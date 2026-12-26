"""快速打點的全螢幕頁（docs/design/quick-tap.md §1、§2.1）與遊戲手把（§3）。

用靜音的合成 WAV、音量 0；手把用假的（`karastella.Gamepad(fake=True)`，只有測試用的建置有）。測試裡這一頁開成一般的視窗，
不蓋住整個螢幕。
"""

import sys

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_studio import gamepad as gp
from karastella_studio.app import build_main_window
from karastella_studio.calibration import COUNT_IN, CalibrationDialog
from karastella_studio.quicktap import QuickTap
from karastella_studio.tapping import LIVE, OFF, STANDBY
from PySide6.QtCore import QPoint, Qt
from PySide6.QtGui import QContextMenuEvent
from PySide6.QtWidgets import QApplication, QDialog
from test_tapping import cursor_line, gc_back, heads, open_window  # noqa: F401
from test_transport import make_wav, needs_output

windows_only = pytest.mark.skipif(sys.platform != "win32", reason="目前只有 Windows 讀得到手把")


@pytest.fixture(autouse=True)
def small_page(monkeypatch):
    def show(self):
        self.page.resize(1280, 800)
        self.page.show()

    monkeypatch.setattr(QuickTap, "show_page", show)


def enter(qtbot, win):
    win.commands.action("tag.quickTap").trigger()
    q = win.quick_tap
    assert q.active
    qtbot.waitExposed(q.page)
    qtbot.waitUntil(q.page.hasFocus, timeout=3000)
    qtbot.waitUntil(lambda: q.page.band.data is not None, timeout=3000)
    return q.page


def test_nothing_opens_without_audio(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=False)
    win.commands.action("tag.quickTap").trigger()
    assert not win.quick_tap.active and win.quick_tap.page is None
    assert "尚未載入音訊" in win.statusBar().currentMessage()


def test_it_is_off_in_source_mode(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, audio=False)
    quick, source = win.commands.action("tag.quickTap"), win.commands.action("view.sourceMode")
    assert quick.isEnabled()
    source.trigger()
    assert source.isChecked() and not quick.isEnabled()


