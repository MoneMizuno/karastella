"""文字面板（studio-ui §1.4、§2.2「套用文字面板的變更…」、§3.2 S15、§4.5；design/tap-flow §6.2）。

- 整首主歌詞的純文字，一行一行（大量貼上、分行、改字）；只有主軌（studio-ui §1.9）。
- 打字不會馬上改歌詞表：按「套用…」（Ctrl+Enter）才寫回，**一律先開影響預覽**：新增、刪除、修改各幾行，會丟的時間逐項列出；
  修改的行裡換掉起點字的照原地改字附「保留這個時間」；刪除的行可以手動配到某一行新增的行（搬動過的行），時間跟過去。
  一步就能復原。「捨棄」回到歌詞表目前的文字。
- 沒有未套用的變更時，歌詞表一改，面板跟著換成新的文字；有的話留著你打的，上方寫明歌詞表在你打字之後改過了
  （套用時照當下的歌詞表比）。
- 空白可視化：只是顯示（Qt 的 ShowTabsAndSpaces），不寫進文字（editor-design §2.1）；右鍵 S15 可以切換。
- 面板預設收起（PV-32），從「檢視 ▸ 文字」打開。焦點進到面板時打點模式自動擱置（tapping 的焦點規則）。
"""

import karastella
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QTextOption
from PySide6.QtWidgets import QDockWidget, QHBoxLayout, QLabel, QPlainTextEdit, QPushButton, QVBoxLayout, QWidget

from karastella_studio.impact import CHOOSE, LOSES, MODIFIED, ImpactPreview
from karastella_studio.segmenting import readings_lost_texts

# 預設收起（PV-32）
VISIBLE_BY_DEFAULT = False


def what_text(what):
    return {
        "inserted": translate("TextPanel", "新增"),
        "deleted": translate("TextPanel", "刪除"),
        "modified": translate("TextPanel", "修改"),
        "unpaired": translate("TextPanel", "同時歌詞的配對行解除配對並保留"),
        "pair_deleted": translate("TextPanel", "一併刪除配對行"),
    }.get(what, what)


