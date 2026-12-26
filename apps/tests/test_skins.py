"""樣式包：內建的兩個、分層合併、系統色、桌面歌詞換樣式包與熱重載、壞的樣式包保留上一個。
只在 tmp_path 底下動；不改你的系統設定。"""

import pytest
from PySide6.QtGui import QGuiApplication, QPalette


def test_ktv_classic_equals_the_built_in_defaults(qapp):
    """KTV 經典的 skin.toml 每個鍵都和程式裡的內建預設一樣（沒換過樣式包的人畫面不會變）。"""
    from karastella_lyrics import overlay as ov
    from karastella_qt import skinpack
    from karastella_qt.render import style

    e = skinpack.load(skinpack.DEFAULT_ID, None)
    assert e.error is None, e.error
    o = e.overlay
    assert o["sweep_colors"] == {"unsung": style.KTV["text"], "sung": style.KTV["sung"]}
    main = o["fonts"]["main"]
    # 字重不寫進內建樣式包：沒設時照字型風格與平台的預設（PV-413）
    assert main == {"size": style.FONT_BASE, "outline": style.DEFAULT_OUTLINE, "letter_spacing": 0}
    assert set(o["fonts"]) == {"main"}, "其他角色照比例跟著主歌詞，不能寫死"
    assert o["layout"] == {
        "anchor": ov.DEFAULT_ANCHOR,
        "margin": ov.MARGIN_PX,
        "max_width": ov.MAX_WIDTH_PX,
        "line_spacing": ov.LINE_SPACING_PX,
    }
    assert o["opacity"] == 100 and o["window_background"] == "system:window"
    assert not e.notes, e.notes


def test_minimal_window_follows_the_system_palette(qapp):
    from karastella_qt import skinpack

    e = skinpack.load("builtin:minimal-window", None)
    assert e.error is None, e.error
    pal = QGuiApplication.palette()
    colors = skinpack.layer(e.overlay, "sweep_colors", None)
    assert colors == {"unsung": pal.color(QPalette.ColorRole.WindowText).name(), "sung": pal.color(QPalette.ColorRole.Highlight).name()}
    assert skinpack.layer(e.overlay, "window_background", None) == pal.color(QPalette.ColorRole.Window).name()
    fonts = skinpack.layer(e.overlay, "fonts", None)
    assert all(fonts[r]["outline"] == "" for r in ("main", "ruby", "simultaneous", "translation"))


def test_layering_merges_key_by_key():
    from karastella_qt import skinpack

    skin = {
        "fonts": {"main": {"size": 60, "weight": 700}, "ruby": {"color": "#112233"}},
        "sweep_colors": {"unsung": "#000000", "sung": "#ffffff"},
        "script_font_map": {"ja": ["A", "B"], "ko": ["K"]},
        "layout": {"anchor": "top", "margin": 10},
    }
    mine_fonts = {"main": {"size": 30}}
    got = skinpack.layer(skin, "fonts", mine_fonts)
    assert got == {"main": {"size": 30, "weight": 700}, "ruby": {"color": "#112233"}}
    assert skinpack.layer(skin, "sweep_colors", {"sung": "#ff0000"}) == {"unsung": "#000000", "sung": "#ff0000"}
    # 字型表以一種文字為單位整串取代
    assert skinpack.layer(skin, "script_font_map", {"ja": ["Mine"]}) == {"ja": ["Mine"], "ko": ["K"]}
    assert skinpack.layer(skin, "layout", {"margin": 99}) == {"anchor": "top", "margin": 99}
    # 點分隔的子鍵
    assert skinpack.layer(skin, "layout.anchor", None) == "top"
    assert skinpack.layer(skin, "fonts.main", {"weight": 300}) == {"size": 60, "weight": 300}
    # 只屬於你的鍵：樣式包不影響
    assert skinpack.layer({"offset_ms": 50}, "offset_ms", None) is None


@pytest.mark.parametrize(
    ("src", "want"),
    [("Blue", "Blue"), ("  ..hidden. ", "hidden"), ("CON", "_CON"), ("a/b:c", "abc"), ("PROGRA~1", "PROGRA-1"), ("...", "skin")],
)
def test_folder_names_are_cleaned(src, want):
    from karastella_qt import skinpack

    assert skinpack.folder_name(src) == want
