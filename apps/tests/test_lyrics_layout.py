"""桌面歌詞的位置與螢幕（design/lyrics-ui §3.1「位置與螢幕」；PV-88）：錨點、邊距、最大寬度、行距；拖移過的位置依螢幕記住、
優先於錨點、「回到錨點位置」拿掉；螢幕依識別記住。換螢幕、不同縮放的情況在 `test_lyrics_multiscreen.py`（螢幕不到兩個時略過）。
僅讀取視窗自己的位置，不截取畫面。"""

import pytest


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    dlg = getattr(lyr, "settings_dialog", None)
    if dlg is not None and dlg.isVisible():
        dlg.reject()
    lyr.close()


def geo(lyr):
    g = lyr.overlay.view.geometry()
    return g.x(), g.y(), g.width(), g.height()


def screen_geo(lyr):
    a = lyr.overlay.target_screen().availableGeometry()
    return a.x(), a.y(), a.width(), a.height()


def test_default_is_bottom_centre(lyr):
    lyr.overlay.place()
    x, y, w, h = geo(lyr)
    sx, sy, sw, sh = screen_geo(lyr)
    assert w == min(1600, sw - 96)
    assert x == sx + (sw - w) // 2
    assert y == sy + sh - 48 - h
    assert lyr.overlay.host.root.property("alignBottom") is True


@pytest.mark.parametrize(("anchor", "fx", "fy", "bottom"), [
    ("top_left", "l", "t", False), ("top_right", "r", "t", False), ("center", "c", "c", True), ("bottom_left", "l", "b", True),
])
def test_anchor_margin_and_width(lyr, anchor, fx, fy, bottom):
    assert lyr.settings.save({"overlay.layout.anchor": anchor, "overlay.layout.margin": 20, "overlay.layout.max_width": 800, "overlay.layout.line_spacing": 14}).ok
    lyr.apply_settings(["overlay.layout.anchor"])
    x, y, w, h = geo(lyr)
    sx, sy, sw, sh = screen_geo(lyr)
    assert w == min(800, sw - 40)
    assert x == {"l": sx + 20, "r": sx + sw - 20 - w, "c": sx + (sw - w) // 2}[fx]
    assert y == {"t": sy + 20, "b": sy + sh - 20 - h, "c": sy + (sh - h) // 2}[fy]
    assert lyr.overlay.host.root.property("alignBottom") is bottom
    assert lyr.overlay.host.root.property("lineSpacing") == 14


def test_dragged_position_is_remembered_per_screen_and_back_to_anchor(qtbot, lyr):
    from karastella_lyrics.overlay import screen_id

    lyr.overlay.place()
    sx, sy, _sw, _sh = screen_geo(lyr)
    # 互動模式中被拖移（直接移動視窗，代替拖移）
    lyr.overlay.set_interactive(True)
    lyr.overlay.begin_grab()
    lyr.overlay.view.setPosition(sx + 30, sy + 40)
    qtbot.waitUntil(lambda: lyr.settings.load().get("overlay.layout.positions") is not None, timeout=3000)
    sid = screen_id(lyr.overlay.target_screen())
    assert lyr.settings.load().get("overlay.layout.positions") == {sid: [30, 40]}
    lyr.overlay.set_interactive(False)
    # 重開（新的執行個體）也在那裡
    from karastella_lyrics.app import Lyrics

    again = Lyrics(lyr.settings, None, None, None, workdir=None, tray=False)
    try:
        again.overlay.place()
        assert geo(again)[:2] == (sx + 30, sy + 40)
        # 回到錨點位置（設定畫面），按確定
        dlg = again.open_settings()
        qtbot.addWidget(dlg)
        dlg.back_to_anchor()
        _x, y, _w, h = geo(again)
        assert y == sy + screen_geo(again)[3] - 48 - h
        dlg.accept()
        assert lyr.settings.load().get("overlay.layout.positions") is None
    finally:
        again.close()


def test_unknown_monitor_falls_back_to_primary(lyr):
    from PySide6.QtGui import QGuiApplication

    assert lyr.settings.save({"overlay.layout.monitor": "nope|nope|nope"}).ok
    assert lyr.overlay.target_screen() is QGuiApplication.primaryScreen()


def test_choosing_a_screen_remembers_its_identity(lyr):
    from karastella_lyrics.overlay import screen_id
    from PySide6.QtGui import QGuiApplication

    s = QGuiApplication.screens()[0]
    lyr.set_screen(s)
    # 設定在背景排隊寫：讀檔之前先等寫完
    lyr.flush_settings()
    assert lyr.settings.load().get("overlay.layout.monitor") == screen_id(s)
    assert lyr.overlay.target_screen() is s


def test_position_page_live_and_cancel(qtbot, lyr):
    lyr.overlay.place()
    before = geo(lyr)
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("position")
    # 示範文字開著時桌面歌詞一定顯示；改邊距立即移動
    dlg.widgets["overlay.layout.margin"].setValue(100)
    assert geo(lyr)[1] == screen_geo(lyr)[1] + screen_geo(lyr)[3] - 100 - geo(lyr)[3]
    dlg.reject()
    assert geo(lyr) == before
    assert lyr.settings.load().get("overlay.layout.margin") is None


def test_interactive_mode_stays_on_by_default_and_across_tracks(qtbot, lyr):
    """互動模式預設不自動結束（PV-94； 閒置 30 秒自動結束「怪怪的」）；換歌也不會關掉。
    設了秒數時，閒置那麼久才回到穿透。"""
    lyr.overlay.place()
    lyr.overlay.set_interactive(True)
    assert not lyr.overlay._idle.isActive()
    lyr.on_state("play", 0)
    lyr.on_track({"path": "C:\nowhere\a.mp3", "title": "a"})
    lyr.on_track({"path": "C:\nowhere\b.mp3", "title": "b"})
    qtbot.wait(50)
    assert lyr.overlay.interactive
    # 設了 1 秒：閒置 1 秒後回到穿透
    assert lyr.settings.save({"overlay.interactive_timeout_s": 1}).ok
    lyr.apply_settings(["overlay.interactive_timeout_s"])
    assert lyr.overlay._idle.isActive()
    qtbot.waitUntil(lambda: not lyr.overlay.interactive, timeout=3000)
