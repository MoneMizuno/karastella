"""打到一半、離開那一格才算的字（原地改字、翻譯面板、屬性的時間）：存檔、匯出、關閉、✕、進打點模式、別處改了文件，
都不可以不聲不響地不見，也不可以寫「已儲存」而檔案裡沒有。文件是合成的。"""

import ctypes
import shutil
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import karastella
import pytest
from karastella_qt.workdir import Workdir
from karastella_studio import document, export, segmenting, textedit
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_UNITS
from PySide6.QtCore import QEvent, QObject, QPoint, Qt
from PySide6.QtGui import QFocusEvent
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QDialog, QLineEdit, QMenu
from shiboken6 import isValid
from test_transport import make_wav, needs_output

SAMPLE = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def main_text(session, row=0):
    r = [x for x in session.rows(0, session.row_count()) if x[0] == "main"][row]
    return "".join(u[1] for u in r[7])


def pair_text(session, row=0):
    track = next(tid for tid, role, _l in session.track_list() if role == "translation")
    return session.pair_rows(track)[row][4]


@pytest.fixture
def win(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    song = tmp_path / "song.lrc"
    shutil.copy(SAMPLE, song)
    karastella.Session.open(str(song), workdir=str(tmp_path)).save(str(tmp_path / "song.kstproj"), str(tmp_path))
    w = build_main_window()
    qtbot.addWidget(w)
    w.workdir = Workdir(tmp_path, "ok")
    w.resize(1300, 800)
    w.show()
    w.activateWindow()
    w.document.open_path(tmp_path / "song.kstproj")
    qtbot.waitUntil(lambda: not w.document.busy, timeout=10_000)
    w.commands.action("view.panel.translation").setChecked(True)
    w.translation_panel.dock.raise_()
    r = w.document.session.rows(0, 1)[0]
    w.editing.on_click(r[1], r[2], 0)
    return w


@pytest.fixture
def asked(monkeypatch):
    """「有未儲存的變更」問了幾次；回答由 `answer` 決定。"""
    state = {"n": 0, "answer": "cancel"}

    def ask(_w, _name):
        state["n"] += 1
        return state["answer"]

    monkeypatch.setattr(document, "ask_unsaved", ask)
    return state


def type_line(qtbot, w, text="XY"):
    """原地改字：開編輯框、在最後面打字，不按 Enter。"""
    w.textedit.open_editor()
    qtbot.waitUntil(w.textedit.editor.hasFocus, timeout=3000)
    QTest.keyClicks(w.textedit.editor, text)
    return main_text(w.document.session) + text


def type_cell(qtbot, w, text="XY"):
    """翻譯面板：第一列直接打字（蓋掉原本的），不按 Enter。"""
    p = w.translation_panel
    item = p.table.item(0, 2)
    p.table.setCurrentItem(item)
    p.table.setFocus()
    p.table.editItem(item)
    box, _item = p._typing()
    qtbot.waitUntil(box.hasFocus, timeout=3000)
    box.selectAll()
    QTest.keyClicks(box, text)
    return text


def type_time(qtbot, w, text="0:01.5"):
    """屬性的時間：打了不按 Enter。"""
    w.commands.action("view.panel.properties").setChecked(True)
    w.properties.dock.raise_()
    t = w.properties.time
    t.setFocus()
    qtbot.waitUntil(t.hasFocus, timeout=3000)
    t.selectAll()
    QTest.keyClicks(t, text)
    return 1500


def head_time(session):
    return session.rows(0, 1)[0][7][0][2]


PLACES = [
    pytest.param(type_line, main_text, id="line"),
    pytest.param(type_cell, pair_text, id="translation"),
    pytest.param(type_time, head_time, id="time"),
]


@pytest.mark.parametrize("typing, value", PLACES)
def test_saving_includes_what_you_are_typing(qtbot, win, tmp_path, typing, value):
    """寫「已儲存」的時候，正在打的字真的在檔案裡。"""
    want = typing(qtbot, win)
    assert value(win.document.session) != want
    assert win.document.save() and not win.document.session.dirty
    again = karastella.Session.open(str(tmp_path / "song.kstproj"), workdir=str(tmp_path))
    assert value(again) == want


@pytest.mark.parametrize("typing, value", PLACES)
def test_exporting_includes_what_you_are_typing(qtbot, win, monkeypatch, typing, value):
    want, seen = typing(qtbot, win), []
    monkeypatch.setattr(export, "ExportDialog", lambda w, d, *_a: SimpleNamespace(exec=lambda: seen.append(value(d.session))))
    export.export_dialog(win, win.document)
    assert seen == [want]


@pytest.mark.parametrize("typing, value", PLACES)
def test_closing_asks_when_you_are_typing(qtbot, win, asked, typing, value):
    """關閉（Ctrl+W）與視窗的 ✕：先套用，再問要不要儲存；取消就留在這裡，字還在。"""
    want = typing(qtbot, win)
    first = win.document.session
    win.document.close()
    assert asked["n"] == 1 and win.document.session is first and value(first) == want
    win.commands.action("edit.undo").trigger()
    assert not first.dirty
    want = typing(qtbot, win)
    assert not win.close()
    assert asked["n"] == 2 and win.isVisible() and value(first) == want


@needs_output
@pytest.mark.parametrize("mode", ["tag.tapMode", "tag.stakeMode"])
@pytest.mark.parametrize("typing, value", PLACES[:2])
def test_tap_mode_keeps_what_you_are_typing(qtbot, win, tmp_path, typing, value, mode):
    """進打點、打樁模式：先套用（翻譯面板在打點模式中不能編輯，之後才收就會被拒絕）。"""
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 3.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    want = typing(qtbot, win)
    win.commands.action(mode).trigger()
    assert win.commands.action(mode).isChecked() and value(win.document.session) == want
    win.commands.action(mode).trigger()


def test_undo_from_the_menu_keeps_the_cell_open(qtbot, win):
    """打到一半時別處改了文件（選單的「復原」不會讓那一格失去焦點）：重畫之後接著打，不蓋掉。"""
    win.editing.run(lambda s: s.set_time(1_111))
    type_cell(qtbot, win, "half")
    win.commands.action("edit.undo").trigger()
    box, item = win.translation_panel._typing()
    assert box.text() == "half" and item.row() == 0
    assert win.document.settle() and pair_text(win.document.session) == "half"


def test_cancelled_preview_stops_the_save(qtbot, win, monkeypatch):
    """套用要先看影響預覽時按了取消：那一次的存檔、關閉不做，文件沒有變。"""
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(lambda _d: QDialog.DialogCode.Rejected))
    monkeypatch.setattr(textedit.TextEditing, "commit", lambda *_a, **_k: None)
    type_line(qtbot, win)
    before = main_text(win.document.session)
    assert not win.document.save()
    assert main_text(win.document.session) == before and win.textedit.editor is None


