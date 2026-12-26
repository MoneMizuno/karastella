"""這一首的間奏設定：歌詞 ▸ 標註 ▸ 間奏 ▸。

- 空白行（主軌上有時間、沒有字的行）標「自動判斷／是間奏／不是間奏」：選取範圍裡的空白行一起標，其他行略過；
  選取裡沒有空白行時三項都停用。
- 「這首的間奏門檻 ▸」：照設定、3～20 秒（和桌面歌詞右鍵選單的同一組）。
- 存在專案檔的 `work.interlude` 與這首記住的設定（`records/lyrics.json`；空白行用時間對回），**不寫進歌詞檔**。
  不是編輯步驟：不進復原歷史，算未存變更（PV-110）。改了就重寫紀錄、告訴桌面歌詞重讀（沒在執行就略過）。
- 預覽跟著（門檻照這一首的，標記由核心套進顯示時間軸）。
"""

import json

from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Signal
from PySide6.QtGui import QActionGroup

from karastella_studio import source_mode

MARKS = {
    "lyric.mark.interlude.auto": None,
    "lyric.mark.interlude.yes": True,
    "lyric.mark.interlude.no": False,
}
# 這首的間奏門檻（秒；None＝照設定）——和桌面歌詞的「這首的間奏門檻 ▸」同一組
GAPS = {
    "lyric.mark.interludeGap.default": None,
    "lyric.mark.interludeGap.3": 3000,
    "lyric.mark.interludeGap.5": 5000,
    "lyric.mark.interludeGap.8": 8000,
    "lyric.mark.interludeGap.10": 10000,
    "lyric.mark.interludeGap.15": 15000,
    "lyric.mark.interludeGap.20": 20000,
}
IDS = (*MARKS, *GAPS)
MENUS = ("menu.lyric.mark", "menu.lyric.mark.interlude", "menu.lyric.mark.interludeGap")


# 這首記住的設定裡跟著目前文件的欄位（間奏、「管理演唱者」設的顏色與順序）；其他欄位由辨識結果那一邊寫
LIVE_KEYS = ("interlude", "interlude_gap_ms", "singer_colors", "singer_order")


def record_has_content(value):
    """這首記住的設定的值有沒有要記的（沒有就拿掉那一筆）。"""
    return any(value.get(k) for k in ("no_split", "reverted", "roles", "auto_reading", *LIVE_KEYS))


class Interlude(QObject):
    # 改了這一首的間奏設定（預覽重算用）
    changed = Signal()

    def __init__(self, win, document, registry, editing, settings):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.settings = settings
        self.mark_group = QActionGroup(self)
        self.mark_group.setExclusive(False)
        for cid, v in MARKS.items():
            a = registry.action(cid)
            a.setCheckable(True)
            self.mark_group.addAction(a)
            a.triggered.connect(lambda _=False, value=v: self.set_mark(value))
        self.gap_group = QActionGroup(self)
        for cid, ms in GAPS.items():
            a = registry.action(cid)
            a.setCheckable(True)
            self.gap_group.addAction(a)
            a.triggered.connect(lambda _=False, value=ms: self.set_gap(value))
        menus = getattr(win, "menus", {})
        for mid in MENUS:
            m = menus.get(mid)
            if m is not None:
                m.aboutToShow.connect(self.update_checks)
        document.sessionChanged.connect(self.update_checks)
        editing.applied.connect(lambda _cs: self.update_checks())
        # 演唱者的顏色：改了（含復原、重做）就跟著改紀錄（singer-display §3.4）；換一份文件時只記下現在的樣子
        self._colors = {}
        document.sessionChanged.connect(self._note_colors)
        editing.applied.connect(self._follow_colors)
        self.update_checks()

    # ------------------------------------------------------------------ 狀態

    def _writable(self):
        s = self.doc.session
        return s is not None and s.read_only is None

    def update_checks(self):
        s = self.doc.session
        st = s.interlude_state() if self._writable() else None
        for cid, v in MARKS.items():
            a = self.reg.action(cid)
            a.setEnabled(st is not None)
            a.setChecked(st is not None and not st[1] and st[0] is v)
        gap = s.interlude_gap() if s is not None else None
        for cid, ms in GAPS.items():
            a = self.reg.action(cid)
            a.setEnabled(self._writable())
            a.setChecked(s is not None and gap == ms)

    # ------------------------------------------------------------------ 指令

    def set_mark(self, value):
        s = self.doc.session
        if not self._writable() or source_mode.locked(self.win):
            return
        if s.set_interlude_mark(value) == 0:
            self._say(translate("Interlude", "選取裡沒有空白行：間奏只標在有時間、沒有字的行。"))
        else:
            self._after()
        self.update_checks()

    def set_gap(self, ms):
        s = self.doc.session
        if not self._writable() or source_mode.locked(self.win):
            return
        if s.set_interlude_gap(ms):
            self._after()
        self.update_checks()

    def _after(self):
        self.remember()
        self.doc._show()
        fields = getattr(self.win, "status_fields", None)
        if fields is not None and hasattr(fields, "update_project"):
            fields.update_project()
        self.changed.emit()

    # ------------------------------------------------------------------ 這首記住的設定

    def _singer_colors(self):
        """「管理演唱者」設的顏色與順序現在的樣子。"""
        s = self.doc.session
        if s is None:
            return {}, []
        rows = s.singers()
        return {r[1]: r[3] for r in rows if r[3]}, [r[1] for r in rows] if s.singers_by_list else []

    def _note_colors(self):
        self._colors = self._singer_colors()

    def _follow_colors(self, _cs):
        now = self._singer_colors()
        if now != self._colors:
            self._colors = now
            self.remember()

    def remember(self):
        """紀錄裡跟著目前文件的那幾欄照目前的狀態改寫（其他欄位照舊；沒有要記的就拿掉那一筆），再告訴桌面歌詞重讀。"""
        s = self.doc.session
        if self.settings is None or s is None:
            return
        key = s.song_record_key()
        if key is None:
            return
        key = json.loads(key)
        old = self.settings.record("lyrics", key)
        value = dict(old) if isinstance(old, dict) else {}
        current = json.loads(s.song_record())
        for k in LIVE_KEYS:
            if current.get(k):
                value[k] = current[k]
            else:
                value.pop(k, None)
        saved = self.settings.remember("lyrics", key, value) if record_has_content(value) else self.settings.forget("lyrics", key)
        if not saved.ok:
            self._say(translate("Interlude", "這首記住的設定未能儲存（{0}）。").format(saved.code))
            return
        from karastella_studio.messages import notify_lyrics

        notify_lyrics("records")

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)