def refusal_text(why):
    return {
        "text_unchanged": translate("TextPanel", "與歌詞表的文字相同，無需套用。"),
        "bad_pair": translate("TextPanel", "僅可將刪除的行配對到新增的行。"),
        "stale_plan": translate("TextPanel", "文件已變更，請重新執行。"),
        "read_only": translate("TextPanel", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


class Editor(QPlainTextEdit):
    def __init__(self, panel):
        super().__init__()
        self.panel = panel
        self.setObjectName("text.editor")
        self.setLineWrapMode(QPlainTextEdit.LineWrapMode.NoWrap)

    def contextMenuEvent(self, e):
        self.panel.build_context_menu().exec(e.globalPos())


class TextPanel(QObject):
    # 測試換掉預覽的顯示方式：run(dialog) → exec 的結果
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        self._loading = False
        self.dirty = False
        self._base_revision = None
        box = QWidget()
        col = QVBoxLayout(box)
        col.setContentsMargins(4, 4, 4, 4)
        self.note = QLabel()
        self.note.setObjectName("text.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        self.editor = Editor(self)
        col.addWidget(self.editor, 1)
        row = QHBoxLayout()
        row.addStretch(1)
        self.discard_button = QPushButton(translate("TextPanel", "捨棄"))
        self.discard_button.setObjectName("text.discard")
        self.apply_button = QPushButton(translate("TextPanel", "套用…"))
        self.apply_button.setObjectName("text.apply")
        for b in (self.discard_button, self.apply_button):
            b.setAutoDefault(False)
            row.addWidget(b)
        col.addLayout(row)
        self.dock = QDockWidget(translate("TextPanel", "文字"), win)
        self.dock.setObjectName("dock.text")
        self.dock.setWidget(box)
        win.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, self.dock)
        # 「檢視 ▸ 空白可視化」：文字面板與歌詞表一起。啟動時照設定檔的 [editor] show_whitespace（沒寫＝開，settings §8）；
        # 勾選沒變時 toggled 不會送，所以另外套一次
        self.whitespace = registry.action("view.whitespace")
        self.whitespace.toggled.connect(self._show_whitespace)
        on = self.stored_show_whitespace()
        self.whitespace.setChecked(on)
        self._show_whitespace(on)
        panel = registry.action("view.panel.text")
        panel.setChecked(VISIBLE_BY_DEFAULT)
        self.dock.setVisible(VISIBLE_BY_DEFAULT)
        panel.toggled.connect(self.dock.setVisible)
        self.dock.toggleViewAction().toggled.connect(panel.setChecked)
        # Ctrl+Enter：文字面板有焦點時（studio-ui §4.5）
        registry.surface("lyric.applyText", self.editor)
        registry.action("lyric.applyText").triggered.connect(self.apply)
        registry.action("lyric.discardText").triggered.connect(self.discard)
        self.apply_button.clicked.connect(self.apply)
        self.discard_button.clicked.connect(self.discard)
        self.editor.textChanged.connect(self._edited)
        document.unapplied.append(lambda: (self.dock.windowTitle(), self.editor.toPlainText()) if self.dirty else None)
        editing.applied.connect(lambda _cs: self.refresh())
        document.sessionChanged.connect(lambda: self.refresh(force=True))
        self.refresh(force=True)

    def stored_show_whitespace(self):
        """設定檔的 [editor] show_whitespace（沒寫或不是布林＝開）。"""
        st = getattr(self.win, "settings_store", None)
        v = st.load().get("editor.show_whitespace") if st is not None else None
        return v if isinstance(v, bool) else True

    def whitespace_style(self):
        """選項「空白的樣式」（[editor] whitespace_style；沒設＝點）。"""
        st = getattr(self.win, "settings_store", None)
        v = st.load().get("editor.whitespace_style") if st is not None else None
        return v if isinstance(v, str) else "dot"

    def _show_whitespace(self, on):
        self.doc.table.set_whitespace(self.whitespace_style() if on else None)
        opt = self.editor.document().defaultTextOption()
        flags = opt.flags()
        flag = QTextOption.Flag.ShowTabsAndSpaces
        opt.setFlags(flags | flag if on else flags & ~flag)
        self.editor.document().setDefaultTextOption(opt)

    def build_context_menu(self):
        """S15：Qt 內建的文字選單 ― 套用／捨棄 ― 空白可視化。"""
        menu = self.editor.createStandardContextMenu()
        menu.setObjectName("text.menu")
        menu.addSeparator()
        menu.addAction(self.reg.action("lyric.applyText"))
        menu.addAction(self.reg.action("lyric.discardText"))
        menu.addSeparator()
        menu.addAction(self.whitespace)
        return menu

    # ------------------------------------------------------------------ 狀態

    def _set_dirty(self, on):
        self.dirty = on
        for cid in ("lyric.applyText", "lyric.discardText"):
            self.reg.action(cid).setEnabled(on)
        self.apply_button.setEnabled(on)
        self.discard_button.setEnabled(on)

    def _edited(self):
        if self._loading:
            return
        if not self.dirty:
            self._base_revision = self.doc.session.revision
        self._set_dirty(True)
        self._note()

    def _note(self):
        s = self.doc.session
        if self.dirty and s is not None and self._base_revision is not None and s.revision != self._base_revision:
            self.note.setText(translate("TextPanel", "⚠ 您輸入之後歌詞表已變更：套用時將依目前的歌詞表比對。"))
        elif self.dirty:
            self.note.setText(translate("TextPanel", "有尚未套用的變更（Ctrl+Enter 套用）。"))
        else:
            self.note.setText(translate("TextPanel", "主歌詞的文字，逐行列出；修改後請按「套用…」寫回歌詞表。"))

    def refresh(self, force=False):
        s = self.doc.session
        if s is None:
            return
        if self.dirty and not force:
            self._note()
            return
        self._loading = True
        try:
            text = s.panel_text()
            if self.editor.toPlainText() != text:
                self.editor.setPlainText(text)
        finally:
            self._loading = False
        self._set_dirty(False)
        self._note()

    def discard(self):
        self.dirty = False
        self.refresh(force=True)

    # ------------------------------------------------------------------ 套用

    def apply(self):
        s = self.doc.session
        if s is None or not self.dirty:
            return
        text = self.editor.toPlainText()
        rules, latin = self.segmenting.rules()
        pairs, drop = {}, set()

        def plan():
            return s.text_plan(text, pairs=sorted(pairs.items()), drop=sorted(drop), rules=rules, latin_split=latin)

        try:
            p = plan()
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            if why == "text_unchanged":
                self.discard()
            self.win.statusBar().showMessage(refusal_text(why), 5000)
            return
        dlg = ImpactPreview(self.win, translate("TextPanel", "套用文字面板的變更"), jump=self._jump)
        dlg.setObjectName("dialog.applyText")
        state = {"plan": p}

        def fill(p):
            state["plan"] = p
            rows, losses = self.rows(p, pairs)
            dlg.set_rows(rows, self.summary(p, losses), losses, count=p["inserted"] + p["deleted"] + p["modified"])

        def changed(key, value):
            kind, k = key
            if kind == "keep":
                (drop.discard if value else drop.add)(k)
            elif value == "delete":
                pairs.pop(k, None)
            else:
                pairs[k] = int(value)
            try:
                fill(plan())
            except karastella.EditRefused as e:
                self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 5000)

        dlg._on_check = changed
        fill(p)
        if self.run(dlg) != dlg.DialogCode.Accepted:
            return
        try:
            cs = s.text_commit(state["plan"]["revision"])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 5000)
            return
        self.dirty = False
        self.editing._apply(cs)
        self.refresh(force=True)

    def rows(self, plan, pairs):
        inserted = [it for it in plan["items"] if it["what"] == "inserted"]
        rows, losses = [], 0
        for it in plan["items"]:
            lost = "、".join(
                [
                    (translate("Segmenting", "結束 {0}") if end else translate("Segmenting", "時間 {0}")).format(time_text(ms))
                    for _t, end, ms in it["losses"]
                ]
                + readings_lost_texts(it.get("readings_lost", []))
            )
            losses += len(it["losses"]) + sum(len(times) for _text, times in it.get("readings_lost", []))
            if it["new"] is not None:
                number = translate("TextPanel", "第 {0} 行").format(it["new"] + 1)
            elif it["old"] is not None:
                number = translate("TextPanel", "原第 {0} 行").format(it["old"] + 1)
            else:
                number = "—"
            row = {
                "line": number,
                "where": what_text(it["what"]),
                "before": it["before"] or "—",
                "after": it["after"] or "—",
                "result": LOSES if it["losses"] or it.get("readings_lost") else MODIFIED,
                "lost": lost or "—",
                "choice": "—",
                "jump": (it["track"], it["line"], "head") if it["what"] != "inserted" else None,
            }
            manual = it["what"] == "modified" and pairs.get(it["old"]) == it["new"]
            if (it["what"] == "deleted" and inserted) or manual:
                # 搬動過的行：配到某一行新增的行，時間跟過去
                options = [("delete", translate("TextPanel", "刪除（將捨棄時間）"), True)]
                targets = list(inserted)
                if manual:
                    targets.append(it)
                for t in sorted(targets, key=lambda x: x["new"]):
                    options.append(
                        (
                            str(t["new"]),
                            translate("TextPanel", "配到第 {0} 行「{1}」").format(t["new"] + 1, t["after"]),
                            True,
                        )
                    )
                row.update(result=CHOOSE if not it["losses"] else LOSES, options=options, option=str(it["new"]) if manual else "delete", key=("pair", it["old"]), choice="")
            rows.append(row)
            for word, text, ms, keep in it["choices"]:
                rows.append(
                    {
                        "line": number,
                        "where": translate("TextPanel", "變更了單位的第一個字"),
                        "before": f"{text} {time_text(ms)}",
                        "after": text if not keep else f"{time_text(ms)}",
                        "result": CHOOSE,
                        "lost": "—" if keep else translate("Segmenting", "時間 {0}").format(time_text(ms)),
                        "choice": translate("Segmenting", "保留這個時間"),
                        "check": (("keep", word), keep),
                        "jump": (it["track"], it["line"], "head"),
                    }
                )
        return rows, losses

    def summary(self, plan, losses):
        parts = [
            translate("TextPanel", "新增 {0} 行、刪除 {1} 行、修改 {2} 行").format(plan["inserted"], plan["deleted"], plan["modified"]),
            translate("Segmenting", "將捨棄 {0} 個時間").format(losses) if losses else translate("Segmenting", "沒有將捨棄的時間"),
        ]
        if plan["deleted"] and plan["inserted"]:
            parts.append(translate("TextPanel", "移動過的行視為刪除＋新增：在「您的選擇」欄配對到新的位置，時間即會隨之移動"))
        return translate("Segmenting", "；").join(parts)

    def _jump(self, target):
        if target is not None and self.doc.session.row_of(target[0], target[1]) is not None:
            self.editing.on_click(*target)