def test_nothing_typed_changes_nothing(qtbot, win, asked):
    """開了編輯框沒打字：關閉時不問、也不多一步復原。"""
    win.textedit.open_editor()
    assert win.document.settle() and not win.document.session.dirty
    p = win.translation_panel
    p.table.setCurrentItem(p.table.item(0, 2))
    p.table.editItem(p.table.item(0, 2))
    assert win.document.settle() and not win.document.session.dirty
    first = win.document.session
    win.document.close()
    assert asked["n"] == 0 and win.document.session is not first


def test_escape_still_gives_up(qtbot, win):
    type_line(qtbot, win)
    before = main_text(win.document.session)
    QTest.keyClick(win.textedit.editor, Qt.Key.Key_Escape)
    assert win.textedit.editor is None and main_text(win.document.session) == before and not win.document.session.dirty


def test_switching_programs_keeps_the_box_open(qtbot, win):
    """改字中切到別的程式再回來：編輯框還在，退格刪的是字，不是單位的時間。"""
    want = type_line(qtbot, win)
    box, time = win.textedit.editor, head_time(win.document.session)
    QApplication.sendEvent(box, QFocusEvent(QFocusEvent.Type.FocusOut, Qt.FocusReason.ActiveWindowFocusReason))
    QApplication.processEvents()
    assert win.textedit.editor is box
    QTest.keyClick(box, Qt.Key.Key_Backspace)
    assert box.text() == want[:-1] and head_time(win.document.session) == time
    # 焦點去了別的元件：照舊套用
    QApplication.sendEvent(box, QFocusEvent(QFocusEvent.Type.FocusOut, Qt.FocusReason.MouseFocusReason))
    assert win.textedit.editor is None and main_text(win.document.session) == want[:-1]


