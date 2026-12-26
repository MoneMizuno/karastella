"""屬性面板與讀音面板（studio-ui §1.3；右鍵 S12、S13、S16）。

- **屬性**：選取的那一站（行頭、單位、行尾）的精確欄位——位置、時間（可以直接改，Enter 套用；和「設定時間」同一個動作）、
  單位的結束與讀音（只顯示）、聲部（有軌的預設聲部時標出）、強調、演唱者（可以複選）、行標記（結尾標記、資訊行）、配對
  （非主軌的行，只顯示，要改用「配對到行…」）。沒有選取時顯示專案資訊：音檔、長度、輸出裝置與校正值。
  聲部、強調、演唱者、行標記都經 `Marks.apply`（和「歌詞 ▸ 標註 ▸」同一條路：一個復原步驟）。
- **讀音**：選取的那一行的原文與整行假名（雙行）輸入，邊打邊預覽怎麼對到各單位，「套用」和「輸入整行假名…」同一個
  動作（有丟失時先給你看）；另有「輸入ルビ…」「自動對齊假名」「假名行時間：共用主行 ↔ 獨立」的按鈕。
- 時間欄位的右鍵（S12）：Qt 內建的文字選單，加「設為播放頭位置」「微調 ▸」「清除時間」。
"""

import karastella
from karastella_qt import ime
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.texts import parse_time, time_text
from PySide6.QtCore import QObject, Qt, Signal
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDockWidget,
    QFormLayout,
    QFrame,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QListWidgetItem,
    QPushButton,
    QScrollArea,
    QToolButton,
    QVBoxLayout,
    QWidget,
)

PARTS = ("lead", "backing", "adlib", "chorus")


def part_name(p):
    return {
        "lead": translate("Panels", "主唱"),
        "backing": translate("Panels", "伴唱"),
        "adlib": translate("Panels", "即興"),
        "chorus": translate("Panels", "合唱"),
    }.get(p, translate("Panels", "無"))


def _dock(win, registry, name, title, widget, panel_id, visible):
    dock = QDockWidget(title, win)
    dock.setObjectName(name)
    # 內容放進可捲動區：面板可以縮得比內容矮（不把同一欄的預覽擠扁）
    scroll = QScrollArea()
    scroll.setObjectName(name + ".scroll")
    scroll.setWidgetResizable(True)
    scroll.setFrameShape(QFrame.Shape.NoFrame)
    scroll.setWidget(widget)
    dock.setWidget(scroll)
    win.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, dock)
    panel = registry.action(panel_id)
    panel.setChecked(visible)
    dock.setVisible(visible)
    panel.toggled.connect(dock.setVisible)
    dock.toggleViewAction().toggled.connect(panel.setChecked)
    return dock


class TimeEdit(QLineEdit):
    """時間欄位：右鍵（S12）是 Qt 內建的文字選單加上時間的指令。"""

    # 焦點去了別的元件（切到別的程式、開選單不算）
    left = Signal()

    def __init__(self, registry, win):
        super().__init__()
        self.reg = registry
        self.win = win
        self.filled = ""

    def fill(self, text):
        self.filled = text
        self.setText(text)

    def unapplied(self):
        """打了、還沒按 Enter。"""
        return self.isModified() and self.text().strip() != self.filled

    def focusOutEvent(self, e):
        super().focusOutEvent(e)
        why = Qt.FocusReason
        if e.reason() not in (why.ActiveWindowFocusReason, why.PopupFocusReason, why.MenuBarFocusReason):
            self.left.emit()

    def contextMenuEvent(self, e):
        self.build_context_menu().exec(e.globalPos())

    def build_context_menu(self):
        menu = self.createStandardContextMenu()
        menu.addSeparator()
        menu.addAction(self.reg.action("tag.setToPlayhead"))
        nudge = getattr(self.win, "menus", {}).get("menu.tag.nudge")
        if nudge is not None:
            menu.addMenu(nudge)
        menu.addAction(self.reg.action("tag.clear"))
        return menu


