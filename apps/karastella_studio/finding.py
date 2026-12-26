"""尋找、取代、移至（design/dialogs §4；studio-ui §2.2「編輯」）。

- 尋找／取代是同一個不強制回應的對話框（取代多一列「取代為」與兩個按鈕）。選項：區分大小寫、全半形視為相同
  （預設都不勾）、範圍（主歌詞／同時歌詞／讀音／翻譯（含羅馬字軌）／全部，預設全部，PV-30）。F3／Shift+F3 在對話框上
  與主視窗都能用。找到時選取那個單位並捲到看得見；到底從頭繞回時寫明。
- 接著找：上一次找到的那一處之後；你自己改了選取時，從選取的位置找起。
- 取代：目前選取就是上一次找到的那一處時，取代它（走原地改字：會丟時間時先開影響預覽）再找下一處；不是時先找。
  取代讀音：沒有丟時間就直接套用，會丟時間時先開影響預覽。全部取代…：文字與讀音一起，先開影響預覽（同原地改字的「保留這個時間」）。
- 原始碼模式開著時：找、取代的是那一份文字（範圍不適用），找到的選起來；取代可以 Ctrl+Z 復原。
- 移至…：時間（`mm:ss.mmm` 或秒數）→ 那個時間所在的主歌詞行、播放頭也移過去；或軌＋行號（其他軌是那條軌裡的第幾行）。
  格式不對時當場寫明、不能按「移至」。
"""

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.fieldnames import spoken
from karastella_qt.i18n import translate
from karastella_qt.texts import parse_time
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QKeySequence, QShortcut, QTextCursor
from PySide6.QtWidgets import (
    QButtonGroup,
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QRadioButton,
    QSpinBox,
    QVBoxLayout,
)

from karastella_studio.lyrics_table import track_name

# 第一個是預設（PV-30）
SCOPES = ("all", "main", "simultaneous", "reading", "translation")


def scope_text(key):
    return {
        "all": translate("Finding", "全部"),
        "main": translate("Finding", "主歌詞"),
        "simultaneous": translate("Finding", "同時歌詞"),
        "reading": translate("Finding", "讀音"),
        "translation": translate("Finding", "翻譯（含羅馬字）"),
    }[key]


