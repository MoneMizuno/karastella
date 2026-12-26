"""不連續的多段選取（docs/design/time-clipboard.md §4.4；PV-474）。

- 歌詞表 Ctrl＋點選：加一段（目前的選取收成其他段、從點的那一站另起一段），點在已選的段上＝取消那一段（核心 `add_segment`）。
- 每段都畫選取色（併進歌詞表的範圍）；狀態列寫「選取 N 段，共 M 行」。
- Esc 或單純點選回到一段；復原、重做後也回到一段（核心）。只在同一條軌。打點模式中 Ctrl＋點選照一般的點選。
- 支援多段的指令：整段平移與比例縮放（對話框）、清除時間、複製與特殊貼上時間、標註；其他作用在選取上的指令在多段時停用，
  滑過時狀態列說「這個指令只作用在一段」（`LOCKED`）。回到一段時恢復原本的狀態。
"""

from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt, Signal

# 多段時停用：作用在選取（或游標那一行）上、核心沒有照段處理的指令
LOCKED = (
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.delete",
    "lyric.editLine",
    "lyric.insertLine.above",
    "lyric.insertLine.below",
    "lyric.splitLine",
    "lyric.joinLine",
    "lyric.deleteLine",
    "lyric.pairTo",
    "lyric.moveToTrack.new",
    "lyric.seg.merge",
    "lyric.seg.mergePrev",
    "lyric.seg.split",
    "lyric.seg.resegLine",
    "lyric.seg.kanaMerge",
    "lyric.reading.ruby",
    "lyric.reading.twoLine",
    "lyric.reading.kanaTiming",
    "lyric.reading.autoAlign",
    "lyric.reading.auto",
    "lyric.reading.clearTimes",
    "lyric.track.realign",
    "lyric.track.followMain",
    "tag.setToPlayhead",
    "tag.setTime",
    "tag.distribute",
    "tag.fill.selection",
    "tag.fixDupZero",
    "tag.fixOrder",
    "tag.alignLineHead",
    "tag.fixEndOverlap",
    "tag.nudge.plus50",
    "tag.nudge.minus50",
    "tag.nudge.plus100",
    "tag.nudge.minus100",
    "tag.nudge.plus10",
    "tag.nudge.minus10",
    "tag.nudge.plus1",
    "tag.nudge.minus1",
    "tag.groupShift.plus50",
    "tag.groupShift.minus50",
    "tag.groupShift.plus10",
    "tag.groupShift.minus10",
    "tag.groupShift.plus100",
    "tag.groupShift.minus100",
    "play.selection",
    "play.toSelection",
    "play.loop.selection",
)


def merged_range(session):
    """歌詞表、時間軸要畫的範圍：（軌, {行: 選到的幾段（頭尾的單位）}）；沒有單位的行是空的。沒有範圍時 None。
    同一行裡有兩段時各自列（中間沒選到的單位不算進去）。"""
    rng = session.selection_range()
    spans = session.segment_spans() if session.segment_count() > 1 else None
    track = rng[0] if rng is not None else (session.selection[0] if session.selection else None)
    if track is None or (rng is None and not spans):
        return None
    lines = {}
    for seg in spans or []:
        for line, first, last in seg:
            got = lines.setdefault(line, [])
            if first is not None:
                got.append((first, last))
    for line, span in rng[1] if rng is not None else []:
        if line not in lines:
            lines[line] = [] if span is None else [span]
    return track, {line: tuple(sorted(set(got))) for line, got in lines.items()}


def describe(session):
    """多段時的說明：(段數, 「第 1～2 行、第 5～6 行」, 共幾行)；一段時 None。"""
    if session.segment_count() <= 1:
        return None
    spans = session.segment_spans() or []
    parts = []
    total = 0
    for seg in spans:
        numbers = []
        for line, _first, _last in seg:
            r = session.row_of_line(line)
            if r is not None:
                numbers.append(session.rows(r, r + 1)[0][3])
        if not numbers:
            continue
        total += len(numbers)
        lo, hi = min(numbers), max(numbers)
        parts.append(translate("MultiSelect", "第 {0} 行").format(lo) if lo == hi else translate("MultiSelect", "第 {0}～{1} 行").format(lo, hi))
    return len(spans), "、".join(parts), total


