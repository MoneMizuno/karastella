"""打點模式（tap-flow §1、§2、§7、§8）。

用靜音的合成 WAV、音量 0；這台電腦沒有輸出裝置時略過。打點鍵用按鍵碼 F／J（QTest 不帶掃描碼時退回按鍵碼）。
"""

import gc

import pytest
from karastella_studio.app import build_main_window
from karastella_studio.tapping import LIVE, OFF, STANDBY, SUSPENDED
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QLineEdit
from test_transport import make_wav, needs_output

# 三行（合成的假名）：第一行有時間、第二行只有行頭、第三行沒有時間
LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]う\nえ\n"


@pytest.fixture(autouse=True)
def gc_back():
    yield
    # 不管測試怎麼結束，GC 一定回到正常
    gc.unfreeze()
    gc.enable()


def open_window(qtbot, language, tmp_path, audio=True):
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
        win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
        qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def heads(win):
    s = win.document.session
    return [r[5] for r in s.rows(0, s.row_count()) if r[0] == "main"]


def cursor_line(win):
    s = win.document.session
    return s.row_of(*s.selection[:2])


def test_cannot_enter_without_audio(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=False)
    qtbot.keyClick(win.document.table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.state == OFF and not win.commands.action("tag.tapMode").isChecked()
    assert not win.commands.action("tag.stamp").isEnabled()
    assert "尚未載入音訊" in win.statusBar().currentMessage()
    # 關閉時 F 沒有作用
    qtbot.keyClick(win.document.table, Qt.Key.Key_F)
    assert heads(win) == [1000, 3000, None]


@needs_output
def test_standby_stamps_the_playhead_without_advancing(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == STANDBY and win.commands.action("tag.tapMode").isChecked()
    assert win.commands.action("tag.stamp").isEnabled()
    assert "待命" in tap.label.text()
    # 第一站是第一行的行頭（已有時間：預告「將覆寫」）
    assert cursor_line(win) == 0 and win.document.session.selection[2] == "head"
    assert "將覆寫" in win.statusBar().currentMessage() and "連同第一個單位" in win.statusBar().currentMessage()
    # 跳到 2.5 秒（待命時游標馬上移到之後的第一站：第二行）
    t.seek(2500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2500) < 1, timeout=3000)
    assert cursor_line(win) == 1
    # 待命：蓋播放頭、不前進
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert heads(win)[1] == 2500 and cursor_line(win) == 1
    undo = win.commands.action("edit.undo")
    assert "蓋章" in undo.text() and "00:02.500" in undo.text()
    # J 也是打點鍵
    t.seek(2600)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2600) < 1, timeout=3000)
    # 跳轉讓游標移到之後的第一站（第三行）；點回第二行
    assert cursor_line(win) == 2
    row = win.document.session.rows(1, 2)[0]
    win.editing.on_click(row[1], row[2], "head")
    qtbot.keyClick(table, Qt.Key.Key_J)
    assert heads(win)[1] == 2600 and cursor_line(win) == 1
    # Esc 離開
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert tap.state == OFF and win.document.session.tap_state is None