def test_the_box_follows_its_line_when_you_scroll(qtbot, win, tmp_path):
    """改字中捲動：編輯框跟著那一行走，捲回來還在原處，打的字沒有動。"""
    song = tmp_path / "long.lrc"
    song.write_text("".join(f"[00:{i:02}.00]第{i}行\n" for i in range(60)), encoding="utf-8")
    win.document.open_path(song)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    r = win.document.session.rows(0, 1)[0]
    win.editing.on_click(r[1], r[2], 0)
    want = type_line(qtbot, win)
    box, bar = win.textedit.editor, win.document.table.verticalScrollBar()
    top = box.y()
    assert bar.maximum() > 3
    bar.setValue(3)
    assert win.textedit.editor is box and box.text() == want and box.y() < top
    bar.setValue(0)
    assert box.y() == top


def test_commands_on_the_same_line_are_not_overwritten(qtbot, win):
    """打字的期間同一行被別處改了（工具列、別的程式送來的）：不把舊的整行蓋回去，在狀態列說明。"""
    want = type_line(qtbot, win)
    box, s = win.textedit.editor, win.document.session
    rules, latin = win.segmenting.rules()
    got, changes = s.seg_apply("edit_text", text="海を見る人", rules=rules, latin_split=latin)
    assert got == "applied"
    win.editing._apply(changes)
    assert win.textedit.editor is box and box.text() == want
    QTest.keyClick(box, Qt.Key.Key_Return)
    assert main_text(s) == "海を見る人" and "輸入的文字未套用" in win.statusBar().currentMessage()
    # 還沒打字的框：別處改了就收掉，不留著舊的字
    win.textedit.open_editor()
    win.commands.action("edit.undo").trigger()
    assert win.textedit.editor is None and main_text(s) == "海を見る"


def test_the_menu_bar_applies_the_text_first(qtbot, win):
    """點選單列：先套用、收框，指令看到的是剛打的字；編輯框自己的右鍵選單不收。"""
    want = type_line(qtbot, win)
    box = win.textedit.editor
    # 右鍵的按下不會傳到歌詞表（那裡會搶走焦點）
    QTest.mousePress(box, Qt.MouseButton.RightButton)
    assert win.textedit.editor is box and box.hasFocus()
    menu = QMenu(box)
    menu.addAction("x")
    menu.popup(box.mapToGlobal(QPoint(2, 2)))
    QApplication.processEvents()
    assert win.textedit.editor is box
    menu.close()
    QApplication.sendEvent(box, QFocusEvent(QFocusEvent.Type.FocusOut, Qt.FocusReason.MenuBarFocusReason))
    assert win.textedit.editor is None and main_text(win.document.session) == want


def test_a_time_that_cannot_be_read_stops_the_save_once(qtbot, win):
    """屬性的時間打了看不懂的字就存檔：先說明、不存（不然說明馬上被「已儲存」蓋掉）；再存一次就存。"""
    type_time(qtbot, win, "12x")
    time = head_time(win.document.session)
    assert not win.document.save()
    assert "不是有效的時間：12x" in win.statusBar().currentMessage()
    assert win.document.save() and head_time(win.document.session) == time


@pytest.mark.parametrize("cid", ["lyric.deleteLine", "lyric.reading.twoLine"])
def test_a_dialog_from_the_menu_sees_what_you_typed(qtbot, win, monkeypatch, cid):
    """改字中從選單開對話框：真的彈出選單，字先套用，對話框拿到的是新的。"""
    from karastella_studio import readings

    want, seen = type_line(qtbot, win), []

    def run(dlg):
        seen.append([main_text(win.document.session), [e.text() for e in dlg.findChildren(QLineEdit)]])
        return QDialog.DialogCode.Accepted if cid == "lyric.deleteLine" else QDialog.DialogCode.Rejected

    for owner in (readings.Readings, segmenting.Segmenting):
        monkeypatch.setattr(owner, "run", staticmethod(run))
    menu = win.menuBar().actions()[1].menu()
    menu.popup(win.mapToGlobal(QPoint(40, 40)))
    qtbot.waitUntil(lambda: win.textedit.editor is None, timeout=3000)
    menu.close()
    count = win.document.session.row_count()
    win.commands.action(cid).trigger()
    if cid == "lyric.deleteLine":
        assert win.document.session.row_count() < count and want not in main_text(win.document.session)
    else:
        assert seen[0][0] == want and want in seen[0][1]


