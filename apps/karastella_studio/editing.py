"""編輯：選取、時間的動作、復原與重做（studio-ui §2.2「編輯」「時間標籤」）。

- 動作都在核心做，回傳變更集；這裡照變更集更新歌詞表、選取、標題列與復原／重做的文字（不自己猜）。
- 核心不做的（沒選取、去掉偏移後是負的…）在狀態列說明原因，不跳對話框。
- 方向鍵（上一個／下一個單位、上一行／下一行）只在指令面（歌詞表）有效，不搶文字輸入框的方向鍵（studio-ui §4.1）。
"""

from contextlib import contextmanager

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import parse_time, time_text
from PySide6.QtCore import QObject, Qt, Signal
from PySide6.QtWidgets import QDialog, QDialogButtonBox, QLabel, QLineEdit, QVBoxLayout

from karastella_studio.lyrics_table import track_name
from karastella_studio.multisel import merged_range

NUDGES = {
    "tag.nudge.plus50": 50,
    "tag.nudge.minus50": -50,
    "tag.nudge.plus100": 100,
    "tag.nudge.minus100": -100,
    "tag.nudge.plus10": 10,
    "tag.nudge.minus10": -10,
    "tag.nudge.plus1": 1,
    "tag.nudge.minus1": -1,
}
# 單組平移（這一行連同同一組的其他軌與讀音；PV-135）：動作在 transform.Transforms.group_shift，快捷鍵和微調一樣只在指令面有效
# 指令面的單鍵（打點模式中停用：tapping.TAP_BLOCKED）
SURFACE_EXTRA = (
    "tag.clear",
    "tag.setToPlayhead",
    "tag.setTime",
    "lyric.insertLine.above",
    "lyric.insertLine.below",
    "lyric.splitLine",
    "lyric.joinLine",
    "lyric.seg.mergePrev",
    "lyric.reading.toggleDisplay",
    # 整段平移…的 Shift+O（PV-425；打點模式中不停用，不在 tapping.TAP_BLOCKED）
    "tag.shift",
)
GROUP_SHIFTS = {
    "tag.groupShift.plus50": 50,
    "tag.groupShift.minus50": -50,
    "tag.groupShift.plus10": 10,
    "tag.groupShift.minus10": -10,
    "tag.groupShift.plus100": 100,
    "tag.groupShift.minus100": -100,
}
MOVES = {
    "tag.prevUnit": "left",
    "tag.nextUnit": "right",
    "tag.prevLine": "up",
    "tag.nextLine": "down",
}


def refusal_text(why):
    return {
        "no_selection": translate("Editing", "先選一個單位或行。"),
        "no_station": translate("Editing", "此處沒有可設定時間的位置。"),
        "no_time": translate("Editing", "此位置尚無時間，無法微調。"),
        "negative_after_offset": translate("Editing", "扣除全曲偏移後將成為負的時間，未變更。"),
        "out_of_range": translate("Editing", "時間超出可儲存的範圍，未變更。"),
        "read_only": translate("Editing", "此文件僅供檢視，無法修改。"),
        "unchanged": translate("Editing", "時間沒有變。"),
    }.get(why, why)