class PropertiesPanel(QObject):
    def __init__(self, win, document, registry, editing, marks, transport=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.marks = marks
        self.transport = transport
        self._filling = False
        box = QWidget()
        col = QVBoxLayout(box)
        self.where = QLabel()
        self.where.setObjectName("properties.where")
        self.where.setTextFormat(Qt.TextFormat.PlainText)
        self.where.setWordWrap(True)
        col.addWidget(self.where)
        self.form_box = QWidget()
        form = QFormLayout(self.form_box)
        self.time = TimeEdit(registry, win)
        self.time.setObjectName("properties.time")
        self.time.returnPressed.connect(self.apply_time)
        self.time.left.connect(self.drop_time)
        document.settlers.append(self.settle_time)
        form.addRow(translate("Panels", "時間(&M)："), self.time)
        self.end = QLabel()
        self.end.setObjectName("properties.end")
        form.addRow(translate("Panels", "結束："), self.end)
        self.reading = QLabel()
        self.reading.setObjectName("properties.reading")
        self.reading.setTextFormat(Qt.TextFormat.PlainText)
        self.reading.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        form.addRow(translate("Panels", "讀音："), self.reading)
        self.part = QComboBox()
        self.part.setObjectName("properties.part")
        self.part.addItem(part_name(None), None)
        for p in PARTS:
            self.part.addItem(part_name(p), p)
        self.part.activated.connect(self.apply_part)
        self.part_note = QLabel()
        self.part_note.setObjectName("properties.partNote")
        row = QHBoxLayout()
        row.addWidget(self.part)
        row.addWidget(self.part_note, 1)
        form.addRow(translate("Panels", "聲部(&P)："), row)
        self.emphasis = QCheckBox(translate("Panels", "強調(&E)"))
        self.emphasis.setObjectName("properties.emphasis")
        self.emphasis.clicked.connect(lambda: self.marks.apply(lambda s: s.toggle_emphasis()))
        form.addRow("", self.emphasis)
        self.singers = hinted(QListWidget())
        self.singers.setObjectName("properties.singers")
        self.singers.setMaximumHeight(110)
        self.singers.itemChanged.connect(self.apply_singer)
        form.addRow(translate("Panels", "演唱者："), self.singers)
        self.ending = QCheckBox(translate("Panels", "結尾標記(&D)"))
        self.ending.setObjectName("properties.ending")
        self.ending.clicked.connect(lambda: self.marks.apply(lambda s: s.toggle_mark("end")))
        self.info = QCheckBox(translate("Panels", "資訊行(&I)"))
        self.info.setObjectName("properties.info")
        self.info.clicked.connect(lambda: self.marks.apply(lambda s: s.toggle_mark("info")))
        marks_row = QHBoxLayout()
        marks_row.addWidget(self.ending)
        marks_row.addWidget(self.info)
        marks_row.addStretch(1)
        form.addRow(translate("Panels", "行標記："), marks_row)
        self.pair = QLabel()
        self.pair.setObjectName("properties.pair")
        form.addRow(translate("Panels", "配對："), self.pair)
        col.addWidget(self.form_box)
        self.project = QLabel()
        self.project.setObjectName("properties.project")
        self.project.setTextFormat(Qt.TextFormat.PlainText)
        self.project.setWordWrap(True)
        col.addWidget(self.project)
        col.addStretch(1)
        self.dock = _dock(win, registry, "dock.properties", translate("Panels", "屬性"), box, "view.panel.properties", True)
        editing.applied.connect(lambda _cs: self.refresh())
        document.sessionChanged.connect(self.refresh)
        if transport is not None:
            transport.audioChanged.connect(self.refresh)
        self.refresh()

    # ------------------------------------------------------------------ 顯示

    def _row(self, track, line):
        s = self.doc.session
        r = s.row_of(track, line)
        return None if r is None else s.rows(r, r + 1)[0]

    def refresh(self):
        s = self.doc.session
        sel = s.selection if s is not None else None
        self._filling = True
        try:
            if sel is None:
                self.form_box.hide()
                self.where.setText(translate("Panels", "未選取：專案資訊"))
                self.project.setText(self._project_text())
                self.project.show()
                return
            self.project.hide()
            self.form_box.show()
            self._fill(s, sel)
        finally:
            self._filling = False

    def _project_text(self):
        s = self.doc.session
        lines = []
        a = s.audio() if s is not None else None
        if a is not None:
            lines.append(translate("Panels", "音檔：{0}").format(a.get("file_name") or a.get("path") or "—"))
            if a.get("duration_ms") is not None:
                lines.append(translate("Panels", "長度：{0}").format(time_text(a["duration_ms"])))
        else:
            lines.append(translate("Panels", "音檔：尚未載入"))
        label = getattr(self.transport, "device_label", None)
        if label is not None and label.text():
            lines.append(translate("Panels", "輸出裝置：{0}").format(label.text()))
        return "\n".join(lines)

    def _fill(self, s, sel):
        track, line, station = sel
        row = self._row(track, line)
        if row is None:
            self.where.setText("")
            return
        kind, _tid, _lid, number, _tname, head, _singers, units, _raw, _reading_row, tail = row
        if station == "head":
            where, t, end, reading = translate("Panels", "第 {0} 行的行頭").format(number), head, None, None
        elif station in ("end", "kana_end"):
            where, t, end, reading = translate("Panels", "第 {0} 行的行尾").format(number), tail, None, None
        elif not isinstance(station, int):
            # 假名行的站（("reading", k)、"reading_end"）：時間在讀音行打點與時間軸上改；這裡只寫位置
            where = translate("Panels", "第 {0} 行的假名行").format(number)
            self.where.setText(where)
            self.form_box.hide()
            return
        else:
            u = units[station]
            where = translate("Panels", "第 {0} 行第 {1} 個單位「{2}」").format(number, station + 1, u[1])
            t, reading = u[2], u[4]
            # 結束沒有另外存時＝下一個單位的開始（最後一個是行尾）
            end = u[3] if u[3] is not None else (units[station + 1][2] if station + 1 < len(units) else tail)
        self.where.setText(where)
        self.drop_time()
        self.time.fill(time_text(t) if t is not None else "")
        self.time.setPlaceholderText(translate("Panels", "沒有時間"))
        self.end.setText(time_text(end) if end is not None else "—")
        self.reading.setText(reading or "—")
        st = s.mark_state()
        part = st["part"] if st and not st["part_mixed"] else None
        self.part.setCurrentIndex(max(0, self.part.findData(part)))
        note = translate("Panels", "（多種）") if st and st["part_mixed"] else ""
        if not note and part is None:
            # 自己沒標、這條軌有預設聲部：寫出來，和自己標的分開（studio-ui §1.9「軌設定」）
            default = (s.track_spec(track) or {}).get("part")
            if default:
                note = translate("Panels", "{0}（軌的預設）").format(part_name(default))
        self.part_note.setText(note)
        self.emphasis.setChecked(bool(st) and st["emphasis"] is True)
        self.ending.setChecked(bool(st) and st["end"] is True)
        self.info.setChecked(bool(st) and st["info"] is True)
        state = dict(st["singers"]) if st else {}
        self.singers.clear()
        for sid, name, _reading, _color, _kind in s.singers():
            item = QListWidgetItem(name)
            item.setData(Qt.ItemDataRole.UserRole, sid)
            item.setFlags(item.flags() | Qt.ItemFlag.ItemIsUserCheckable)
            v = state.get(sid, False)
            item.setCheckState(Qt.CheckState.Checked if v is True else Qt.CheckState.PartiallyChecked if v is None else Qt.CheckState.Unchecked)
            self.singers.addItem(item)
        if kind == "main":
            self.pair.setText("—")
        else:
            main = self._main_number(s, s.line_pair(track, line))
            self.pair.setText(translate("Panels", "第 {0} 行（若要變更，請使用「配對到行…」）").format(main) if main is not None else translate("Panels", "不配對"))

    def _main_number(self, s, line_id):
        if line_id is None:
            return None
        for i in range(s.row_count()):
            row = s.rows(i, i + 1)[0]
            if row[0] == "main" and row[2] == line_id:
                return row[3]
        return None

    # ------------------------------------------------------------------ 改

    def drop_time(self):
        """打了、沒按 Enter 就離開（或換了選取）：不算，回到目前的時間，在狀態列說一聲。"""
        if self.time.unapplied():
            same = parse_time(self.time.text()) == parse_time(self.time.filled) is not None
            self.time.fill(self.time.filled)
            if same:
                return
            self.win.statusBar().showMessage(translate("Panels", "時間沒有變更。輸入後請按 Enter 套用。"), 5000)

    def settle_time(self):
        """打了、還沒按 Enter 就要存檔、匯出、關閉（`Document.settle`）：看得懂的時間先套用；看不懂或清空的回到目前的
        時間並說明，那件事先不做（做了的話，說明會被「已儲存」蓋掉）。"""
        if not self.time.unapplied():
            return True
        text = self.time.text().strip()
        ms = parse_time(text)
        if ms is not None and ms == parse_time(self.time.filled):
            # 同一個時間換個寫法（1.5 與 00:01.500）
            self.time.fill(self.time.filled)
            return True
        if ms is None:
            self.drop_time()
            if text:
                self.win.statusBar().showMessage(translate("Panels", "不是有效的時間：{0}").format(text), 5000)
            return False
        s, before = self.doc.session, self.doc.session.revision
        self.apply_time()
        return s.revision != before

    def apply_time(self):
        text = self.time.text().strip()
        self.time.setModified(False)
        if not text:
            self.editing.run(lambda s: s.clear_time())
            return
        ms = parse_time(text)
        if ms is None:
            self.win.statusBar().showMessage(translate("Panels", "不是有效的時間：{0}").format(text), 4000)
            self.refresh()
            return
        self.editing.run(lambda s: s.set_time(max(0, ms)))

    def apply_part(self, _index):
        part = self.part.currentData()
        self.marks.apply(lambda s: s.set_part(part))

    def apply_singer(self, item):
        if self._filling:
            return
        sid = item.data(Qt.ItemDataRole.UserRole)
        self.marks.apply(lambda s: s.toggle_singer(sid))


class ReadingPanel(QObject):
    def __init__(self, win, document, registry, editing, readings):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.readings = readings
        self.plan = None
        # 目前顯示的是哪一份文件的哪一行、放進來時的假名（判斷打了、還沒套用）
        self._shown = (None, None)
        self._loaded = ""
        box = QWidget()
        col = QVBoxLayout(box)
        form = QFormLayout()
        self.original = QLineEdit()
        self.original.setObjectName("readingPanel.original")
        self.original.setReadOnly(True)
        form.addRow(translate("Panels", "原文行："), self.original)
        self.kana = QLineEdit()
        self.kana.setObjectName("readingPanel.kana")
        ime.guard(self.kana)
        label = QLabel(translate("Panels", "整行假名(&K)："))
        label.setBuddy(self.kana)
        form.addRow(label, self.kana)
        col.addLayout(form)
        self.preview = QLabel()
        self.preview.setObjectName("readingPanel.preview")
        self.preview.setWordWrap(True)
        self.preview.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.preview)
        buttons = QHBoxLayout()
        self.apply_button = QPushButton(translate("Panels", "套用(&A)"))
        self.apply_button.setObjectName("readingPanel.apply")
        self.apply_button.clicked.connect(self.apply)
        buttons.addWidget(self.apply_button)
        # 和選單同一個 QAction（啟用狀態跟著；studio-ui §2.3）
        for cid, name in (
            ("lyric.reading.ruby", "readingPanel.ruby"),
            ("lyric.reading.autoAlign", "readingPanel.autoAlign"),
            ("lyric.reading.kanaTiming", "readingPanel.kanaTiming"),
        ):
            b = QToolButton()
            b.setObjectName(name)
            b.setDefaultAction(registry.action(cid))
            b.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextOnly)
            buttons.addWidget(b)
        buttons.addStretch(1)
        col.addLayout(buttons)
        col.addStretch(1)
        self.kana.textEdited.connect(lambda _t: self.preview_plan())
        # S16：Qt 內建文字選單 ― 讀音 ▸
        self.kana.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.kana.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.kana.mapToGlobal(pos)))
        self.kana.returnPressed.connect(self.apply)
        self.dock = _dock(win, registry, "dock.reading", translate("Panels", "讀音"), box, "view.panel.reading", True)
        editing.applied.connect(lambda _cs: self.refresh())
        document.sessionChanged.connect(self.refresh)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.refresh())
        document.unapplied.append(lambda: (self.dock.windowTitle(), self.kana.text()) if self.unapplied() else None)
        self.refresh()

    def unapplied(self):
        """打了字、還沒按「套用」。"""
        return self.kana.isModified() and self.kana.text() != self._loaded

    def refresh(self):
        s = self.doc.session
        sel = s.selection if s is not None else None
        tapping = self.reg.action("tag.tapMode").isChecked()
        shown = (s, tuple(sel[:2]) if sel is not None else None)
        before, line = self._shown
        same = before is s and line == shown[1]
        if self.unapplied() and same:
            # 同一行（別處改了歌詞、進出打點模式）：留著打到一半的，只重算對到哪裡
            r = s.row_of(*line)
            self.original.setText("".join(u[1] for u in s.rows(r, r + 1)[0][7]) if r is not None else "")
            self.kana.setEnabled(not tapping)
            self.preview_plan()
            return
        if self.unapplied() and before is s and line is not None:
            r = s.row_of(*line)
            if r is not None:
                number = s.rows(r, r + 1)[0][3]
                self.win.statusBar().showMessage(translate("Panels", "第 {0} 行輸入的整行假名未套用。").format(number), 8000)
        self._shown = shown
        self._loaded = ""
        if sel is None:
            self.original.setText("")
            self.kana.setText("")
            self.kana.setEnabled(False)
            self.apply_button.setEnabled(False)
            self.preview.setText(translate("Panels", "先選一行。"))
            return
        r = s.row_of(sel[0], sel[1])
        self.original.setText("".join(u[1] for u in s.rows(r, r + 1)[0][7]) if r is not None else "")
        self._loaded = s.kana_line_text() or ""
        self.kana.setText(self._loaded)
        self.kana.setEnabled(not tapping)
        self.preview_plan()

    def preview_plan(self):
        from karastella_studio.readings import refusal_text, units_text

        s = self.doc.session
        try:
            self.plan = s.kana_line_plan(self.kana.text())
        except karastella.EditRefused as e:
            self.plan = None
            self.preview.setText(refusal_text(e.args[0] if e.args else ""))
            self.apply_button.setEnabled(False)
            return
        self.preview.setText(units_text(self.plan["units"]))
        self.apply_button.setEnabled(not self.reg.action("tag.tapMode").isChecked())

    def build_context_menu(self):
        menu = self.kana.createStandardContextMenu()
        reading = getattr(self.win, "menus", {}).get("menu.lyric.reading")
        if reading is not None:
            menu.addSeparator()
            menu.addMenu(reading)
        return menu

    def apply(self):
        """和「輸入整行假名…」同一個動作：有丟失時先給你看。"""
        if self.plan is None:
            return
        revision = self.doc.session.revision
        typed = self.kana.isModified()
        self.kana.setModified(False)  # 套用之後的更新照套用的結果顯示
        self.readings.apply_kana_line(self.kana.text())
        if self.doc.session.revision == revision:
            self.kana.setModified(typed)  # 預覽按了取消：還是沒套用