@needs_output
def test_the_same_keys_work_and_leaving_restores_the_editor(qtbot, language, tmp_path):
    """這一頁和編輯器同一份歌詞、同一套按鍵；結束後打點模式回到進來之前的樣子。"""
    win = open_window(qtbot, language, tmp_path)
    tap, t = win.tapping, win.transport
    page = enter(qtbot, win)
    assert tap.state == STANDBY and page.title.text() == "s"
    assert "0:00.0 / 0:06" in page.clock.text()
    t.seek(2500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2500) < 1, timeout=3000)
    qtbot.keyClick(page, Qt.Key.Key_F)
    assert heads(win)[1] == 2500
    # 復原、重做、方向鍵、打點對象
    qtbot.keyClick(page, Qt.Key.Key_Z, Qt.KeyboardModifier.ControlModifier)
    assert heads(win)[1] == 3000
    # 重做照這個平台的快捷鍵（Linux 是 Ctrl+Shift+Z）
    redo = win.commands.action("edit.redo").shortcuts()[0][0]
    qtbot.keyClick(page, redo.key(), redo.keyboardModifiers())
    assert heads(win)[1] == 2500
    qtbot.keyClick(page, Qt.Key.Key_2)
    assert tap.target == "word" and page.targets[1].isChecked() and not page.targets[0].isChecked()
    # 按鈕上寫著 ↑、↓：不加修飾鍵也換行（這一頁沒有歌詞表）
    qtbot.keyClick(page, Qt.Key.Key_Up)
    assert cursor_line(win) == 0
    qtbot.keyClick(page, Qt.Key.Key_Down)
    assert cursor_line(win) == 1
    # 樁是另一種模式：這一頁沒有，按 5 沒有作用
    qtbot.keyClick(page, Qt.Key.Key_5)
    assert win.quick_tap.active and tap.active and tap.target == "word"
    qtbot.keyClick(page, Qt.Key.Key_Up, Qt.KeyboardModifier.ControlModifier)
    assert cursor_line(win) == 0
    qtbot.keyClick(page, Qt.Key.Key_Right)
    # 空白鍵播放、打點、再停
    tap.preroll_s = 0
    qtbot.keyClick(page, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and page.play.text() == "暫停", timeout=3000)
    qtbot.keyClick(page, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: page.play.text() == "播放", timeout=3000)
    # Esc 回編輯器：進來之前沒開打點模式，一起離開；焦點回到歌詞表
    qtbot.keyClick(page, Qt.Key.Key_Escape)
    assert not win.quick_tap.active and not page.isVisible() and tap.state == OFF
    qtbot.waitUntil(win.document.table.hasFocus, timeout=3000)
    # 本來就在打點模式：結束後留在打點模式；再按一次快捷鍵也是結束
    qtbot.keyClick(win.document.table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    page = enter(qtbot, win)
    qtbot.keyClick(page, Qt.Key.Key_F11, Qt.KeyboardModifier.ShiftModifier)
    assert not win.quick_tap.active and tap.active


@needs_output
def test_buttons_do_what_they_say(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tap, t = win.tapping, win.transport
    page = enter(qtbot, win)
    click = lambda b: qtbot.mouseClick(b, Qt.MouseButton.LeftButton)
    # 倒退、前進照設定的步距寫，按了就動那麼多
    assert page.rewind.text() == "−3 秒" and page.forward.text() == "+3 秒"
    click(page.forward)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 3000) < 1, timeout=3000)
    # 倒退前進不移游標；上一行、下一行移游標，不蓋章
    assert cursor_line(win) == 0
    click(page.next)
    assert cursor_line(win) == 1 and heads(win) == [1000, 3000, None]
    click(page.prev)
    assert cursor_line(win) == 0
    # 打點區：按下就蓋
    click(page.next)
    qtbot.mousePress(page.pads, Qt.MouseButton.LeftButton, pos=QPoint(40, 40))
    qtbot.mouseRelease(page.pads, Qt.MouseButton.LeftButton, pos=QPoint(40, 40))
    assert heads(win)[1] == 3000
    # 速度輪替三檔
    for want in (0.75, 0.5, 1.0):
        click(page.speed)
        assert abs(t.rate - want) < 1e-6
    assert page.speed.text() == "1.0×" and not page.speed.isChecked()
    # 循環這一行，再按一次關掉
    click(page.loop)
    assert page.loop.isChecked() and t.loop_line is not None
    click(page.loop)
    assert not page.loop.isChecked() and not win.commands.action("play.loop.enable").isChecked()
    # 打點對象
    click(page.targets[1])
    assert tap.target == "word"
    # 焦點一直在這一頁上（按鈕不拿焦點，打點不會擱置）
    assert page.hasFocus() and tap.state == STANDBY


@needs_output
def test_the_same_menu_everywhere_on_the_page(qtbot, language, tmp_path, monkeypatch):
    """右鍵、Menu 鍵：歌詞帶、打點區、按鈕、空白處都是同一份；最後一項再按一次＝結束。"""
    win = open_window(qtbot, language, tmp_path)
    page = enter(qtbot, win)
    menu = win.quick_tap.build_context_menu()
    ids = [cid for cid in win.commands.ids() if win.commands.action(cid) in menu.actions()]
    assert "tag.quickTap" in ids and "tag.target.kana" in ids and "tag.target.stake" not in ids
    opened = []

    class Shown:
        def exec(self, pos):
            opened.append(pos)

    monkeypatch.setattr(win.quick_tap, "build_context_menu", Shown)
    for w in (page.band, page.pads, page.play, page):
        pos = w.mapToGlobal(w.rect().center())
        QApplication.sendEvent(w, QContextMenuEvent(QContextMenuEvent.Reason.Mouse, w.rect().center(), pos))
        assert opened[-1:] == [pos], w.objectName()
    assert win.quick_tap.active and heads(win) == [1000, 3000, None], "右鍵不蓋章"
    menu.actions()[-1].trigger()
    assert not win.quick_tap.active


