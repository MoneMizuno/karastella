"""延伸選取的跳鍵（Shift+Home／End、Shift+PgUp／PgDn、Ctrl+Shift+Home／End）與播放／循環選取範圍
（studio-ui §1.9、§2.2）。文件是合成的（自己造的假名，不是歌詞）。"""

from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from test_transport import make_wav, needs_output

LYRICS = (
    "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>う<00:02.50>\n"
    "[00:03.00]<00:03.00>え<00:03.50>お<00:04.00>\n"
    "[00:05.00]<00:05.00>か<00:05.50>\n"
)


def open_window(qtbot, language, tmp_path, audio=False):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    if audio:
        win.transport.load_path(make_wav(tmp_path / "s.wav", 8.0))
        qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


def span(win):
    s = win.document.session
    r = s.selection_range()
    if r is None:
        return None
    rows = {row[2]: k for k, row in enumerate(s.rows(0, s.row_count()))}
    return [(rows[line], units) for line, units in r[1]]


def test_extend_jumps_and_selection_span(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    s = win.document.session
    select(win, 0, 1)
    # 沒有範圍：單位「い」的開始到結束
    assert s.selection_span() == (1500, 2000)
    qtbot.keyClick(table, Qt.Key.Key_End, Qt.KeyboardModifier.ShiftModifier)
    assert span(win) == [(0, (1, 2))]
    assert s.selection_span() == (1500, 2500)
    qtbot.keyClick(table, Qt.Key.Key_Home, Qt.KeyboardModifier.ShiftModifier)
    assert span(win) == [(0, (0, 1))]
    # Ctrl+Shift+End：到這條軌的最後一個單位
    qtbot.keyClick(table, Qt.Key.Key_End, Qt.KeyboardModifier.ShiftModifier | Qt.KeyboardModifier.ControlModifier)
    assert span(win)[-1] == (2, (0, 0)) and len(span(win)) == 3
    assert s.selection_span() == (1500, 5500)
    qtbot.keyClick(table, Qt.Key.Key_Home, Qt.KeyboardModifier.ShiftModifier | Qt.KeyboardModifier.ControlModifier)
    assert span(win) == [(0, (0, 1))]
    # Shift+PgDn：往下一頁（這份只有三行，到最後一行）
    qtbot.keyClick(table, Qt.Key.Key_PageDown, Qt.KeyboardModifier.ShiftModifier)
    assert span(win)[-1][0] == 2
    # 選在行頭：那一行
    select(win, 1, "head")
    assert s.selection_span() == (3000, 4000)
    # 沒有音訊時播放選取範圍：狀態列說明
    win.commands.action("play.selection").trigger()
    assert "音訊" in win.statusBar().currentMessage()


@needs_output
def test_play_and_loop_selection(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=True)
    t = win.transport
    select(win, 0, 1)
    win.commands.action("play.selection").trigger()
    assert t.playing and abs(t.position_ms() - 1500) < 200
    # 播到「い」的結束（2.000）就停
    qtbot.waitUntil(lambda: not t.playing, timeout=5000)
    assert 1900 <= t.position_ms() <= 2300
    # 循環選取範圍：往前預捲、結束之後加寬限時間
    select(win, 1, "head")
    win.commands.action("play.loop.selection").trigger()
    assert win.commands.action("play.loop.enable").isChecked()
    assert t.loop_a == max(0.0, 3000 - t.preroll_s * 1000) and t.loop_b == 4000 + t.grace_ms()
    assert t.loop_line is None
