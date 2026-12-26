"""高對比時的演唱者標示（singer-display §6「高對比的畫法」；PV-358）：
名牌改用系統色、歌詞不靠演唱者的顏色區分（名牌＋顏色→只有名牌、只用顏色→照原文字）；關掉高對比就回來。"""

import pytest
from karastella_qt.render import singers


def conf_of(values):
    return lambda key: values.get(key)


@pytest.mark.parametrize(
    ("style", "normal", "contrast"),
    [("plate_color", "plate_color", "plate"), ("color", "color", "text"), ("plate", "plate", "plate"), ("text", "text", "text"), (None, "plate_color", "plate")],
)
def test_style_without_colors_in_high_contrast(style, normal, contrast):
    c = conf_of({"overlay.singer_style": style})
    assert singers.options(c)["singer_style"] == normal
    assert singers.options(c, high_contrast=True)["singer_style"] == contrast


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    lyr.close()


def test_plates_use_system_colors_in_high_contrast(lyr):
    from PySide6.QtGui import QGuiApplication, QPalette

    root = lyr.overlay.host.root
    lyr.pending = {"overlay.high_contrast": "off"}
    lyr.apply_settings(["overlay.high_contrast"])
    assert root.property("plateColors") is None
    lyr.pending = {"overlay.high_contrast": "on"}
    lyr.apply_settings(["overlay.high_contrast"])
    pal = QGuiApplication.palette()
    got = root.property("plateColors")
    got = got.toVariant() if hasattr(got, "toVariant") else got
    assert got == {
        "bg": pal.color(QPalette.ColorRole.Highlight).name(),
        "fg": pal.color(QPalette.ColorRole.HighlightedText).name(),
        "border": pal.color(QPalette.ColorRole.WindowText).name(),
    }
    lyr.pending = {"overlay.high_contrast": "off"}
    lyr.apply_settings(["overlay.high_contrast"])
    assert root.property("plateColors") is None
    lyr.pending = {}
