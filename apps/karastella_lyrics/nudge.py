"""桌面歌詞的時間微調（design/offset-nudge §4、§5.1）：互動模式外框右上角的一小組。

- 目前值（按了打開小選單：±10 細修、歸零、記住這首的微調、把這個值加到全域偏移、說明）、−、＋（每次 50 ms；按住連續）、對齊。
- 點一下對齊：按「對齊…」之後，在一句開始唱的那一刻按「按下去」（或全域熱鍵「對齊」，一次到位）：偏移＝按下時歌曲的位置－那一句的開頭
  （核心 `Display.align_offset`；前後 8 秒內沒有句子開頭時不改、說明原因）。
- 每次改了在那一組下面浮出提示約 1.5 秒；一般的透明 KTV 什麼都不多畫（只有互動模式看得到）。
- 微調預設只有這次（換曲歸零）；「記住這首」記在這首記住的設定（依音檔，`nudge_ms`；不改歌詞檔），記著時再調會跟著更新（PV-480）。
"""

from karastella_qt.commands import fill_menu
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, QTimer

# −／＋ 一次的量
STEP_MS = 50
# 提示停留多久
TOAST_MS = 1500


def signed(ms):
    """「+120」「−80」「0」（負號用 U+2212，和選單的寫法一樣）。"""
    ms = int(ms)
    if ms > 0:
        return f"+{ms}"
    if ms < 0:
        return f"−{-ms}"
    return "0"


