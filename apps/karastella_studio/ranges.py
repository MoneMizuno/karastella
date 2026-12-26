"""範圍選取（studio-ui §1.9「選取與鍵盤」、§4.3）與作用在範圍上的指令。

- Shift＋方向鍵延伸、Shift＋點選延伸到那一站、全選（Ctrl+A）＝這條軌的全部行；選取只在同一條軌裡（核心判斷）。
  打點模式中延伸選取停用（tap-flow §1.2）；進打點模式時從範圍的第一站開始（核心）。
- **在錨點間自動均分**（D；dialogs §8）：範圍裡沒有已打的時間時直接補；有的話先列出，讓你選
  「只補沒有時間的」（預設）、「全部重新均分（會覆寫 N 個）」或取消。
- 清除時間、合併單位在有範圍時作用在範圍（editing、segmenting）。
"""

import karastella
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject
from PySide6.QtWidgets import QDialog, QPushButton

from karastella_studio.impact import ImpactPreview
from karastella_studio.segmenting import seg_refusal_text

EXTEND = {
    "tag.extend.left": "left",
    "tag.extend.right": "right",
    "tag.extend.up": "up",
    "tag.extend.down": "down",
}
# 打點模式中停用的（延伸選取、全選、均分）
# 跳著延伸（studio-ui §1.9：只延伸到同一條軌的行）：到行首、行尾、一頁、軌的開頭與結尾
JUMPS = ("tag.extend.home", "tag.extend.end", "tag.extend.pageUp", "tag.extend.pageDown", "tag.extend.trackStart", "tag.extend.trackEnd")
TAP_OFF = (*EXTEND, *JUMPS, "edit.selectAll", "edit.selectLine", "tag.distribute")


