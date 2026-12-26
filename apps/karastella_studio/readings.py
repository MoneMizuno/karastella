"""讀音的指令（reading-annotation §4；studio-ui §2.2「歌詞 ▸ 讀音 ▸」、「檢視 ▸ 讀音顯示 ▸」；design/dialogs §6）。

- 檢視 ▸ 讀音顯示 ▸ 不顯示／ルビ／雙行對照：三選一，存在專案的 `reading.display`，不進復原歷史；雙行時歌詞表多讀音列。
  「歌詞 ▸ 讀音 ▸ ルビ ↔ 雙行轉換」是同一個設定，在ルビ與雙行之間切換（不動資料、不改匯出）。
- 假名行時間：共用主行 ↔ 獨立：作用在選取的行；會丟時間（改回共用）或有略過的行時先開影響預覽，否則直接套用。
- 自動對齊假名：整首（主軌與同時歌詞軌）的對不齊整行假名對到各單位；會丟讀音的逐字時間時先開影響預覽。
- 輸入整行假名（雙行）…：目前行；對話框即時顯示每個單位對到的假名，對不上時不能套用；按鈕寫明幾處沒有讀音、覆寫幾份、
  丟幾個時間；會覆寫既有讀音或丟時間時，套用前再開影響預覽。不改這一行的假名行時間模式。
- 輸入ルビ…：親文字是選取的單位（同一行；選在行頭時是整行），可以再縮到其中幾個字；讀音每個字一格開始時間，空的格子併進
  前一段（PV-43）；共用主行的行裡，從單位第一個字開始時第一格就是單位的開始、不能填。按鈕寫明覆寫幾份、丟幾個時間；會
  覆寫或丟時間時再開影響預覽。讀音留空＝拿掉這個範圍的讀音。
- 從全假名文字檔匯入…：選檔（作業系統的對話框，預設在工作目錄），一行一行對主軌的歌詞行（保留順序；PV-44），一律先開
  影響預覽：對到的、會覆寫的讀音與丟的時間、對不到任何一行的假名行。
- 都一步就能復原；打點模式中停用。對話框怎麼顯示可以換掉（測試用 `Readings.run`、`Readings.choose`）。
"""

import karastella
from karastella_qt import filedlg, ime
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.texts import parse_time, time_text
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QActionGroup
from PySide6.QtWidgets import (
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QSpinBox,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
)

from karastella_studio.impact import LOSES, MODIFIED, SKIPPED, ImpactPreview

# 作業系統的檔案對話框記住位置用（每種用途一個）
KANA_GUID = "{6F1C2B4E-8A3D-4C5E-9B7A-2D4E6F8A1C3B}"
DISPLAY = {"view.reading.none": "none", "view.reading.ruby": "ruby", "view.reading.twoLine": "dual_line"}
# 作用在選取的那一行的（翻譯、羅馬字的行不掛讀音，選在那裡時停用；studio-ui §1.9「編輯」）
LINE_IDS = ("lyric.reading.ruby", "lyric.reading.twoLine", "lyric.reading.autoAlign", "lyric.reading.kanaTiming", "lyric.reading.clearTimes")
IDS = ("lyric.reading.ruby", "lyric.reading.twoLine", "lyric.reading.import", "lyric.reading.autoAlign", "lyric.reading.toggleDisplay", "lyric.reading.kanaTiming", "lyric.reading.clearTimes")


def refusal_text(why):
    return {
        "not_reading_track": translate("Readings", "翻譯、羅馬字軌的行不掛讀音。"),
        "no_unaligned": translate("Readings", "沒有未對齊的整行假名。"),
        "kana_not_aligned": translate("Readings", "輸入的假名與這一行的原文不一致：請檢查是否漏打或多打了字。"),
        "reading_unchanged": translate("Readings", "讀音沒有變。"),
        "only_unaligned": translate(
            "Readings", "選取的行有未對齊的整行假名，假名行時間一律為獨立：請先使用「自動對齊假名」。"
        ),
        "no_selection": translate("Readings", "先選一行。"),
        "stale_plan": translate("Readings", "文件已變更，請重新執行。"),
        "read_only": translate("Readings", "此文件僅供檢視，無法修改。"),
        "ruby_cross_line": translate("Readings", "ルビ的親文字不得跨行：請選取同一行內的單位。"),
        "ruby_has_unaligned": translate("Readings", "這一行有未對齊的整行假名：請先使用「自動對齊假名」。"),
        "ruby_bad_range": translate("Readings", "親文字的範圍或時間的格數不對。"),
        "ruby_bad_time": translate("Readings", "時間扣除全曲偏移後為負值，或超出範圍。"),
    }.get(why, why)


