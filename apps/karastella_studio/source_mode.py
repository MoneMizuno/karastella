"""原始碼模式（spec/source-mode.md；暫定 PV-140）。

- 檢視 ▸ 原始碼模式（Ctrl+/）：中央的歌詞表換成目前匯出格式的原文（核心 `Session.source_text`；UTF-8、LF），
  直接打字改；再按一次切回歌詞表時才讀回。
- 讀回（核心 `source_plan`）：文字沒變直接切回；變了先給預覽（行數、改了幾行、時間標籤多少、讀的時候的錯誤與警告），
  選「套用」整份換上（`source_commit`，一個復原步驟）、「繼續編輯」留在原始碼、「放棄修改」回到歌詞表、文件不動。
- 原始碼模式中：打點模式不能進來；其他會改文件的指令停用（播放、檢視、說明照常），存檔、關閉、開檔前先照上面讀回。
- 打字停 0.3 秒後在背景讀一次（`source_check`），說明列寫出錯誤與警告的數目，有問題的那幾行標底色。
- 語法上色、按住 Ctrl 點時間標籤跳播放頭、播放時標出目前那一行（`source_syntax`；source-mode §7；暫定 PV-350、PV-351）。
"""

import karastella
from karastella_qt.fieldnames import spoken
from karastella_qt.i18n import translate
from karastella_qt.texts import code_text, time_text
from PySide6.QtCore import QEvent, QObject, Qt, QTimer
from PySide6.QtGui import QColor, QFontDatabase, QPalette, QTextCursor, QTextFormat
from PySide6.QtWidgets import QLabel, QMessageBox, QPlainTextEdit, QTextEdit, QVBoxLayout, QWidget

from karastella_studio import source_syntax

ACTION = "view.sourceMode"
# 原始碼模式中照常可用的指令（其他會改文件的停用）
ALLOWED_PREFIXES = ("play.", "view.", "help.")
ALLOWED = ("file.quit", "edit.find", "edit.findNext", "edit.findPrev", "edit.replace")
# 照常可用、做之前先讀回的（source-mode §3 第 6 點；document.before_leave）
READ_BACK = ("file.save", "file.saveAs", "file.export", "file.quickExport")
CHECK_DELAY_MS = 300


def locked(win):
    """原始碼模式中，會改文件的都不能用（切回歌詞表時整份照原始碼換上）。指令由 `_lock` 停用；
    打開選單時才建的項目（演唱者名單）、不經過指令的地方自己問這個。"""
    sm = getattr(win, "source_mode", None)
    return sm is not None and sm.active