class SetTimeDialog(Dialog):
    """設定時間（dialogs §7）：打字時當場提示——行頭或第一個單位會一起改、比前一個時間早或同值（照樣可以套用）；看不懂的時間
    寫在下面、不能按確定，打的字留著。`note`：核心的 `Session.set_time_note`。"""

    def __init__(self, parent, current, note):
        super().__init__(parent)
        self.setObjectName("setTime")
        self.setWindowTitle(translate("Editing", "設定時間"))
        self._note = note
        col = QVBoxLayout(self)
        self.edit = QLineEdit(time_text(current) if current is not None else "")
        self.edit.setObjectName("setTime.value")
        label = QLabel(translate("Editing", "時間（例：01:23.456）："))
        label.setBuddy(self.edit)
        col.addWidget(label)
        col.addWidget(self.edit)
        self.hint = QLabel()
        self.hint.setObjectName("setTime.hint")
        self.hint.setTextFormat(Qt.TextFormat.PlainText)
        self.hint.setWordWrap(True)
        self.hint.setMinimumHeight(2 * self.fontMetrics().height())
        col.addWidget(self.hint)
        box = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        self.ok = box.button(QDialogButtonBox.StandardButton.Ok)
        self.ok.setText(translate("Options", "確定"))
        box.button(QDialogButtonBox.StandardButton.Cancel).setText(translate("Options", "取消"))
        box.accepted.connect(self.accept)
        box.rejected.connect(self.reject)
        col.addWidget(box)
        self.edit.textChanged.connect(lambda _t: self._check())
        self.edit.selectAll()
        self._check()

    def ms(self):
        return parse_time(self.edit.text())

    def _check(self):
        text, ms = self.edit.text(), self.ms()
        self.ok.setEnabled(ms is not None)
        if ms is None:
            self.hint.setText(translate("Editing", "不是有效的時間：{0}").format(text) if text.strip() else "")
            return
        lines = []
        got = self._note(ms)
        if got is not None:
            coupled, order = got
            if coupled == "head":
                lines.append(translate("Editing", "套用時，行頭將一併改為此時間。"))
            elif coupled is not None:
                lines.append(translate("Editing", "套用時，第一個單位將一併改為此時間。"))
            if order != "ok":
                lines.append(translate("Tapping", "⚠ 比前一個時間早（或同值）。"))
        self.hint.setText("\n".join(lines))