def timing_text(to):
    return translate("Readings", "獨立") if to == "independent" else translate("Readings", "共用主行")


def units_text(units):
    """每個單位對到的假名：有讀音的寫「原文（讀音）」。"""
    parts = []
    for text, readings in units:
        parts.append(translate("Readings", "{0}（{1}）").format(text, "・".join(readings)) if readings else text)
    return translate("Readings", "｜").join(parts)


def spans_text(spans):
    """輸入的整行假名對到哪裡：對不上的那一段寫成「【原文 ↔ 假名】」（dialogs §6「對不齊的地方標出」）。"""
    parts = []
    for text, kana, misfit in spans:
        if misfit:
            parts.append(translate("Readings", "【{0} ↔ {1}】").format(text or "—", kana or "—"))
        else:
            parts.append(translate("Readings", "{0}（{1}）").format(text, kana) if kana else text)
    return translate("Readings", "｜").join(parts)


def apply_label(plan):
    if plan is None:
        return translate("Readings", "套用(&A)")
    parts = []
    if plan["unread"]:
        parts.append(translate("Readings", "{0} 處無讀音").format(plan["unread"]))
    rest = []
    if plan["overwritten"]:
        rest.append(translate("Readings", "覆寫 {0} 份讀音").format(plan["overwritten"]))
    if plan["lost"]:
        rest.append(translate("Readings", "捨棄 {0} 個時間").format(plan["lost"]))
    if rest:
        parts.append(translate("Readings", "、").join(rest))
    if not parts:
        return translate("Readings", "套用(&A)")
    return translate("Readings", "套用（{0}）(&A)").format(translate("Readings", "；").join(parts))


