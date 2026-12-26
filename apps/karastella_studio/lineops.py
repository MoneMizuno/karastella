"""行的指令（studio-ui §2.2「歌詞」：插入行 ▸ 在上方／在下方、分割行、與下一行合併、刪除行；§1.9；§2.4）。

- 核心試算，沒有丟失、也沒有配對變動就直接套用；會丟時間、配對行要併或解除配對、行層的欄位不同時先開影響預覽
  （dialogs §2）。刪除有自己時間的行（含跟著刪的配對行）一律先確認。
- 打點模式中停用（tap-flow §1.2：會動到時間的編輯指令）。
- 「插入行 ▸ 在上方」在同時歌詞列上、那一組的第一行時不停用：按了在狀態列說明原因（studio-ui §3.1 的例外）。
- 分割行切在跨單位ルビ中間（ir-reference §12 IR-6）：先問你——拆成兩邊各自的讀音（在讀音上選一個分割點；共用主行的行裡
  後段第一個假名的時間預設改成獨立留著）、取消此ルビ（連同時間，套用前列出），或取消操作（不分割）。
"""

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QObject
from PySide6.QtWidgets import QCheckBox, QDialog, QHBoxLayout, QLabel, QPushButton, QRadioButton, QVBoxLayout

from karastella_studio.editing import refusal_text
from karastella_studio.impact import CHOOSE, LOSES, MODIFIED
from karastella_studio.lyrics_table import track_name
from karastella_studio.segmenting import SplitStrip, char_index, seg_refusal_text

IDS = {
    "lyric.insertLine.above": "insert_above",
    "lyric.insertLine.below": "insert_below",
    "lyric.splitLine": "split",
    "lyric.joinLine": "join",
    "lyric.deleteLine": "delete",
}


def line_refusal_text(why):
    return {
        "not_line_track": translate("LineOps", "翻譯、羅馬字軌的行請在「翻譯」面板新增與合併，此處不提供。"),
        "cannot_split_line": translate("LineOps", "請先選取斷開的起始單位（第二個單位起）。"),
        "no_next_line": translate("LineOps", "這一條軌沒有下一行可以合併。"),
        "insert_above_first_in_group": translate(
            "LineOps",
            "這一行是該組在此軌上的第一行：新的行沒有配對與時間，插入上方時將歸入上一組。請改用「插入行 ▸ 在下方」。",
        ),
        "not_lyric_line": translate("LineOps", "原樣行（註解、無法辨識的行）不分割、不合併。"),
        "has_readings": translate("LineOps", "這一行有跨越斷開處的讀音或整行假名，目前版本無法分割或合併。"),
    }.get(why) or seg_refusal_text(why) or refusal_text(why)