class SourceMode(QObject):
    def __init__(self, win, document, registry, tapping=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.tapping = tapping
        self.active = False
        self.original = ""
        self.problem_rows = []
        self.page = QWidget()
        self.page.setObjectName("sourceMode")
        col = QVBoxLayout(self.page)
        col.setContentsMargins(0, 0, 0, 0)
        col.setSpacing(0)
        self.bar = QLabel()
        self.bar.setObjectName("sourceMode.bar")
        self.bar.setTextFormat(Qt.TextFormat.PlainText)
        self.bar.setWordWrap(True)
        self.bar.setContentsMargins(8, 4, 8, 4)
        self.edit = QPlainTextEdit()
        self.edit.setObjectName("sourceMode.edit")
        self.edit.setAccessibleName(spoken(translate("Menu", "原始碼模式(&E)", "view.sourceMode")))
        self.edit.setLineWrapMode(QPlainTextEdit.LineWrapMode.NoWrap)
        self.edit.setFont(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont))
        col.addWidget(self.bar)
        col.addWidget(self.edit, 1)
        document.stack.addWidget(self.page)
        self._timer = QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.setInterval(CHECK_DELAY_MS)
        self._timer.timeout.connect(self.check)
        self.edit.textChanged.connect(self._timer.start)
        self._losses = []
        self._format = ""
        # 語法上色、目前那一行、Ctrl＋點時間標籤（source-mode §7）
        self.highlighter = source_syntax.SourceHighlighter(self.edit.document(), self.edit.palette)
        self._entries = []
        self._keys = []
        self._now = None
        self._problem_marks = []
        self.edit.installEventFilter(self)
        self.edit.viewport().installEventFilter(self)
        transport = getattr(win, "transport", None)
        if transport is not None:
            transport.positionChanged.connect(self._follow)
        a = registry.action(ACTION)
        a.toggled.connect(self._toggled)
        # 存檔、關閉、開新檔之前：人在原始碼模式時先讀回
        document.before_leave.append(self.leave_for_other)
        document.sessionChanged.connect(self._session_changed)

    # ------------------------------------------------------------------ 進出

    def _toggled(self, on):
        if on and not self.active:
            if not self.enter():
                self._set_checked(False)
        elif not on and self.active and not self.leave():
            self._set_checked(True)

    def _set_checked(self, on):
        a = self.reg.action(ACTION)
        a.blockSignals(True)
        a.setChecked(on)
        a.blockSignals(False)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def enter(self):
        s = self.doc.session
        if self.tapping is not None and self.tapping.active:
            self._say(translate("SourceMode", "打點模式中無法切換至原始碼；請先離開打點模式（Esc）。"))
            return False
        if s.row_count() == 0 and s.path is None:
            self._say(translate("SourceMode", "沒有文件。"))
            return False
        try:
            text, losses = s.source_text(plugins=self.doc.plugins, config_dir=self.doc.config_dir)
        except karastella.EditRefused as e:
            self._say(translate("SourceMode", "無法寫出原始碼：{0}").format(e.args[0] if e.args else ""))
            return False
        self.active = True
        self.original = text
        self._losses = losses
        self._format = s.export_format
        self.edit.blockSignals(True)
        self.edit.setPlainText(text)
        self.edit.blockSignals(False)
        self.edit.document().setModified(False)
        self._update_bar(0, 0, 0)
        self.problem_rows = []
        self._problem_marks = []
        self._set_entries(text)
        self._show_marks()
        self.doc.stack.setCurrentWidget(self.page)
        self._lock(True)
        self._set_checked(True)
        self.edit.setFocus(Qt.FocusReason.OtherFocusReason)
        return True

    def _session_changed(self):
        """換了文件（例：開檔還在背景讀的時候切進來）：這裡的原始碼是上一份的，直接回歌詞表，不可以套進新的這一份。"""
        if self.active:
            self._back()

    def _back(self):
        self.active = False
        self._timer.stop()
        self._lock(False)
        self.doc.stack.setCurrentWidget(self.doc.table)
        self._set_checked(False)
        self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)

    def leave(self):
        """切回歌詞表：文字沒變直接回；變了先預覽再套用。回 True＝已經回到歌詞表。"""
        if not self.active:
            return True
        s = self.doc.session
        text = self.edit.toPlainText()
        if text == self.original:
            self._back()
            return True
        try:
            plan = s.source_plan(self.original, text, plugins=self.doc.plugins, config_dir=self.doc.config_dir)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            if why == "source_unchanged":
                self._back()
                return True
            answer = self.ask(translate("SourceMode", "此原始碼無法讀回（{0}），無法套用。").format(why), can_apply=False)
            if answer == "discard":
                self._back()
                return True
            return False
        answer = self.ask(self.summary(plan), can_apply=True)
        if answer == "edit":
            return False
        if answer == "discard":
            self._back()
            return True
        try:
            cs = s.source_commit(plan["revision"])
        except karastella.EditRefused:
            self._say(translate("SourceMode", "文件已變更，請重新切換。"))
            return False
        self._back()
        self.win.editing._apply(cs)
        self._say(translate("SourceMode", "已套用原始碼的修改（Ctrl+Z 可以一次復原）。"))
        return True

    def leave_for_other(self):
        """存檔、關閉、開檔之前：人在原始碼模式時先讀回；選「繼續編輯」回 False（那件事不做）。"""
        return self.leave()

    # ------------------------------------------------------------------ 預覽

    def summary(self, plan):
        lines = [
            translate("SourceMode", "行數：{0} → {1}，改了 {2} 行").format(plan["lines_before"], plan["lines_after"], plan["changed"]),
            translate("SourceMode", "時間標籤：{0} → {1}").format(plan["times_before"], plan["times_after"]),
        ]
        if plan["errors"] or plan["warnings"]:
            lines.append(translate("SourceMode", "讀取時：錯誤 {0}、警告 {1}（可在驗證面板檢視）").format(plan["errors"], plan["warnings"]))
        if self._losses:
            lines.append(translate("SourceMode", "這個格式無法保存的內容（切回時以原始碼為準，將會捨棄）：{0}").format(self.loss_names()))
        return "\n".join(lines)

    def loss_names(self):
        """這個格式放不下的寫成字（「讀音、聲部」），不是代碼。"""
        return translate("SourceMode", "、").join(code_text(code, {"count": n}).rstrip("。") for code, n in self._losses)

    def ask(self, text, can_apply):
        """預覽對話框：回 "apply"、"edit"、"discard"（測試可以換掉）。"""
        box = QMessageBox(self.win)
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setObjectName("dialog.sourceApply")
        box.setWindowTitle(translate("SourceMode", "套用原始碼的修改"))
        box.setText(text)
        apply = box.addButton(translate("SourceMode", "套用(&A)"), QMessageBox.ButtonRole.AcceptRole) if can_apply else None
        edit = box.addButton(translate("SourceMode", "繼續編輯(&E)"), QMessageBox.ButtonRole.RejectRole)
        discard = box.addButton(translate("SourceMode", "放棄修改(&D)"), QMessageBox.ButtonRole.DestructiveRole)
        box.setDefaultButton(apply or edit)
        box.exec()
        clicked = box.clickedButton()
        if apply is not None and clicked is apply:
            return "apply"
        if clicked is discard:
            return "discard"
        return "edit"

    # ------------------------------------------------------------------ 即時檢查

    def check(self):
        if not self.active:
            return
        text = self.edit.toPlainText()
        self._set_entries(text)
        errors, warnings, infos, rows = self.doc.session.source_check(text, plugins=self.doc.plugins, config_dir=self.doc.config_dir)
        self._update_bar(errors, warnings, infos)
        marks = []
        color = QColor(self.edit.palette().color(QPalette.ColorRole.Highlight))
        color.setAlphaF(0.25)
        doc = self.edit.document()
        for n in rows:
            block = doc.findBlockByNumber(int(n) - 1)
            if not block.isValid():
                continue
            sel = QTextEdit.ExtraSelection()
            fmt = sel.format
            fmt.setBackground(color)
            fmt.setProperty(QTextFormat.Property.FullWidthSelection, True)
            sel.format = fmt
            sel.cursor = QTextCursor(block)
            marks.append(sel)
        self._problem_marks = marks
        self.problem_rows = list(rows)
        self._follow(None)
        self._show_marks()

    # ------------------------------------------------------------------ 目前那一行與跳播放頭

    def _set_entries(self, text):
        self._entries = source_syntax.line_times(text)
        self._keys = [e[0] for e in self._entries]
        self._now = None

    def _follow(self, pos):
        """播放頭動了：標出那時正在唱的那一行（SRT／WebVTT 是整個 cue）。`pos` 是有效時間；None＝照目前的播放頭。"""
        if not self.active:
            return
        t = getattr(self.win, "transport", None)
        if pos is None:
            if t is None or t.player is None:
                return
            pos = t.position_ms()
        # 原始碼裡寫的是標籤值：有效時間減掉全曲偏移再比
        tag = float(pos) - float(self.doc.session.offset_ms or 0)
        e = source_syntax.current(self._entries, tag, self._keys)
        now = None if e is None else (e[1], e[2])
        if now != self._now:
            self._now = now
            self._show_marks()

    def _show_marks(self):
        marks = []
        if self._now is not None:
            color = QColor(self.edit.palette().color(QPalette.ColorRole.Link))
            color.setAlphaF(0.15)
            doc = self.edit.document()
            for n in range(self._now[0], self._now[1] + 1):
                block = doc.findBlockByNumber(n)
                if not block.isValid():
                    continue
                sel = QTextEdit.ExtraSelection()
                fmt = sel.format
                fmt.setBackground(color)
                fmt.setProperty(QTextFormat.Property.FullWidthSelection, True)
                sel.format = fmt
                sel.cursor = QTextCursor(block)
                marks.append(sel)
        # 有問題的行畫在上面（後畫的蓋前面的）
        self.edit.setExtraSelections(marks + self._problem_marks)

    def current_rows(self):
        """目前標出來的行（從 0 起的 (第一行, 最後一行)；測試用）。"""
        return self._now

    def jump_at(self, line, column):
        """`line` 行（從 0 起）`column` 欄在一個時間上：播放頭移到那裡；回 True＝移了。"""
        block = self.edit.document().findBlockByNumber(line)
        if not block.isValid():
            return False
        ms = source_syntax.ms_at(block.text(), column)
        if ms is None:
            return False
        t = getattr(self.win, "transport", None)
        if t is None or t.player is None:
            self._say(translate("SourceMode", "尚未載入音訊，無法跳至此時間。"))
            return True
        eff = ms + int(self.doc.session.offset_ms or 0)
        t.seek(max(0, eff))
        self._say(translate("SourceMode", "播放頭移到 {0}。").format(time_text(max(0, eff))))
        return True

    def eventFilter(self, obj, event):
        et = event.type()
        if obj is self.edit and et in (QEvent.Type.PaletteChange, QEvent.Type.ApplicationPaletteChange):
            self.highlighter.refresh()
        elif (
            obj is self.edit.viewport()
            and et == QEvent.Type.MouseButtonRelease
            and event.button() == Qt.MouseButton.LeftButton
            and event.modifiers() & Qt.KeyboardModifier.ControlModifier
        ):
            # 按住 Ctrl 點時間標籤（PV-351）
            pt = event.position().toPoint()
            c = self.edit.cursorForPosition(pt)
            col = c.positionInBlock()
            # 游標落在字與字之間：點在游標左邊＝點的是前一個字（點在字的右半邊）
            if col > 0 and pt.x() < self.edit.cursorRect(c).x():
                col -= 1
            if self.jump_at(c.blockNumber(), col):
                return True
        return False

    def _update_bar(self, errors, warnings, infos=0):
        parts = [translate("SourceMode", "原始碼（{0}）：直接改；Ctrl+/ 切回歌詞表時才套用。").format(self._format)]
        if errors or warnings or infos:
            parts.append(translate("SourceMode", "無法解析之處：錯誤 {0}、警告 {1}、提示 {2}（已標示底色的行）").format(errors, warnings, infos))
        if self._losses:
            parts.append(translate("SourceMode", "這個格式放不下：{0}").format(self.loss_names()))
        self.bar.setText("　".join(parts))

    # ------------------------------------------------------------------ 其他指令停用

    def _lock(self, on):
        # 右邊會改文件的面板也先不能改：切回來時整份照原始碼換上，那裡改的會被蓋掉
        for name in ("properties", "reading_panel", "translation_panel", "textpanel"):
            dock = getattr(getattr(self.win, name, None), "dock", None)
            if dock is not None and dock.widget() is not None:
                dock.widget().setEnabled(not on)
        # 各模組在這段期間照樣重算自己的指令（例：換讀音的顯示方式、驗證重跑）：先記著，離開時才算數
        for cid, a in self.reg._actions.items():
            if not (cid.startswith(ALLOWED_PREFIXES) or cid in ALLOWED or cid in READ_BACK):
                a.hold(on)
