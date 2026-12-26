"""整段平移、比例縮放（design/dialogs §8；studio-ui §2.2「時間標籤」）。

- 範圍：選取（有範圍時才能選）／本行／全曲；畫面寫明動到幾行、幾個時間，最早與最晚的時間改前改後。
- 會動哪些時間：單位、行頭、行尾、讀音的逐字時間，以及翻譯、羅馬字、同時歌詞軌（選取在非主軌時這三項停用）。
- 範圍下面寫明是第幾行、幾個單位；清單列出每個時間的改前改後（太多時只列前面的，右鍵選單 D19：複製、複製清單）。
- 每改一個欄位就請核心重新試算；變成負值或超出曲長（有音訊時）就寫明原因、套用按鈕停用；範圍邊界新出現的
  逆序或零間隔列出來，照樣可以套用。預設按鈕是「取消」（dialogs §1）。一步就能復原。
"""

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.texts import parse_time, time_text
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QButtonGroup,
    QCheckBox,
    QDialog,
    QDoubleSpinBox,
    QFormLayout,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMenu,
    QPushButton,
    QRadioButton,
    QSpinBox,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

from karastella_studio.editing import GROUP_SHIFTS
from karastella_studio.lyrics_table import track_name
from karastella_studio.multisel import describe

PARTS = ("units", "heads", "ends", "readings", "translation", "romanization", "simultaneous")



