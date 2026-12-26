"""範圍選取（studio-ui §1.9、§3.2 S3）與在錨點間自動均分（dialogs §8）、範圍的清除與合併。

影響預覽不真的叫出來：把 `Segmenting.run` 換掉。文字是合成的假名，不是歌詞。
"""

import pytest
from karastella_studio import segmenting
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_UNITS, RANGE_ROLE, UNITS_ROLE, unit_cells
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog
from test_transport import make_wav, needs_output

# 第一行：1.000 有、中間兩個沒有、2.000 有、行尾 2.500；第二行只有行頭
LYRICS = "[00:01.00]<00:01.00>あ<00:01.20>い<00:01.40>う<00:02.00>え<00:02.50>\n[00:03.00]お\n"


def open_window(qtbot, language, tmp_path, song=LYRICS):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(song, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def starts(win, k):
    s = win.document.session
    return [u[2] for u in s.rows(k, k + 1)[0][7]]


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


def clear_middle(win):
    """先清掉「い」「う」的時間（單站的清除），做出要補的空缺。"""
    for k in (1, 2):
        select(win, 0, k)
        win.commands.action("tag.clear").trigger()
    assert starts(win, 0) == [1000, None, None, 2000]


def test_shift_keys_mark_the_range_and_distribute_fills(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    clear_middle(win)
    select(win, 0, 0)
    qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    # 歌詞表標出範圍：第一行第 0～2 個單位
    idx = table.model().index(0, COL_UNITS)
    assert idx.data(RANGE_ROLE) == ((0, 2),)
    # D：範圍裡沒有已打的時間（第一個是錨點）→ 直接補
    qtbot.keyClick(table, Qt.Key.Key_D)
    assert not dialogs["seen"]
    assert starts(win, 0) == [1000, 1333, 1666, 2000]
    assert "在錨點間自動均分" in win.commands.action("edit.undo").text()
    # 不按 Shift 移動：範圍取消
    qtbot.keyClick(table, Qt.Key.Key_Left)
    assert table.model().index(0, COL_UNITS).data(RANGE_ROLE) is None


def test_distribute_asks_before_overwriting(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    clear_middle(win)
    # 整行（含「え」的 2.000）：範圍裡已有時間 → 先問
    select(win, 0, 0)
    for _ in range(3):
        qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    seen = {}

    def fill(d):
        seen["apply"] = d.apply_button.text()
        seen["default"] = d.findChild(type(d.apply_button), "distribute.fill").isDefault()
        return 2

    dialogs["answer"] = fill
    win.commands.action("tag.distribute").trigger()
    assert "會覆寫 1 個" in seen["apply"] and seen["default"]
    # 只補沒有時間的：「え」的 2.000 不動
    assert starts(win, 0) == [1000, 1333, 1666, 2000]
    win.commands.action("edit.undo").trigger()
    # 全部重新均分：後面的錨點是行尾 2.500
    dialogs["answer"] = lambda d: QDialog.DialogCode.Accepted
    select(win, 0, 0)
    for _ in range(3):
        qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    win.commands.action("tag.distribute").trigger()
    assert starts(win, 0) == [1000, 1375, 1750, 2125]
    # 取消：不改
    win.commands.action("edit.undo").trigger()
    dialogs["answer"] = lambda d: QDialog.DialogCode.Rejected
    select(win, 0, 0)
    for _ in range(3):
        qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    win.commands.action("tag.distribute").trigger()
    assert starts(win, 0) == [1000, None, None, 2000]


def test_shift_click_select_all_clear_and_merge(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    reg = win.commands
    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cells[1].center())
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier, cells[2].center())
    assert table.model().index(0, COL_UNITS).data(RANGE_ROLE) == ((1, 2),)
    # 右鍵在範圍裡：S3，不改選取
    names = [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in win.lyrics_menu(cells[2].center()).actions() if not a.isSeparator()]
    assert names[2:8] == ["tag.distribute", "tag.shift", "tag.scale", "tag.clear", "menu.tag.fill", "lyric.seg.merge"]
    assert table.model().index(0, COL_UNITS).data(RANGE_ROLE) == ((1, 2),)
    # M：範圍裡的單位合成一個（「う」的時間會丟 → 先給你看；照套用）
    dialogs["answer"] = lambda d: QDialog.DialogCode.Accepted
    qtbot.keyClick(table, Qt.Key.Key_M)
    s = win.document.session
    assert [u[1] for u in s.rows(0, 1)[0][7]] == ["あ", "いう", "え"]
    # Ctrl+A：這條軌全部；清除時間清整個範圍（連行頭、行尾）
    qtbot.keyClick(table, Qt.Key.Key_A, Qt.KeyboardModifier.ControlModifier)
    assert table.model().index(1, COL_UNITS).data(RANGE_ROLE) is not None
    reg.action("tag.clear").trigger()
    rows = s.rows(0, s.row_count())
    assert all(u[2] is None for r in rows for u in r[7]) and all(r[5] is None for r in rows)
    reg.action("edit.undo").trigger()
    assert s.rows(0, 1)[0][5] == 1000


@needs_output
def test_dragging_selects_within_the_track(qtbot, language, tmp_path):
    """按住滑鼠拖曳：從按下的那一站延伸到拖到的那一站；沒移動多少不算；放開就停。"""
    win = open_window(qtbot, language, tmp_path)
    t, vp = win.document.table, win.document.table.viewport()
    s = win.document.session

    def cell(row, k):
        idx = t.model().index(row, COL_UNITS)
        return unit_cells(t.visualRect(idx), t.fontMetrics(), idx.data(UNITS_ROLE))[k].center()

    a, b = cell(0, 0), cell(0, 1)
    qtbot.mousePress(vp, Qt.MouseButton.LeftButton, pos=a)
    qtbot.mouseMove(vp, a + (b - a) / 40)
    assert s.selection_range() is None, "只動一點點不算拖曳"
    # qtbot.mouseMove 不帶按著的鍵：直接送
    drag(vp, b)
    assert s.selection[:3] == (*s.rows(0, 1)[0][1:3], 1)
    assert s.selection_range() is not None
    # 拖到別的行：同一條軌才延伸
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    last = s.row_of(rows[-1][1], rows[-1][2])
    drag(vp, cell(last, 0))
    assert s.selection[1] == rows[-1][2]
    assert len(s.selection_range()[1]) == len(rows)
    qtbot.mouseRelease(vp, Qt.MouseButton.LeftButton, pos=cell(last, 0))
    before = s.selection
    qtbot.mouseMove(vp, b)
    assert s.selection == before, "放開之後不再選"


def drag(viewport, pos):
    from PySide6.QtCore import QEvent, QPointF, Qt
    from PySide6.QtGui import QMouseEvent
    from PySide6.QtWidgets import QApplication

    p = QPointF(pos)
    e = QMouseEvent(
        QEvent.Type.MouseMove, p, QPointF(viewport.mapToGlobal(pos)), Qt.MouseButton.NoButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier
    )
    QApplication.sendEvent(viewport, e)


def test_long_lines_scroll_sideways_and_follow_the_selection(qtbot, language, tmp_path):
    """一行很長：欄寬放得下整行、左右捲得到；選到後面的單位時自動捲過去，回到前面時捲回最左邊。"""
    song = "[00:01.00]" + "".join(f"<00:{1 + k // 10:02}.{k % 10}0>かな" for k in range(60)) + "\n[00:09.00]<00:09.00>み<00:09.50>じかい\n"
    win = open_window(qtbot, language, tmp_path, song)
    win.resize(900, 600)
    t, s = win.document.table, win.document.session
    bar = t.horizontalScrollBar()
    assert t.columnWidth(COL_UNITS) > t.viewport().width(), "放得下最長的一行"
    assert bar.maximum() > 0 and bar.value() == 0
    r = s.rows(0, 1)[0]

    def shown(k):
        idx = t.model().index(0, COL_UNITS)
        c = unit_cells(t.visualRect(idx), t.fontMetrics(), idx.data(UNITS_ROLE))[k]
        return c.left() >= 0 and c.right() <= t.viewport().width()

    assert not shown(50)
    win.editing.on_click(r[1], r[2], 50)
    assert shown(50) and bar.value() > 0
    win.editing.on_click(r[1], r[2], 0)
    assert shown(0) and bar.value() == 0
    # 點得到捲過去之後看到的單位
    win.editing.on_click(r[1], r[2], 40)
    idx = t.model().index(0, COL_UNITS)
    c = unit_cells(t.visualRect(idx), t.fontMetrics(), idx.data(UNITS_ROLE))[41]
    assert t.station_at(c.center())[2] == 41


def test_tap_mode_starts_from_the_range_and_blocks_extending(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    # 範圍：第二行（目前的站）往上延伸到第一行第 2 個單位 → 範圍的第一站在第一行
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_Up, Qt.KeyboardModifier.ShiftModifier)
    s = win.document.session
    first = s.rows(0, 1)[0][2]
    assert s.selection_range() is not None and s.selection[1] == first
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_Left, Qt.KeyboardModifier.ShiftModifier)
    assert s.selection_range() is not None
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    # 打點對象是行頭：游標在範圍第一站那一行的行頭，範圍收掉
    assert s.selection[1] == first and s.selection[2] == "head" and s.selection_range() is None
    assert not win.commands.action("tag.extend.right").isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert win.commands.action("tag.extend.right").isEnabled()