def test_the_same_time_written_differently_is_not_a_change(qtbot, win):
    """同一個時間換個寫法打（1.5 與 00:01.500）：存檔照存，不說「沒有變更」。"""
    win.editing.run(lambda s: s.set_time(1_500))
    for text in ("0:01.5", "1.5"):
        type_time(qtbot, win, text)
        win.statusBar().clearMessage()
        assert win.document.settle() and "時間沒有變更" not in win.statusBar().currentMessage()
        assert win.properties.time.text() == "00:01.500"


def test_undoing_the_row_you_type_in_keeps_the_text(qtbot, win):
    """在翻譯面板打字時，選單的「復原」剛好拿掉那一行：打的字留在同一行主歌詞旁的空格。"""
    s = win.document.session
    p = win.translation_panel
    track = p.track()
    row = next(i for i, r in enumerate(s.pair_rows(track)) if r[3] is None)
    p.table.item(row, 2).setText("new")
    assert s.pair_rows(track)[row][4] == "new"
    item = p.table.item(row, 2)
    p.table.setCurrentItem(item)
    p.table.editItem(item)
    p._typing()[0].setText("half")
    win.commands.action("edit.undo").trigger()
    box, at = p._typing()
    assert box.text() == "half" and at.row() == row and s.pair_rows(track)[row][3] is None
    assert win.document.settle() and s.pair_rows(track)[row][4] == "half"


def test_typing_in_a_panel_while_a_file_loads_is_asked_about(qtbot, win, monkeypatch):
    """背景讀檔的期間在文字面板打的字，換上新文件之前也要問。"""
    asked = []
    monkeypatch.setattr(document, "ask_unapplied", lambda _w, panel: asked.append(panel) or False)
    before = win.document._mark()
    assert win.document._still_leaving(before) and asked == []
    win.textpanel.editor.setPlainText("たちつ")
    assert not win.document._still_leaving(before) and asked == [win.textpanel.dock.windowTitle()]


@pytest.mark.parametrize("row", [0, -1])
def test_settling_a_translation_keeps_the_selection(qtbot, win, row):
    """選著某一行主歌詞、在翻譯面板打別行的翻譯：先收尾時選取留在原來那一行（接著的刪除行、打點才不會作用到翻譯）。"""
    s = win.document.session
    p = win.translation_panel
    mains = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    win.editing.on_click(mains[1][1], mains[1][2], 0)
    before = s.selection
    item = p.table.item(row % p.table.rowCount(), 2)
    p.table.setCurrentItem(item)
    p.table.editItem(item)
    p._typing()[0].setText("half")
    assert win.document.settle() and s.selection == before
    assert "half" in [r[4] for r in s.pair_rows(p.track())]


# ---------------------------------------------------------------- 輸入法組字中（Windows 的系統介面，不是模擬的事件）


def compose(box, text="かな"):
    """讓系統的輸入法在這個輸入框組字（還沒確定）。"""
    imm = ctypes.WinDLL("imm32")
    imm.ImmGetContext.restype = ctypes.c_void_p
    imm.ImmGetContext.argtypes = [ctypes.c_void_p]
    imm.ImmReleaseContext.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    imm.ImmSetOpenStatus.argtypes = [ctypes.c_void_p, ctypes.c_int]
    imm.ImmSetCompositionStringW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_wchar_p, ctypes.c_uint, ctypes.c_void_p, ctypes.c_uint]
    seen = []

    class Watch(QObject):
        def eventFilter(self, _obj, e):
            if e.type() == QEvent.Type.InputMethod:
                seen.append(e.preeditString())
            return False

    watch = Watch()
    box.installEventFilter(watch)
    hwnd = int(box.window().winId())
    h = imm.ImmGetContext(hwnd)
    if not h:
        pytest.skip("這個桌面沒有輸入法")
    imm.ImmSetOpenStatus(h, 1)
    imm.ImmSetCompositionStringW(h, 9, text, len(text.encode("utf-16-le")), None, 0)
    imm.ImmReleaseContext(hwnd, h)
    for _ in range(50):
        QApplication.processEvents()
        if text in seen:
            break
        time.sleep(0.02)
    if isValid(box):
        box.removeEventFilter(watch)
    if text not in seen:
        pytest.skip("系統的輸入法沒有開始組字")


composing = pytest.mark.skipif(sys.platform != "win32", reason="用 Windows 的輸入法介面")