class Nudge(QObject):
    def __init__(self, lyr):
        super().__init__(lyr)
        from PySide6.QtWidgets import QMenu

        from karastella_lyrics import menus

        self.lyr = lyr
        self.aligning = False
        self._toast = QTimer(self)
        self._toast.setSingleShot(True)
        self._toast.setInterval(TOAST_MS)
        self._toast.timeout.connect(lambda: self.root.setProperty("nudgeToast", ""))
        self.menu = QMenu()
        self.menu.setObjectName("lyrics.nudge.menu")
        fill_menu(self.menu, menus.nudge(translate), lyr.reg)
        root = self.root
        root.nudgeStep.connect(lambda d: lyr.adjust(STEP_MS * (1 if d > 0 else -1)))
        root.nudgeMenu.connect(self._open_menu)
        root.nudgeAlign.connect(self.align_button)
        lyr.overlay.interactive_changed.connect(self._interactive)
        self.refresh()

    @property
    def root(self):
        return self.lyr.overlay.host.root

    # ── 畫面

    def refresh(self):
        r = self.root
        r.setProperty("nudgeText", translate("Lyrics", "微調 {0} ms").format(signed(self.lyr.adjust_ms)))
        r.setProperty("nudgeAlignText", translate("Lyrics", "按下去") if self.aligning else translate("Lyrics", "對齊…"))
        r.setProperty("nudgeAligning", self.aligning)
        reg = self.lyr.reg
        reg.action("lyrics.adjust.toGlobal").setEnabled(self.lyr.adjust_ms != 0)
        reg.action("lyrics.adjust.remember").setEnabled(self.lyr.song is not None and self.lyr.settings is not None)

    def toast(self, text):
        self.root.setProperty("nudgeToast", text)
        self._toast.start()

    def changed(self):
        """微調改了（−／＋、小選單、系統匣、熱鍵）：更新目前值、浮出「微調 +120 ms（全域 +50 ms）」。"""
        self.refresh()
        base = self.lyr.total_offset() - self.lyr.adjust_ms
        self.toast(translate("Lyrics", "微調 {0} ms（全域 {1} ms）").format(signed(self.lyr.adjust_ms), signed(base)))

    def _interactive(self, on):
        if not on and self.aligning:
            self.aligning = False
            self.refresh()

    def _open_menu(self, x, y):
        from PySide6.QtCore import QPoint

        self.refresh()
        self.menu.popup(self.lyr.overlay.view.mapToGlobal(QPoint(int(x), int(y))))

    # ── 點一下對齊

    def align_button(self):
        """「對齊…」：第一下準備好、第二下（「按下去」）就是那一刻。"""
        if not self.aligning:
            self.aligning = True
            self.refresh()
            self.root.setProperty("nudgeToast", translate("Lyrics", "請在下一句開始演唱的瞬間按「按下去」"))
            self._toast.stop()
            return
        self.align_now()

    def align_now(self):
        """照現在歌曲的位置對齊最近的一句開頭（熱鍵「對齊」直接走這裡）。"""
        self.aligning = False
        lyr = self.lyr
        display = lyr.presenter.display
        follower = lyr.presenter.follower
        if display is None or follower.shown is None:
            self.refresh()
            self.toast(translate("Lyrics", "沒有播放中的歌詞，未變更"))
            return
        pos = round(follower.displayed(lyr.presenter.clock()))
        total = lyr.total_offset()
        hit = display.align_offset(pos, total)
        if hit is None:
            self.refresh()
            self.toast(translate("Lyrics", "附近沒有句子的開頭，未變更（請在句子開始演唱的瞬間按下）"))
            return
        _start, new_total = hit
        lyr.adjust(new_total - total, quiet=True)
        self.refresh()
        self.toast(translate("Lyrics", "已對齊：微調 {0} ms").format(signed(lyr.adjust_ms)))

    # ── 記住這首、加到全域、說明

    def remembered(self):
        rec = self.lyr.song_record()
        return rec is not None and "nudge_ms" in rec

    def set_remember(self, on):
        lyr = self.lyr
        rec = lyr.song_record()
        if rec is None:
            return
        if on:
            rec["nudge_ms"] = int(lyr.adjust_ms)
            text = translate("Lyrics", "已記住：此曲下次播放時微調 {0} ms").format(signed(lyr.adjust_ms))
        else:
            rec.pop("nudge_ms", None)
            text = translate("Lyrics", "不再記住這首的微調")
        lyr.save_song_record(rec)
        self.refresh()
        self.toast(text)

    def follow_remembered(self):
        """記著這首的微調時，再調就跟著更新（PV-480）。"""
        rec = self.lyr.song_record()
        if rec is not None and "nudge_ms" in rec and rec["nudge_ms"] != self.lyr.adjust_ms:
            rec["nudge_ms"] = int(self.lyr.adjust_ms)
            self.lyr.save_song_record(rec)

    def to_global(self):
        lyr = self.lyr
        if not lyr.adjust_ms:
            return
        try:
            glob = int(lyr.conf("overlay.offset_ms"))
        except (TypeError, ValueError):
            glob = 0
        glob += lyr.adjust_ms
        lyr.set_global_offset(glob)
        rec = lyr.song_record()
        if rec is not None and "nudge_ms" in rec:
            # 加到全域之後這首不再另外偏（不然會重複加）
            rec.pop("nudge_ms", None)
            lyr.save_song_record(rec)
        lyr.reg.action("lyrics.adjust.remember").setChecked(False)
        lyr.adjust(None, quiet=True)
        self.refresh()
        self.toast(translate("Lyrics", "已加到全域偏移：全域 {0} ms").format(signed(glob)))

    def help(self):
        from PySide6.QtCore import Qt
        from PySide6.QtWidgets import QMessageBox

        text = "\n\n".join((
            translate("Lyrics", "微調僅影響歌詞出現的時間（正值＝歌詞延後），不會修改歌詞檔。"),
            translate("Lyrics", "−／＋ 每次 50 ms，按住可連續調整；小選單提供 ±10 ms 細調。換曲時歸零，除非已選取「記住這首的微調」。"),
            translate("Lyrics", "按一下對齊：按「對齊…」後，在下一句開始演唱的瞬間按「按下去」，即依該時刻對齊。也可以在「設定 ▸ 熱鍵」指定「對齊」的熱鍵。"),
            translate("Lyrics", "所有歌曲的偏移量都相同時（例：更換藍牙耳機後），請使用「把這個值加到全域偏移」。"),
        ))
        box = QMessageBox(QMessageBox.Icon.Information, translate("Lyrics", "時間微調"), text)
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setObjectName("lyrics.nudge.help")
        box.open()
        self._help = box
