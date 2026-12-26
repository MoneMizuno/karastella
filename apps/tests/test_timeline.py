"""時間軸（studio-ui §1.7～§1.9、§3.2 S8、S9、S11）與歌詞表的右鍵選單（S1、S2、S7）。

播放的部分用靜音的合成 WAV、音量 0；這台電腦沒有輸出裝置時略過。只畫自己的元件（repaint），不截取螢幕。
"""

import statistics
import time

import karastella
import pytest
from karastella_studio.app import build_main_window
from PySide6.QtCore import QPoint, QPointF, Qt
from PySide6.QtWidgets import QMenu
from test_transport import make_wav, needs_output

# 合成的假名（不是歌詞）
LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>う<00:02.40>\n[00:03.00]<00:03.00>え<00:03.60>お<00:04.20>\n"


def open_window(qtbot, language, tmp_path, lyrics=LYRICS, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.resize(1400, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(lyrics, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    qtbot.waitExposed(win.timeline.view)
    return win


def span_point(view, sp, where="mid"):
    """方塊上的一點（viewport 座標）。"""
    rects = {lane[0]: (y, sub) for lane, y, _h, sub in view.lane_rects()}
    y, sub_h = rects[view.tl.core_lanes[sp[0]][0]]
    x0, x1 = view.x_of(sp[5]), view.x_of(sp[6])
    x = {"mid": (x0 + x1) / 2, "left": x0 + 1, "right": x1 - 1}[where]
    return QPoint(round(x), round(y + sp[1] * sub_h + sub_h / 2))


def test_core_lanes_and_spans(tmp_path):
    lrc = tmp_path / "a.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    s = karastella.Session.open(str(lrc))
    lanes = s.timeline_lanes()
    assert len(lanes) == 1 and lanes[0][1] == "main" and lanes[0][3] == 1
    spans = s.timeline_spans(0, 10_000)
    assert [(sp[4], sp[5], sp[6], sp[7]) for sp in spans] == [
        (0, 1000, 1500, "あ"),
        (1, 1500, 2000, "い"),
        (2, 2000, 2400, "う"),
        (0, 3000, 3600, "え"),
        (1, 3600, 4200, "お"),
    ]
    # 最後一個單位的結束是明寫的行尾：可以拖
    assert spans[2][9] and not spans[1][9]
    assert s.timeline_spans(1700, 1800) == [spans[1]]
    assert s.timeline_extent() == (1000, 4200)


def test_timeline_shows_lanes_and_empty_audio_state(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl = win.timeline
    from PySide6.QtWidgets import QDockWidget

    assert win.findChild(QDockWidget, "dock.timeline") is not None
    assert [lane[1] for lane in tl.lanes] == ["main"]
    assert "尚未載入音訊" in tl.empty_text()
    # 沒有音檔：整首符合視窗照歌詞的時間
    assert tl.t0 == 0 and 4200 <= tl.view.t_of(tl.view.width()) <= 8000
    # 停靠區不會把時間軸擠到 0（之前真的發生過：畫不出來也不會報錯）
    assert tl.view.height() >= tl.view.minimumSizeHint().height() > tl.view.lanes_top()
    tl.view.repaint()
    assert win.commands.action("view.panel.timeline").isChecked()


def test_click_selects_and_drag_sets_time(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl, view, s = win.timeline, win.timeline.view, win.document.session
    spans = tl.spans(0, 10_000)
    qtbot.mouseClick(view, Qt.MouseButton.LeftButton, pos=span_point(view, spans[1]))
    assert s.selection[2] == 1
    # 拖「い」的左緣往右：放開才改，一個復原步驟
    start = span_point(view, spans[1], "left")
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=start)
    qtbot.mouseMove(view, start + QPoint(10, 0))
    qtbot.mouseMove(view, start + QPoint(20, 0))
    assert s.timeline_spans(0, 10_000)[1][5] == 1500
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=start + QPoint(20, 0))
    moved = s.timeline_spans(0, 10_000)[1][5]
    assert abs(moved - (1500 + 20 * tl.mpp)) <= tl.mpp + 1
    undo = win.commands.action("edit.undo")
    assert undo.isEnabled() and "設定時間" in undo.text()
    assert "●" in win.windowTitle()
    undo.trigger()
    assert s.timeline_spans(0, 10_000)[1][5] == 1500
    # Esc 取消拖曳：不改
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=start)
    qtbot.mouseMove(view, start + QPoint(30, 0))
    qtbot.keyClick(view, Qt.Key.Key_Escape)
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=start + QPoint(30, 0))
    # 沒有多一個步驟：剛才復原的那一步還能重做
    assert s.timeline_spans(0, 10_000)[1][5] == 1500 and win.commands.action("edit.redo").isEnabled()


def test_dragging_a_units_own_end_leaves_the_line_end_alone(qtbot, language, tmp_path):
    """行中的停頓（單位有自己的結束）：拖那個單位的右緣只改它、選到它；行尾不動。最後一個單位的右緣是行尾。"""
    win = open_window(qtbot, language, tmp_path, "[00:01.00]<00:01.00>あ<00:01.50><00:02.00>い<00:02.50>\n")
    tl, view, s = win.timeline, win.timeline.view, win.document.session
    first, second = tl.spans(0, 10_000)
    assert first[6] == 1500 and first[9] and first[10]
    assert second[6] == 2500 and second[9] and not second[10]

    def drag(sp, dx):
        at = span_point(view, sp, "right")
        qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=at)
        qtbot.mouseMove(view, at + QPoint(dx // 2, 0))
        qtbot.mouseMove(view, at + QPoint(dx, 0))
        qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=at + QPoint(dx, 0))
        return tl.spans(0, 10_000)

    got = drag(first, 20)
    assert abs(got[0][6] - (1500 + 20 * tl.mpp)) <= tl.mpp + 1
    assert got[1][5:7] == (2000, 2500) and s.selection[2] == 0
    win.commands.action("edit.undo").trigger()
    assert tl.spans(0, 10_000)[0][6] == 1500
    got = drag(second, 20)
    assert got[1][6] > 2500 and got[0][6] == 1500 and s.selection[2] == "end"


def test_dragging_while_stopped_lets_you_hear_the_position(qtbot, language, tmp_path, monkeypatch):
    """停著時拖曳單位的邊界：試聽拖到的那個位置（播放頭不動）；太密的不重複。"""
    win = open_window(qtbot, language, tmp_path)
    view = win.timeline.view
    heard = []
    monkeypatch.setattr(win.transport, "audition", heard.append)
    view.dragMoved.emit(1234.0)
    view.dragMoved.emit(1234.0)
    assert heard == [1234.0]
    view.dragMoved.emit(1300.0)
    assert heard == [1234.0], "80 毫秒內不換"
    qtbot.wait(100)
    view.dragMoved.emit(1300.0)
    assert heard == [1234.0, 1300.0]


def test_zoom_and_scroll(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl, reg = win.timeline, win.commands
    before = tl.mpp
    reg.action("view.timeline.in").trigger()
    assert tl.mpp < before
    reg.action("view.timeline.out").trigger()
    assert tl.mpp == pytest.approx(before)
    # 最粗是整首（studio-ergonomics §1）：再縮不動、狀態列提示一次
    reg.action("view.timeline.out").trigger()
    assert tl.mpp == pytest.approx(before)
    assert "整首" in win.statusBar().currentMessage()
    reg.action("view.timeline.fit").trigger()
    assert tl.mpp == pytest.approx(before) and tl.t0 == 0
    # 放大到選取的那一行
    win.editing.on_click(tl.spans(0, 10_000)[3][2], tl.spans(0, 10_000)[3][3], 0)
    reg.action("view.timeline.zoomSelection").trigger()
    assert tl.view.t_of(tl.view.metrics()["label"]) <= 3000 and tl.view.t_of(tl.view.width()) >= 4200
    assert tl.mpp < before
    # Ctrl＋滾輪縮放、滾輪捲動
    from PySide6.QtCore import QPoint as P
    from PySide6.QtGui import QWheelEvent

    def wheel(dy, mods=Qt.KeyboardModifier.NoModifier):
        pos = QPointF(tl.view.width() / 2, 10)
        e = QWheelEvent(pos, tl.view.mapToGlobal(pos), P(0, 0), P(0, dy), Qt.MouseButton.NoButton, mods, Qt.ScrollPhase.NoScrollPhase, False)
        tl.view.wheelEvent(e)

    m = tl.mpp
    wheel(120, Qt.KeyboardModifier.ControlModifier)
    assert tl.mpp < m
    # Shift＋滾輪＝左右捲；不加修飾鍵預設上下捲，不動左右
    t0 = tl.t0
    wheel(-120)
    assert tl.t0 == t0
    wheel(-120, Qt.KeyboardModifier.ShiftModifier)
    assert tl.t0 > t0


def test_ctrl_wheel_zooms_by_the_scroll_amount(qtbot, language, tmp_path):
    """Ctrl＋滾輪照滾動量縮放：觸控板的小段（12 次 10）和滑鼠一格（120）縮一樣多，不是每個事件一整格；量是 0 的不動。"""
    from PySide6.QtGui import QWheelEvent

    win = open_window(qtbot, language, tmp_path)
    tl = win.timeline

    def wheel(dy):
        pos = QPointF(tl.view.width() / 2, 10)
        e = QWheelEvent(
            pos, tl.view.mapToGlobal(pos), QPoint(0, 0), QPoint(0, dy), Qt.MouseButton.NoButton,
            Qt.KeyboardModifier.ControlModifier, Qt.ScrollPhase.NoScrollPhase, False,
        )
        tl.view.wheelEvent(e)

    tl.fit()
    start = tl.mpp
    wheel(120)
    notch = tl.mpp
    # 一格 ×1.25（studio-ergonomics §0 第 4 點）
    assert notch == pytest.approx(start / 1.25)
    tl.fit()
    for _ in range(12):
        wheel(10)
    assert tl.mpp == pytest.approx(notch)
    wheel(0)
    assert tl.mpp == pytest.approx(notch)
    # 往回一樣多就回到原本的刻度
    wheel(-120)
    assert tl.mpp == pytest.approx(start)



def wheel_event(view, dx=0, dy=0, mods=Qt.KeyboardModifier.NoModifier, x=None):
    from PySide6.QtGui import QWheelEvent

    pos = QPointF(view.width() / 2 if x is None else x, 10)
    e = QWheelEvent(pos, view.mapToGlobal(pos), QPoint(0, 0), QPoint(dx, dy), Qt.MouseButton.NoButton, mods, Qt.ScrollPhase.NoScrollPhase, False)
    view.wheelEvent(e)


def long_lyrics():
    # 合成的假名，拉長到 2 分鐘（捲動要有空間）
    return "".join(f"[{m:02d}:{s:02d}.00]<{m:02d}:{s:02d}.00>あ<{m:02d}:{s:02d}.50>い\n" for m in range(2) for s in range(0, 60, 5))


def test_wheel_modes_and_trackpad(qtbot, language, tmp_path):
    """不加修飾鍵的滾輪照選項：上下捲（預設）／左右捲／縮放；觸控板左右滑（水平量）一律左右捲（studio-ergonomics §5 E-2）。"""
    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl = win.timeline
    assert tl.wheel_mode == "vertical"
    tl.set_mpp(tl.mpp_range()[1] / 4)
    tl.scroll_to(30_000)
    t0, m = tl.t0, tl.mpp
    wheel_event(tl.view, dy=-120)
    assert (tl.t0, tl.mpp) == (t0, m)
    # 觸控板往左滑（水平量）：左右捲
    wheel_event(tl.view, dx=-120)
    assert tl.t0 > t0
    tl.wheel_mode = "horizontal"
    t1 = tl.t0
    wheel_event(tl.view, dy=120)
    assert tl.t0 < t1
    tl.wheel_mode = "zoom"
    m = tl.mpp
    wheel_event(tl.view, dy=120)
    assert tl.mpp == pytest.approx(m / 1.25)


def test_zoom_range_is_one_second_to_whole_song(qtbot, language, tmp_path):
    """最細＝1 秒佔滿整個寬、最粗＝整首；碰到時狀態列提示一次；縮放時游標旁浮出顯示範圍。"""
    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl = win.timeline
    lo, hi = tl.mpp_range()
    assert lo == pytest.approx(1000.0 / tl.plot_width())
    assert hi == pytest.approx(tl.duration() / tl.plot_width())
    win.statusBar().clearMessage()
    for _ in range(80):
        wheel_event(tl.view, dy=120, mods=Qt.KeyboardModifier.ControlModifier)
    assert tl.mpp == pytest.approx(lo)
    assert "1 秒" in win.statusBar().currentMessage()
    # 只提示一次：清掉之後再滾不再出現
    win.statusBar().clearMessage()
    wheel_event(tl.view, dy=120, mods=Qt.KeyboardModifier.ControlModifier)
    assert win.statusBar().currentMessage() == ""
    assert tl.toast.isVisible() and tl.toast.text().startswith("顯示")
    qtbot.waitUntil(lambda: not tl.toast.isVisible(), timeout=3000)


def test_alt_wheel_changes_only_the_wave_height(qtbot, language, tmp_path):
    """Alt＋滾輪＝波形高度（studio-ergonomics §1）：1～16 倍、一格 ×1.25；刻度與位置不動，游標旁浮出倍數。"""
    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl = win.timeline
    tl.set_mpp(tl.mpp_range()[1] / 4)
    tl.scroll_to(30_000)
    t0, m = tl.t0, tl.mpp
    alt = Qt.KeyboardModifier.AltModifier
    # Windows 上 Qt 把 Alt＋滾輪換成水平量：兩種都要認得
    wheel_event(tl.view, dx=120, mods=alt)
    wheel_event(tl.view, dy=120, mods=alt)
    assert tl.wave_gain == pytest.approx(1.25**2) and (tl.t0, tl.mpp) == (t0, m)
    assert tl.toast.isVisible() and "1.6" in tl.toast.text()
    for dy, end in ((120, 16.0), (-120, 1.0)):
        for _ in range(40):
            wheel_event(tl.view, dy=dy, mods=alt)
        assert tl.wave_gain == end
    assert (tl.t0, tl.mpp) == (t0, m)


def test_alt_released_after_the_wheel_stays_out_of_the_menu_bar(qtbot, language, tmp_path):
    from PySide6.QtTest import QTest

    win = open_window(qtbot, language, tmp_path)
    view, bar = win.timeline.view, win.menuBar()

    def alt(between=lambda: None):
        view.setFocus()
        QTest.keyPress(view, Qt.Key.Key_Alt, Qt.KeyboardModifier.AltModifier)
        between()
        QTest.keyRelease(view, Qt.Key.Key_Alt)
        entered = bar.activeAction() is not None
        if entered:
            QTest.keyClick(bar, Qt.Key.Key_Escape)
        return entered

    if not alt():
        pytest.skip("這個環境單按 Alt 不會進選單列")
    assert not alt(lambda: wheel_event(view, dy=120, mods=Qt.KeyboardModifier.AltModifier))
    assert alt(), "下一次照常"


def test_native_pinch_zooms(qtbot, language, tmp_path):
    """觸控板捏合（macOS、Linux 的原生手勢）：照倍率縮放。"""
    from PySide6.QtGui import QNativeGestureEvent, QPointingDevice

    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl = win.timeline
    m = tl.mpp
    pos = QPointF(tl.view.width() / 2, 40)
    e = QNativeGestureEvent(
        Qt.NativeGestureType.ZoomNativeGesture, QPointingDevice.primaryPointingDevice(), 2, pos, pos, tl.view.mapToGlobal(pos), 0.5, QPointF(0, 0), 0
    )
    assert tl.view.event(e)
    assert tl.mpp == pytest.approx(m / 1.5)


def test_middle_drag_scrolls(qtbot, language, tmp_path):
    from PySide6.QtGui import QMouseEvent

    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl, view = win.timeline, win.timeline.view
    tl.set_mpp(tl.mpp_range()[1] / 4)
    tl.scroll_to(30_000)
    t0 = tl.t0

    def mouse(kind, x, button, buttons):
        pos = QPointF(x, 60)
        return QMouseEvent(kind, pos, view.mapToGlobal(pos), button, buttons, Qt.KeyboardModifier.NoModifier)

    mid = Qt.MouseButton.MiddleButton
    view.mousePressEvent(mouse(QMouseEvent.Type.MouseButtonPress, 500, mid, mid))
    view.mouseMoveEvent(mouse(QMouseEvent.Type.MouseMove, 400, Qt.MouseButton.NoButton, mid))
    assert tl.t0 == pytest.approx(t0 + 100 * tl.mpp)
    view.mouseReleaseEvent(mouse(QMouseEvent.Type.MouseButtonRelease, 400, mid, Qt.MouseButton.NoButton))
    assert view._pan is None


def test_keyboard_scrolling_commands(qtbot, language, tmp_path):
    """Ctrl+←／→ 捲一成寬、Ctrl+PgUp／PgDn 一整頁、Home／End 到開頭結尾；只在時間軸有焦點時（指令面），←／→ 照舊是單位移動。"""
    from PySide6.QtGui import QKeySequence

    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl, reg = win.timeline, win.commands
    keys = {
        "view.timeline.scroll.left": "Ctrl+Left",
        "view.timeline.scroll.right": "Ctrl+Right",
        "view.timeline.scroll.pageLeft": "Ctrl+PgUp",
        "view.timeline.scroll.pageRight": "Ctrl+PgDown",
        "view.timeline.scroll.start": "Home",
        "view.timeline.scroll.end": "End",
    }
    for cid, key in keys.items():
        a = reg.action(cid)
        assert a.shortcut() == QKeySequence(key)
        assert a.shortcutContext() == Qt.ShortcutContext.WidgetShortcut and a in tl.view.actions()
    assert reg.action("tag.prevUnit").shortcut() == QKeySequence("Left")
    tl.set_mpp(tl.mpp_range()[1] / 4)
    tl.scroll_to(30_000)
    page = tl.view.view_ms()
    reg.action("view.timeline.scroll.right").trigger()
    assert tl.t0 == pytest.approx(30_000 + page * 0.1)
    reg.action("view.timeline.scroll.pageLeft").trigger()
    assert tl.t0 == pytest.approx(30_000 + page * 0.1 - page)
    reg.action("view.timeline.scroll.end").trigger()
    assert tl.t0 + page == pytest.approx(tl.duration())
    reg.action("view.timeline.scroll.start").trigger()
    assert tl.t0 == 0


def test_follow_modes_and_manual_pause(qtbot, language, tmp_path, monkeypatch):
    """跟隨播放頭：翻頁／置中／不跟隨，記在設定；手動捲動後暫停，按播放或 3 秒後回復。"""
    from karastella_qt.settings import Settings
    from karastella_studio import timeline as tlmod

    win = open_window(qtbot, language, tmp_path, long_lyrics(), settings=Settings(tmp_path / "config"))
    tl, reg = win.timeline, win.commands
    assert tl.follow_mode == "page" and reg.action("view.timeline.follow.page").isChecked()
    monkeypatch.setattr(win.transport, "playing", True)
    tl.set_mpp(tl.mpp_range()[1] / 4)
    page = tl.view.view_ms()
    # 翻頁：走出 85% 才翻
    tl.scroll_to(0)
    tl._manual = None
    tl.on_position(page * 0.5)
    assert tl.t0 == 0
    tl.on_position(page * 0.9)
    assert tl.t0 == pytest.approx(page * 0.9 - page * 0.1)
    # 置中
    reg.action("view.timeline.follow.center").trigger()
    assert tl.follow_mode == "center" and win.settings_store.load().get("editor.timeline_follow") == "center"
    assert reg.action("view.timeline.follow.center").isChecked() and not reg.action("view.timeline.follow.page").isChecked()
    assert tl.zoom_bar.follow_button.text() == "跟隨：置中"
    tl.on_position(60_000)
    assert tl.t0 == pytest.approx(60_000 - page / 2)
    # 手動捲動後暫停
    wheel_event(tl.view, dy=120, mods=Qt.KeyboardModifier.ShiftModifier)
    held = tl.t0
    tl.on_position(61_000)
    assert tl.t0 == held
    # 3 秒後回復
    tl._manual -= tlmod.FOLLOW_IDLE_S + 0.1
    tl.on_position(61_000)
    assert tl.t0 == pytest.approx(61_000 - page / 2)
    # 按播放也回復
    tl.scroll_h(120)
    tl._on_playing(True)
    tl.on_position(62_000)
    assert tl.t0 == pytest.approx(62_000 - page / 2)
    # 不跟隨
    reg.action("view.timeline.follow.off").trigger()
    t0 = tl.t0
    tl.on_position(90_000)
    assert tl.t0 == t0


def test_follow_mode_reads_the_old_key():
    """`timeline_follow` 沒寫時照舊讀 `follow_playhead`。"""
    from karastella_qt.settings import Loaded
    from karastella_studio.timeline import follow_mode, parse_range, wheel_mode

    assert follow_mode(None) == "page"
    assert follow_mode(Loaded("ok", {"editor.follow_playhead": False})) == "off"
    assert follow_mode(Loaded("ok", {"editor.follow_playhead": False, "editor.timeline_follow": "center"})) == "center"
    assert wheel_mode(Loaded("ok", {})) == "vertical"
    assert wheel_mode(Loaded("ok", {"editor.timeline_wheel": "zoom"})) == "zoom"
    assert parse_range("3.2") == 3.2 and parse_range("3.2 秒") == 3.2 and parse_range("3,5s") == 3.5
    assert parse_range("1:30") == 90 and parse_range("") is None and parse_range("abc") is None and parse_range("0") is None


def test_zoom_bar(qtbot, language, tmp_path):
    """縮放列：在時間尺那一列的右邊；刻度、整首、選取、打秒數；按鈕不拿焦點。"""
    win = open_window(qtbot, language, tmp_path, long_lyrics())
    tl = win.timeline
    bar = tl.zoom_bar
    assert bar.isVisible()
    assert bar.y() == 0 and bar.height() == tl.view.metrics()["ruler"]
    assert bar.geometry().right() == tl.view.width() - 1
    assert bar.slider.value() == 0 and not bar.out_button.isEnabled() and bar.in_button.isEnabled()
    bar.in_button.click()
    assert tl.mpp == pytest.approx(tl.mpp_range()[1] / 1.25)
    bar.slider.setValue(1000)
    assert tl.mpp == pytest.approx(tl.mpp_range()[0])
    assert not bar.in_button.isEnabled()
    bar.fit_button.click()
    assert tl.mpp == pytest.approx(tl.mpp_range()[1]) and bar.slider.value() == 0
    # 打秒數
    bar.range_edit.setFocus()
    bar.range_edit.setText("2")
    bar._typed()
    assert tl.view.view_ms() == pytest.approx(2000)
    assert bar.range_edit.text() == "2.0 秒"
    for b in (bar.in_button, bar.out_button, bar.fit_button, bar.sel_button, bar.follow_button, bar.slider):
        assert b.focusPolicy() == Qt.FocusPolicy.NoFocus
    assert bar.follow_button.text() == "跟隨：翻頁"


def test_zoom_shortcuts_follow_focus(qtbot, language, tmp_path):
    """Ctrl+=／Ctrl+-／Ctrl+0 只在「跟著焦點」的三個指令上，由有焦點的那一區決定縮放什麼。"""
    from PySide6.QtGui import QKeySequence

    win = open_window(qtbot, language, tmp_path, long_lyrics())
    reg, zf, tl = win.commands, win.zoomfocus, win.timeline
    assert QKeySequence("Ctrl+=") in reg.action("view.zoom.in").shortcuts()
    assert reg.action("view.zoom.out").shortcut() == QKeySequence("Ctrl+-")
    assert reg.action("view.zoom.reset").shortcut() == QKeySequence("Ctrl+0")
    for cid in ("view.timeline.in", "view.timeline.out", "view.timeline.fit", "view.textSize.in", "view.preview.fontSize.in"):
        assert reg.action(cid).shortcut().isEmpty()
    assert zf.area(tl.view) == "timeline" and zf.area(tl.zoom_bar.range_edit) == "timeline"
    assert zf.area(win.document.table) == "text" and zf.area(win.document.table.viewport()) == "text"
    assert zf.area(win.textpanel.editor) == "text" and zf.area(win.translation_panel.table) == "text"
    assert zf.area(win.preview.panel) == "preview"
    seen = []
    for cid in ("view.timeline.in", "view.textSize.in", "view.preview.fontSize.reset"):
        reg.action(cid).triggered.connect(lambda _c=False, c=cid: seen.append(c))
    for area, which in (("timeline", 0), ("text", 0), ("preview", 2)):
        zf.area = lambda _w=None, a=area: a
        zf.run(which)
    assert seen == ["view.timeline.in", "view.textSize.in", "view.preview.fontSize.reset"]


def test_context_menus_use_the_shared_actions(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl, view = win.timeline, win.timeline.view
    shown = []

    def record(menu):
        assert isinstance(menu, QMenu)
        shown.append([x.objectName() or (x.menu().objectName() if x.menu() else "") for x in menu.actions() if not x.isSeparator()])

    spans = tl.spans(0, 10_000)
    # S9：單位方塊——先選到那裡
    p = span_point(view, spans[4])
    record(tl.build_context_menu(view.hit(QPointF(p)), view.t_of(p.x())))
    assert shown[-1] == ["play.selection", "play.toSelection", "tag.setToPlayhead", "menu.tag.nudge", "tag.setTime", "tag.shift", "tag.clear", "lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", "menu.lyric.mark", "edit.copy", "edit.copyTimes", "edit.pasteTimes", "edit.selectLine"]
    assert win.document.session.selection[2] == 1
    # S8：波形空白處
    m = view.metrics()
    p = QPoint(m["label"] + 5, m["ruler"] + 5)
    record(tl.build_context_menu(view.hit(QPointF(p)), view.t_of(p.x())))
    assert shown[-1] == ["context.playHere", "context.playheadHere", "context.loopAHere", "context.loopBHere", "play.loop.clear", "menu.view.timeline"]
    # 歌詞表：單位（S2）、行頭（S1）、空白處（S7）
    table = win.document.table
    from karastella_studio.lyrics_table import COL_NUMBER, COL_UNITS, UNITS_ROLE, unit_cells

    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    record(win.lyrics_menu(cells[1].center()))
    assert shown[-1] == ["play.selection", "play.toSelection", "tag.setToPlayhead", "menu.tag.nudge", "tag.setTime", "tag.shift", "tag.clear", "lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", "menu.lyric.reading", "menu.lyric.mark", "edit.copy", "edit.copyTimes", "edit.pasteTimes"]
    record(win.lyrics_menu(table.visualRect(table.model().index(0, COL_NUMBER)).center()))
    assert shown[-1] == ["play.selection", "play.loop.selection", "tag.tapMode", "menu.tag.target", "lyric.editLine", "menu.lyric.insertLine", "lyric.splitLine", "lyric.joinLine", "lyric.deleteLine", "menu.lyric.moveToTrack", "menu.lyric.seg", "menu.lyric.reading", "menu.lyric.mark", "menu.tag.fill", "tag.shift", "tag.clear", "edit.cut", "edit.copy", "edit.paste", "edit.copyTimes", "edit.pasteTimes"]
    record(win.lyrics_menu(QPoint(10, table.viewport().height() - 5)))
    assert shown[-1] == ["edit.paste", "menu.lyric.insertLine", "file.open", "file.loadAudio"]


@needs_output
def test_audio_waveform_follow_and_surface_keys(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl, t = win.timeline, win.transport
    t.load_path(make_wav(tmp_path / "s.wav", 4.0))
    qtbot.waitUntil(lambda: t.state == "ready", timeout=10_000)
    assert tl.has_wave() and tl.duration() == 4000
    pm = tl.tile(0, tl.view.metrics()["wave"])
    assert pm is not None and not pm.isNull()
    tl.view.repaint()
    # 點波形：跳到那裡
    m = tl.view.metrics()
    x = round(tl.view.x_of(2000))
    qtbot.mouseClick(tl.view, Qt.MouseButton.LeftButton, pos=QPoint(x, m["ruler"] + 5))
    qtbot.waitUntil(lambda: abs(t.position_ms() - 2000) <= tl.mpp + 1, timeout=3000)
    # 跟隨播放頭：放大到一秒多一點，播放時翻頁
    tl.mpp = 1000 / (tl.view.width() - m["label"])
    tl.scroll_to(0)
    t.seek(0)
    qtbot.waitUntil(lambda: t.position_ms() < 5, timeout=3000)
    tl.view.setFocus()
    qtbot.waitUntil(tl.view.hasFocus, timeout=3000)
    # Space 在時間軸上也是播放／暫停（指令面）
    qtbot.keyClick(tl.view, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: tl.t0 > 500, timeout=5000)
    qtbot.keyClick(tl.view, Qt.Key.Key_Space)
    assert not t.playing
    # 下一塊磚先畫好了
    k = int(tl.view.t_of(tl.view.width()) // (512 * tl.mpp)) + 1
    qtbot.waitUntil(lambda: any(key[1] == k for key in tl._tiles), timeout=2000)
    # 方向鍵在時間軸上移動選取
    win.editing.on_click(tl.spans(0, 10_000)[0][2], tl.spans(0, 10_000)[0][3], 0)
    qtbot.keyClick(tl.view, Qt.Key.Key_Right)
    assert win.document.session.selection[2] == 1


def test_repaint_stays_fast_with_many_units(qtbot, language, tmp_path):
    # 400 行 × 10 個單位（假名，不是歌詞）；SP4 的門檻：p95 < 16 ms
    lines = []
    t = 1000
    for _ in range(400):
        tags = []
        for k in range(10):
            tags.append(f"<{t // 60000:02d}:{t // 1000 % 60:02d}.{t % 1000 // 10:02d}>{'あいうえおかきくけこ'[k]}")
            t += 300
        lines.append(f"[{(t - 3000) // 60000:02d}:{(t - 3000) // 1000 % 60:02d}.{(t - 3000) % 1000 // 10:02d}]" + "".join(tags))
        t += 500
    win = open_window(qtbot, language, tmp_path, "\n".join(lines) + "\n")
    tl = win.timeline
    tl.mpp = 5.0
    # 真的有東西畫（高度是 0 時重繪不花時間，量不到）
    assert tl.view.height() > tl.view.lanes_top() and len(tl.spans(0, 10_000)) > 20
    # 視窗其他部分（歌詞表、各面板）還沒畫的更新，會在第一次 repaint 時一起畫掉（剖析看得到歌詞表的 data
    # 被叫了幾千次）：先讓它們畫完，量的才只有時間軸自己
    qtbot.wait(50)
    tl.view.repaint()
    times = []
    for i in range(30):
        tl.scroll_to(i * 2000.0)
        tl._revision += 1
        a = time.perf_counter()
        tl.view.repaint()
        times.append((time.perf_counter() - a) * 1000)
    p95 = statistics.quantiles(times, n=20)[-1]
    print(f"重繪 p95 {p95:.2f} ms、最大 {max(times):.2f} ms")
    assert p95 < 16.0, times


@needs_output
def test_snap_to_zero_crossing(qtbot, language, tmp_path):
    import math
    import struct
    import wave

    win = open_window(qtbot, language, tmp_path)
    tl, t = win.timeline, win.transport
    # 100 Hz 的正弦波：每 5 ms 過一次零
    path = tmp_path / "sine.wav"
    rate = 48_000
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"".join(struct.pack("<h", int(12000 * math.sin(2 * math.pi * 100 * i / rate))) for i in range(rate)))
    t.load_path(path)
    qtbot.waitUntil(lambda: t.state == "ready", timeout=10_000)
    # 關著：照原本的時間
    assert tl.snap(111.0) == 111.0
    win.commands.action("view.timeline.snap.zeroCrossing").setChecked(True)
    assert abs(tl.snap(111.0) - 110.0) < 0.1
    assert abs(tl.snap(113.4) - 115.0) < 0.1
