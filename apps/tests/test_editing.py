"""選取、時間的動作、復原與重做（tap-flow §2.3；studio-ui §4.1）。"""

from pathlib import Path

import karastella
import pytest
from karastella_qt.texts import parse_time
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, unit_cells

ROOT = Path(__file__).resolve().parents[2]
SAMPLE = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"
# 逐字都有時間的合成樣本（假名，不是歌詞）
WORDS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>う\n[00:03.00]<00:03.00>え<00:03.40>お\n"


@pytest.fixture
def words_file(tmp_path):
    f = tmp_path / "words.lrc"
    f.write_text(WORDS, encoding="utf-8")
    return f


@pytest.mark.parametrize(
    "text, ms",
    [
        ("01:23.456", 83_456),
        ("1:02.5", 62_500),
        ("12.3", 12_300),
        ("1:00:00.001", 3_600_001),
        ("−00:01.000", -1000),
        ("01：02．030", 62_030),
        ("1:60.0", None),
        ("abc", None),
        ("1:02.3456", None),
        ("", None),
    ],
)
def test_parse_time(text, ms):
    assert parse_time(text) == ms


def test_session_time_actions():
    s = karastella.Session.open(str(SAMPLE))
    with pytest.raises(karastella.EditRefused) as e:
        s.nudge(10)
    assert e.value.args[0] == "no_selection"
    cs = s.move_selection("down")
    track, line, station = cs["selection"]
    assert station == 0 and not cs["dirty"]
    head = s.rows(0, 1)[0][5]
    # 這個單位還沒有時間（只有行頭有）：不能微調
    with pytest.raises(karastella.EditRefused) as e:
        s.nudge(10)
    assert e.value.args[0] == "no_time"
    s.select(track, line, "head")
    cs = s.nudge(10)
    assert cs["dirty"] and cs["lines"] == [line] and cs["undo"][0] == "nudge"
    # 行頭有時間、第一個單位沒有：一起動（tap-flow §2.3）
    row = s.rows(0, 1)[0]
    assert row[7][0][2] == head + 10 and row[5] == head + 10
    s.select(track, line, "end")
    cs = s.set_time(5_000)
    assert s.rows(0, 1)[0][10] == 5_000
    with pytest.raises(karastella.EditRefused) as e:
        s.set_time(5_000)
    assert e.value.args[0] == "unchanged"
    with pytest.raises(karastella.EditRefused) as e:
        s.set_time(-5)
    assert e.value.args[0] == "negative_after_offset"
    s.clear_time()
    assert s.rows(0, 1)[0][10] is None
    # 復原三步回到讀入時
    for _ in range(3):
        cs = s.undo()
    assert not cs["dirty"] and cs["undo"] is None and s.undo() is None
    assert s.rows(0, 1)[0][5] == head
    assert s.redo()["dirty"]


def open_in(qtbot, language, path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1200, 700)
    win.show()
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def click_unit(qtbot, table, row, unit):
    from PySide6.QtCore import QPoint, Qt

    idx = table.model().index(row, COL_UNITS)
    rect = table.visualRect(idx)
    cells = unit_cells(rect, table.fontMetrics(), idx.data(UNITS_ROLE))
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(cells[unit].center()))


def test_set_time_dialog_tells_what_else_changes(qtbot, language, words_file, monkeypatch):
    """設定時間：打字時當場寫行頭（第一個單位）一起改、比前一個早；看不懂的時間不能按確定，打的字留著。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    win.document.open_path(words_file)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    row = s.rows(0, 1)[0]
    seen = []

    def typed(*steps):
        def run(d):
            for text in steps:
                d.edit.setText(text)
                seen.append((d.ok.isEnabled(), d.hint.text()))
            assert d.edit.text() == steps[-1]
            return d.DialogCode.Rejected

        return run

    win.editing.on_click(row[1], row[2], "head")
    monkeypatch.setattr(type(win.editing), "run_dialog", staticmethod(typed("00:00.900", "看不懂")))
    win.commands.action("tag.setTime").trigger()
    assert seen[0][0] and "第一個單位" in seen[0][1]
    assert not seen[1][0] and "不是有效的時間" in seen[1][1]
    win.editing.on_click(row[1], row[2], 1)
    monkeypatch.setattr(type(win.editing), "run_dialog", staticmethod(typed("00:00.500", "00:01.600")))
    win.commands.action("tag.setTime").trigger()
    assert seen[2][0] and "⚠" in seen[2][1] and seen[3] == (True, "")
    # 取消：沒有改
    assert [u[2] for u in s.rows(0, 1)[0][7]] == [1000, 1500, 2000]


def test_set_time_goes_to_the_station_the_dialog_was_opened_for(qtbot, language, words_file, monkeypatch):
    """設定時間的對話框開著時選取自己移走（打點模式中循環目前行繞回）：提示與寫入都還是打開時選的那一站。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    win.document.open_path(words_file)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    row = s.rows(0, 1)[0]

    hints = []

    def run(d):
        s.select(row[1], row[2], 0)
        # 提示也照第二個單位算：900 毫秒比第一個單位早
        d.edit.setText("00:00.900")
        hints.append(d.hint.text())
        d.edit.setText("00:01.600")
        return d.DialogCode.Accepted

    win.editing.on_click(row[1], row[2], 1)
    monkeypatch.setattr(type(win.editing), "run_dialog", staticmethod(run))
    win.commands.action("tag.setTime").trigger()
    assert "⚠" in hints[0]
    assert [u[2] for u in s.rows(0, 1)[0][7]] == [1000, 1600, 2000]
    assert s.selection[:3] == (row[1], row[2], 1)


def test_click_nudge_undo_in_studio(qtbot, language, words_file):
    win = open_in(qtbot, language, words_file)
    doc, reg = win.document, win.commands
    table = doc.table
    click_unit(qtbot, table, 0, 1)
    sel = doc.session.selection
    assert sel is not None and sel[2] == 1
    before = doc.session.rows(0, 1)[0][7][1][2]
    reg.action("tag.nudge.plus10").trigger()
    assert table.model().index(0, COL_UNITS).data(UNITS_ROLE)[1][2] == before + 10
    assert "●" in win.windowTitle()
    undo = reg.action("edit.undo")
    assert undo.isEnabled() and "微調" in undo.text() and "+10 ms" in undo.text()
    undo.trigger()
    assert table.model().index(0, COL_UNITS).data(UNITS_ROLE)[1][2] == before
    assert "●" not in win.windowTitle() and not undo.isEnabled()
    assert reg.action("edit.redo").isEnabled()


def test_arrows_only_on_the_command_surface(qtbot, language, words_file):
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QLineEdit

    win = open_in(qtbot, language, words_file)
    table = win.document.table
    click_unit(qtbot, table, 0, 0)
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Right)
    assert win.document.session.selection[2] == 1
    # 文字輸入框有焦點時，方向鍵是它自己的（不移動選取）
    edit = QLineEdit(win)
    edit.setText("abc")
    edit.show()
    edit.setFocus()
    qtbot.waitUntil(edit.hasFocus, timeout=3000)
    qtbot.keyClick(edit, Qt.Key.Key_Left)
    assert win.document.session.selection[2] == 1
    assert edit.cursorPosition() == 2
