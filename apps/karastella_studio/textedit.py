"""原地改字（studio-ui §1.8、§2.2「編輯此行文字」；design/tap-flow §6.1）。

- 歌詞表照 SP6 定案用做法①：格子不可編輯（打點鍵不會被當成打字），F2／Enter 由程式開一個浮在那一列上的
  `QLineEdit`（輸入法可用）。編輯框自己吃掉 Enter（套用並關閉）與 Esc（放棄並關閉）——`QLineEdit` 處理完 Enter
  會把事件往上傳，表格會把它當成「再開一次編輯框」（SP6 人工確認）。焦點離開編輯框也算套用（暫定，PV-13）；
  切到別的程式、編輯框自己的右鍵選單不算離開，回來接著打（收掉的話，回來按的退格會變成清除時間）；點選單列照舊先套用，
  指令才作用。捲動時編輯框跟著那一行。那一行在打字的期間被別的指令改過時不蓋回去。
- **點一下、停一下**（暫定 PV-6、PV-7）：在已經選取的那一站上再點一下，系統的連按兩下間隔之內沒有接著點第二下，
  就開編輯框，游標放在點的那個字前面（F2／Enter 時放在行尾）。等待中拖動滑鼠、按鍵、捲動、焦點離開都取消。
- **連按兩下**（暫定，PV-5）：不開編輯框；播放頭跳到那一站的時間（那一站沒有時間就只選取）。
- 打點模式中都不作用（`lyric.editLine` 停用；點一下仍是移動打點游標）。
- 套用照核心的試算（tap-flow §6.1）：沒有丟失也沒有換掉起點字就直接套用；否則開影響預覽，換掉起點字的那幾項
  有「保留這個時間」（預設勾選）。
"""

from itertools import pairwise

import karastella
from karastella_qt import ime
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, QPoint, Qt, QTextBoundaryFinder, QTimer, Signal
from PySide6.QtGui import QFontMetricsF
from PySide6.QtWidgets import QApplication, QDialog, QLineEdit

from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, unit_cells
from karastella_studio.segmenting import seg_refusal_text


def utf16_len(text):
    return len(text.encode("utf-16-le")) // 2


def graphemes(text):
    """字位叢集的邊界（Python 字串的索引）。"""
    f = QTextBoundaryFinder(QTextBoundaryFinder.BoundaryType.Grapheme, text)
    out = []
    pos = 0
    # QTextBoundaryFinder 的位置是 UTF-16；換回 Python 的索引
    u16 = [0]
    for ch in text:
        u16.append(u16[-1] + (2 if ord(ch) > 0xFFFF else 1))
    while True:
        nxt = f.toNextBoundary()
        if nxt < 0:
            break
        pos = u16.index(nxt) if nxt in u16 else pos
        out.append(pos)
    return out


class LineBox(QLineEdit):
    """原地改字的編輯框。`left`：焦點離開了，帶著原因。"""

    left = Signal(object)

    def focusOutEvent(self, e):
        super().focusOutEvent(e)
        self.left.emit(e.reason())


