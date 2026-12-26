"""原地改字（studio-ui §1.8；design/tap-flow §6.1；暫定 PV-5～PV-7、PV-13）。

影響預覽不真的叫出來：把 `Segmenting.run` 換掉。文字是合成的假名，不是歌詞。
"""

import pytest
from karastella_studio import segmenting
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, unit_cells
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QDialog
from test_transport import make_wav, needs_output

LYRICS = "[00:01.00]<00:01.00>か<00:01.20>き<00:01.50>\n[00:03.00]たい\n"


def open_window(qtbot, language, tmp_path, audio=False):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    if audio:
        win.transport.set_volume(0)
        win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
        qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def units(win, k):
    s = win.document.session
    return [(u[1], u[2]) for u in s.rows(k, k + 1)[0][7]]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def dialogs(monkeypatch):
    state = {"seen": [], "answer": lambda d: QDialog.DialogCode.Rejected}

    def run(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(run))
    return state


def test_comma_and_period_type_into_the_editor(qtbot, language, tmp_path):
    """播放頭改用逗號、句點之後（PV-134），原地改字時打逗號、句點照樣進編輯框，不會變成倒退、前進。"""
    win = open_window(qtbot, language, tmp_path)
    table, te = win.document.table, win.textedit
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_F2)
    ed = te.editor
    qtbot.waitUntil(ed.hasFocus, timeout=3000)
    qtbot.keyClicks(ed, ",.")
    assert ed.text().endswith(",.")
    qtbot.keyClick(ed, Qt.Key.Key_Escape)


def test_f2_opens_the_editor_and_enter_commits_once(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table, te = win.document.table, win.textedit
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_F2)
    ed = te.editor
    assert ed is not None and ed.text() == "たい" and ed.cursorPosition() == 2
    qtbot.waitUntil(ed.hasFocus, timeout=3000)
    # 編輯框的輸入法可用；歌詞表的關著（studio-ui §1.8）
    assert ed.testAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled)
    assert not table.inputMethodQuery(Qt.InputMethodQuery.ImEnabled)
    ed.insert("よ")
    qtbot.keyClick(ed, Qt.Key.Key_Return)
    # Enter 套用並關閉，不會再開一個（SP6 的錯）
    assert te.editor is None
    qtbot.wait(50)
    assert te.editor is None and table.hasFocus()
    # 手動併好的「たい」不動，新的字照規則一格
    assert [u[0] for u in units(win, 1)] == ["たい", "よ"]
    assert "編輯此行文字" in win.commands.action("edit.undo").text()
    # Enter 也能開；Esc 放棄
    qtbot.keyClick(table, Qt.Key.Key_Return)
    ed = te.editor
    assert ed is not None
    ed.setText("ぜんぶちがう")
    qtbot.keyClick(ed, Qt.Key.Key_Escape)
    assert te.editor is None and [u[0] for u in units(win, 1)] == ["たい", "よ"]
    win.commands.action("edit.undo").trigger()
    assert [u[0] for u in units(win, 1)] == ["たい"]


