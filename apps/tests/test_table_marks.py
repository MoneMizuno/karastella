"""歌詞表上的標示與捲動：即時驗證的問題（studio-ui §1.2）、打點時的預告與覆寫（tap-flow §2.1、§7）、擱置的提示、拖曳選取
（studio-ui §1.9）、長行左右捲（studio-ergonomics §4）、傳輸列上的打點開關與對象（studio-ui §1.5）。歌詞是合成的假名。"""

import gc

import pytest
from karastella_studio import shortcuts
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_NUMBER, COL_UNITS, PROBLEM_ROLE, TAP_FACE_ROLE, UNITS_ROLE, unit_cells
from karastella_studio.tapping import STANDBY, SUSPENDED
from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
from PySide6.QtGui import QMouseEvent, QWheelEvent
from PySide6.QtWidgets import QApplication, QDialog, QLineEdit
from test_transport import make_wav, needs_output

# 第一行第二個單位比第一個早；第二行正常；第三行很長
LYRICS = (
    "[00:01.00]<00:01.00>あ<00:00.50>い<00:02.00>\n"
    "[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"
    "[00:05.00]" + "".join(f"<00:{5 + k * 0.1:05.2f}>な" for k in range(80)) + "<00:14.00>\n"
)


@pytest.fixture(autouse=True)
def gc_back():
    yield
    gc.unfreeze()
    gc.enable()


def open_window(qtbot, language, tmp_path, text=LYRICS, audio=False):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1200, 760)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(text, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    if audio:
        win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
        qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def cell(table, row, unit):
    """第 `row` 列第 `unit` 個單位的格子（viewport 座標）。"""
    idx = table.model_.index(row, COL_UNITS)
    return unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))[unit]


def mouse(table, kind, pos, buttons=Qt.MouseButton.LeftButton):
    button = Qt.MouseButton.NoButton if kind == QEvent.Type.MouseMove else Qt.MouseButton.LeftButton
    p = QPointF(pos)
    QApplication.sendEvent(
        table.viewport(), QMouseEvent(kind, p, QPointF(table.viewport().mapToGlobal(pos)), button, buttons, Qt.KeyboardModifier.NoModifier)
    )


def test_live_problems_are_marked_on_the_unit(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    m = win.document.table.model_
    qtbot.waitUntil(lambda: bool(m.index(0, COL_UNITS).data(PROBLEM_ROLE)), timeout=5000)
    assert m.index(0, COL_UNITS).data(PROBLEM_ROLE) == {1: "warning"}
    tip = m.index(0, COL_NUMBER).data(Qt.ItemDataRole.ToolTipRole)
    assert "第 2 個" in tip and m.index(0, COL_NUMBER).data(Qt.ItemDataRole.DecorationRole) is not None
    assert not m.index(1, COL_UNITS).data(PROBLEM_ROLE)
    # 面板把警告篩掉：表上也不標；勾回來又標出
    show = win.commands.action("tools.validate.filter.warning")
    show.trigger()
    assert not m.index(0, COL_UNITS).data(PROBLEM_ROLE)
    show.trigger()
    assert m.index(0, COL_UNITS).data(PROBLEM_ROLE) == {1: "warning"}
    # 改好：不標了
    row = win.document.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 1)
    win.editing._run(lambda s: s.set_time(1500))
    qtbot.waitUntil(lambda: not m.index(0, COL_UNITS).data(PROBLEM_ROLE), timeout=5000)