@needs_output
def test_the_focus_comes_back_after_a_dialog(qtbot, language, tmp_path):
    """對話框掛在編輯器上：關掉之後系統把焦點還給編輯器，要回到這一頁，不然之後的按鍵都打在看不見的編輯器上。"""
    win = open_window(qtbot, language, tmp_path)
    page = enter(qtbot, win)
    dlg = QDialog(win)
    qtbot.addWidget(dlg)
    dlg.setModal(True)
    dlg.show()
    qtbot.waitUntil(lambda: QApplication.activeWindow() is dlg, timeout=3000)
    dlg.reject()
    win.activateWindow()
    qtbot.waitUntil(lambda: QApplication.activeWindow() is page and page.hasFocus(), timeout=3000)
    assert win.quick_tap.active
    # 結束之後就不再搶
    win.quick_tap.exit()
    qtbot.waitUntil(win.document.table.hasFocus, timeout=3000)
    qtbot.wait(50)
    assert not page.isVisible()


@needs_output
def test_restarting_a_line_is_one_undo_step(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    page = enter(qtbot, win)
    before = win.document.session.rows(0, 1)[0]
    qtbot.mouseClick(page.again, Qt.MouseButton.LeftButton)
    assert heads(win)[0] is None and "已清除" in page.status.text()
    assert cursor_line(win) == 0
    qtbot.mouseClick(page.undo, Qt.MouseButton.LeftButton)
    assert win.document.session.rows(0, 1)[0] == before


@needs_output
def test_the_band_shows_the_line_and_a_click_moves_the_cursor(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    page = enter(qtbot, win)
    band = page.band
    d = band.data
    kinds = [r[0] for r in d["rows"]]
    assert kinds == [0, 1, 3] and d["line"] == 0
    words = [[u[0] for u in r[11]] for r in d["rows"]]
    assert words == [["あ", "い"], ["う"], ["え"]]
    # 蓋過的寫時間；沒有時間的是空的
    assert [u[3] for u in d["rows"][0][11]] == ["0:01.00", "0:01.50"]
    assert d["rows"][2][10] == ""
    # 控制列上的按鈕和其他的一樣寫字
    assert win.commands.action("tag.quickTap").iconText() == "快速打點"
    # 目前這一行的框和字都在畫面裡
    y, h = d["frame"]
    assert y > 0 and y + h < band.height()
    # 說明：有時間的站寫「將覆寫」，移到沒有時間的站馬上換掉
    assert "將覆寫" in page.status.text()
    win.tapping.move("down")
    win.tapping.move("down")
    assert cursor_line(win) == 2 and page.status.text().endswith("尚無時間")
    win.tapping.move("up")
    win.tapping.move("up")
    # 點「い」：游標移過去、不蓋章
    win.tapping.set_target("word")
    band.repaint()
    r = next(r for r, line, unit in band.hits if (line, unit) == (0, 1))
    qtbot.mouseClick(band, Qt.MouseButton.LeftButton, pos=r.center().toPoint())
    assert win.document.session.selection[2] == 1 and heads(win) == [1000, 3000, None]
    # 點空白的地方＝播放
    band.repaint()
    qtbot.mouseClick(band, Qt.MouseButton.LeftButton, pos=QPoint(band.width() - 4, 4))
    assert win.transport.playing
    win.transport.toggle()
    # 往下捲開，蓋一下就回到目前這一行
    band.scroll = -40.0
    band.repaint()
    win.quick_tap.refresh()
    assert band.scroll == 0.0


@needs_output
def test_the_page_closes_with_tap_mode(qtbot, language, tmp_path):
    """換了音檔、按了打點模式的快捷鍵：打點模式關掉，這一頁也收起來。"""
    win = open_window(qtbot, language, tmp_path)
    page = enter(qtbot, win)
    qtbot.keyClick(page, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert not win.quick_tap.active and win.tapping.state == OFF
    page = enter(qtbot, win)
    win.transport.confirm_mismatch = lambda *_a: True
    win.transport.load_path(make_wav(tmp_path / "other.wav", 2.0))
    qtbot.waitUntil(lambda: not win.quick_tap.active, timeout=10_000)
    assert not page.isVisible() and win.isVisible()
    # 關這一頁（Alt+F4）是回編輯器，不是結束程式
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    page = enter(qtbot, win)
    page.close()
    assert not win.quick_tap.active and win.isVisible()


# ---------------------------------------------------------------------------- 手把


class Pad:
    """假的手把：按一下、按住。"""

    def __init__(self, qtbot, win):
        self.qtbot, self.g = qtbot, win.gamepad
        self.pad = karastella.Gamepad(win.gamepad.changes, fake=True)
        self.pad.press("LS", False)
        self.g.use(self.pad)

    def ready(self):
        """接上了，畫面也知道了（另一條執行緒先知道，下一輪才通知畫面）。"""
        self.qtbot.waitUntil(lambda: self.g.first() is not None, timeout=5000)
        self.g.drain()

    def tap(self, name):
        """按下、放開，等動作做完。"""
        self.down(name)
        self.up(name)

    def down(self, name):
        done = []
        real = self.g._do if self.g._grab is None else self.g._grab
        if self.g._grab is None:
            self.g._do = lambda *a: (real(*a), done.append(a))
        else:
            self.g._grab = lambda *a: (real(*a), done.append(a))
        try:
            assert self.pad.press(name, True)
            self.qtbot.waitUntil(lambda: bool(done), timeout=5000)
        finally:
            if self.g._grab is None:
                del self.g._do
            else:
                self.g._grab = real

    def up(self, name):
        self.pad.press(name, False)
        self.qtbot.wait(20)


@windows_only
@needs_output
def test_the_gamepad_taps_and_moves(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    t, tap = win.transport, win.tapping
    pad = Pad(qtbot, win)
    # 打點模式沒開：不讀手把
    pad.pad.press("A", True)
    pad.pad.press("A", False)
    qtbot.wait(60)
    assert win.gamepad.first() is None and heads(win) == [1000, 3000, None]
    page = enter(qtbot, win)
    pad.ready()
    # 一開始寫鍵盤的按鍵
    assert page.pads.hints == ["F", "J"] and page.end.hint == "Esc" and page.rewind.hint == ","
    t.seek(2500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2500) < 1, timeout=3000)
    pad.tap("LB")
    assert heads(win)[1] == 2500
    # 用了手把：按鈕改寫手把的按鍵
    assert page.pads.hints == ["LB", "RB"] and page.end.hint == "Back" and page.speed.hint == "左搖桿"
    assert (page.prev.hint, page.rewind.hint, page.play.hint) == ("↑", "LT", "Start")
    # RB、A 也打點（待命時蓋播放頭、不前進）
    t.seek(2600, moves_cursor=False)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2600) < 1, timeout=3000)
    pad.tap("RB")
    assert heads(win)[1] == 2600
    t.seek(2700, moves_cursor=False)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2700) < 1, timeout=3000)
    pad.tap("A")
    assert heads(win)[1] == 2700
    pad.tap("B")
    assert heads(win)[1] == 2600
    # 十字鍵移游標、X 換對象、LT／RT 倒退前進、搖桿調速
    pad.tap("Up")
    assert cursor_line(win) == 0
    pad.tap("X")
    assert tap.target == "word"
    pad.tap("Right")
    assert win.document.session.selection[2] == 1
    at = t.position_ms()
    pad.tap("LT")
    qtbot.waitUntil(lambda: t.position_ms() < at - 1000, timeout=3000)
    pad.tap("LeftStickLeft")
    assert abs(t.rate - 0.75) < 1e-6
    # 改用鍵盤：按鈕改寫回鍵盤的
    qtbot.keyClick(page, Qt.Key.Key_Left)
    assert page.pads.hints == ["F", "J"]
    # Back 要按住 1 秒才結束
    pad.pad.press("Back", True)
    qtbot.wait(300)
    assert win.quick_tap.active
    qtbot.waitUntil(lambda: not win.quick_tap.active, timeout=4000)
    pad.pad.press("Back", False)
    assert tap.state == OFF
    win.gamepad.close()