def test_replacing_a_start_character_asks_to_keep_the_time(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    te = win.textedit
    select(win, 0, 1)
    seen = {}

    def look(d):
        # 換掉「き」的起點字：一列「要你選」，預設勾著「保留這個時間」
        rows = [d.tree.topLevelItem(i) for i in range(d.tree.topLevelItemCount())]
        checkable = [r for r in rows if r.flags() & Qt.ItemFlag.ItemIsUserCheckable]
        assert len(checkable) == 1 and checkable[0].checkState(6) == Qt.CheckState.Checked
        seen["default"] = d.apply_button.text()
        # Space 取消勾選：當場重算，會丟 1 個時間
        d.tree.setCurrentItem(checkable[0])
        d.tree.setFocus()
        qtbot.keyClick(d.tree, Qt.Key.Key_Space)
        qtbot.waitUntil(lambda: "將捨棄" in d.apply_button.text(), timeout=2000)
        seen["unticked"] = d.apply_button.text()
        # 重算後清單換新了：取消的那一列還是取消，再按 Space 勾回去
        items = [d.tree.topLevelItem(i) for i in range(d.tree.topLevelItemCount())]
        item = next(i for i in items if i.flags() & Qt.ItemFlag.ItemIsUserCheckable)
        assert item.checkState(6) == Qt.CheckState.Unchecked
        d.tree.setCurrentItem(item)
        qtbot.keyClick(d.tree, Qt.Key.Key_Space)
        qtbot.waitUntil(lambda: "將捨棄" not in d.apply_button.text(), timeout=2000)
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = look
    te.open_editor()
    te.editor.setText("かぎ")
    qtbot.keyClick(te.editor, Qt.Key.Key_Return)
    assert "改 " in seen["default"] and "將捨棄 1 個時間" in seen["unticked"]
    # 照預設（保留）套用：「ぎ」帶著原本的 1.200
    assert units(win, 0) == [("か", 1000), ("ぎ", 1200)]
    # 取消勾選後套用：時間丟
    def untick(d):
        d.tree.setCurrentItem(d.tree.topLevelItem(d.tree.topLevelItemCount() - 1))
        d.toggle_current()
        qtbot.waitUntil(lambda: "將捨棄" in d.apply_button.text(), timeout=2000)
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = untick
    te.open_editor()
    te.editor.setText("かぐ")
    qtbot.keyClick(te.editor, Qt.Key.Key_Return)
    assert units(win, 0) == [("か", 1000), ("ぐ", None)]


def test_slow_click_opens_the_editor_at_the_clicked_character(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table, te = win.document.table, win.textedit
    idx = table.model().index(1, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    cell = cells[0]
    # 第一下：選到那一格（還沒選取時不開）
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cell.center())
    qtbot.wait(QApplication.styleHints().mouseDoubleClickInterval() + 150)
    assert te.editor is None
    # 再點一下、停一下：開編輯框；點在「たい」右半邊 → 游標在「い」前面或後面（不全選）
    right = cell.center()
    right.setX(cell.center().x() + 2)
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=right)
    qtbot.waitUntil(lambda: te.editor is not None, timeout=2000)
    assert te.editor.cursorPosition() in (1, 2) and not te.editor.hasSelectedText()
    qtbot.keyClick(te.editor, Qt.Key.Key_Escape)
    # 等待中按鍵：取消
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cell.center())
    qtbot.keyClick(table, Qt.Key.Key_Shift)
    qtbot.wait(QApplication.styleHints().mouseDoubleClickInterval() + 150)
    assert te.editor is None
    # 連按兩下：不開編輯框
    qtbot.mouseDClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cell.center())
    qtbot.wait(QApplication.styleHints().mouseDoubleClickInterval() + 150)
    assert te.editor is None


@needs_output
def test_double_click_in_tap_mode_seeks_and_keeps_the_cursor(qtbot, language, tmp_path):
    """打點模式中連按兩下前面的字：播放頭跳過去（往回聽幾個字），打點游標留在原本要打的那一站、不蓋章。"""
    from PySide6.QtWidgets import QApplication

    win = open_window(qtbot, language, tmp_path, audio=True)
    table, t = win.document.table, win.transport
    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.active
    # 打點對象切到 2「逐字」，游標先放在第 1 個字
    qtbot.keyClick(table, Qt.Key.Key_2)
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cells[0].center())
    qtbot.wait(QApplication.styleHints().mouseDoubleClickInterval() + 100)
    s = win.document.session
    here = tuple(s.selection[:3])
    assert here[2] == 0, here
    before = repr(table.model().index(0, COL_UNITS).data(UNITS_ROLE))
    # 連按兩下「き」：播放頭到 1.200，游標回到第 1 個字，沒有蓋章
    qtbot.mouseDClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cells[1].center())
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1200) < 1, timeout=3000)
    assert tuple(s.selection[:3]) == here
    assert repr(table.model().index(0, COL_UNITS).data(UNITS_ROLE)) == before, "沒有蓋章"
    qtbot.keyClick(table, Qt.Key.Key_Escape)


def test_double_click_seeks_and_tap_mode_blocks_editing(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=True)
    table, te, t = win.document.table, win.textedit, win.transport
    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    # 連按兩下「き」：播放頭跳到 1.200
    qtbot.mouseDClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cells[1].center())
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1200) < 1, timeout=3000)
    assert te.editor is None
    # 打點模式中：F2、Enter 不開編輯框
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.active and not win.commands.action("lyric.editLine").isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_F2)
    qtbot.keyClick(table, Qt.Key.Key_Return)
    assert te.editor is None
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert win.commands.action("lyric.editLine").isEnabled()