class MultiSelect(QObject):
    # 回到一段、指令恢復之後
    unlocked = Signal()

    def __init__(self, win, document, registry, editing, tapping):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.tapping = tapping
        # 停用前的狀態：指令 ID → 原本 enabled
        self._saved = {}
        # 自己在設 enabled 時（changed 訊號不當成別的模組的意思）
        self._setting = False
        document.table.stationCtrlClicked.connect(self.add_segment)
        document.table.stationCtrlDragged.connect(self.drag_segment)
        document.table.installEventFilter(self)
        editing.applied.connect(lambda _cs: self.refresh())
        document.sessionChanged.connect(self.refresh)
        for cid in LOCKED:
            a = self.reg.action(cid)
            # 別的模組在多段時把它打開：照樣關回去（hovered：說明為什麼不能用）
            a.changed.connect(lambda c=cid: self._relock(c))
            a.hovered.connect(lambda c=cid: self._hint(c))

    def count(self):
        s = self.doc.session
        return s.segment_count() if s is not None else 0

    def add_segment(self, track, line, station):
        s = self.doc.session
        if s is None:
            return
        if self.tapping is not None and self.tapping.active:
            # 打點模式中不能多選（游標就是選取）：照一般的點選
            self.editing.on_click(track, line, station)
            return
        self.editing._apply(s.add_segment(track, line, station), select_only=True)

    def drag_segment(self, start, to):
        """Ctrl＋拖曳：從按下的那一站到拖到的那一站加一段；打點模式中不選（游標就是選取）。"""
        s = self.doc.session
        if s is not None and not (self.tapping is not None and self.tapping.active):
            self.editing._apply(s.drag_segment(tuple(start), tuple(to)), select_only=True)

    def clear(self):
        s = self.doc.session
        if s is None or s.segment_count() <= 1:
            return False
        s.clear_segments()
        self.doc.table.model_.set_range(merged_range(s))
        self.refresh()
        return True

    def eventFilter(self, obj, e):
        esc = e.type() == QEvent.Type.KeyPress and e.key() == Qt.Key.Key_Escape and e.modifiers() == Qt.KeyboardModifier.NoModifier
        if esc and self.count() > 1 and not (self.tapping is not None and self.tapping.active):
            self.clear()
            return True
        return False

    def refresh(self):
        s = self.doc.session
        info = describe(s) if s is not None else None
        if info is None:
            self._unlock()
            return
        n, where, total = info
        self._lock()
        self.win.statusBar().showMessage(
            translate("MultiSelect", "選取 {0} 段，共 {1} 行（{2}；Ctrl＋點選加選或取消一段、Esc 回到一段）").format(n, total, where)
        )

    def _set(self, a, on):
        self._setting = True
        try:
            a.setEnabled(on)
        finally:
            self._setting = False

    def _lock(self):
        for cid in LOCKED:
            a = self.reg.action(cid)
            # 讀各模組要的狀態：原始碼模式中看起來一律不能按
            if cid not in self._saved:
                self._saved[cid] = a.wanted()
            if a.wanted():
                self._set(a, False)

    def _relock(self, cid):
        if self._setting or cid not in self._saved or self.count() <= 1:
            return
        a = self.reg.action(cid)
        # 別的模組照它自己的條件改了：記下它要的（回到一段時用），這段期間仍然關著
        self._saved[cid] = a.wanted()
        if a.wanted():
            self._set(a, False)

    def _unlock(self):
        saved, self._saved = self._saved, {}
        for cid, on in saved.items():
            self._set(self.reg.action(cid), on)
        if saved:
            # 多段期間選取換了種類（例：點到翻譯行），記下的狀態可能過時：請各模組照現在的選取再算一次
            self.unlocked.emit()

    def _hint(self, cid):
        if cid in self._saved and self.count() > 1:
            self.win.statusBar().showMessage(translate("MultiSelect", "這個指令只作用在一段：按 Esc 回到一段再用。"), 3000)