@needs_output
def test_live_advances_grace_and_gc(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    # 打點中：GC 凍結
    assert not gc.isenabled()
    qtbot.waitUntil(lambda: t.position_ms() > 1200, timeout=4000)
    qtbot.keyClick(table, Qt.Key.Key_F)
    first = heads(win)[0]
    assert 1100 <= first <= 2500 and cursor_line(win) == 1
    # 停止後的寬限時間內：照樣以聽到的位置蓋、游標前進
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == STANDBY, timeout=3000)
    assert tap._live_until is not None and not gc.isenabled()
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert cursor_line(win) == 2 and heads(win)[1] >= first
    # 寬限時間過後：GC 恢復；待命的蓋法（不前進）
    qtbot.waitUntil(lambda: tap._live_until is None and gc.isenabled(), timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert cursor_line(win) == 2


@needs_output
def test_focus_leaving_suspends(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, table = win.tapping, win.document.table
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    edit = QLineEdit(win)
    edit.show()
    edit.setFocus()
    qtbot.waitUntil(lambda: tap.state == SUSPENDED, timeout=3000)
    assert "擱置" in tap.label.text()
    # 擱置中 F 是文字框自己的
    qtbot.keyClick(edit, Qt.Key.Key_F)
    assert edit.text() == "f" and heads(win) == [1000, 3000, None]
    # 焦點回到打點面（時間軸也算）
    win.timeline.view.setFocus()
    qtbot.waitUntil(lambda: tap.state == STANDBY, timeout=3000)
    # 選單列不算離開
    win.menuBar().setFocus()
    qtbot.wait(50)
    assert tap.state == STANDBY


@needs_output
def test_targets_preroll_and_session_change(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    # 2：逐字；游標到這一行的第一個單位
    qtbot.keyClick(table, Qt.Key.Key_2)
    assert win.document.session.selection[2] == 0 and win.document.session.tap_state["target"] == "word"
    # Ctrl+→ 照站序：第二個單位、行尾、下一行（打點模式中移游標用 Ctrl，PV-1）
    for expect in (1, "end"):
        qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ControlModifier)
        assert win.document.session.selection[2] == expect
    qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ControlModifier)
    assert cursor_line(win) == 1 and win.document.session.selection[2] == 0
    # 預捲：游標那一站 3.0 秒、預捲 2 秒 → 從 1.0 秒開始
    tap.preroll_s = 2
    tap._last_moved = "cursor"
    assert tap.preroll_start() == pytest.approx(1000)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    assert 900 <= t.start_ms <= 1100
    qtbot.keyClick(table, Qt.Key.Key_Space)
    # 停止回到起點之後再播放：不再往前退（起點已經含預捲）
    t.stop()
    assert tap._last_moved == "stop"
    assert tap.preroll_start() == pytest.approx(t.position_ms(), abs=1)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    assert 900 <= t.start_ms <= 1100
    qtbot.keyClick(table, Qt.Key.Key_Space)
    # 1：行頭
    qtbot.keyClick(table, Qt.Key.Key_1)
    assert win.document.session.selection[2] == "head"
    # 開另一個檔：打點模式關閉
    other = tmp_path / "other.lrc"
    other.write_text("[00:01.00]お\n", encoding="utf-8")
    win.document.open_path(other)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert tap.state == OFF and gc.isenabled()


@needs_output
def test_jumps_while_live(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 200, timeout=3000)
    # 播放中跳轉：游標先不動，等聽到新位置再過寬限時間才移到之後的第一站
    t.seek(2500)
    assert cursor_line(win) == 0 and tap._pending is not None
    # 聽到跳轉後、游標還沒移之前按下：值已在跳轉後 → 先移到第二行再蓋（tap-flow §2.4）
    qtbot.waitUntil(lambda: t.player.last_jump_ns is not None and t.player.now_ns() > t.player.last_jump_ns + 20_000_000, timeout=2000)
    assert tap._pending is not None
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert 2500 <= heads(win)[1] <= 3000 and cursor_line(win) == 2 and tap._pending is None
    # 再跳一次，不按：寬限時間過後游標自己移（早於 4 秒的最後一站是第二行 → 第三行）
    win.editing.on_click(*win.document.session.rows(0, 1)[0][1:3], "head")
    t.seek(4000)
    qtbot.waitUntil(lambda: cursor_line(win) == 2, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Space)


@needs_output
def test_late_key_after_a_jump_still_moves_the_cursor(qtbot, language, tmp_path):
    """播放中跳轉後，寬限時間內遲到的一下（值在跳轉前）蓋在原來那一站、游標前進一站；寬限時間過後游標照樣移到新位置
    （那一下不是「你自己移了游標」）。"""
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 200, timeout=3000)
    assert cursor_line(win) == 0
    t.seek(4000)
    # 同一個呼叫裡馬上蓋：輸出還沒播到新位置，這一下的值在跳轉前
    tap.stamp()
    assert heads(win)[0] < 1000 and tap._pending is not None
    # 寬限時間過後移到 4 秒之後的第一站（第三行）
    qtbot.waitUntil(lambda: cursor_line(win) == 2, timeout=int(tap.grace_ms()) + 3000)
    qtbot.keyClick(table, Qt.Key.Key_Space)


