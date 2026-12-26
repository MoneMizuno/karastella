"""剪下、複製、貼上、刪除（studio-ui §2.2「編輯」、§1.9、§4.3；ir-reference §11）。

- 作用在指令面（歌詞表、時間軸）：快捷鍵只在它們有焦點時作用，文字輸入元件照它自己的（studio-ui §4.3）。
- 複製什麼由核心判斷（單位或整行，PV-28）。剪貼簿同時放純文字（`text/plain`）、A2 文字（`text/x-lrc`，PV-29）與
  IR 片段（`application/x-kotonoha-fragment+json`，只給本程式貼上）。
- 寫剪貼簿可能失敗：別的程式（例：Windows 的剪貼簿記錄）剛好開著剪貼簿時，Qt 重試幾次就放棄、不會告訴你。
  這裡寫完確認剪貼簿真的是這一份，不是就再試（共 3 次；Qt 每次失敗自己會等約 0.3 秒，最多約 1 秒），還是不行就在
  狀態列寫明「沒有複製成功」（例：Free Download Manager 之類監看剪貼簿的程式會長時間開著剪貼簿）。
- 剪下＝複製再刪除，**複製成功才刪**；刪除：單位用原地改字拿掉那幾個字（會丟時間先開預覽），整行用「刪除行」（範圍裡的每一行；
  有自己的時間的先確認）。
- 貼上：有本程式的片段就用它，沒有就把文字照格式偵測讀進來（LRC、字幕格式；認不出時當成沒有時間的歌詞）。
  配對行貼不上（貼在非主軌、或對不到軌）時先開影響預覽。
- 打點模式中剪下、貼上、刪除停用（studio-ui §4.4；複製照常）。
"""

import karastella
from karastella_qt.i18n import translate
from PySide6.QtCore import QCoreApplication, QDeadlineTimer, QEventLoop, QMimeData, QObject, QThread
from PySide6.QtGui import QGuiApplication

from karastella_studio.lineops import line_refusal_text

FRAGMENT_MIME = "application/x-kotonoha-fragment+json"
# A2 文字的剪貼簿格式（PV-29：沒有公認的 MIME，用這個名字；純文字另外放）
LRC_MIME = "text/x-lrc"
IDS = ("edit.cut", "edit.copy", "edit.paste", "edit.delete")
# 剪貼簿正被別的程式開著時：重試幾次、每次等幾毫秒
SET_TRIES, SET_WAIT_MS = 6, 50
CHANGES = ("edit.cut", "edit.paste", "edit.delete")


def let_others_finish():
    """等別的程式用完剪貼簿。遠端桌面、剪貼簿紀錄這一類程式開著它的時候，多半正在跟我們要剛才複製的內容：要處理系統的訊息
    它才讀得完，光是等會一直卡住。不處理按鍵與滑鼠（這時候再按一次不會插進來）。"""
    end = QDeadlineTimer(SET_WAIT_MS)
    while not end.hasExpired():
        QCoreApplication.processEvents(QEventLoop.ProcessEventsFlag.ExcludeUserInputEvents, 10)
        QThread.msleep(5)


class Clipboard(QObject):
    def __init__(self, win, document, registry, editing, lineops, textedit, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.lineops = lineops
        self.textedit = textedit
        self.segmenting = segmenting
        surfaces = [document.table]
        timeline = getattr(win, "timeline", None)
        if timeline is not None:
            surfaces.append(timeline.view)
        for cid in IDS:
            registry.surface(cid, *surfaces)
        registry.action("edit.copy").triggered.connect(self.copy)
        registry.action("edit.cut").triggered.connect(self.cut)
        registry.action("edit.paste").triggered.connect(self.paste)
        registry.action("edit.delete").triggered.connect(self.delete)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    def update_enabled(self):
        tapping = self.reg.action("tag.tapMode").isChecked()
        has = self.doc.session is not None
        self.reg.action("edit.copy").setEnabled(has)
        for cid in CHANGES:
            self.reg.action(cid).setEnabled(has and not tapping)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def copy(self):
        s = self.doc.session
        clip = s.copy_clip() if s is not None else None
        if clip is None:
            self._say(translate("Clipboard", "先選一行或一段。"))
            return None
        if not self._put(clip):
            self._say(translate("Clipboard", "⚠ 剪貼簿正由其他程式使用，本次未能複製，請再試一次。"))
            return None
        if clip["words"]:
            self._say(translate("Clipboard", "已複製 {0} 個單位").format(clip["words"]))
        else:
            self._say(translate("Clipboard", "已複製 {0} 行").format(clip["lines"]))
        return clip

    @staticmethod
    def _put(clip):
        """寫進剪貼簿，確認剪貼簿真的是這一份；不是就重試。成功回 True。"""
        cb = QGuiApplication.clipboard()
        for k in range(SET_TRIES):
            md = QMimeData()
            md.setText(clip["text"])
            md.setData(FRAGMENT_MIME, clip["json"].encode("utf-8"))
            if clip["lrc"]:
                md.setData(LRC_MIME, clip["lrc"].encode("utf-8"))
            cb.setMimeData(md)
            got = cb.mimeData()
            if got is not None and got.hasFormat(FRAGMENT_MIME) and bytes(got.data(FRAGMENT_MIME)) == clip["json"].encode("utf-8"):
                return True
            if k + 1 < SET_TRIES:
                let_others_finish()
        return False

    def cut(self):
        if self.copy() is not None:
            self.delete()

    def delete(self):
        s = self.doc.session
        if s is None or s.selection is None:
            return
        text = s.cut_text()
        if text is not None:
            track, line, _st = s.selection
            self.textedit.commit(track, line, text, title=translate("LineOps", "刪除"))
            return
        self.lineops.run("delete")

    def paste(self):
        s = self.doc.session
        if s is None:
            return
        json, text = None, None
        for k in range(SET_TRIES):
            # 讀剪貼簿也可能剛好被別的程式開著（讀到空的）：再讀一次
            md = QGuiApplication.clipboard().mimeData()
            json = bytes(md.data(FRAGMENT_MIME)).decode("utf-8") if md is not None and md.hasFormat(FRAGMENT_MIME) else None
            text = md.text() if md is not None and md.hasText() else None
            if json is not None or text or k + 1 == SET_TRIES:
                break
            let_others_finish()
        if json is None and not text:
            self._say(translate("Clipboard", "剪貼簿中沒有可貼上的歌詞。"))
            return
        rules, latin = self.segmenting.rules()
        try:
            plan = s.paste_plan(json=json, text=None if json else text, rules=rules, latin_split=latin)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            self._say(
                {
                    "bad_clipboard": translate("Clipboard", "無法辨識剪貼簿的內容，未貼上。"),
                    "negative_after_offset": translate("Clipboard", "依此文件的全曲偏移換算後，部分時間為負值，未貼上。"),
                }.get(why)
                or line_refusal_text(why)
            )
            return
        if plan["needs_review"]:
            self.lineops.preview("paste", plan)
            return
        try:
            cs = s.line_commit(plan["revision"])
        except karastella.EditRefused as e:
            self._say(line_refusal_text(e.args[0] if e.args else ""))
            return
        self.editing._apply(cs)