def test_dragging_selects_from_the_pressed_unit(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table, s = win.document.table, win.document.session
    start, mid, end = cell(table, 0, 1).center(), cell(table, 1, 0).center(), cell(table, 1, 1).center()
    mouse(table, QEvent.Type.MouseButtonPress, start)
    # 動一點點不算拖曳
    mouse(table, QEvent.Type.MouseMove, start + QPoint(1, 0))
    assert s.selection_range() is None
    mouse(table, QEvent.Type.MouseMove, mid)
    mouse(table, QEvent.Type.MouseMove, end)
    mouse(table, QEvent.Type.MouseButtonRelease, end, Qt.MouseButton.NoButton)
    assert s.selection_range() is not None
    assert s.row_of(*s.selection[:2]) == 1 and s.selection[2] == 1
    # 放開之後移動不再改選取
    mouse(table, QEvent.Type.MouseMove, start, Qt.MouseButton.NoButton)
    assert s.row_of(*s.selection[:2]) == 1


def test_a_long_line_scrolls_and_the_selection_stays_visible(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table, s = win.document.table, win.document.session
    bar = table.horizontalScrollBar()
    # 表格排版完才有捲動範圍
    qtbot.waitUntil(lambda: bar.maximum() > 0, timeout=3000)
    assert bar.value() == 0
    row = s.rows(2, 3)[0]
    win.editing.on_click(row[1], row[2], 79)
    r = cell(table, 2, 79)
    assert bar.value() > 0 and r.left() >= 0 and r.right() <= table.viewport().width()
    # 選回短的那一行：回到最左邊
    row = s.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 0)
    assert bar.value() == 0
    # Shift＋滾輪＝左右捲
    pos = QPointF(table.viewport().rect().center())
    e = QWheelEvent(
        pos, QPointF(table.viewport().mapToGlobal(pos.toPoint())), QPoint(), QPoint(0, -120), Qt.MouseButton.NoButton,
        Qt.KeyboardModifier.ShiftModifier, Qt.ScrollPhase.NoScrollPhase, False,
    )
    table.wheelEvent(e)
    assert bar.value() > 0


@needs_output
def test_tap_marks_next_station_overwrite_and_suspension(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=True)
    table, tap = win.document.table, win.tapping
    m = table.model_
    box, reg = tap.target_box, win.commands
    # 傳輸列：開關與對象；沒開時不能選對象
    assert reg.action("tag.tapMode") in win.transport.toolbar.actions() and not box.isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == STANDBY and box.isEnabled() and box.count() == 5
    tap.set_target("word")
    assert box.currentData() == "word"
    row = win.document.session.rows(1, 2)[0]
    win.editing.on_click(row[1], row[2], 0)
    face = m.index(1, COL_UNITS).data(TAP_FACE_ROLE)
    # 這一站有時間：原時間加刪除線；下一站淡色
    assert face["strike"] == 0 and face["pale"] == {1}
    # 從清單選對象：換了，焦點回到歌詞表
    box.setCurrentIndex(0)
    box.activated.emit(0)
    assert tap.target == "line" and table.hasFocus()
    # 焦點離開：表的上緣寫明擱置；回來就收起
    edit = QLineEdit(win)
    edit.show()
    edit.setFocus()
    qtbot.waitUntil(lambda: tap.state == SUSPENDED, timeout=3000)
    assert table.notice.isVisible() and "擱置" in table.notice.text()
    table.setFocus()
    qtbot.waitUntil(lambda: tap.state == STANDBY, timeout=3000)
    assert not table.notice.isVisible()
    # 離開：標示都拿掉
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert not m.index(1, COL_UNITS).data(TAP_FACE_ROLE) and not box.isEnabled()


@needs_output
def test_a_stamp_before_the_previous_one_is_marked_at_once(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=True)
    table, tap, t = win.document.table, win.tapping, win.transport
    m = table.model_
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    tap.set_target("word")
    t.seek(1000)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1000) < 1, timeout=3000)
    row = win.document.session.rows(1, 2)[0]
    win.editing.on_click(row[1], row[2], 1)
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert m.index(1, COL_UNITS).data(PROBLEM_ROLE) == {1: "warning"}
    # 重蓋成正常的：拿掉
    t.seek(3700)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3700) < 1, timeout=3000)
    win.editing.on_click(row[1], row[2], 1)
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert not m.index(1, COL_UNITS).data(PROBLEM_ROLE)


def test_tips_follow_changed_shortcuts(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    tip = lambda cid: reg.action(cid).toolTip()  # noqa: E731
    # 按鍵寫這台電腦看得懂的名字（介面語言是中文時 Space 寫「空白鍵」）
    assert "Shift+空白鍵" in tip("play.stop") and "Ctrl+T" in tip("tag.tapMode")

    def change(d):
        d.assign["play.stop"] = ["Ctrl+Alt+S"]
        d.assign["tag.tapMode"] = ["Ctrl+Alt+T"]
        d.problems = {}
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(shortcuts.Shortcuts, "run", staticmethod(change))
    win.shortcuts.open()
    assert "Ctrl+Alt+S" in tip("play.stop") and "Ctrl+Alt+T" in tip("tag.tapMode")