def refusal_text(why):
    return {
        "nothing_to_move": translate("Transform", "範圍內沒有需要變更的時間。"),
        "negative_after_offset": translate("Transform", "部分時間將成為負值（扣除全曲偏移後），無法套用。"),
        "beyond_audio_end": translate("Transform", "部分時間將超出音檔的長度，無法套用。"),
        "bad_ratio": translate("Transform", "比例要大於 0；縮放到目標結束時間時，範圍裡要有兩個以上不同的時間，而且目標要晚於最早的時間。"),
        "no_selection": translate("Transform", "先選一行或一段。"),
        "stale_plan": translate("Transform", "文件已變更，請重新執行。"),
        "read_only": translate("Transform", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


def number_text(label, number):
    """行的稱呼：主軌只寫第幾行，其他軌連軌名。"""
    if number is None:
        return "—"
    if label is None:
        return str(number)
    return translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(label), number)


def what_text(what, word, text):
    """位置欄：行頭、第幾個單位（它的結尾、它的讀音）、行尾。"""
    if what == "head":
        return translate("Tidy", "行頭")
    if what == "end":
        return translate("Tidy", "行尾")
    if what == "reading_end":
        return translate("Transform", "假名行的行尾")
    if word is None:
        return translate("Tidy", "讀音")
    unit = translate("Tidy", "第 {0} 個單位「{1}」").format(word + 1, text)
    if what == "unit_end":
        return translate("Transform", "{0}的結尾").format(unit)
    if what == "reading":
        return translate("Tidy", "{0}的讀音").format(unit)
    return unit


class TransformDialog(Dialog):
    def __init__(self, win, session, scale, has_range, audio_ms):
        super().__init__(win)
        self.s = session
        self.scale = scale
        self.audio_ms = audio_ms
        self.plan = None
        self.setObjectName("dialog.scale" if scale else "dialog.shift")
        self.setWindowTitle(translate("Transform", "比例縮放") if scale else translate("Transform", "整段平移"))
        col = QVBoxLayout(self)
        # 範圍
        scope_box = QGroupBox(translate("Transform", "範圍"))
        row = QHBoxLayout(scope_box)
        self.scopes = QButtonGroup(self)
        for k, (key, text) in enumerate(
            (
                ("selection", translate("Transform", "選取(&S)")),
                ("line", translate("Transform", "本行(&L)")),
                ("all", translate("Transform", "全曲(&W)")),
            )
        ):
            b = QRadioButton(text)
            b.setObjectName(f"transform.scope.{key}")
            b.setProperty("key", key)
            self.scopes.addButton(b, k)
            row.addWidget(b)
        self.scopes.button(0).setEnabled(has_range)
        self.scopes.button(0 if has_range else 1).setChecked(True)
        col.addWidget(scope_box)
        # 範圍寫明第幾行、幾個單位
        self.where = QLabel()
        self.where.setObjectName("transform.range")
        self.where.setWordWrap(True)
        col.addWidget(self.where)
        # 不連續的多段選取：寫明是哪幾段、每段怎麼動
        multi = describe(session)
        if multi is not None:
            n, where, total = multi
            how = (
                translate("Transform", "每一段各以該段最早的時間為固定點縮放；未選取的行不變更。")
                if scale
                else translate("Transform", "每一段平移相同的量；未選取的行不變更。")
            )
            note = QLabel(translate("Transform", "選取的 {0} 段——{1}（共 {2} 行）").format(n, where, total) + "\n" + how)
            note.setObjectName("transform.segments")
            note.setWordWrap(True)
            col.addWidget(note)
        # 位移或比例
        form = QFormLayout()
        if scale:
            self.by_ratio = QRadioButton(translate("Transform", "比例(&R)"))
            self.by_ratio.setObjectName("transform.byRatio")
            self.ratio = QDoubleSpinBox()
            self.ratio.setObjectName("transform.ratio")
            self.ratio.setDecimals(3)
            self.ratio.setRange(0.01, 100.0)
            self.ratio.setSingleStep(0.01)
            self.ratio.setValue(1.0)
            self.by_end = QRadioButton(translate("Transform", "目標結束時間(&N)"))
            self.by_end.setObjectName("transform.byEnd")
            self.end_edit = QLineEdit()
            self.end_edit.setObjectName("transform.end")
            self.end_edit.setPlaceholderText(translate("Transform", "例：01:23.456"))
            self.by_ratio.setChecked(True)
            form.addRow(self.by_ratio, self.ratio)
            form.addRow(self.by_end, self.end_edit)
            note = QLabel(translate("Transform", "固定點：範圍裡最早的時間（不動）。"))
            form.addRow(note)
            for w in (self.by_ratio, self.by_end):
                w.toggled.connect(lambda _on: self.replan())
            self.ratio.valueChanged.connect(lambda _v: self.replan())
            self.end_edit.textChanged.connect(lambda _t: self.replan())
        else:
            self.delta = QSpinBox()
            self.delta.setObjectName("transform.delta")
            self.delta.setRange(-3_600_000, 3_600_000)
            self.delta.setSingleStep(10)
            self.delta.setSuffix(translate("Transform", " ms"))
            form.addRow(translate("Transform", "位移（正值＝延後）(&D)："), self.delta)
            self.delta.valueChanged.connect(lambda _v: self.replan())
        col.addLayout(form)
        # 會動哪些時間
        parts_box = QGroupBox(translate("Transform", "會動哪些時間"))
        grid = QHBoxLayout(parts_box)
        texts = {
            "units": translate("Transform", "單位(&U)"),
            "heads": translate("Transform", "行頭(&H)"),
            "ends": translate("Transform", "行尾(&E)"),
            "readings": translate("Transform", "讀音的逐字時間(&K)"),
            "translation": translate("Transform", "翻譯軌(&T)"),
            "romanization": translate("Transform", "羅馬字軌(&O)"),
            "simultaneous": translate("Transform", "同時歌詞軌(&I)"),
        }
        self.parts = {}
        for key in PARTS:
            c = QCheckBox(texts[key])
            c.setObjectName(f"transform.part.{key}")
            # 預設連同同一組的其他軌一起平移（暫定，PV-135）
            c.setChecked(True)
            c.toggled.connect(lambda _on: self.replan())
            grid.addWidget(c)
            self.parts[key] = c
        col.addWidget(parts_box)
        self.scopes.idToggled.connect(lambda _id, on: on and self.replan())
        # 結果
        self.summary = QLabel()
        self.summary.setObjectName("transform.summary")
        self.summary.setWordWrap(True)
        col.addWidget(self.summary)
        self.issues = QLabel()
        self.issues.setObjectName("transform.issues")
        self.issues.setWordWrap(True)
        col.addWidget(self.issues)
        # 每個時間的改前改後
        self.list = hinted(QTreeWidget())
        self.list.setObjectName("transform.list")
        self.list.setRootIsDecorated(False)
        self.list.setUniformRowHeights(True)
        self.list.setMinimumHeight(110)
        self.list.setHeaderLabels(
            [
                translate("Impact", "行"),
                translate("Impact", "位置"),
                translate("Impact", "改前"),
                translate("Impact", "改後"),
            ]
        )
        self.list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.list.customContextMenuRequested.connect(self._list_menu)
        col.addWidget(self.list, 1)
        self.more = QLabel()
        self.more.setObjectName("transform.more")
        col.addWidget(self.more)
        if audio_ms is None:
            col.addWidget(QLabel(translate("Transform", "未載入音訊：不檢查是否超出曲長。")))
        col.addWidget(QLabel(translate("Transform", "套用後可用 Ctrl+Z 復原")))
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Transform", "取消"))
        self.cancel.setObjectName("transform.cancel")
        self.cancel.clicked.connect(self.reject)
        self.apply = QPushButton(translate("Transform", "縮放(&A)") if scale else translate("Transform", "平移(&A)"))
        self.apply.setObjectName("transform.apply")
        self.apply.clicked.connect(self.accept)
        self.apply.setAutoDefault(False)
        self.cancel.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.apply)
        col.addLayout(buttons)
        self.resize(620, 560)
        self.replan()

    def range_text(self):
        """範圍是第幾行、幾個單位；全曲與多段選取只寫共幾行。"""
        scope = self.scope()
        got = self.s.transform_range(scope)
        if got is None:
            return ""
        label, first, last, lines, units = got
        if scope == "all" or (scope == "selection" and self.s.segment_count() > 1):
            return translate("Transform", "共 {0} 行、{1} 個單位").format(lines, units)
        if lines == 1:
            text = translate("Transform", "第 {0} 行，{1} 個單位").format(first, units)
        else:
            text = translate("Transform", "第 {0}～{1} 行，共 {2} 行、{3} 個單位").format(first, last, lines, units)
        return text if label is None else translate("Validation", "〈{0}〉").format(track_name(label)) + " " + text

    def _fill_list(self, changes, times):
        """清單換內容；沒有列時留一列灰字（不能選）。"""
        self.list.clear()
        for label, number, what, word, text, before, after in changes:
            QTreeWidgetItem(self.list, [number_text(label, number), what_text(what, word, text), time_text(before), time_text(after)])
        if not changes:
            empty = QTreeWidgetItem(self.list, [translate("Options", "（無資料）")])
            empty.setFlags(Qt.ItemFlag.NoItemFlags)
            empty.setFirstColumnSpanned(True)
        else:
            self.list.setCurrentItem(self.list.topLevelItem(0))
        for i in range(3):
            self.list.resizeColumnToContents(i)
        self.more.setVisible(times > len(changes))
        self.more.setText(translate("Transform", "只列出前 {0} 個時間。").format(len(changes)))

    def _row_text(self, item):
        return "\t".join(item.text(i) for i in range(4))

    def copy_current(self):
        item = self.list.currentItem()
        if self.plan is not None and item is not None:
            QGuiApplication.clipboard().setText(self._row_text(item))

    def copy_list(self):
        if self.plan is None:
            return
        rows = [self.list.headerItem(), *(self.list.topLevelItem(i) for i in range(self.list.topLevelItemCount()))]
        QGuiApplication.clipboard().setText("\n".join(self._row_text(r) for r in rows))

    def build_context_menu(self):
        """D19：複製／複製清單。"""
        menu = QMenu(self)
        for name, text, slot in (
            ("transform.copy", translate("Impact", "複製(&C)"), self.copy_current),
            ("transform.copyList", translate("Impact", "複製清單(&T)"), self.copy_list),
        ):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(self.plan is not None)
            a.triggered.connect(slot)
            menu.addAction(a)
        return menu

    def _list_menu(self, pos):
        self.build_context_menu().exec(self.list.viewport().mapToGlobal(pos))

    def scope(self):
        return self.scopes.checkedButton().property("key")

    def op(self):
        """（op, value）；看不懂目標結束時間時 None。"""
        if not self.scale:
            return "shift", float(self.delta.value())
        if self.by_ratio.isChecked():
            return "scale", float(self.ratio.value())
        ms = parse_time(self.end_edit.text())
        return ("scale_to", float(ms)) if ms is not None else None

    def replan(self):
        self.plan = None
        self.apply.setEnabled(False)
        self.issues.setText("")
        self.where.setText(self.range_text())
        self._fill_list([], 0)
        got = self.op()
        if got is None:
            self.summary.setText(translate("Transform", "目標結束時間無效（例：01:23.456）。"))
            return
        if not self.scale and got[1] == 0:
            self.summary.setText(translate("Transform", "位移為 0：無需變更。"))
            return
        parts = {k: c.isChecked() for k, c in self.parts.items()}
        try:
            p = self.s.transform_plan(self.scope(), got[0], got[1], parts=parts, audio_ms=self.audio_ms)
        except karastella.EditRefused as e:
            self.summary.setText(refusal_text(e.args[0] if e.args else ""))
            return
        for key in ("translation", "romanization", "simultaneous"):
            self.parts[key].setEnabled(not p["other_tracks_off"])
        self.plan = p
        self.apply.setEnabled(True)
        self._fill_list(p["changes"], p["times"])
        self.summary.setText(
            translate("Transform", "動到 {0} 行、{1} 個時間；最早 {2} → {3}，最晚 {4} → {5}").format(
                p["lines"],
                p["times"],
                time_text(p["first"][0]),
                time_text(p["first"][1]),
                time_text(p["last"][0]),
                time_text(p["last"][1]),
            )
        )
        if p["issues"]:
            where = []
            for _code, _track, line in p["issues"][:5]:
                r = self.s.row_of_line(line) if line is not None else None
                if r is not None:
                    where.append(str(self.s.rows(r, r + 1)[0][3]))
            self.issues.setText(
                translate("Transform", "⚠ 變更後將新增 {0} 處逆序或零間隔（第 {1} 行…）；仍可套用，驗證面板將列出這些項目。").format(
                    len(p["issues"]), translate("Transform", "、").join(where) or "—"
                )
            )