class Ranges(QObject):
    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        surfaces = [document.table]
        timeline = getattr(win, "timeline", None)
        if timeline is not None:
            surfaces.append(timeline.view)
        for cid, d in EXTEND.items():
            registry.surface(cid, *surfaces).triggered.connect(lambda _=False, x=d: self.extend(x))
        registry.surface("edit.selectAll", *surfaces).triggered.connect(self.select_all)
        registry.action("edit.selectLine").triggered.connect(self.select_line)
        for cid in JUMPS:
            registry.surface(cid, *surfaces).triggered.connect(lambda _=False, c=cid: self.extend_jump(c))
        registry.surface("tag.distribute", *surfaces).triggered.connect(self.distribute)
        # 第一行／最後一行：打點模式中照打點游標的規則（點那一行）
        for cid in ("tag.firstLine", "tag.lastLine"):
            registry.surface(cid, *surfaces).triggered.connect(lambda _=False, c=cid: self.jump_line(c))
        document.table.stationShiftClicked.connect(self.select_to)
        document.table.stationDragged.connect(self.drag_to)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    def update_enabled(self):
        on = self.doc.session is not None and not self.reg.action("tag.tapMode").isChecked()
        for cid in TAP_OFF:
            self.reg.action(cid).setEnabled(on)

    def _session(self):
        return self.doc.session

    def extend(self, direction):
        s = self._session()
        if s is not None:
            self.editing._apply(s.extend_selection(direction), select_only=True)

    def select_to(self, track, line, station):
        s = self._session()
        if s is None or self.reg.action("tag.tapMode").isChecked():
            # 打點模式中 Shift＋點選照一般的點選（移動游標）
            self.editing.on_click(track, line, station)
            return
        self.editing._apply(s.select_to(track, line, station), select_only=True)

    def drag_to(self, track, line, station):
        """按住滑鼠拖曳：從按下的那一站延伸到拖到的那一站（studio-ui §1.9）；打點模式中不選（游標就是選取）。"""
        s = self._session()
        if s is not None and not self.reg.action("tag.tapMode").isChecked():
            self.editing._apply(s.select_to(track, line, station), select_only=True)

    def select_all(self):
        s = self._session()
        if s is not None:
            self.editing._apply(s.select_all(), select_only=True)

    def extend_jump(self, cid):
        """把範圍的另一端移到行首、行尾、上下一頁、這條軌的開頭或結尾（錨點不動）。"""
        s = self._session()
        if s is None or s.selection is None:
            return
        track, line, station = s.selection
        lines = [r for r in s.rows(0, s.row_count()) if r[1] == track and r[0] != "reading"]
        at = next((k for k, r in enumerate(lines) if r[2] == line), None)
        if at is None:
            return
        # 一頁＝看得到的列數減一（PV-35）
        page = max(1, self.doc.table.viewport().height() // max(1, self.doc.table.verticalHeader().defaultSectionSize()) - 1)
        if cid == "tag.extend.home":
            k, unit = at, 0
        elif cid == "tag.extend.end":
            k, unit = at, -1
        elif cid == "tag.extend.pageUp":
            k, unit = max(0, at - page), station
        elif cid == "tag.extend.pageDown":
            k, unit = min(len(lines) - 1, at + page), station
        elif cid == "tag.extend.trackStart":
            k, unit = 0, 0
        else:
            k, unit = len(lines) - 1, -1
        n = len(lines[k][7])
        if n == 0:
            st = "head"
        elif unit == -1:
            st = n - 1
        elif isinstance(unit, int):
            st = min(unit, n - 1)
        else:
            st = 0
        self.editing._apply(s.select_to(track, lines[k][2], st), select_only=True)

    def jump_line(self, cid):
        """選到目前這條軌的第一行或最後一行（行頭；打點模式中照打點游標的規則，editing.on_click）。"""
        s = self._session()
        if s is None or s.selection is None:
            return
        track = s.selection[0]
        lines = [r for r in s.rows(0, s.row_count()) if r[1] == track and r[0] != "reading"]
        if not lines:
            return
        r = lines[0] if cid == "tag.firstLine" else lines[-1]
        self.editing.on_click(track, r[2], "head")

    def select_line(self):
        """選取整行：目前這一行的第一個到最後一個單位（沒有單位的行選行頭）。"""
        s = self._session()
        if s is None or s.selection is None:
            return
        track, line, _st = s.selection
        r = s.row_of(track, line)
        n = len(s.rows(r, r + 1)[0][7]) if r is not None else 0
        if n == 0:
            self.editing.on_click(track, line, "head")
            return
        self.editing._apply(s.select(track, line, 0), select_only=True)
        self.editing._apply(s.select_to(track, line, n - 1), select_only=True)

    def distribute(self):
        s = self._session()
        if s is None:
            return
        rules, latin = self.segmenting.rules()

        def plan(overwrite):
            return s.seg_plan("distribute", include_manual=overwrite, rules=rules, latin_split=latin)

        try:
            over = plan(True)
        except karastella.EditRefused:
            over = None
        overwritten = sum(len(c["losses"]) for c in over["lines"]) if over else 0
        if overwritten == 0:
            # 範圍裡沒有已打的時間：直接補
            try:
                got, cs = s.seg_apply("distribute", rules=rules, latin_split=latin)
            except karastella.EditRefused as e:
                self.win.statusBar().showMessage(seg_refusal_text(e.args[0] if e.args else ""), 5000)
                return
            if got == "applied":
                self.editing._apply(cs)
            return
        dlg = ImpactPreview(self.win, translate("Ranges", "在錨點間自動均分"), jump=self.segmenting._jump)
        rows, losses = self.segmenting.rows(over)
        dlg.set_rows(rows, translate("Ranges", "範圍內已有 {0} 個已標記的時間").format(overwritten), losses)
        dlg.apply_button.setText(translate("Ranges", "全部重新均分（會覆寫 {0} 個）(&R)").format(overwritten))
        fill = QPushButton(translate("Ranges", "只補沒有時間的(&F)"))
        fill.setObjectName("distribute.fill")
        fill.clicked.connect(lambda: dlg.done(2))
        dlg.add_button(fill)
        # 預設是「只補沒有時間的」（dialogs §8）
        dlg.cancel.setDefault(False)
        fill.setDefault(True)
        answer = self.segmenting.run(dlg)
        code = int(getattr(answer, "value", answer))
        if code not in (int(QDialog.DialogCode.Accepted.value), 2):
            return
        try:
            # 套用＝全部重新均分；2＝只補沒有時間的
            p = plan(code != 2)
            cs = s.seg_commit(p["revision"])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(seg_refusal_text(e.args[0] if e.args else ""), 5000)
            return
        self.editing._apply(cs)

    def in_range(self, track, line, station):
        """這一站在目前的範圍裡嗎（右鍵選單用：在範圍裡按右鍵不改選取，開 S3）。"""
        s = self._session()
        rng = s.selection_range() if s is not None else None
        if rng is None or rng[0] != track:
            return False
        for lid, span in rng[1]:
            if lid == line:
                if span is None or not isinstance(station, int):
                    return True
                return span[0] <= station <= span[1]
        return False