class Editing(QObject):
    # 套用了變更集（時間軸照它重畫）
    applied = Signal(object)

    # 對話框怎麼顯示（測試換掉這一個）
    run_dialog = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        # 打點模式（tapping.Tapping）：開著時點選與方向鍵改成移動打點游標
        self.tapping = None
        table = document.table
        table.stationClicked.connect(self.on_click)
        table.readingClicked.connect(self.on_reading_click)
        reg = registry
        reg.action("edit.undo").triggered.connect(self.undo)
        reg.action("edit.redo").triggered.connect(self.redo)
        reg.action("tag.setTime").triggered.connect(self.set_time)
        reg.action("tag.clear").triggered.connect(self.clear)
        for cid, delta in NUDGES.items():
            reg.action(cid).triggered.connect(lambda _=False, d=delta: self._run(lambda s: s.nudge(d)))
        for cid, direction in MOVES.items():
            reg.action(cid).triggered.connect(lambda _=False, d=direction: self._move(d))
        self.add_surface(table)
        document.sessionChanged.connect(self.reset)
        self.reset()

    def add_surface(self, widget):
        """指令面（歌詞表、時間軸）：方向鍵與微調只在它本身有焦點時有效，焦點在文字輸入框時不搶（studio-ui §4.1、§4.3）。"""
        for cid in (*MOVES, *NUDGES, *GROUP_SHIFTS, *SURFACE_EXTRA):
            self.reg.surface(cid, widget)

    # ------------------------------------------------------------------ 動作

    def on_click(self, track, line, station):
        s = self.doc.session
        if s is not None and s.row_of(track, line) is None and track in s.hidden_tracks():
            # 跳至隱藏的軌上的行（驗證、尋找、移至）：先把那條軌勾回來（studio-ui §1.9）
            try:
                self._apply(s.set_track_hidden(track, False))
            except karastella.EditRefused:
                pass
        if self.tapping is not None and self.tapping.active:
            self.tapping.click(track, line, station)
            return
        self._apply(self.doc.session.select(track, line, station), select_only=True)

    def on_reading_click(self, track, line, station):
        """點歌詞表單位上面的讀音：選到那一段讀音（照全假名打點的站），
        之後清除時間、設定時間、微調都作用在那一段；狀態列寫出那一段與它的時間。
        打點中照點那個單位（打點游標的規則不變）。"""
        s = self.doc.session
        got = s.kana_stations(track, line) if s is not None else None
        k = station[1]
        entry = got[0][k] if got and k < len(got[0]) else None
        if self.tapping is not None and self.tapping.active:
            word = entry[0] if entry is not None else None
            self.on_click(track, line, word if word is not None else "head")
            return
        self.on_click(track, line, station)
        if entry is not None:
            t = entry[2]
            self.win.statusBar().showMessage(
                translate("Editing", "讀音「{0}」：{1}").format(entry[1], time_text(t) if t is not None else "—"), 4000
            )

    def clear(self):
        """清除時間：有範圍時清範圍（單位的開始與結束，蓋到第一個、最後一個單位時連行頭、行尾）；否則只清這一站。"""
        s = self.doc.session
        # 多段選取：最後一段只點了一下（沒有拉範圍）時也是每一段都清（time-clipboard §4.4）
        if s is not None and (s.selection_range() is not None or s.segment_count() > 1):
            try:
                _got, cs = s.seg_apply("clear_range")
            except karastella.EditRefused as e:
                self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 4000)
                return
            self._apply(cs)
            return
        self._run(lambda s: s.clear_time())

    def _move(self, direction):
        if self.tapping is not None and self.tapping.active:
            self.tapping.move(direction)
            return
        self._apply(self.doc.session.move_selection(direction), select_only=True)

    def run(self, fn):
        """跑一個時間的動作（`fn(session)` 回傳變更集）；核心不做時在狀態列說明。"""
        self._run(fn)

    def drag_to(self, track, line, station, ms):
        """時間軸上拖曳放開：選那一站、改成拖到的時間（一個復原步驟）。站是 `("unit_end", k)`＝第 k 個單位自己的結束。"""
        if isinstance(station, tuple) and station[0] == "unit_end":
            self._run(lambda s: s.set_unit_end(track, line, station[1], max(0, int(ms))))
            return
        s = self.doc.session
        with self.keep_selection():
            try:
                s.select(track, line, station)
            except karastella.EditRefused as e:
                self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 4000)
                return
            self._run(lambda s: s.set_time(max(0, int(ms))))

    def _run(self, fn):
        try:
            cs = fn(self.doc.session)
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 4000)
            self.sync_mark()
            return
        self._apply(cs)

    def set_time(self):
        s = self.doc.session
        sel = s.selection
        if sel is None:
            self.win.statusBar().showMessage(refusal_text("no_selection"), 4000)
            return
        # 提示和寫入都照打開時選的那一站：對話框開著時，打點游標可能自己移走
        dlg = SetTimeDialog(self.win, self.station_time(), lambda ms: s.set_time_note(ms, tuple(sel[:3])))
        if self.run_dialog(dlg) != QDialog.DialogCode.Accepted:
            return
        ms = dlg.ms()
        if ms is not None:
            with self.keep_selection():
                self._run(lambda s: self._set_at(s, sel, ms))

    @staticmethod
    def _set_at(s, sel, ms):
        """寫在打開對話框時選的那一站：對話框開著時，打點游標可能自己移走（循環目前行繞回）。"""
        if s.selection != sel:
            s.select(*sel[:3])
        return s.set_time(ms)

    def station_time(self):
        """選到的站的有效時間；沒選或沒有時間時 None。"""
        s = self.doc.session
        sel = s.selection
        if sel is None:
            return None
        r = s.row_of(sel[0], sel[1])
        if r is None:
            return None
        row = s.rows(r, r + 1)[0]
        station = sel[2]
        if station == "head":
            return row[5]
        if station == "end":
            return row[10]
        if station == "kana_end" or (isinstance(station, tuple) and station[0] == "kana"):
            got = s.kana_stations(sel[0], sel[1])
            if got is None:
                return None
            if station == "kana_end":
                return got[1]
            return got[0][station[1]][2] if station[1] < len(got[0]) else None
        if station == "reading_end" or isinstance(station, tuple):
            got = s.reading_stations(sel[0], sel[1])
            if got is None:
                return None
            if station == "reading_end":
                return got[1]
            return got[0][station[1]][2] if station[1] < len(got[0]) else None
        units = row[7]
        return units[station][2] if isinstance(station, int) and station < len(units) else None

    def undo(self):
        cs = self.doc.session.undo()
        if cs is not None:
            self._apply(cs)

    def redo(self):
        cs = self.doc.session.redo()
        if cs is not None:
            self._apply(cs)

    # ------------------------------------------------------------------ 畫面

    @contextmanager
    def keep_selection(self):
        """先選到別的行再做一件事時包著：沒有做成（預覽按了取消、核心不收）就把選取放回原來那一站；做成了留在新的地方。
        兩種情況標示都和核心的選取相同——標示在這一行、「刪除行」卻作用在另一行是最糟的錯。"""
        s = self.doc.session
        before, revision = s.selection, s.revision
        try:
            yield
        finally:
            if self.doc.session is s:
                if s.revision == revision and before is not None and s.selection != before and s.row_of(before[0], before[1]) is not None:
                    # 走平常的更新：選到別行時，原本的範圍與其他段在核心已經收掉了，畫的範圍、多段停用的指令要一起回到一站
                    self._apply(s.select(*before[:3]), select_only=True)
                self.sync_mark()

    def sync_mark(self):
        """標示跟上核心的選取：核心移了選取卻沒有變更集可以套（例：打點前先跳到新位置，那一下又被拒絕）時叫。"""
        s, table = self.doc.session, self.doc.table
        if table.model_.selection != s.selection:
            table.show_selection(s.selection)
        table.model_.set_range(merged_range(s))

    def _apply(self, cs, select_only=False):
        model = self.doc.table.model_
        if not select_only:
            if cs["reordered"]:
                model.reset_rows()
            else:
                model.refresh_rows([self.doc.session.row_of_line(line) for line in cs["lines"]])
        self.doc.table.show_selection(cs["selection"])
        # 多段選取時每段都畫
        self.doc.table.model_.set_range(merged_range(self.doc.session))
        self._history(cs["undo"], cs["redo"])
        self.doc._show()
        self.applied.emit(cs)

    def reset(self):
        """換了一份文件：選取與復原／重做從頭來。"""
        s = self.doc.session
        self.doc.table.show_selection(s.selection)
        self.doc.table.model_.set_range(None)
        self._history(None, None)

    def _history(self, undo, redo):
        for cid, label in (("edit.undo", undo), ("edit.redo", redo)):
            a = self.reg.action(cid)
            base = self.reg.base_text(cid)
            a.setEnabled(label is not None)
            a.setText(base if label is None else translate("Editing", "{0}：{1}").format(base, self.describe(label)))

    def describe(self, label):
        """步驟的名稱（tap-flow §2.3：寫明位置與時間）。"""
        kind, track, line, unit, value, count = label
        verb = {
            "set_time": translate("Editing", "設定時間"),
            "clear_time": translate("Editing", "清除時間"),
            "nudge": translate("Editing", "微調"),
            # 讀音的樁（打樁模式；還沒分段的讀音也進復原）
            "reading_stake": translate("Editing", "讀音打樁"),
            "stamp": translate("Editing", "蓋章"),
            "seg_merge": translate("Editing", "合併單位"),
            "seg_split": translate("Editing", "分割單位"),
            "seg_reseg": translate("Editing", "依規則重切"),
            "edit_text": translate("Editing", "編輯此行文字"),
            "line_insert": translate("Editing", "插入行"),
            "line_split": translate("Editing", "分割行"),
            "line_join": translate("Editing", "與下一行合併"),
            "line_delete": translate("Editing", "刪除行"),
            "distribute": translate("Editing", "在錨點間自動均分"),
            "clear_range": translate("Editing", "清除時間"),
            "time_shift": translate("Editing", "整段平移"),
            "time_scale": translate("Editing", "比例縮放"),
            "align_heads": translate("Editing", "行頭對齊第一個單位"),
            "fix_zero_gap": translate("Editing", "修正零間隔重複標籤"),
            "fix_order": translate("Editing", "修復逆序"),
            "fix_end_overlap": translate("Editing", "行尾對齊下一行的行頭"),
            "stall_fill": translate("Editing", "停留字元補完"),
            "set_offset": translate("Editing", "全曲偏移"),
            "paste": translate("Editing", "貼上"),
            "replace_all": translate("Editing", "全部取代"),
            "replace_reading": translate("Editing", "取代讀音"),
            "apply_text": translate("Editing", "套用文字面板的變更"),
            "track_add": translate("Editing", "新增軌"),
            "track_settings": translate("Editing", "軌設定"),
            "track_delete": translate("Editing", "刪除軌"),
            "pair_to": translate("Editing", "配對到行"),
            "move_to_track": translate("Editing", "移到軌"),
            "realign": translate("Editing", "重新對齊到行"),
            "follow_main": translate("Editing", "翻譯行的時間依主行"),
            "paste_times": translate("Editing", "特殊貼上（只貼時間）"),
            "seg_kana_merge": translate("Editing", "合併 ん 與拉長的母音"),
            "pair_line_add": translate("Editing", "新增配對行"),
            "kana_line": translate("Editing", "輸入整行假名"),
            "ruby": translate("Editing", "輸入ルビ"),
            "kana_import": translate("Editing", "從全假名文字檔匯入"),
            "mark_singer": translate("Editing", "標註演唱者"),
            "mark_part": translate("Editing", "標註聲部"),
            "mark_emphasis": translate("Editing", "強調"),
            "mark_end": translate("Editing", "結尾標記"),
            "mark_info": translate("Editing", "資訊行"),
            "singer_add": translate("Editing", "新增演唱者"),
            "singer_edit": translate("Editing", "編輯演唱者"),
            "singer_delete": translate("Editing", "刪除演唱者"),
            "singer_order": translate("Editing", "變更演唱者的順序"),
            "meta_edit": translate("Editing", "編輯曲目資訊"),
            "legacy_clear": translate("Editing", "清除舊檔標記"),
            "recognition_revert": translate("Editing", "還原開檔時的辨識"),
            "recognition_apply": translate("Editing", "套用辨識結果的還原"),
            "recognize_convention": translate("Editing", "依慣例辨識目前歌詞"),
            "recognize_roles": translate("Editing", "指定每組的角色"),
            "skip_suggestion": translate("Editing", "略過辨識的建議"),
            "kana_timing": translate("Editing", "假名行時間"),
            "reading_clear_times": translate("Editing", "清除讀音的時間"),
            "reading_merge": translate("Editing", "合併讀音段"),
            "reading_split": translate("Editing", "分割讀音段"),
            "source_apply": translate("Editing", "套用原始碼"),
            "kana_align": translate("Editing", "自動對齊假名"),
            "project_setting": translate("Editing", "只用在本專案的設定"),
            "auto_reading": translate("Editing", "自動推測讀音"),
        }.get(kind, kind)
        if kind in ("recognition_revert", "recognition_apply", "recognize_convention", "project_setting"):
            return translate("Editing", "{0}（{1} 項）").format(verb, count) if count > 1 else verb
        if kind == "set_offset" and value is not None:
            return translate("Editing", "{0} → {1}").format(verb, translate("Editing", "{0} ms").format(f"{value:+d}" if value else "0"))
        if track is None:
            return translate("Editing", "{0}（{1} 行）").format(verb, count) if count > 1 else verb
        where = ""
        s = self.doc.session
        r = s.row_of(track, line) if track is not None else None
        if r is not None:
            row = s.rows(r, r + 1)[0]
            number, tlabel = row[3], row[4]
            where = (
                translate("Editing", "第 {0} 行").format(number)
                if tlabel is None
                else translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(tlabel), number)
            )
            if unit is not None:
                where += translate("Editing", "第 {0} 個").format(unit + 1)
        if kind == "nudge" and value is not None:
            amount = translate("Editing", "{0} ms").format(f"{value:+d}".replace("-", "−"))
            return translate("Editing", "{0}（{1}）{2}").format(verb, where, amount)
        if kind in ("set_time", "stamp") and value is not None:
            return translate("Editing", "{0}（{1}）→ {2}").format(verb, where, time_text(value))
        return translate("Editing", "{0}（{1}）").format(verb, where)