class FindDialog(Dialog):
    def __init__(self, win, finding):
        super().__init__(win)
        self.finding = finding
        self.setObjectName("dialog.find")
        self.setModal(False)
        col = QVBoxLayout(self)
        form = QFormLayout()
        self.query = QLineEdit()
        self.query.setObjectName("find.query")
        form.addRow(translate("Finding", "尋找(&N)："), self.query)
        self.replacement = QLineEdit()
        self.replacement.setObjectName("find.replacement")
        self.replace_label = QLabel(translate("Finding", "取代為(&W)："))
        self.replace_label.setBuddy(self.replacement)
        form.addRow(self.replace_label, self.replacement)
        self.scope = QComboBox()
        self.scope.setObjectName("find.scope")
        for key in SCOPES:
            self.scope.addItem(scope_text(key), key)
        scope_label = QLabel(translate("Finding", "範圍(&S)："))
        scope_label.setBuddy(self.scope)
        form.addRow(scope_label, self.scope)
        col.addLayout(form)
        opts = QHBoxLayout()
        self.case = QCheckBox(translate("Finding", "區分大小寫(&C)"))
        self.case.setObjectName("find.case")
        self.width_box = QCheckBox(translate("Finding", "全半形視為相同(&I)"))
        self.width_box.setObjectName("find.width")
        opts.addWidget(self.case)
        opts.addWidget(self.width_box)
        opts.addStretch(1)
        col.addLayout(opts)
        self.status = QLabel()
        self.status.setObjectName("find.status")
        self.status.setWordWrap(True)
        col.addWidget(self.status)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.next = QPushButton(translate("Finding", "找下一個(&F)"))
        self.next.setObjectName("find.next")
        self.prev = QPushButton(translate("Finding", "找上一個(&P)"))
        self.prev.setObjectName("find.prev")
        self.replace_one = QPushButton(translate("Finding", "取代(&R)"))
        self.replace_one.setObjectName("find.replace")
        self.replace_all = QPushButton(translate("Finding", "全部取代…(&A)"))
        self.replace_all.setObjectName("find.replaceAll")
        self.close_button = QPushButton(translate("Finding", "關閉"))
        self.close_button.setObjectName("find.close")
        for b in (self.next, self.prev, self.replace_one, self.replace_all, self.close_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        self.next.setDefault(True)
        col.addLayout(buttons)
        self.next.clicked.connect(lambda: finding.find(True))
        self.prev.clicked.connect(lambda: finding.find(False))
        self.replace_one.clicked.connect(finding.replace)
        self.replace_all.clicked.connect(finding.replace_everything)
        self.close_button.clicked.connect(self.close)
        for w in (self.case, self.width_box):
            w.toggled.connect(lambda _on: finding.reset())
        self.scope.currentIndexChanged.connect(lambda _i: finding.reset())
        self.query.textChanged.connect(lambda _t: finding.reset())
        QShortcut(QKeySequence(QKeySequence.StandardKey.FindNext), self, lambda: finding.find(True))
        QShortcut(QKeySequence(QKeySequence.StandardKey.FindPrevious), self, lambda: finding.find(False))

    def set_mode(self, replace):
        self.setWindowTitle(translate("Finding", "取代") if replace else translate("Finding", "尋找"))
        for w in (self.replace_label, self.replacement, self.replace_one, self.replace_all):
            w.setVisible(replace)

    def options(self):
        return {"case": self.case.isChecked(), "width": self.width_box.isChecked(), "scope": self.scope.currentData()}


class GotoDialog(Dialog):
    def __init__(self, win, session):
        super().__init__(win)
        self.s = session
        self.setObjectName("dialog.goto")
        self.setWindowTitle(translate("Finding", "移至"))
        col = QVBoxLayout(self)
        self.kinds = QButtonGroup(self)
        self.by_time = QRadioButton(translate("Finding", "時間(&T)"))
        self.by_time.setObjectName("goto.byTime")
        self.by_line = QRadioButton(translate("Finding", "行(&L)"))
        self.by_line.setObjectName("goto.byLine")
        self.kinds.addButton(self.by_time)
        self.kinds.addButton(self.by_line)
        form = QFormLayout()
        self.time = QLineEdit()
        self.time.setObjectName("goto.time")
        self.time.setPlaceholderText(translate("Finding", "例：01:23.456 或 83.5"))
        form.addRow(self.by_time, self.time)
        row = QHBoxLayout()
        self.track = QComboBox()
        self.track.setObjectName("goto.track")
        self.track.setAccessibleName(spoken(translate("TranslationPanel", "軌(&K)：")))
        for tid, _kind, label, _rows in session.timeline_lanes():
            self.track.addItem(track_name(label) if label is not None else translate("LyricsTable", "主歌詞"), tid)
        self.number = QSpinBox()
        self.number.setObjectName("goto.number")
        self.number.setRange(1, 1_000_000)
        row.addWidget(self.track, 1)
        row.addWidget(self.number)
        form.addRow(self.by_line, row)
        col.addLayout(form)
        self.status = QLabel()
        self.status.setObjectName("goto.status")
        col.addWidget(self.status)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Finding", "取消"))
        self.cancel.setObjectName("goto.cancel")
        self.cancel.clicked.connect(self.reject)
        self.go = QPushButton(translate("Finding", "移至(&G)"))
        self.go.setObjectName("goto.go")
        self.go.clicked.connect(self.accept)
        self.go.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.go)
        col.addLayout(buttons)
        self.by_line.setChecked(True)
        for w in (self.by_time, self.by_line):
            w.toggled.connect(lambda _on: self.refresh())
        self.time.textChanged.connect(lambda _t: (self.by_time.setChecked(True), self.refresh()))
        self.number.valueChanged.connect(lambda _v: self.refresh())
        self.track.currentIndexChanged.connect(lambda _i: self.refresh())
        self.refresh()

    def target(self):
        """("time", 毫秒) 或 ("line", (軌 id, 行 id))；看不懂或沒有那一行時 None。"""
        if self.by_time.isChecked():
            text = self.time.text().strip()
            ms = parse_time(text)
            if ms is None:
                try:
                    ms = round(float(text) * 1000)
                except ValueError:
                    return None
            return ("time", ms) if ms >= 0 else None
        got = self.s.goto_line(self.number.value(), track=self.track.currentData())
        return ("line", got) if got is not None else None

    def refresh(self):
        t = self.target()
        self.go.setEnabled(t is not None)
        if t is not None:
            self.status.setText("")
        elif self.by_time.isChecked():
            self.status.setText(translate("Finding", "不是有效的時間（例：01:23.456 或 83.5）。"))
        else:
            self.status.setText(translate("Finding", "這條軌沒有第 {0} 行。").format(self.number.value()))