class Transforms(QObject):
    # 測試換掉對話框的顯示方式：run(dialog) → exec 的結果
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, transport=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        registry.action("tag.shift").triggered.connect(lambda: self.open(False))
        registry.action("tag.scale").triggered.connect(lambda: self.open(True))
        for cid, delta in GROUP_SHIFTS.items():
            registry.action(cid).triggered.connect(lambda _=False, d=delta: self.group_shift(d))

    def group_shift(self, delta):
        """單組平移：選到的那一行連同同一組的其他軌、讀音的時間一起平移 delta 毫秒，一個復原步驟（PV-135）。"""
        s = self.doc.session
        if s is None:
            return
        try:
            plan = s.transform_plan("line", "shift", float(delta), parts={k: True for k in PARTS}, audio_ms=self.audio_ms())
            cs = s.transform_commit(plan["revision"])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 5000)
            return
        self.editing._apply(cs)
        msg = translate("Transform", "單組平移 {0} ms：{1} 個時間").format(f"{delta:+d}", plan["times"])
        if plan.get("issues"):
            msg += translate("Transform", "（有 {0} 處逆序或零間隔，請檢查）").format(len(plan["issues"]))
        self.win.statusBar().showMessage(msg, 4000)

    def audio_ms(self):
        tr = self.transport
        data = getattr(tr, "data", None) if tr is not None else None
        return data.duration_ms if data is not None else None

    def open(self, scale):
        s = self.doc.session
        if s is None:
            return
        dlg = TransformDialog(self.win, s, scale, s.selection_range() is not None or s.segment_count() > 1, self.audio_ms())
        if self.run(dlg) != QDialog.DialogCode.Accepted or dlg.plan is None:
            return
        try:
            cs = s.transform_commit(dlg.plan["revision"])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 5000)
            return
        self.editing._apply(cs)