@needs_output
def test_comma_and_period_step_the_playhead_and_arrows_move_the_cursor(qtbot, language, tmp_path):
    """播放頭改用逗號、句點（修飾鍵切步距），方向鍵只留給打點游標（暫定，PV-134）。"""
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    s = win.document.session
    Mod = Qt.KeyboardModifier
    # 打點模式外（測試音 6 秒）：．前進 3 秒、Shift＋，倒退 1 秒、Alt＋．前進 0.5 秒、Ctrl＋，倒退 10 秒（到開頭）（PV-142）
    t.seek(500)
    qtbot.keyClick(table, Qt.Key.Key_Period)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3500) < 1, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Comma, Mod.ShiftModifier)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2500) < 1, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Period, Mod.AltModifier)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3000) < 1, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Comma, Mod.ControlModifier)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 0) < 1, timeout=3000)
    t.seek(2500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2500) < 1, timeout=3000)
    # Ctrl＋→ 不再動播放頭
    qtbot.keyClick(table, Qt.Key.Key_Right, Mod.ControlModifier)
    qtbot.wait(100)
    assert abs(t.position_ms() - 2500) < 1
    qtbot.keyClick(table, Qt.Key.Key_T, Mod.ControlModifier)
    assert tap.state == STANDBY
    before = s.selection
    # 待命：Shift＋．前進 1 秒，游標留在原來那一站
    qtbot.keyClick(table, Qt.Key.Key_Period, Mod.ShiftModifier)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3500) < 1, timeout=3000)
    assert s.selection == before and tap._last_moved == "playhead"
    # → 與 Ctrl＋→ 都移一站，播放頭不動
    qtbot.keyClick(table, Qt.Key.Key_Right)
    assert s.selection != before and abs(t.position_ms() - 3500) < 1
    qtbot.keyClick(table, Qt.Key.Key_Left)
    assert s.selection == before
    qtbot.keyClick(table, Qt.Key.Key_Right, Mod.ControlModifier)
    assert s.selection != before
    qtbot.keyClick(table, Qt.Key.Key_Left, Mod.ControlModifier)
    assert s.selection == before
    qtbot.keyClick(table, Qt.Key.Key_Down, Mod.ControlModifier)
    assert cursor_line(win) == 1
    # 播放中：，倒退不留下「等寬限時間後移游標」
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Comma)
    assert tap._pending is None
    qtbot.wait(int(tap.grace_ms()) + 200)
    assert cursor_line(win) == 1
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.keyClick(table, Qt.Key.Key_Escape)


@needs_output
def test_manual_ab_wrap_keeps_the_cursor(qtbot, language, tmp_path):
    """手動 A-B 繞回不移打點游標：停在同一個字上等它繞回來再按（暫定，PV-2）。"""
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    s = win.document.session
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_2)
    # A-B 是 0.2～0.9 秒；游標停在第一行第二個單位（那一站在範圍之後）
    t.seek(200)
    t.set_a(200)
    t.set_b(900)
    assert win.commands.action("play.loop.enable").isChecked() and t.loop_line is None
    qtbot.keyClick(table, Qt.Key.Key_Right, Qt.KeyboardModifier.ControlModifier)
    here = s.selection
    assert here[2] == 1
    wraps = []
    t.jumped.connect(lambda ms, moves: wraps.append(moves))
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    qtbot.waitUntil(lambda: len(wraps) >= 1, timeout=4000)
    qtbot.wait(int(tap.grace_ms()) + 200)
    assert wraps[0] is False and s.selection == here and tap._pending is None
    qtbot.keyClick(table, Qt.Key.Key_Space)