class Finding(QObject):
    # 測試換掉移至與全部取代的對話框顯示方式：run(dialog) → exec 的結果
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, textedit, segmenting, transport=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.textedit = textedit
        self.segmenting = segmenting
        self.transport = transport
        self.dialog = None
        self.last = None  # (找到的那一處, 那時的選取)
        registry.action("edit.find").triggered.connect(lambda: self.show(False))
        registry.action("edit.replace").triggered.connect(lambda: self.show(True))
        registry.action("edit.findNext").triggered.connect(lambda: self.find(True))
        registry.action("edit.findPrev").triggered.connect(lambda: self.find(False))
        registry.action("edit.goto").triggered.connect(self.goto)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        document.sessionChanged.connect(self.reset)
        self.update_enabled()

    def source(self):
        """原始碼模式開著時的編輯框；沒開時 None。"""
        sm = getattr(self.win, "source_mode", None)
        return sm.edit if sm is not None and sm.active else None

    def _spans(self, edit):
        """原始碼裡的每一處（編輯框的位置：UTF-16 單位）。"""
        text = edit.toPlainText()
        o = self.dialog.options()
        spans = karastella.Session.find_in_text(text, self.dialog.query.text(), case=o["case"], width=o["width"])
        # 字的索引換成編輯框的位置：基本平面以外的字佔兩格
        at, wide = [], 0
        for c in text:
            at.append(len(at) + wide)
            wide += ord(c) > 0xFFFF
        at.append(len(at) + wide)
        return [(at[a], at[b]) for a, b in spans]

    def _select(self, edit, span):
        c = edit.textCursor()
        c.setPosition(span[0])
        c.setPosition(span[1], QTextCursor.MoveMode.KeepAnchor)
        edit.setTextCursor(c)
        edit.ensureCursorVisible()

    def _find_in_source(self, edit, forward):
        spans = self._spans(edit)
        if not spans:
            self._say(translate("Finding", "找不到「{0}」。").format(self.dialog.query.text()))
            return None
        c = edit.textCursor()
        a, b = c.selectionStart(), c.selectionEnd()
        hit = next((s for s in spans if s[0] >= b), None) if forward else next((s for s in reversed(spans) if s[1] <= a), None)
        wrapped = hit is None
        if wrapped:
            hit = spans[0] if forward else spans[-1]
        self._select(edit, hit)
        line = edit.document().findBlock(hit[0]).blockNumber() + 1
        text = translate("Finding", "{0}（共 {1} 處）").format(translate("Finding", "第 {0} 行").format(line), len(spans))
        if wrapped:
            text = (translate("Finding", "{0}；已從開頭繞回") if forward else translate("Finding", "{0}；已從結尾繞回")).format(text)
        self._say(text)
        return hit

    def _replace_in_source(self, edit):
        c = edit.textCursor()
        if (c.selectionStart(), c.selectionEnd()) in self._spans(edit) and c.hasSelection():
            c.insertText(self.dialog.replacement.text())
            edit.setTextCursor(c)
        self._find_in_source(edit, True)

    def _replace_all_in_source(self, edit):
        spans = self._spans(edit)
        if not spans:
            self._say(translate("Finding", "沒有可取代的項目。"))
            return
        # 一個復原步驟
        c = edit.textCursor()
        c.beginEditBlock()
        for a, b in reversed(spans):
            c.setPosition(a)
            c.setPosition(b, QTextCursor.MoveMode.KeepAnchor)
            c.insertText(self.dialog.replacement.text())
        c.endEditBlock()
        self._say(translate("Finding", "取代了 {0} 處（Ctrl+Z 復原）").format(len(spans)))

    def update_enabled(self):
        tapping = self.reg.action("tag.tapMode").isChecked()
        self.reg.action("edit.replace").setEnabled(not tapping)
        if self.dialog is not None:
            for b in (self.dialog.replace_one, self.dialog.replace_all):
                b.setEnabled(not tapping)

    def reset(self):
        self.last = None

    def show(self, replace):
        if self.dialog is None:
            self.dialog = FindDialog(self.win, self)
        self.dialog.set_mode(replace)
        self.update_enabled()
        # 原始碼模式：對著那一份文字找，範圍（主歌詞、讀音…）不適用
        self.dialog.scope.setEnabled(self.source() is None)
        self.dialog.show()
        self.dialog.raise_()
        self.dialog.activateWindow()
        self.dialog.query.setFocus()
        self.dialog.query.selectAll()

    def _say(self, text):
        if self.dialog is not None:
            self.dialog.status.setText(text)
        self.win.statusBar().showMessage(text, 5000)

    def _where(self, hit):
        s = self.doc.session
        r = s.row_of(hit["track"], hit["line"])
        if r is None:
            return ""
        row = s.rows(r, r + 1)[0]
        if row[4] is None:
            return translate("Finding", "第 {0} 行").format(row[3])
        return translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(row[4]), row[3])

    def find(self, forward):
        s = self.doc.session
        if self.dialog is None or not self.dialog.query.text():
            self.show(False)
            return None
        if self.source() is not None:
            return self._find_in_source(self.source(), forward)
        o = self.dialog.options()
        after = None
        if self.last is not None and self.last[1] == s.selection:
            after = self.last[0]["key"]
        hit = s.find_next(self.dialog.query.text(), after=after, forward=forward, **o)
        if hit is None:
            self.last = None
            self._say(translate("Finding", "找不到「{0}」。").format(self.dialog.query.text()))
            return None
        word = hit["word"]
        self.editing.on_click(hit["track"], hit["line"], "head" if word is None else word)
        self.last = (hit, s.selection)
        total = s.find_count(self.dialog.query.text(), **o)
        text = translate("Finding", "{0}（共 {1} 處）").format(self._where(hit), total)
        if hit["reading"]:
            text = translate("Finding", "{0}：讀音").format(text)
        if hit["wrapped"]:
            text = (
                translate("Finding", "{0}；已從開頭繞回") if forward else translate("Finding", "{0}；已從結尾繞回")
            ).format(text)
        self._say(text)
        return hit

    def replace(self):
        if self.source() is not None:
            if self.dialog is not None and self.dialog.query.text():
                self._replace_in_source(self.source())
            return
        s = self.doc.session
        if self.last is None or self.last[1] != s.selection:
            self.find(True)
            return
        hit = self.last[0]
        if hit["reading"]:
            rules, latin = self.segmenting.rules()
            try:
                plan = s.replace_reading_plan(
                    hit["track"], hit["line"], hit["key"][1], hit["start"], hit["end"], self.dialog.replacement.text(), rules=rules, latin_split=latin
                )
            except karastella.EditRefused as e:
                self.segmenting._refused(e)
                return
            self.last = None
            if plan["needs_review"]:
                self.segmenting.preview(translate("Finding", "取代讀音"), plan)
            else:
                self.editing._apply(s.seg_commit(plan["revision"]))
            self.find(True)
            return
        r = s.row_of(hit["track"], hit["line"])
        row = s.rows(r, r + 1)[0]
        text = "".join(u[1] for u in row[7])
        new = text[: hit["start"]] + self.dialog.replacement.text() + text[hit["end"] :]
        self.last = None
        self.textedit.commit(hit["track"], hit["line"], new)
        self.find(True)

    def replace_everything(self):
        s = self.doc.session
        if self.dialog is None or not self.dialog.query.text():
            return
        if self.source() is not None:
            self._replace_all_in_source(self.source())
            return
        o = self.dialog.options()
        rules, latin = self.segmenting.rules()
        drop = set()
        query, repl = self.dialog.query.text(), self.dialog.replacement.text()

        def plan():
            return s.replace_all_plan(query, repl, drop=sorted(drop), rules=rules, latin_split=latin, **o)[1]

        try:
            count, payload = s.replace_all_plan(query, repl, rules=rules, latin_split=latin, **o)
        except karastella.EditRefused:
            self._say(translate("Finding", "沒有可取代的項目。"))
            return

        def checked(word, on):
            if on:
                drop.discard(word)
            else:
                drop.add(word)

        # 會改到隱藏的軌：先勾回來，看得到改了什麼（studio-ui §1.9）
        hidden = set(s.hidden_tracks())
        for track in dict.fromkeys(c["track"] for c in payload["lines"]):
            if track in hidden:
                self.editing._apply(s.set_track_hidden(track, False))
        before = s.revision
        self.segmenting.preview(
            translate("Finding", "全部取代（{0} 處）").format(count), payload, replan=plan, on_check=checked
        )
        self.last = None
        if s.revision != before:
            self._say(translate("Finding", "取代了 {0} 處（Ctrl+Z 復原）").format(count))

    def goto(self):
        s = self.doc.session
        if s is None:
            return
        dlg = GotoDialog(self.win, s)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        t = dlg.target()
        if t is None:
            return
        if t[0] == "time":
            got = s.goto_time(t[1])
            if self.transport is not None and getattr(self.transport, "data", None) is not None:
                self.transport.seek(t[1])
        else:
            got = t[1]
        if got is not None:
            self.editing.on_click(got[0], got[1], "head")
            self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)