class TextEditing(QObject):
    def __init__(self, win, document, registry, editing, segmenting, transport=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        self.transport = transport
        self.editor = None
        self._target = None
        table = document.table
        self.table = table
        registry.surface("lyric.editLine", table)
        registry.action("lyric.editLine").triggered.connect(lambda: self.open_editor())
        registry.action("tag.tapMode").toggled.connect(lambda _on: self._update_enabled())
        document.sessionChanged.connect(self._session_changed)
        table.selectedClicked.connect(self._slow_candidate)
        table.stationDoubleClicked.connect(self._double)
        table.stationClicked.connect(lambda *_: self._cancel_slow())
        table.verticalScrollBar().valueChanged.connect(lambda _v: self._scrolled())
        table.installEventFilter(self)
        # 視窗關掉時表格可能先拆掉：比對時只用存下來的物件，不再呼叫表格的方法
        self._viewport = table.viewport()
        self._viewport.installEventFilter(self)
        self._slow = QTimer(self)
        self._slow.setSingleShot(True)
        self._slow.timeout.connect(self._slow_fire)
        self._slow_at = None
        document.settlers.append(self.settle)
        editing.applied.connect(lambda _cs: self._line_changed())
        self._update_enabled()

    # ------------------------------------------------------------------ 狀態

    def _tapping(self):
        return self.reg.action("tag.tapMode").isChecked()

    def _update_enabled(self):
        self.reg.action("lyric.editLine").setEnabled(self.doc.session is not None and not self._tapping())

    def _session_changed(self):
        self._close(False)
        self._cancel_slow()
        self._update_enabled()

    # ------------------------------------------------------------------ 點一下、停一下

    def _slow_candidate(self, track, line, station, pos):
        if self._tapping() or self.editor is not None or not self.reg.action("lyric.editLine").isEnabled():
            return
        self._slow_at = (track, line, station, QPoint(pos))
        self._slow.start(QApplication.styleHints().mouseDoubleClickInterval())

    def _cancel_slow(self):
        self._slow.stop()
        self._slow_at = None

    def _slow_fire(self):
        at, self._slow_at = self._slow_at, None
        sel = self.doc.session.selection if self.doc.session is not None else None
        if at is None or sel is None or tuple(sel[:3]) != at[:3] or self._tapping():
            return
        self.open_editor(caret=self._caret_at(at[3], at[2]))

    def _double(self, track, line, station):
        """連按兩下：不開編輯框；播放頭跳到那一站的時間（暫定，PV-5）。打點模式中游標留在原處（tapping.double_click）。"""
        self._cancel_slow()
        if self._tapping():
            tp = self.editing.tapping
            if tp is not None and tp.active:
                tp.double_click(track, line, station)
            return
        # 第一下通常已經選到這一站；沒有的話（例：只收到連按兩下的事件）先選
        sel = self.doc.session.selection if self.doc.session is not None else None
        if sel is None or tuple(sel[:3]) != (track, line, station):
            self.editing.on_click(track, line, station)
        t = self.editing.station_time()
        tr = self.transport
        if t is not None and tr is not None and tr.player is not None:
            tr.seek(t)

    def _caret_at(self, pos, station):
        """點的位置在這一行文字裡的哪個字前面（Python 的索引）；點在行頭、行尾時是行尾。"""
        s = self.doc.session
        sel = s.selection
        r = s.row_of(sel[0], sel[1])
        idx = self.table.model().index(r, COL_UNITS)
        units = idx.data(UNITS_ROLE) or []
        texts = [u[1] for u in units]
        full = "".join(texts)
        if not isinstance(station, int) or station >= len(units):
            return len(full)
        cells = unit_cells(self.table.visualRect(idx), self.table.fontMetrics(), units)
        cell = cells[station]
        text = texts[station]
        fm = QFontMetricsF(self.table.font())
        left = cell.center().x() - fm.horizontalAdvance(text) / 2
        before = sum(len(t) for t in texts[:station])
        bounds = [0, *graphemes(text)]
        for a, b in pairwise(bounds):
            mid = left + fm.horizontalAdvance(text[:a]) + fm.horizontalAdvance(text[a:b]) / 2
            if pos.x() < mid:
                return before + a
        return before + len(text)

    # ------------------------------------------------------------------ 編輯框

    def line_text(self):
        s = self.doc.session
        sel = s.selection
        return None if sel is None else self._text_of(sel[0], sel[1])

    def open_editor(self, caret=None):
        """在選取的那一列開編輯框；`caret`：游標的位置（Python 的索引），None＝行尾。"""
        self._cancel_slow()
        s = self.doc.session
        if s is None or self._tapping() or self.editor is not None:
            return
        sel = s.selection
        text = self.line_text()
        if text is None:
            self.win.statusBar().showMessage(seg_refusal_text("no_selection"), 4000)
            return
        self.table.reveal(s.row_of(sel[0], sel[1]), sel[2])
        ed = LineBox(self.table.viewport())
        ed.setObjectName("lyricsTable.editor")
        ed.setText(text)
        self._place(ed, sel[0], sel[1])
        pos = len(text) if caret is None else max(0, min(caret, len(text)))
        ed.setCursorPosition(utf16_len(text[:pos]))
        ime.guard(ed)
        ed.installEventFilter(self)
        ed.left.connect(self._left)
        self.editor = ed
        self._target = (sel[0], sel[1], text)
        ed.show()
        ed.setFocus(Qt.FocusReason.OtherFocusReason)

    def _place(self, ed, track, line):
        """編輯框放在那一行上面（捲到外面時也跟著出去，捲回來還在）。"""
        r = self.doc.session.row_of(track, line)
        if r is None:
            return
        rect = self.table.visualRect(self.table.model().index(r, COL_UNITS))
        # 長的行左右捲過時，編輯框只蓋看得到的那一段
        view = self.table.viewport().rect()
        left, right = max(rect.left(), view.left()), min(rect.right(), view.right())
        h = ed.sizeHint().height()
        ed.setGeometry(left, rect.top() + max(0, (rect.height() - h) // 2), max(1, right - left + 1), h)

    def _left(self, why):
        """焦點離開編輯框：套用並關閉。切到別的程式、編輯框自己的右鍵選單不算；點選單列、換到這個程式的別的視窗
        （對話框）照舊套用——指令要看到剛打的字。"""
        popup = QApplication.activePopupWidget()
        if why == Qt.FocusReason.PopupFocusReason and popup is not None and popup.parentWidget() is self.editor:
            return
        if why == Qt.FocusReason.ActiveWindowFocusReason:
            # 這時候還不知道換到哪個視窗：排完事件再看
            QTimer.singleShot(0, self, self._left_window)
            return
        self._close(True)

    def _left_window(self):
        if self.editor is not None and QApplication.activeWindow() not in (None, self.editor.window()):
            self._close(True)

    def _text_of(self, track, line):
        """那一行現在的文字；行不在了回 None。"""
        s = self.doc.session
        r = s.row_of(track, line)
        return None if r is None else "".join(u[1] for u in s.rows(r, r + 1)[0][7])

    def _line_changed(self):
        """編輯框開著時文件從別處改了：還沒打字就關掉（框裡是舊的字）；打了的留著，位置跟著那一行；那一行不在了就收掉並說明。"""
        if self.editor is None or self._target is None:
            return
        track, line, text = self._target
        now, typed = self._text_of(track, line), self.editor.text() != text
        if typed and now is not None:
            self._place(self.editor, track, line)
        elif now != text:
            self._close(False)
            if typed:
                self._not_applied()

    def _scrolled(self):
        self._cancel_slow()
        if self.editor is not None and self._target is not None:
            self._place(self.editor, self._target[0], self._target[1])

    def settle(self):
        """編輯框開著：套用並關閉（`Document.settle`）。影響預覽按了取消、或核心不收時回 False。"""
        if self.editor is None:
            return True
        ime.finish()
        if self.editor is None:
            return True
        s, before = self.doc.session, self.doc.session.revision
        same = self._target is None or self.editor.text() == self._target[2]
        self._close(True)
        return same or s.revision != before

    def _close(self, commit):
        if commit and self.editor is not None:
            # 組字到一半就離開：那幾個字也算
            ime.finish()
        ed, target = self.editor, self._target
        if ed is None:
            return
        self.editor = None
        self._target = None
        text = ed.text()
        ed.hide()
        ed.deleteLater()
        self.table.setFocus(Qt.FocusReason.OtherFocusReason)
        if commit and target is not None and text != target[2]:
            if self._text_of(target[0], target[1]) != target[2]:
                # 打字的期間這一行被別的指令改過（斷行、合併、刪除單位）：整行蓋回去會把那次的結果弄壞
                self._not_applied()
                return
            self.commit(target[0], target[1], text)

    def _not_applied(self):
        self.win.statusBar().showMessage(translate("TextEditing", "此行在輸入期間已變更，輸入的文字未套用。"), 8000)

    def commit(self, track, line, text, title=None):
        """這一行改成 `text`；會丟時間時先開影響預覽，標題是 `title`（沒給＝編輯此行文字）。沒有做成時選取不動。"""
        with self.editing.keep_selection():
            self._commit(track, line, text, title)

    def _commit(self, track, line, text, title):
        s = self.doc.session
        sel = s.selection
        if sel is None or (sel[0], sel[1]) != (track, line):
            # 編輯中選取被換掉了（例：復原）：照編輯時的那一行
            s.select(track, line, "head")
        rules, latin = self.segmenting.rules()
        drop = set()
        cut = {}
        # 刪掉被跨單位ルビ蓋到的頭或尾的單位、其他字沒變：先問這份ルビ要拆開還是取消
        offer = s.deletion_cut(text)
        if offer is not None:
            from karastella_studio.lineops import CrossReadingDialog

            reading, timed, shared, head = offer
            dlg = CrossReadingDialog(self.win, reading, timed, shared, mode="delete_head" if head else "delete_tail")
            if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted:
                return
            c = dlg.choice()
            if c is None:
                return
            if c[0] == "cut":
                cut = {"reading_cuts": [c[1]], "keep_reading_times": c[2]}

        def plan():
            return s.seg_plan("edit_text", text=text, drop=sorted(drop), rules=rules, latin_split=latin, **cut)

        try:
            got, payload = s.seg_apply("edit_text", text=text, rules=rules, latin_split=latin, **cut)
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(seg_refusal_text(e.args[0] if e.args else ""), 5000)
            return
        if got == "applied":
            self.editing._apply(payload)
            return

        def checked(word, on):
            if on:
                drop.discard(word)
            else:
                drop.add(word)

        self.segmenting.preview(title or translate("TextEditing", "編輯此行文字"), payload, replan=plan, on_check=checked)

    # ------------------------------------------------------------------ 按鍵

    def eventFilter(self, obj, e):
        t = e.type()
        if obj is self.editor and t == QEvent.Type.MouseButtonPress and e.button() == Qt.MouseButton.RightButton:
            # QLineEdit 不收右鍵的按下，會傳到歌詞表、把焦點搶走；右鍵選單是另一個事件，照樣會來
            return True
        if obj is self.editor and t == QEvent.Type.KeyPress:
            if e.key() == Qt.Key.Key_Escape:
                self._close(False)
                return True
            # Enter 要在這裡吃掉（見模組說明）；輸入法組字中的 Enter 是輸入法事件，不是這裡的 KeyPress
            if e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
                self._close(True)
                return True
        if obj is self.table and t in (QEvent.Type.KeyPress, QEvent.Type.FocusOut):
            self._cancel_slow()
        if (
            obj is self._viewport
            and t == QEvent.Type.MouseMove
            and self._slow_at is not None
            and (e.position().toPoint() - self._slow_at[3]).manhattanLength() >= QApplication.startDragDistance()
        ):
            self._cancel_slow()
        return False