@needs_output
def test_loop_current_line(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table, reg = win.tapping, win.transport, win.document.table, win.commands
    s = win.document.session
    row0, row2 = s.rows(0, 1)[0], s.rows(2, 3)[0]
    # 行頭沒有時間的行不能循環
    win.editing.on_click(row2[1], row2[2], "head")
    qtbot.keyClick(table, Qt.Key.Key_L)
    assert "尚無時間" in win.statusBar().currentMessage() and t.loop_a is None
    # 第一行：1.0～2.0 秒（明寫的行尾），往前預捲 2 秒、往後加寬限時間 300 ms
    win.editing.on_click(row0[1], row0[2], "head")
    qtbot.keyClick(table, Qt.Key.Key_L)
    assert (t.loop_a, t.loop_b) == (0.0, 2300.0) and reg.action("play.loop.enable").isChecked()
    # 沒在播放：只設定範圍，播放頭不動
    assert t.position_ms() < 1
    # 打點模式中繞回：寬限時間過後游標回到這一行的第一站
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_2)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 1050, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert s.selection[2] == 1
    qtbot.waitUntil(lambda: t.position_ms() < 1000 and s.selection[2] == 0, timeout=6000)
    assert cursor_line(win) == 0
    qtbot.keyClick(table, Qt.Key.Key_Space)
    # 手動設 A 點：不再是循環目前行
    reg.action("play.loop.setA").trigger()
    assert t.loop_line is None


@needs_output
def test_reading_line_target_only_on_independent_kana_lines(qtbot, language, tmp_path):
    from pathlib import Path

    # 雙行的合成樣本：第 2 行的假名行時間獨立（不是歌詞）
    dual = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "a2" / "002-dual-independent.lrc"
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    win.document.open_path(dual)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 8.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    tap, t, table, s = win.tapping, win.transport, win.document.table, win.document.session
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == STANDBY and cursor_line(win) == 0
    # 第 1 行的假名行時間跟著主行：按 3 沒有作用，打點對象不變
    qtbot.keyClick(table, Qt.Key.Key_3)
    assert tap.target == "line" and "與主行共用時間" in win.statusBar().currentMessage()
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    track, line = rows[1][1], rows[1][2]
    tap.click(track, line, "head")
    qtbot.keyClick(table, Qt.Key.Key_3)
    assert tap.target == "reading" and s.selection == (track, line, ("reading", 0))
    assert "讀音「はな」" in win.statusBar().currentMessage() and "將覆寫" in win.statusBar().currentMessage()
    # 畫得出來（讀音那一層標出選到的站）
    assert not table.viewport().grab().isNull()
    # 待命時蓋的是播放頭位置、游標不前進；主行不動
    main_before = s.rows(s.row_of(track, line), s.row_of(track, line) + 1)[0][7]
    t.seek(3500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3500) < 1, timeout=3000)
    tap.click(track, line, ("reading", 0))
    qtbot.keyClick(table, Qt.Key.Key_F)
    got, end = s.reading_stations(track, line)
    assert got[0][2] == 3500 and s.selection[2] == ("reading", 0)
    assert win.editing.station_time() == 3500
    assert s.rows(s.row_of(track, line), s.row_of(track, line) + 1)[0][7] == main_before
    # 假名行行尾一站
    tap.click(track, line, "reading_end")
    assert "假名行行尾" in win.statusBar().currentMessage()
    # 離開打點模式後方向鍵照常（從行頭算）
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == OFF
    qtbot.keyClick(table, Qt.Key.Key_Down)
    assert cursor_line(win) == 2


