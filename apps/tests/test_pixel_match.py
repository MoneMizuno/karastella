"""預覽與桌面歌詞像素比對。

同一份顯示視圖、同樣的大小與樣式：Studio 的即時預覽（停靠在主視窗裡的容器）與桌面歌詞的視窗（同一個渲染模組，
桌面歌詞的旗標）各畫一次，讀兩個**程式自己的視窗**的繪製結果（`QQuickWindow.grabWindow`；不截取螢幕）逐像素比。
差異只容許反鋸齒：每個像素每個色版差 ≤ 32，而且差超過 8 的像素 ≤ 0.5%。比對時兩邊用同一個底色（桌面歌詞平常是透明的）。
offscreen 平台沒有字型與真的繪製，跳過。每個螢幕各比一次（縮放不同的螢幕也要一樣；螢幕不夠的那一項略過）。
"""

import os

import pytest
from test_render import wait

pytestmark = pytest.mark.skipif(os.environ.get("QT_QPA_PLATFORM") == "offscreen", reason="offscreen 沒有真的繪製")

W, H = 900, 260


def scene():
    def u(text, font, start, end, ruby=None):
        d = {"runs": [{"text": text, "font": font}], "start": start, "end": end}
        if ruby:
            d["ruby"] = ruby
        return d

    rb = [{"from": 0, "to": 1, "runs": [{"text": "ほし", "font": "ja"}], "segs": [{"text": "ほし", "start": 0, "end": 500}]}]
    return {
        "v": 2,
        "reserve": {"main_reading": 0, "ruby": 1, "simultaneous": 0, "simultaneous_reading": 0},
        "rows": [
            {"role": "main", "units": [u("星", "ja", 0, 500, rb), u("の", "ja", 500, 900), u("歌", "ja", 900, 1500), u(" Stella", "latin", 1500, 2500)]},
            {"role": "translation", "units": [u("Song of the stars", "latin", None, None)]},
        ],
    }


def compare(a, b):
    """（最大差, 差超過 8 的像素比例）。"""
    assert a.size() == b.size(), (a.size(), b.size())
    worst = 0
    big = 0
    n = a.width() * a.height()
    for y in range(a.height()):
        for x in range(a.width()):
            p, q = a.pixelColor(x, y), b.pixelColor(x, y)
            d = max(abs(p.red() - q.red()), abs(p.green() - q.green()), abs(p.blue() - q.blue()))
            worst = max(worst, d)
            if d > 8:
                big += 1
    return worst, big / n


def ink(img):
    return sum(1 for y in range(0, img.height(), 2) for x in range(0, img.width(), 2) if img.pixelColor(x, y).lightness() > 128)


@pytest.mark.parametrize("screen_index", [0, 1])
def test_preview_and_desktop_lyrics_draw_the_same(qtbot, tmp_path, screen_index):
    from karastella_lyrics.overlay import Overlay
    from karastella_qt.render.host import RenderHost
    from karastella_qt.render.style import KTV
    from PySide6.QtGui import QColor, QGuiApplication
    from PySide6.QtWidgets import QWidget

    screens = QGuiApplication.screens()
    if screen_index >= len(screens):
        pytest.skip("這台只有一個螢幕")
    area = screens[screen_index].availableGeometry()
    bg = QColor(*KTV["background"])
    # Studio 的預覽：停靠在一般視窗裡的容器
    preview = RenderHost()
    holder = QWidget()
    qtbot.addWidget(holder)
    box = preview.widget(holder)
    box.setGeometry(0, 0, W, H)
    holder.setGeometry(area.x() + 40, area.y() + 40 + H + 40, W, H)
    holder.show()
    preview.set_style(bg, QColor(KTV["text"]), QColor(KTV["sung"]))
    preview.root.setProperty("alignBottom", True)
    # 桌面歌詞：同一個渲染模組＋桌面歌詞的旗標（比對時暫時用同一個底色）
    ov = Overlay()
    try:
        ov.host.set_style(bg, QColor(KTV["text"]), QColor(KTV["sung"]))
        ov.view.setGeometry(area.x() + 40, area.y() + 40, W, H)
        ov.view.show()
        qtbot.waitUntil(lambda: ov.view.isExposed() and preview.view.isExposed(), timeout=5000)
        qtbot.waitUntil(lambda: ov.view.screen() is screens[screen_index] and holder.screen() is screens[screen_index], timeout=3000)
        for h in (preview, ov.host):
            h.show(scene(), 1000, False)
        wait(300)
        a = preview.view.grabWindow()
        b = ov.view.grabWindow()
        a.save(str(tmp_path / "preview.png"))
        b.save(str(tmp_path / "overlay.png"))
        # 真的畫出字了（不是兩張空白一樣）
        assert ink(a) > 200 and ink(b) > 200
        # 兩邊都照那個螢幕的縮放畫
        assert a.devicePixelRatio() == b.devicePixelRatio() == pytest.approx(screens[screen_index].devicePixelRatio())
        worst, ratio = compare(a, b)
        assert worst <= 32 and ratio <= 0.005, (worst, ratio)
    finally:
        ov.close()
        import shiboken6

        if shiboken6.isValid(preview.view):
            preview.view.close()


