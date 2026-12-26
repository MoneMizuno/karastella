"""打點模式：tap-flow §8 驗收表裡 test_tapping.py 沒涵蓋到的列。

靜音的合成 WAV、音量 0；沒有輸出裝置時略過。合成的假名，不是歌詞。
"""

import gc

import pytest
from karastella_studio.tapping import LIVE, STANDBY, SUSPENDED
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QComboBox, QDialog, QLineEdit, QMenu, QVBoxLayout
from test_tapping import cursor_line, heads, open_window
from test_transport import needs_output


@pytest.fixture(autouse=True)
def gc_back():
    yield
    gc.unfreeze()
    gc.enable()


@needs_output
def test_what_counts_as_focus_leaving(qtbot, language, tmp_path):
    """焦點離開的判定：選單、右鍵選單、下拉清單、傳輸控制列、浮出的時間軸不算；文字欄位、對話框、切到別的程式算。"""
    win = open_window(qtbot, language, tmp_path)
    tap, table = win.tapping, win.document.table
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert tap.state == STANDBY
    # 右鍵選單、下拉清單的彈出框：不算
    tap._focus_changed(table, QMenu(win))
    assert tap.state == STANDBY
    combo = QComboBox(win)
    combo.addItems(["a", "b"])
    combo.show()
    combo.showPopup()
    container = combo.view().window()
    assert container.inherits("QComboBoxPrivateContainer")
    # 下拉清單有展開動畫（Windows 的 UI_AnimateCombo）：動畫還沒跑完就 hidePopup 的話，動畫結束時彈出框又會出來、一直開著，
    # 焦點留在它的清單裡，後面的對話框拿不到焦點（這一項偶發失敗的原因：系統忙時動畫拖得久，重新出來的時間落在對話框那一步之前）。
    # 等它真的展開再收，收完確認沒有彈出框。
    qtbot.waitUntil(container.isVisible, timeout=3000)
    tap._focus_changed(table, container)
    assert tap.state == STANDBY
    # 焦點真的落在彈出框裡的清單時（程式在前景；macOS 上一定會）：也不算
    tap._focus_changed(table, combo.view())
    assert tap.state == STANDBY
    combo.hidePopup()
    qtbot.waitUntil(lambda: QApplication.activePopupWidget() is None and not container.isVisible(), timeout=3000)
    # 收起彈出框後焦點要過一下才回到歌詞表（macOS 實測的診斷）
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    # 傳輸控制列：按鈕不取焦點，按了播放仍在打點面上（打點中）
    button = win.transport.toolbar.widgetForAction(win.commands.action("play.toggle"))
    qtbot.mouseClick(button, Qt.MouseButton.LeftButton)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    assert table.hasFocus()
    qtbot.mouseClick(button, Qt.MouseButton.LeftButton)
    qtbot.waitUntil(lambda: tap.state == STANDBY, timeout=3000)
    # 浮出的時間軸：還是打點面
    dock = win.findChild(type(win.validation.dock), "dock.timeline")
    dock.setFloating(True)
    win.timeline.view.setFocus()
    qtbot.wait(50)
    assert tap.state == STANDBY
    dock.setFloating(False)
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    # 對話框：算
    dlg = QDialog(win)
    QVBoxLayout(dlg).addWidget(QLineEdit())
    assert QApplication.activePopupWidget() is None
    dlg.show()
    dlg.findChild(QLineEdit).setFocus()
    qtbot.waitUntil(lambda: tap.state == SUSPENDED, timeout=3000)
    dlg.close()
    # 焦點回到打點面就恢復（實際的焦點事件在 test_tapping.py::test_focus_leaving_suspends；這裡測判斷本身）
    tap._focus_changed(None, table)
    assert tap.state == STANDBY
    # 切到別的程式（這個程式沒有焦點元件）：算
    tap._focus_changed(table, None)
    assert tap.state == SUSPENDED


def test_combo_popup_hidden_mid_animation_comes_back(qtbot):
    """重現條件（test_what_counts_as_focus_leaving 偶發失敗的原因）：下拉清單的展開動畫開著時，展開後馬上 hidePopup，
    動畫結束時彈出框又會出來、一直開著。動畫關著的平台不會這樣，略過。"""
    from PySide6.QtCore import Qt

    if not QApplication.isEffectEnabled(Qt.UIEffect.UI_AnimateCombo):
        pytest.skip("這個平台的下拉清單沒有展開動畫")
    combo = QComboBox()
    qtbot.addWidget(combo)
    combo.addItems(["a", "b"])
    combo.show()
    qtbot.waitExposed(combo)
    combo.showPopup()
    combo.hidePopup()
    container = combo.view().window()
    assert not container.isVisible()
    qtbot.waitUntil(container.isVisible, timeout=3000)
    assert QApplication.activePopupWidget() is container
    container.close()
    qtbot.waitUntil(lambda: QApplication.activePopupWidget() is None, timeout=3000)