@needs_output
def test_kana_target_stamps_the_kana_and_the_unit(qtbot, language, tmp_path):
    """照全假名打點（打點對象 4，tap-flow §2.7）：共用主行的行也能打；一站同時寫讀音與單位。"""
    from pathlib import Path

    dual = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "a2" / "002-dual-independent.lrc"
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    win.document.open_path(dual)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 8.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    tap, t, table, s = win.tapping, win.transport, win.document.table, win.document.session
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    # 第 1 行的假名行時間跟著主行：照樣可以按 4
    qtbot.keyClick(table, Qt.Key.Key_4)
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    track, line = rows[0][1], rows[0][2]
    assert tap.target == "kana" and s.selection == (track, line, ("kana", 0))
    msg = win.statusBar().currentMessage()
    assert "讀音「か」" in msg and "連同第 1 個單位" in msg and "連同行頭" in msg
    # 待命時蓋播放頭：單位的開始與行頭一起改；共用主行的行，讀音第一段不另存
    # 跳轉會移游標（tap-flow §2.1）：跳完再點回那一站
    t.seek(1100)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1100) < 1, timeout=3000)
    tap.click(track, line, ("kana", 0))
    qtbot.keyClick(table, Qt.Key.Key_F)
    row = s.rows(s.row_of(track, line), s.row_of(track, line) + 1)[0]
    assert row[5] == 1100 and row[7][0][2] == 1100
    got, _end = s.kana_stations(track, line)
    assert got[0][2] == 1100 and got[0][3] == 0
    assert win.editing.station_time() == 1100
    # 下一站（ん）不寫原文
    t.seek(1250)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1250) < 1, timeout=3000)
    tap.click(track, line, ("kana", 1))
    assert "連同" not in win.statusBar().currentMessage()
    qtbot.keyClick(table, Qt.Key.Key_F)
    got, _end = s.kana_stations(track, line)
    assert got[1][2] == 1250 and got[1][3] is None
    row = s.rows(s.row_of(track, line), s.row_of(track, line) + 1)[0]
    assert row[7][0][2] == 1100
    # 畫得出來（游標標在那個單位）
    assert not table.viewport().grab().isNull()
    # 行尾
    tap.click(track, line, "kana_end")
    assert s.selection[2] == "kana_end"
    # 換回逐字：游標回到那一站所屬的單位
    tap.click(track, line, ("kana", 4))
    qtbot.keyClick(table, Qt.Key.Key_2)
    assert tap.target == "word" and s.selection == (track, line, 2)


@needs_output
def test_shift_tap_key_splits_off_one_beat_and_stamps_it(qtbot, language, tmp_path):
    """邊打點邊切（每按一下切一個字；按鍵暫定 Shift＋打點鍵，PV-136）：逐字打點時切出游標那一格的第一拍、
    蓋這一拍，游標停在剩下的部分；一次復原回去。"""
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    lrc = tmp_path / "split.lrc"
    lrc.write_text("[00:01.00]<00:01.00>たいよう<00:03.00>\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    # 換了歌詞檔，音檔要重新載入才進得了打點模式
    win.transport.load_path(make_wav(tmp_path / "s2.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table.setFocus()
    s = win.document.session
    row = s.rows(0, 1)[0]
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.state == STANDBY
    qtbot.keyClick(table, Qt.Key.Key_2)
    # 先移播放頭（待命時跳轉會把游標帶到那個時間之後的第一站），再把游標放在這一格
    win.transport.seek(1200, moves_cursor=False)
    win.editing.on_click(row[1], row[2], 0)
    qtbot.keyClick(table, Qt.Key.Key_F, Qt.KeyboardModifier.ShiftModifier)
    texts = lambda: [u[1] for u in s.rows(0, 1)[0][7]]  # noqa: E731
    assert texts() == ["た", "いよう"]
    # 待命時蓋章不前進（照一般的規則）：游標留在剛切出、蓋好的那一拍；播放中才前進到剩下的部分（核心測試）
    assert s.selection[2] == 0
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    win.commands.action("edit.undo").trigger()
    assert texts() == ["たいよう"]


@needs_output
def test_target_5_switches_to_staking_and_1_to_4_come_back(qtbot, language, tmp_path):
    """打點對象 5「樁」：打點模式按 5 換到打樁模式；打樁模式按 2 回到打點模式、對象是逐字。"""
    win = open_window(qtbot, language, tmp_path)
    tap, table = win.tapping, win.document.table
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == STANDBY
    # 說法和選單一致：先打樁再蓋、邊蓋邊切
    assert "5 或 Ctrl+Shift+T＝先打樁再蓋" in tap.label.text() and "Shift＋打點鍵＝邊蓋邊切" in tap.label.text()
    qtbot.keyClick(table, Qt.Key.Key_5)
    assert win.staking.active and tap.state == OFF
    assert win.commands.action("tag.stakeMode").isChecked()
    qtbot.keyClick(table, Qt.Key.Key_2)
    assert not win.staking.active and tap.state == STANDBY
    assert tap.target == "word"