# 套用樣式包時也一樣：Studio 的主視窗與桌面歌詞各自照
# 自己的流程載入同一個樣式包（分層、字型、對齊、掃光、陰影、外框、字距），交給畫面端的輸入要一樣、畫出來也要一樣
SKIN = """[skin]
format = 1
name = "Pix"
[overlay]
align = "left"
sweep_easing = "ease"
sweep_colors = { unsung = "#e0f0ff", sung = "#ff6020" }
[overlay.fonts.main]
size = 56
weight = 700
outline = "#301000"
letter_spacing = 2
shadow = "#000000"
shadow_alpha = 80
shadow_dx = 3
shadow_dy = 3
[overlay.fonts.ruby]
color = "#ffe080"
shadow = "#000000"
[overlay.fonts.translation]
size = 30
color = "#c0ffc0"
"""


@pytest.mark.parametrize("screen_index", [0, 1])
def test_a_skin_looks_the_same_in_the_preview_and_the_desktop_lyrics(qtbot, tmp_path, monkeypatch, language, screen_index):
    from types import SimpleNamespace

    from karastella_lyrics.app import Lyrics
    from karastella_qt.render.style import KTV
    from karastella_qt.settings import Settings
    from karastella_studio.app import build_main_window
    from PySide6.QtGui import QColor, QGuiApplication

    screens = QGuiApplication.screens()
    if screen_index >= len(screens):
        pytest.skip("這台只有一個螢幕")
    area = screens[screen_index].availableGeometry()
    language("zh-Hant-TW")
    work = tmp_path / "work"
    (work / "skins" / "Pix").mkdir(parents=True)
    (work / "skins" / "Pix" / "skin.toml").write_text(SKIN, encoding="utf-8")
    settings = Settings(tmp_path / "config")
    # 逐像素一致只在「外觀跟隨＋和桌面歌詞同大」時成立（studio-ergonomics §2）
    assert settings.save({"overlay.skin": "Pix", "preview.size": "overlay"}).ok
    # Studio：主視窗的即時預覽（停靠的容器）
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    monkeypatch.setattr(win, "workdir", SimpleNamespace(path=work, usable=True), raising=False)
    win.setGeometry(area.x() + 20, area.y() + 40, min(1300, area.width() - 40), min(800, area.height() - 80))
    win.show()
    p = win.preview
    p.apply_fonts()
    p._apply_look()
    assert p.skin is not None and p.skin.id == "Pix"
    # 桌面歌詞
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=work, tray=False)
    try:
        assert lyr.skin.id == "Pix"
        ph, lh = p.host, lyr.overlay.host
        # 交給畫面端的輸入一樣
        assert ph.styles == lh.styles
        assert ph.styles["main"]["shadow"] and ph.styles["main"]["weight"] == 700
        for prop in ("textColor", "sungColor", "align", "sweepEasing", "fontSize"):
            assert ph.root.property(prop) == lh.root.property(prop), prop
        assert lh.root.property("align") == "left" and lh.root.property("sweepEasing") == "ease"
        # 畫出來一樣：大小、對齊方向、底色和預覽一樣（桌面歌詞的視窗高度平常跟著內容：比對時不讓它重排）
        qtbot.waitUntil(lambda: ph.view.isExposed(), timeout=5000)
        size = ph.view.size()
        lyr.overlay.show()
        lyr.overlay._placed = False
        lyr.overlay.view.setGeometry(area.x() + 40, area.y() + 60, size.width(), size.height())
        lh.root.setProperty("alignBottom", ph.root.property("alignBottom"))
        bg = QColor(*KTV["background"])
        lyr.overlay.view.setColor(bg)
        qtbot.waitUntil(lambda: lyr.overlay.view.isExposed(), timeout=5000)
        qtbot.waitUntil(lambda: lyr.overlay.view.screen() is screens[screen_index] and ph.view.screen() is screens[screen_index], timeout=3000)
        qtbot.waitUntil(lambda: lyr.overlay.view.size() == size, timeout=3000)
        for h in (ph, lh):
            h.show(scene(), 1000, False)
        wait(300)
        a = ph.view.grabWindow()
        b = lyr.overlay.view.grabWindow()
        a.save(str(tmp_path / "preview.png"))
        b.save(str(tmp_path / "overlay.png"))
        assert ink(a) > 100 and ink(b) > 100
        worst, ratio = compare(a, b)
        assert worst <= 32 and ratio <= 0.005, (worst, ratio)
    finally:
        lyr.close()