@composing
@pytest.mark.parametrize("how", ["settle", "elsewhere", "menu"])
@pytest.mark.parametrize("typing, value", PLACES[:2])
def test_composing_text_is_not_lost(qtbot, win, typing, value, how):
    """組字到一半（還沒確定）就存檔、點別的地方、開選單：那幾個字也進文件，只有一次。"""
    before = main_text(win.document.session) if value is main_text else ""
    typing(qtbot, win, "ab")
    box = win.textedit.editor if value is main_text else win.translation_panel._typing()[0]
    compose(box)
    if how == "settle":
        assert win.document.settle()
    elif how == "elsewhere":
        win.textpanel.editor.setFocus() if win.textpanel.dock.isVisible() else win.document.table.setFocus()
    else:
        menu = win.menuBar().actions()[1].menu()
        menu.popup(win.mapToGlobal(QPoint(40, 40)))
        QApplication.processEvents()
        menu.close()
        assert win.document.settle()
    assert value(win.document.session) == before + "abかな"


@composing
@pytest.mark.parametrize("which", ["text", "reading"])
def test_composing_in_a_panel_is_asked_about(qtbot, win, monkeypatch, which):
    """文字、讀音面板組字到一半就關閉：也算還沒套用的字。"""
    asked = []
    monkeypatch.setattr(document, "ask_unapplied", lambda _w, panel: asked.append(panel) or False)
    panel, box = (win.textpanel, win.textpanel.editor) if which == "text" else (win.reading_panel, win.reading_panel.kana)
    win.commands.action(f"view.panel.{which}").setChecked(True)
    panel.dock.raise_()
    # 面板剛打開時會重排一次：等它排好再放焦點
    qtbot.wait(200)
    box.setFocus()
    qtbot.waitUntil(box.hasFocus, timeout=3000)
    compose(box)
    first = win.document.session
    win.document.close()
    assert asked == [panel.dock.windowTitle()] and win.document.session is first
    assert "かな" in (box.toPlainText() if which == "text" else box.text())


@composing
def test_clicking_in_the_same_box_keeps_the_text_in_place(qtbot, win):
    """組字中在同一個框裡點別的位置：組字中的字留在原來的位置，不會跟著游標跑。"""
    want = type_line(qtbot, win, "ab")
    box = win.textedit.editor
    compose(box)
    QTest.mouseClick(box, Qt.MouseButton.LeftButton, pos=QPoint(6, box.height() // 2))
    assert win.textedit.editor is box and box.text() == want + "かな"
    assert win.document.settle() and main_text(win.document.session) == want + "かな"


@composing
def test_composing_text_enters_once_when_checks_move_the_focus(qtbot, win):
    """交字時的檢查停用了按鈕、焦點又移一次：同一段字只進去一次。"""
    kana = win.reading_panel.kana
    win.commands.action("view.panel.reading").setChecked(True)
    win.reading_panel.dock.raise_()
    qtbot.wait(200)
    kana.setFocus()
    kana.clear()
    qtbot.waitUntil(kana.hasFocus, timeout=3000)
    kana.textChanged.connect(lambda _t: win.document.table.setFocus())
    compose(kana, "そら")
    win.textpanel.editor.setFocus() if win.textpanel.dock.isVisible() else win.document.table.setFocus()
    QApplication.processEvents()
    assert kana.text() == "そら"


@pytest.mark.parametrize("typing, value", PLACES)
def test_clicking_another_line_while_typing_selects_that_line(qtbot, win, monkeypatch, typing, value):
    """打到一半點歌詞表的另一行：字照規則處理，選到的是點的那一行——接著「刪除行」刪的是它，不是剛改的那行。"""
    s, table = win.document.session, win.document.table
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(lambda _d: QDialog.DialogCode.Accepted))
    first = s.rows(0, 1)[0][1:3]
    typing(qtbot, win)
    row = next(i for i in range(s.row_count() - 1, 0, -1) if s.rows(i, i + 1)[0][0] == "main")
    r = s.rows(row, row + 1)[0]
    table.scrollTo(table.model().index(row, 0))
    rect = table.visualRect(table.model().index(row, COL_UNITS))
    QTest.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(rect.left() + 40, rect.center().y()))
    assert s.selection[:2] == (r[1], r[2]) and win.textedit.editor is None
    win.commands.action("lyric.deleteLine").trigger()
    assert s.row_of(r[1], r[2]) is None and s.row_of(*first) == 0