class KanaLineDialog(Dialog):
    """輸入整行假名（雙行）：原文行唯讀、假名行輸入；即時顯示每個單位對到的假名。"""

    def __init__(self, win, session, original, kana):
        super().__init__(win)
        self.s = session
        self.plan = None
        self.setObjectName("dialog.kanaLine")
        self.setWindowTitle(translate("Readings", "輸入整行假名"))
        col = QVBoxLayout(self)
        form = QFormLayout()
        self.original = QLineEdit(original)
        self.original.setObjectName("kana.original")
        self.original.setReadOnly(True)
        form.addRow(QLabel(translate("Readings", "原文行：")), self.original)
        self.kana = QLineEdit(kana or "")
        self.kana.setObjectName("kana.input")
        ime.guard(self.kana)
        label = QLabel(translate("Readings", "假名行(&K)："))
        label.setBuddy(self.kana)
        form.addRow(label, self.kana)
        col.addLayout(form)
        self.preview = QLabel()
        self.preview.setObjectName("kana.preview")
        self.preview.setWordWrap(True)
        col.addWidget(self.preview)
        self.note = QLabel(translate("Readings", "不改這一行的假名行時間模式。"))
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Readings", "取消"))
        self.cancel.setObjectName("kana.cancel")
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Readings", "套用(&A)"))
        self.ok.setObjectName("kana.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.kana.textChanged.connect(lambda _t: self.refresh())
        self.refresh()

    def refresh(self):
        try:
            self.plan = self.s.kana_line_plan(self.kana.text())
        except karastella.EditRefused as e:
            self.plan = None
            why = e.args[0] if e.args else ""
            spans = self.s.kana_line_spans(self.kana.text()) if why == "kana_not_aligned" else []
            marks = "\n" + spans_text(spans) if any(x[2] for x in spans) else ""
            self.preview.setText(refusal_text(why) + marks)
            self.ok.setEnabled(False)
            self.ok.setText(apply_label(None))
            return
        self.preview.setText(units_text(self.plan["units"]))
        self.ok.setEnabled(True)
        self.ok.setText(apply_label(self.plan))


class RubyDialog(Dialog):
    """輸入ルビ：親文字（選取的範圍，可以縮到其中幾個字）、讀音、讀音每個字的開始。"""

    def __init__(self, win, session, target):
        super().__init__(win)
        self.s = session
        self.t = target
        self.plan = None
        self.error = None
        self.setObjectName("dialog.ruby")
        self.setWindowTitle(translate("Readings", "輸入ルビ"))
        col = QVBoxLayout(self)
        form = QFormLayout()
        n = len(target["text"])
        self.base = QLabel()
        self.base.setObjectName("ruby.base")
        form.addRow(QLabel(translate("Readings", "親文字：")), self.base)
        span = QHBoxLayout()
        self.first = QSpinBox()
        self.first.setObjectName("ruby.from")
        self.first.setRange(1, n)
        self.first.setValue(1)
        self.last = QSpinBox()
        self.last.setObjectName("ruby.to")
        self.last.setRange(1, n)
        self.last.setValue(n)
        lf = QLabel(translate("Readings", "從第(&F)"))
        lf.setBuddy(self.first)
        lt = QLabel(translate("Readings", "字到第(&T)"))
        lt.setBuddy(self.last)
        span.addWidget(lf)
        span.addWidget(self.first)
        span.addWidget(lt)
        span.addWidget(self.last)
        span.addWidget(QLabel(translate("Readings", "字")))
        span.addStretch(1)
        form.addRow(QLabel(), span)
        self.reading = QLineEdit(target["reading"])
        self.reading.setObjectName("ruby.reading")
        ime.guard(self.reading)
        lr = QLabel(translate("Readings", "讀音(&R)："))
        lr.setBuddy(self.reading)
        form.addRow(lr, self.reading)
        col.addLayout(form)
        self.times = hinted(QTableWidget(0, 2))
        self.times.setObjectName("ruby.times")
        self.times.setHorizontalHeaderLabels([translate("Readings", "字"), translate("Readings", "開始（空＝併進前一段）")])
        self.times.verticalHeader().setVisible(False)
        self.times.horizontalHeader().setStretchLastSection(True)
        col.addWidget(self.times, 1)
        self.note = QLabel()
        self.note.setObjectName("ruby.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Readings", "取消"))
        self.cancel.setObjectName("ruby.cancel")
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Readings", "套用(&A)"))
        self.ok.setObjectName("ruby.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self._filling = False
        self._fill_times(target["times"])
        self.reading.textChanged.connect(lambda _t: self._fill_times(self.values()[3]))
        self.first.valueChanged.connect(lambda _v: self._fill_times(self.values()[3]))
        self.last.valueChanged.connect(lambda _v: self.refresh())
        self.times.itemChanged.connect(lambda _i: self.refresh())

    def _fill_times(self, times):
        """讀音每個字一列；換讀音時照位置留著打過的時間。"""
        self._filling = True
        text = self.reading.text().strip()
        self.times.setRowCount(len(text))
        fixed = self.t["first_fixed"] and self.first.value() == 1
        for k, ch in enumerate(text):
            c = QTableWidgetItem(ch)
            c.setFlags(c.flags() & ~Qt.ItemFlag.ItemIsEditable)
            ms = times[k] if k < len(times) else None
            v = QTableWidgetItem(time_text(ms) if ms is not None else "")
            if k == 0 and fixed:
                v.setText(translate("Readings", "（單位的開始）"))
                v.setFlags(v.flags() & ~Qt.ItemFlag.ItemIsEditable & ~Qt.ItemFlag.ItemIsEnabled)
            self.times.setItem(k, 0, c)
            self.times.setItem(k, 1, v)
        self._filling = False
        self.refresh()

    def values(self):
        """(from, to, 讀音, 每個字的開始)；時間看不懂時 self.error 寫明是第幾個字。"""
        self.error = None
        times = []
        fixed = self.t["first_fixed"] and self.first.value() == 1
        for k in range(self.times.rowCount()):
            item = self.times.item(k, 1)
            text = item.text() if item is not None else ""
            if k == 0 and fixed:
                times.append(None)
                continue
            ms = parse_time(text) if text.strip() else None
            if text.strip() and ms is None:
                self.error = translate("Readings", "第 {0} 個字的時間無效（例：01:23.450）。").format(k + 1)
            times.append(ms)
        return self.first.value() - 1, self.last.value(), self.reading.text().strip(), times

    def refresh(self):
        if self._filling:
            return
        frm, to, text, times = self.values()
        self.base.setText(self.t["text"][frm:to] if frm < to else "—")
        if self.error is not None:
            self.plan = None
            self.note.setText(self.error)
            self.ok.setEnabled(False)
            return
        try:
            self.plan = self.s.ruby_plan(frm, to, text, times=times if any(t is not None for t in times) else None)
        except karastella.EditRefused as e:
            self.plan = None
            self.note.setText(refusal_text(e.args[0] if e.args else ""))
            self.ok.setEnabled(False)
            self.ok.setText(apply_label(None))
            return
        self.note.setText(
            translate("Readings", "讀音留空＝移除此範圍的讀音。") if not text else ""
        )
        self.ok.setEnabled(True)
        self.ok.setText(apply_label(self.plan))


def choose_kana_file(win):
    wd = getattr(win, "workdir", None)
    paths = filedlg.file_open(
        win,
        title=translate("Readings", "從全假名文字檔匯入"),
        folder=str(wd.path) if wd is not None and wd.path is not None else None,
        client_guid=KANA_GUID,
        filters=[
            (translate("Readings", "文字檔與歌詞檔"), ["*.txt", "*.lrc"]),
            (translate("Readings", "所有檔案"), ["*.*"]),
        ],
    )
    return paths[0] if paths else None


class Readings(QObject):
    run = staticmethod(lambda d: d.exec())
    choose = staticmethod(choose_kana_file)

    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        self.group = QActionGroup(self)
        self.group.setExclusive(True)
        for cid, value in DISPLAY.items():
            a = registry.action(cid)
            a.setCheckable(True)
            self.group.addAction(a)
            a.triggered.connect(lambda _=False, v=value: self.set_display(v))
        registry.action("lyric.reading.toggleDisplay").triggered.connect(self.toggle_display)
        registry.action("lyric.reading.kanaTiming").triggered.connect(self.kana_timing)
        registry.action("lyric.reading.autoAlign").triggered.connect(self.auto_align)
        registry.action("lyric.reading.clearTimes").triggered.connect(self.clear_times)
        registry.action("lyric.reading.twoLine").triggered.connect(self.kana_line)
        registry.action("lyric.reading.ruby").triggered.connect(self.ruby)
        registry.action("lyric.reading.import").triggered.connect(self.import_kana)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        # 選取換到別的軌
        editing.applied.connect(lambda _cs: self.update_enabled())
        self.update_enabled()

    # ------------------------------------------------------------------ 狀態

    def update_enabled(self):
        s = self.doc.session
        on = s is not None and not self.reg.action("tag.tapMode").isChecked()
        sel = s.selection if on else None
        r = s.row_of(sel[0], sel[1]) if sel is not None else None
        paired = r is not None and s.rows(r, r + 1)[0][0] in ("translation", "romanization")
        for cid in IDS:
            self.reg.action(cid).setEnabled(on and not (paired and cid in LINE_IDS))
        for cid in DISPLAY:
            self.reg.action(cid).setEnabled(s is not None)
        if s is not None:
            current = s.reading_display
            for cid, value in DISPLAY.items():
                self.reg.action(cid).setChecked(value == current)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _refused(self, e):
        self._say(refusal_text(e.args[0] if e.args else ""))

    def _label(self, line):
        s = self.doc.session
        r = s.row_of_line(line)
        if r is None:
            return "?"
        return str(s.rows(r, r + 1)[0][3])

    # ------------------------------------------------------------------ 讀音顯示

    def set_display(self, value):
        s = self.doc.session
        if s is None:
            return
        self.editing._apply(s.set_reading_display(value))
        self.update_enabled()

    def toggle_display(self):
        s = self.doc.session
        if s is None:
            return
        self.set_display("ruby" if s.reading_display == "dual_line" else "dual_line")

    # ------------------------------------------------------------------ 指令

    def _commit(self, plan):
        try:
            cs = self.doc.session.reading_commit(plan["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return False
        self.editing._apply(cs)
        return True

    def _preview(self, title, rows, summary, losses, count):
        dlg = ImpactPreview(self.win, title)
        dlg.set_rows(rows, summary, losses, count=count)
        return self.segmenting.run(dlg) == QDialog.DialogCode.Accepted

    def kana_timing(self):
        s = self.doc.session
        try:
            p = s.kana_timing_plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        if p["needs_review"]:
            frm = "independent" if p["to"] == "shared" else "shared"
            rows = []
            for line, text, lost, _written, skipped in p["timing"]:
                rows.append(
                    {
                        "line": self._label(line),
                        "where": text or "—",
                        "before": timing_text(frm),
                        "after": timing_text(frm if skipped else p["to"]),
                        "result": SKIPPED if skipped else (LOSES if lost else MODIFIED),
                        "lost": translate("Readings", "{0} 個時間").format(lost) if lost else "—",
                        "choice": translate("Readings", "有未對齊的整行假名，維持獨立") if skipped else "—",
                    }
                )
            changed = sum(1 for x in p["timing"] if not x[4])
            summary = translate("Readings", "改回共用主行將捨棄假名行的行尾，以及從單位第一個字開始的讀音的第一段時間。")
            if not self._preview(translate("Readings", "假名行時間"), rows, summary, p["lost"], changed):
                return
        if self._commit(p):
            self._say(translate("Readings", "假名行時間已改為「{0}」。").format(timing_text(p["to"])))

    def clear_unit_times(self):
        """清除此字讀音的時間（驗證面板「讀音的時間早於這個字／晚於下一個時間」的快速修正；只有選到的那一個單位）：
        照「清除讀音的時間」一樣先開影響預覽。"""
        s = self.doc.session
        try:
            p = s.reading_clear_unit_times_plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        rows = [
            {
                "line": self._label(line),
                "where": text or "—",
                "before": translate("Readings", "讀音有逐字時間"),
                "after": translate("Readings", "只有讀音的文字"),
                "result": LOSES,
                "lost": translate("Readings", "{0} 個時間").format(lost),
                "choice": "—",
            }
            for line, text, lost, _written, _skipped in p["timing"]
        ]
        summary = translate("Readings", "讀音的文字將保留，原文單位的時間不變更。")
        if not self._preview(translate("Readings", "清除此字讀音的時間"), rows, summary, p["lost"], len(rows)):
            return
        if self._commit(p):
            self._say(translate("Readings", "清除了 {0} 個讀音的時間。").format(p["lost"]))

    def clear_times(self):
        """清除讀音的時間（選取範圍或目前行）：讀音的逐字時間、假名行的行尾全部拿掉、文字留著；
        會丟時間，先開影響預覽。"""
        s = self.doc.session
        try:
            p = s.reading_clear_times_plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        rows = [
            {
                "line": self._label(line),
                "where": text or "—",
                "before": translate("Readings", "讀音有逐字時間"),
                "after": translate("Readings", "只有讀音的文字"),
                "result": LOSES,
                "lost": translate("Readings", "{0} 個時間").format(lost),
                "choice": "—",
            }
            for line, text, lost, _written, _skipped in p["timing"]
        ]
        summary = translate("Readings", "讀音的文字將保留，原文單位的時間不變更。")
        if not self._preview(translate("Readings", "清除讀音的時間"), rows, summary, p["lost"], len(rows)):
            return
        if self._commit(p):
            self._say(translate("Readings", "清除了 {0} 個讀音的時間。").format(p["lost"]))

    def auto_align(self):
        s = self.doc.session
        try:
            p = s.kana_align_plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        ok = [x for x in p["aligned"] if x[2]]
        bad = [x for x in p["aligned"] if not x[2]]
        if p["needs_review"]:
            rows = [
                {
                    "line": self._label(line),
                    "where": text or "—",
                    "before": translate("Readings", "未對齊的整行假名"),
                    "after": translate("Readings", "已對齊至各單位") if aligned else translate("Readings", "仍未對齊"),
                    "result": (LOSES if lost else MODIFIED) if aligned else SKIPPED,
                    "lost": translate("Readings", "{0} 個時間").format(lost) if lost else "—",
                    "choice": "—",
                }
                for line, text, aligned, lost in p["aligned"]
            ]
            summary = translate("Readings", "部分假名的時間位於無法對應的位置，無法保留。")
            if not self._preview(translate("Readings", "自動對齊假名"), rows, summary, p["lost"], len(ok)):
                return
        if self._commit(p):
            self._say(translate("Readings", "已對齊 {0} 行；{1} 行仍未對齊。").format(len(ok), len(bad)))

    def ruby(self):
        s = self.doc.session
        try:
            target = s.ruby_target()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        dlg = RubyDialog(self.win, s, target)
        if self.run(dlg) != QDialog.DialogCode.Accepted or dlg.plan is None:
            return
        p = dlg.plan
        if p["needs_review"]:
            rows = [
                {
                    "line": self._label(target["line"]),
                    "where": translate("Readings", "讀音"),
                    "before": target["reading"] or "—",
                    "after": dlg.reading.text() or translate("Readings", "（移除）"),
                    "result": LOSES if p["lost"] else MODIFIED,
                    "lost": translate("Readings", "{0} 個時間").format(p["lost"]) if p["lost"] else "—",
                    "choice": "—",
                }
            ]
            summary = translate("Readings", "覆寫 {0} 份讀音。").format(p["overwritten"])
            if not self._preview(translate("Readings", "輸入ルビ"), rows, summary, p["lost"], 1):
                return
        self._commit(p)

    def _readings_now(self, line):
        """這一行現在的讀音（會被覆寫的；沒有時「—」）。"""
        units = self.doc.session.line_readings(line)
        return units_text(units) if any(kana for _text, kana in units) else "—"

    def import_kana(self):
        s = self.doc.session
        path = self.choose(self.win)
        if path is None:
            return
        try:
            lines = karastella.Session.kana_file_lines(str(path))
            p = s.kana_import_plan(lines)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            if why.startswith(("io:", "too_large:")):
                self._say(translate("Readings", "無法讀取這個檔案：{0}").format(why))
            else:
                self._refused(e)
            return
        rows = [
            {
                "line": self._label(line),
                "where": translate("Readings", "讀音"),
                "before": self._readings_now(line),
                "after": kana,
                "result": LOSES if lost else MODIFIED,
                "lost": translate("Readings", "{0} 個時間").format(lost) if lost else "—",
                "choice": "—",
            }
            for line, kana, _ok, lost in p["aligned"]
        ] + [
            {
                "line": "—",
                "where": translate("Readings", "沒有對應的行"),
                "before": "—",
                "after": kana,
                "result": SKIPPED,
                "lost": "—",
                "choice": "—",
            }
            for kana in p["unmatched"]
        ]
        summary = translate("Readings", "對應 {0} 行（覆寫 {1} 份讀音）；{2} 行假名沒有對應的行，不匯入。").format(
            len(p["aligned"]), p["overwritten"], len(p["unmatched"])
        )
        if not self._preview(translate("Readings", "從全假名文字檔匯入"), rows, summary, p["lost"], len(p["aligned"])):
            return
        if self._commit(p):
            self._say(translate("Readings", "匯入 {0} 行的讀音。").format(len(p["aligned"])))

    def kana_line(self):
        s = self.doc.session
        sel = s.selection
        if sel is None:
            self._say(refusal_text("no_selection"))
            return
        r = s.row_of(sel[0], sel[1])
        original = "".join(u[1] for u in s.rows(r, r + 1)[0][7]) if r is not None else ""
        dlg = KanaLineDialog(self.win, s, original, s.kana_line_text())
        if self.run(dlg) != QDialog.DialogCode.Accepted or dlg.plan is None:
            return
        self._apply_kana(dlg.plan, dlg.kana.text())

    def apply_kana_line(self, text):
        """讀音面板的「套用」：和「輸入整行假名…」同一個動作（有丟失時先給你看）。"""
        s = self.doc.session
        if s.selection is None:
            self._say(refusal_text("no_selection"))
            return
        try:
            plan = s.kana_line_plan(text)
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        self._apply_kana(plan, text)

    def _apply_kana(self, p, text):
        s = self.doc.session
        sel = s.selection
        if p["needs_review"]:
            rows = [
                {
                    "line": self._label(sel[1]),
                    "where": translate("Readings", "讀音"),
                    "before": s.kana_line_text() or "—",
                    "after": text or "—",
                    "result": LOSES if p["lost"] else MODIFIED,
                    "lost": translate("Readings", "{0} 個時間").format(p["lost"]) if p["lost"] else "—",
                    "choice": "—",
                }
            ]
            summary = translate("Readings", "覆寫 {0} 份讀音。").format(p["overwritten"])
            if not self._preview(translate("Readings", "輸入整行假名"), rows, summary, p["lost"], 1):
                return
        self._commit(p)
