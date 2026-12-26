"""桌面歌詞在多個螢幕、不同縮放上的位置（design/lyrics-ui §3.1「位置與螢幕」；PV-88）。

螢幕不到兩個時整份略過。僅讀取視窗自己的位置與它所在的螢幕，不截取畫面。
縮放不同的螢幕在 Qt 的邏輯座標裡可能不相接（例：200% 的螢幕在左邊時，左緣是實體像素、寬度是邏輯像素），
所以每一項都核對視窗真的落在選的那個螢幕上（`QWindow.screen`），不只比座標。
"""

import pytest
from PySide6.QtGui import QGuiApplication

@pytest.fixture
def lyr(qapp, tmp_path):
    if len(QGuiApplication.screens()) < 2:
        pytest.skip("這台只有一個螢幕")
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    lyr.close()


def screens():
    return QGuiApplication.screens()


def inside(g, a):
    return a.contains(g.topLeft()) and a.contains(g.bottomRight())


def shown_on(qtbot, lyr, screen):
    view = lyr.overlay.view
    view.show()
    qtbot.waitUntil(lambda: view.screen() is screen, timeout=3000)
    return view.geometry()


@pytest.mark.parametrize("anchor", ["bottom", "top_left", "top_right", "center", "bottom_right"])
def test_each_screen_each_anchor_lands_on_that_screen(qtbot, lyr, anchor):
    assert lyr.settings.save({"overlay.layout.anchor": anchor}).ok
    for s in screens():
        lyr.set_screen(s)
        g = shown_on(qtbot, lyr, s)
        a = s.availableGeometry()
        assert inside(g, a), (anchor, s.name(), g, a)
        assert g.width() == min(1600, a.width() - 96)
        assert lyr.overlay.view.devicePixelRatio() == pytest.approx(s.devicePixelRatio())
    lyr.overlay.view.hide()


def test_screen_choice_survives_restart(qtbot, lyr):
    from karastella_lyrics.app import Lyrics
    from karastella_lyrics.overlay import screen_id

    other = next(s for s in screens() if s is not QGuiApplication.primaryScreen())
    lyr.set_screen(other)
    # 設定在背景排隊寫：讀檔之前先等寫完
    lyr.flush_settings()
    assert lyr.settings.load().get("overlay.layout.monitor") == screen_id(other)
    again = Lyrics(lyr.settings, None, None, None, workdir=None, tray=False)
    try:
        assert again.overlay.target_screen() is other
        g = shown_on(qtbot, again, other)
        assert inside(g, other.availableGeometry())
    finally:
        again.close()


def test_dragged_positions_are_kept_per_screen(qtbot, lyr):
    from karastella_lyrics.overlay import screen_id

    first, second = screens()[0], screens()[1]
    want = {}
    for s, (dx, dy) in ((first, (30, 40)), (second, (50, 60))):
        lyr.set_screen(s)
        shown_on(qtbot, lyr, s)
        a = s.availableGeometry()
        lyr.overlay.set_interactive(True)
        lyr.overlay.begin_grab()
        lyr.overlay.view.setPosition(a.x() + dx, a.y() + dy)
        want[screen_id(s)] = [dx, dy]
        qtbot.waitUntil(lambda w=dict(want): lyr.settings.load().get("overlay.layout.positions") == w, timeout=3000)
        lyr.overlay.set_interactive(False)
    # 換回第一個螢幕：用它自己記住的位置
    lyr.set_screen(first)
    g = shown_on(qtbot, lyr, first)
    a = first.availableGeometry()
    assert (g.x() - a.x(), g.y() - a.y()) == (30, 40)
    lyr.overlay.view.hide()


def test_text_size_follows_logical_pixels_on_each_screen(qtbot, lyr):
    """字級是邏輯像素：在 200% 的螢幕上畫得更細，但邏輯大小一樣（不會小一半或大一倍）。"""
    sizes = set()
    for s in screens():
        lyr.set_screen(s)
        g = shown_on(qtbot, lyr, s)
        sizes.add((g.height(), lyr.overlay.host.main_px()))
    assert len(sizes) == 1
    lyr.overlay.view.hide()


def test_dragged_to_another_screen_it_stays_there_after_a_relayout(qtbot, lyr):
    """互動模式中拖到另一個螢幕，關掉互動模式、換歌（重排位置）之後還在那裡：那個螢幕記成要顯示的螢幕，
    位置照它換算（原本照主螢幕換算，換歌時飛回主螢幕）。"""
    from karastella_lyrics.overlay import screen_id

    primary = QGuiApplication.primaryScreen()
    other = next(s for s in screens() if s is not primary)
    lyr.set_screen(primary)
    shown_on(qtbot, lyr, primary)
    lyr.overlay.set_interactive(True)
    a = other.availableGeometry()
    lyr.overlay.begin_grab()
    lyr.overlay.view.setPosition(a.x() + 40, a.y() + 30)
    qtbot.waitUntil(lambda: (lyr.settings.load().get("overlay.layout.positions") or {}).get(screen_id(other)) == [40, 30], timeout=3000)
    # 位置與螢幕各自停下來 0.5 秒後存，先後不一定
    qtbot.waitUntil(lambda: lyr.settings.load().get("overlay.layout.monitor") == screen_id(other), timeout=3000)
    lyr.overlay.set_interactive(False)
    # 換歌時會重排位置
    lyr.overlay.place()
    g = shown_on(qtbot, lyr, other)
    assert (g.x() - a.x(), g.y() - a.y()) == (40, 30)
    lyr.overlay.view.hide()


def test_settings_dialog_reopens_on_the_screen_you_left_it(qtbot, lyr):
    """桌面歌詞設定：在每個螢幕上關掉，重開時在同一個螢幕、同一個地方，整個（含標題列）在可用範圍裡
    （settings §9.2； 設定視窗超出螢幕）。"""
    for screen in screens():
        dlg = lyr.open_settings()
        qtbot.addWidget(dlg)
        avail = screen.availableGeometry()
        dlg.setGeometry(avail.left() + 60, avail.top() + 80, min(640, avail.width() - 120), min(420, avail.height() - 160))
        qtbot.waitUntil(lambda d=dlg, s=screen: d.windowHandle() is not None and d.windowHandle().screen() is s, timeout=3000)
        qtbot.waitUntil(lambda d=dlg, a=avail: inside(d.frameGeometry(), a), timeout=3000)
        want = dlg.geometry()
        dlg.reject()
        again = lyr.open_settings()
        qtbot.addWidget(again)
        qtbot.waitUntil(lambda d=again, s=screen: d.windowHandle() is not None and d.windowHandle().screen() is s, timeout=3000)
        qtbot.waitUntil(lambda d=again, w=want: d.geometry() == w, timeout=3000)
        assert inside(again.frameGeometry(), avail)
        again.reject()