class CrossReadingDialog(Dialog):
    """跨單位ルビ要被切開時：拆開、取消此ルビ，或取消操作（IR-6）。

    `mode`：`split`＝分割行切在它中間；`delete_head`／`delete_tail`＝刪掉被它蓋到的頭／尾的單位（刪掉的那一段
    讀音丟掉、其餘留在剩下的單位）。"""

    def __init__(self, win, text, timed, shared, mode="split"):
        super().__init__(win)
        self.mode = mode
        self.setObjectName("dialog.crossReading")
        self.setWindowTitle(translate("LineOps", "分割行") if mode == "split" else translate("LineOps", "刪除ルビ涵蓋的單位"))
        self.timed = timed
        self.shared = shared
        col = QVBoxLayout(self)
        if mode == "split":
            question = translate("LineOps", "分割位置位於跨單位的ルビ「{0}」中間。請選擇此ルビ的處理方式。").format(text)
        else:
            question = translate("LineOps", "刪除的單位位於跨單位的ルビ「{0}」之下。請選擇此ルビ的處理方式。").format(text)
        info = QLabel(question)
        info.setWordWrap(True)
        col.addWidget(info)
        self.cut = QRadioButton(
            translate("LineOps", "拆成兩邊各自的讀音：選讀音的分割點(&S)")
            if mode == "split"
            else translate("LineOps", "拆開：移除刪除單位對應的讀音，保留其餘；選取讀音的分割點(&S)")
        )
        self.cut.setObjectName("cross.cut")
        self.cut.setChecked(True)
        col.addWidget(self.cut)
        self.strip = SplitStrip(text, [len(text[:k].encode("utf-8")) for k in range(1, len(text))])
        self.strip.setObjectName("cross.strip")
        self.strip.setAccessibleName(translate("LineOps", "讀音的分割點"))
        col.addWidget(self.strip)
        self.keep = QCheckBox(translate("LineOps", "後段讀音第一個假名的時間：改為假名行時間獨立並保留(&K)"))
        self.keep.setObjectName("cross.keep")
        self.keep.setChecked(True)
        col.addWidget(self.keep)
        self.drop = QRadioButton(translate("LineOps", "取消此ルビ（連同其時間）(&R)"))
        self.drop.setObjectName("cross.drop")
        col.addWidget(self.drop)
        self.note = QLabel()
        self.note.setObjectName("cross.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("LineOps", "取消（不分割）") if mode == "split" else translate("LineOps", "取消（不改）"))
        self.cancel.setObjectName("cross.cancel")
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("LineOps", "分割(&A)") if mode == "split" else translate("LineOps", "繼續(&A)"))
        self.ok.setObjectName("cross.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.cut.toggled.connect(lambda _on: self.refresh())
        self.strip.changed.connect(self.refresh)
        self.refresh()

    def choice(self):
        """("cut", 讀音文字裡的位置, 留著) 或 ("drop", 0, True)；拆開但還沒選分割點時 None。"""
        if self.drop.isChecked():
            return "drop", 0, True
        pts = sorted(self.strip.chosen)
        if len(pts) != 1:
            return None
        # 刪掉的是尾：留下的是前段，後段第一個假名的時間跟著刪掉的那一段丟掉（不必把這一行改成獨立）
        keep = self.keep.isChecked() and self.mode != "delete_tail"
        return "cut", char_index(self.strip.text, pts[0]), keep

    def refresh(self):
        cutting = self.cut.isChecked()
        self.strip.setEnabled(cutting)
        c = self.choice()
        stranded = cutting and c is not None and self.shared and c[1] in self.timed and self.mode != "delete_tail"
        self.keep.setVisible(stranded)
        if cutting and c is None:
            self.note.setText(
                {
                    "split": translate("LineOps", "在讀音上選一個分割點（前面的留在這一行、後面的到下一行）。"),
                    "delete_head": translate("LineOps", "請在讀音上選取分割點（之前的部分隨刪除的單位移除，之後的部分保留）。"),
                    "delete_tail": translate("LineOps", "請在讀音上選取分割點（之前的部分保留，之後的部分隨刪除的單位移除）。"),
                }[self.mode]
            )
        elif self.drop.isChecked():
            self.note.setText(translate("LineOps", "此ルビ與其逐字時間將被移除，套用前會列出。"))
        else:
            self.note.setText("")
        self.ok.setEnabled(c is not None)


def what_text(what):
    return {
        "inserted": translate("LineOps", "新增"),
        "deleted": translate("LineOps", "刪除"),
        "split": translate("LineOps", "分割"),
        "joined": translate("LineOps", "合併"),
        "reading_dropped": translate("LineOps", "移除的ルビ"),
        "merged_pair": translate("LineOps", "配對行併進前一行的配對行"),
        "repaired": translate("LineOps", "改配對到前一行"),
        "unpaired": translate("LineOps", "解除配對並保留"),
        "pasted_units": translate("LineOps", "貼上單位"),
        "pair_dropped": translate("LineOps", "配對行沒有貼上（貼在非主軌）"),
        "new_translation": translate("LineOps", "新增翻譯軌"),
        "new_romanization": translate("LineOps", "新增羅馬字軌"),
        "new_simultaneous": translate("LineOps", "新增同時歌詞軌"),
    }.get(what, what)


class LineOps(QObject):
    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        for cid, kind in IDS.items():
            registry.action(cid).triggered.connect(lambda _=False, k=kind: self.run(k))
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    def update_enabled(self):
        on = self.doc.session is not None and not self.reg.action("tag.tapMode").isChecked()
        for cid in IDS:
            self.reg.action(cid).setEnabled(on)

    def _title(self, kind):
        return {
            "insert_above": translate("LineOps", "插入行"),
            "insert_below": translate("LineOps", "插入行"),
            "split": translate("LineOps", "分割行"),
            "join": translate("LineOps", "與下一行合併"),
            "delete": translate("LineOps", "刪除行"),
            "paste": translate("LineOps", "貼上"),
        }[kind]

    def run(self, kind, **kw):
        s = self.doc.session
        if s is None:
            return
        try:
            got, payload = s.line_apply(kind, **kw)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            if why == "crossing_reading" and kind == "split" and not kw:
                self._cross_reading()
                return
            self.win.statusBar().showMessage(line_refusal_text(why), 6000)
            return
        if got == "applied":
            self.editing._apply(payload)
            return
        self.preview(kind, payload)

    def _cross_reading(self):
        info = self.doc.session.crossing_reading()
        if info is None:
            return
        text, timed, shared = info
        dlg = CrossReadingDialog(self.win, text, timed, shared)
        if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted:
            return
        c = dlg.choice()
        if c is None:
            return
        what, at, keep = c
        self.run("split", reading=what, reading_at=at, keep_reading_times=keep)

    def preview(self, kind, plan):
        from karastella_studio.impact import ImpactPreview

        state = {"plan": plan}

        def chosen(_key, second):
            # 行層的欄位留哪一行的：照選的重算一次
            state["plan"] = self.doc.session.line_plan("join_keep_second" if second else "join")
            fill()

        dlg = ImpactPreview(self.win, self._title(kind), jump=self._jump, on_check=chosen)

        def fill():
            rows, losses = self.rows(state["plan"])
            dlg.set_rows(rows, self.summary(state["plan"], losses), losses)

        fill()
        if self.segmenting.run(dlg) != dlg.DialogCode.Accepted:
            return
        try:
            cs = self.doc.session.line_commit(state["plan"]["revision"])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(line_refusal_text(e.args[0] if e.args else ""), 6000)
            return
        self.editing._apply(cs)

    def rows(self, plan):
        s = self.doc.session
        rows, losses = [], 0
        for it in plan["items"]:
            number, _ = self.segmenting._where(it["track"], it["line"])
            lost = "、".join(
                (translate("Segmenting", "結束 {0}") if end else translate("Segmenting", "時間 {0}")).format(time_text(ms))
                for _t, end, ms in it["losses"]
            )
            losses += len(it["losses"])
            choose = it["what"] == "joined" and plan["attr_conflicts"]
            pick = {
                "options": [(False, translate("LineOps", "前一行的"), True), (True, translate("LineOps", "後一行的"), True)],
                "option": bool(plan.get("kept_second")),
                "key": "fields",
            }
            rows.append(
                {
                    **(pick if choose else {}),
                    "line": number or "—",
                    "where": what_text(it["what"]),
                    "before": it["before"] or "—",
                    "after": it["after"] or "—",
                    "result": LOSES if it["losses"] else (CHOOSE if choose else MODIFIED),
                    "lost": lost or "—",
                    "choice": "" if choose else "—",
                    "jump": (it["track"], it["line"], "head") if s.row_of(it["track"], it["line"]) is not None else None,
                }
            )
        return rows, losses

    def summary(self, plan, losses):
        parts = [translate("LineOps", "影響 {0} 行").format(len(plan["items"]))]
        parts.append(
            translate("Segmenting", "將捨棄 {0} 個時間").format(losses) if losses else translate("Segmenting", "沒有將捨棄的時間")
        )
        if plan["attr_conflicts"]:
            parts.append(translate("LineOps", "兩行的演唱者、行標記或假名行時間不同，請選擇保留哪一行的"))
        if plan.get("joins_group"):
            # 下一行在別組：寫明併到哪一行、在哪一組（studio-ui §1.9）
            number, group = plan["joins_group"]
            label = next((x for tid, _role, x in self.doc.session.track_list() if tid == plan["items"][0]["track"]), None)
            name = track_name(label) if label is not None else ""
            where = (
                translate("LineOps", "合併到〈{0}〉 #{1}（第 {2} 行所屬的組）").format(name, number, group)
                if group
                else translate("LineOps", "合併到〈{0}〉 #{1}（在第一行之前）").format(name, number)
            )
            parts.append(where)
        return translate("Segmenting", "；").join(parts)

    def _jump(self, target):
        if target is not None:
            self.editing.on_click(*target)