@needs_output
def test_gc_is_not_collected_on_entering_and_restarting_within_grace_keeps_it_frozen(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    tap.preroll_s = 0
    calls = []
    real = gc.collect
    monkeypatch.setattr(gc, "collect", lambda *a: calls.append(1) or real(*a))
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    # 進入打點中：凍結、不先回收
    assert not gc.isenabled() and calls == []
    # 停止 → 寬限時間內又開始播放：一直凍結、沒有回收
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == STANDBY, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE, timeout=3000)
    assert not gc.isenabled() and calls == [] and tap._live_until is None
    # 停止、等寬限時間過完：恢復並回收一次
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: gc.isenabled(), timeout=3000)
    assert calls == [1]


@needs_output
def test_only_the_last_of_quick_jumps_counts(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    tap.preroll_s = 0
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 200, timeout=3000)
    # 連跳兩次：第一次（2.5 秒會落到第二行的下一站）不算，照最後一次（0.5 秒 → 第一行）
    t.seek(2500)
    t.seek(500)
    qtbot.wait(int(tap.grace_ms()) + 400)
    assert cursor_line(win) == 0 and tap._pending is None
    qtbot.keyClick(table, Qt.Key.Key_Space)


@needs_output
@pytest.mark.parametrize("preroll", [0, 2])
def test_loop_wrap_returns_the_cursor_unless_it_left_the_line(qtbot, language, tmp_path, preroll):
    win = open_window(qtbot, language, tmp_path)
    tap, t, table = win.tapping, win.transport, win.document.table
    s = win.document.session
    tap.preroll_s = preroll
    t.preroll_s = preroll
    row0 = s.rows(0, 1)[0]
    win.editing.on_click(row0[1], row0[2], "head")
    qtbot.keyClick(table, Qt.Key.Key_L)
    # 範圍：行頭往前預捲、行尾（2.0 秒）往後加寬限時間
    a, b = t.loop_a, t.loop_b
    assert a == max(0.0, 1000.0 - preroll * 1000) and b == 2000.0 + tap.grace_ms()
    # 範圍在按 L 時固定：之後改了這一行的行尾也不變
    s.select(row0[1], row0[2], "end")
    win.editing.run(lambda x: x.nudge(10))
    assert (t.loop_a, t.loop_b) == (a, b)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    qtbot.keyClick(table, Qt.Key.Key_2)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 1050, timeout=4000)
    qtbot.keyClick(table, Qt.Key.Key_F)
    assert s.selection[2] == 1
    # 繞回：游標回到這一行的第一站
    qtbot.waitUntil(lambda: s.selection[2] == 0 and cursor_line(win) == 0, timeout=7000)
    assert t.position_ms() < 1600
    # 已經把游標移出這一行（按 ↓ 準備打下一行）：繞回不動它
    qtbot.keyClick(table, Qt.Key.Key_Down)
    assert cursor_line(win) == 1
    qtbot.waitUntil(lambda: t.position_ms() > 1800, timeout=4000)
    qtbot.waitUntil(lambda: t.position_ms() < a + 300, timeout=4000)
    qtbot.wait(int(tap.grace_ms()) + 200)
    assert cursor_line(win) == 1
    qtbot.keyClick(table, Qt.Key.Key_Space)
    assert heads(win)[2] is None


@needs_output
def test_set_to_playhead_takes_the_exact_playhead_and_undoes(qtbot, language, tmp_path):
    """studio-ui §2.4「設為播放頭位置」：取精確的播放頭位置（不扣校正），已有時間＝覆寫；一步復原。"""
    win = open_window(qtbot, language, tmp_path)
    t, s = win.transport, win.document.session
    row1 = s.rows(1, 2)[0]
    win.editing.on_click(row1[1], row1[2], "head")
    t.seek(3456)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3456) < 1, timeout=3000)
    win.commands.action("tag.setToPlayhead").trigger()
    assert heads(win)[1] == 3456
    win.commands.action("edit.undo").trigger()
    assert heads(win)[1] == 3000


def test_clear_time_command_clears_only_the_selected_station(qtbot, language, tmp_path):
    """studio-ui §2.4「清除時間」：只清你選的那一站（行頭與第一個單位不連動），一步復原。"""
    win = open_window(qtbot, language, tmp_path, audio=False)
    s = win.document.session
    row0 = s.rows(0, 1)[0]
    win.editing.on_click(row0[1], row0[2], 1)
    win.commands.action("tag.clear").trigger()
    units = s.rows(0, 1)[0][7]
    assert units[1][2] is None and units[0][2] == 1000 and heads(win)[0] == 1000
    assert "清除時間" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    assert s.rows(0, 1)[0][7][1][2] == 1500