@needs_output
def test_a_press_nobody_can_place_is_not_stamped(qtbot, language, tmp_path):
    """播放中，按下的時刻早到時鐘查不到（畫面卡了很久才輪到）：不蓋，不可以當成 0:00。"""
    win = open_window(qtbot, language, tmp_path)
    t, tap = win.transport, win.tapping
    page = enter(qtbot, win)
    tap.preroll_s = 0
    qtbot.keyClick(page, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 200, timeout=5000)
    before = heads(win)
    # 這個行程的起點：那時還沒開始播放
    tap.stamp(at=0)
    assert heads(win) == before and "未蓋章" in win.statusBar().currentMessage()
    qtbot.keyClick(page, Qt.Key.Key_Space)


@windows_only
@needs_output
def test_a_press_is_stamped_at_the_moment_it_happened(qtbot, language, tmp_path):
    """畫面卡住 300 ms 才處理：蓋的還是按下那一刻聽到的位置；手把的校正量加在鍵盤的上面。"""
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text("あ\nい\nう\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 8.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    t, tap = win.transport, win.tapping
    tap.preroll_s = 0
    pad = Pad(qtbot, win)
    page = enter(qtbot, win)
    pad.ready()
    qtbot.keyClick(page, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tap.state == LIVE and t.position_ms() > 600, timeout=5000)
    import time

    def late():
        """按下的時候聽到哪裡；之後畫面卡住 300 ms 才處理。"""
        heard = t.player.heard_ms(0.0)
        pad.pad.press("A", True)
        time.sleep(0.3)
        n = len([h for h in heads(win) if h is not None])
        qtbot.waitUntil(lambda: len([h for h in heads(win) if h is not None]) > n, timeout=3000)
        pad.pad.press("A", False)
        return heard, [h for h in heads(win) if h is not None][-1]

    heard, got = late()
    assert abs(got - heard) < 60, (heard, got)
    # 這種手把校正過 −100 ms：蓋得更早
    assert gp.save_offset(settings, "0000:0000", "Test Gamepad", -100.0, 5.0).ok
    win.gamepad.reload()
    heard, got = late()
    assert abs(got - (heard - 100)) < 60, (heard, got)
    win.gamepad.close()


@windows_only
def test_the_buttons_can_be_changed(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    pad = Pad(qtbot, win)
    dlg = gp.GamepadKeysDialog(win, win.gamepad)
    qtbot.addWidget(dlg)
    dlg.show()
    pad.ready()
    row = lambda a: (dlg.items[a].text(1), dlg.items[a].text(2))
    assert row("stamp") == ("LB、RB、A", "") and row("prev_line")[0] == "十字鍵 ↑"
    assert "已連線：Test Gamepad" in dlg.status.text() and dlg.ok.isEnabled()
    # 復原改成 X、Y 兩顆：和別的動作相同，先不能按確定
    dlg.tree.setCurrentItem(dlg.items["undo"])
    dlg.record_button.click()
    pad.tap("X")
    pad.tap("Y")
    dlg.record_button.click()
    assert row("undo")[0] == "X、Y" and "切換打點對象" in row("undo")[1]
    assert not dlg.ok.isEnabled() and "有衝突" in dlg.status.text()
    for a in ("cycle_target", "loop_line"):
        dlg.tree.setCurrentItem(dlg.items[a])
        dlg.clear_button.click()
    assert dlg.ok.isEnabled() and row("loop_line") == ("", "")
    dlg.undo_button.click()
    assert row("loop_line")[0] == "Y" and not dlg.ok.isEnabled()
    dlg.clear_button.click()
    # 右鍵選單和按鈕相同
    names = [a.objectName() for a in dlg.build_context_menu().actions() if a.objectName()]
    assert names == ["gamepad.menu.record", "gamepad.menu.clear", "gamepad.menu.reset"]
    # 存下來的只有改過的；重開對話框看到改過的；全部重設就清掉
    gp.run, keep = lambda d: (d.assign.update(dlg.assign), d.refresh(), QDialog.DialogCode.Accepted)[2], gp.run
    try:
        dlg.done(0)
        assert gp.edit_keys(win, win.gamepad)
        assert gp.load_keys(settings) == {"undo": ["X", "Y"], "cycle_target": [], "loop_line": []}
        assert win.gamepad.hint("undo") == "X" and win.gamepad.hint("loop_line") == ""
        gp.run = lambda d: (d.reset_all(), QDialog.DialogCode.Accepted)[1]
        assert gp.edit_keys(win, win.gamepad)
        assert gp.load_keys(settings) == {}
    finally:
        gp.run = keep
    win.gamepad.close()


@windows_only
def test_without_a_config_folder_the_buttons_last_until_the_program_ends(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path, audio=False)
    monkeypatch.setattr(gp, "run", lambda d: (d.tree.setCurrentItem(d.items["undo"]), d.clear_current(), QDialog.DialogCode.Accepted)[2])
    assert win.gamepad.hint("undo") == "B"
    assert gp.edit_keys(win, win.gamepad)
    assert win.gamepad.hint("undo") == "" and "僅在本次執行期間有效" in win.statusBar().currentMessage()
    win.gamepad.close()


@windows_only
@needs_output
def test_the_gamepad_is_calibrated_against_the_keyboard(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    pad = Pad(qtbot, win)

    def measure():
        dlg = CalibrationDialog(win, win.transport, settings, interval_ms=300, gamepad=win.gamepad)
        qtbot.addWidget(dlg)
        dlg.gain = 0.0
        dlg.show()
        assert "LB、RB、A" in dlg.findChildren(type(dlg.progress))[0].text()
        pad.ready()
        dlg.start_button.click()
        p = dlg.player
        for i, c in enumerate(dlg.positions[COUNT_IN:]):
            name = ("LB", "RB")[i % 2]
            qtbot.waitUntil(lambda c=c: (p.heard_ms(0.0) or 0) >= c + 40, timeout=5000)
            pad.pad.press(name, True)
            qtbot.wait(20)
            pad.pad.press(name, False)
        # 不是打點的按鍵、另一種手把都不算
        for name, slot in (("B", 0), ("LB", 1)):
            pad.pad.press(name, True, slot)
            qtbot.wait(20)
            pad.pad.press(name, False, slot)
        qtbot.waitUntil(lambda: dlg.measured is not None, timeout=8000)
        return dlg

    # 這個輸出裝置還沒用鍵盤校正過：算不出差
    dlg = measure()
    assert not dlg.apply_button.isEnabled() and "尚未以鍵盤校正" in dlg.result_label.text()
    dev = dlg.device_id()
    dlg.reject()
    assert settings.save({"audio.calibration": [{"device": dev, "offset_ms": -20.0, "jitter_ms": 1.0, "keyboard": "", "date": "2000-01-01"}]}).ok
    dlg = measure()
    r = dlg.measured
    assert r["verdict"] in ("ok", "jittery"), r
    assert dlg.apply_button.isEnabled() and "相差" in dlg.result_label.text()
    assert r["extra"] == 0 and dlg.pad[0] == "0000:0000", (r, dlg.pad)
    dlg.apply_button.click()
    assert abs(gp.offset_ms(settings, "0000:0000") - (round(r["offset_ms"], 1) + 20.0)) < 0.2
    # 設定檔手改成離譜的值：當作最大的差
    assert gp.save_offset(settings, "0000:0001", "", 1e18, 1.0).ok
    assert gp.offset_ms(settings, "0000:0001") == gp.OFFSET_MAX
    # 放掉手把：對話框關了就不再讀
    assert win.gamepad._grab is None and not win.gamepad._reading
    win.gamepad.close()


@windows_only
def test_the_options_page_says_which_gamepad_is_connected(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    pad = Pad(qtbot, win)
    assert gp.save_offset(settings, "0000:0000", "Test Gamepad", -18.0, 5.0).ok
    from karastella_studio.options import OptionsDialog

    dlg = OptionsDialog(win.options)
    qtbot.addWidget(dlg)
    dlg.show()
    assert dlg.pad_name.text() == "未連接" and not dlg.pad_calibrate.isEnabled()
    # 翻到「打點」頁才問有沒有接上
    assert not win.gamepad._reading
    dlg.show_page("tap")
    qtbot.waitUntil(lambda: dlg.pad_name.text() == "Test Gamepad（已連線）", timeout=5000)
    assert dlg.pad_delay.text() == "−18 ms" and dlg.pad_calibrate.isEnabled()
    pad.pad.press(None)
    qtbot.waitUntil(lambda: dlg.pad_name.text() == "未連接", timeout=5000)
    # 關掉「用遊戲手把打點」：存了就不再讀
    dlg.widgets["tap.gamepad"].setChecked(False)
    assert dlg.apply()
    assert not win.gamepad.enabled
    dlg.reject()
    assert not win.gamepad._reading
    win.gamepad.close()
    assert QApplication.activeModalWidget() is None
