"""演唱者的標示（singer-display §4）：交給核心 `display`／`display_scene` 的參數。
桌面歌詞與 Studio 預覽共用。

- `[overlay] singer_style`：`plate_color`（名牌＋顏色，預設）｜`plate`（只有名牌）｜`color`（只用顏色）｜`text`（照原文字）。
- `[overlay] singer_single`：整首只有一位演唱者時也標（預設關）。
- `[overlay] singer_plates`：多人同唱的名牌 `stack`（各自一個，預設）｜`merged`（合成一個）。
- `[overlay] singer_chorus_color`：合唱色；`[overlay.singer_colors]`：名字 → 顏色。第一位的顏色是你的已唱色。
- 樣式包可以設合唱色與色盤（`singer_palette`：第一位以外依序用的顏色；沒設時用內建的）。
"""

from karastella_qt.i18n import translate

STYLES = ("plate_color", "plate", "color", "text")
PLATES = ("stack", "merged")
CHORUS_DEFAULT = "#ffc20e"


def style_labels():
    """設定畫面的選項（值, 顯示文字）。"""
    return (
        ("plate_color", translate("LyricsSettings", "名牌＋顏色")),
        ("plate", translate("LyricsSettings", "只有名牌")),
        ("color", translate("LyricsSettings", "只用顏色")),
        ("text", translate("LyricsSettings", "依原文字")),
    )


def plates_labels():
    return (
        ("stack", translate("LyricsSettings", "各自一個（上下疊）")),
        ("merged", translate("LyricsSettings", "合成一個（合唱色）")),
    )


def plate_ruby_labels():
    """名牌讀音大小的四檔（值, 顯示文字）：名字字級的倍數，0＝不顯示（singer-display §3.7）。"""
    return (
        (0.0, translate("LyricsSettings", "不顯示")),
        (0.45, translate("LyricsSettings", "小（0.45 倍）")),
        (0.55, translate("LyricsSettings", "標準（0.55 倍）")),
        (0.7, translate("LyricsSettings", "大（0.7 倍）")),
    )


def _hex(v):
    return isinstance(v, str) and len(v) == 7 and v[0] == "#" and all(c in "0123456789abcdefABCDEF" for c in v[1:])


# 高對比時不用演唱者的顏色（字色一律照系統），換成不靠顏色也分得出的標示（PV-358）
HIGH_CONTRAST_STYLE = {"plate_color": "plate", "color": "text"}


def options(conf, high_contrast=False):
    """`conf(key)` 給分層後的值。`high_contrast`：高對比開著時演唱者不用顏色區分（名牌照留、「只用顏色」改成照原文字）。"""
    from karastella_qt.render.style import KTV

    style = conf("overlay.singer_style")
    if high_contrast:
        style = HIGH_CONTRAST_STYLE.get(style, style) if style in STYLES else "plate"
    plates = conf("overlay.singer_plates")
    chorus = conf("overlay.singer_chorus_color")
    sweep = conf("overlay.sweep_colors")
    sung = sweep.get("sung") if isinstance(sweep, dict) else None
    table = conf("overlay.singer_colors")
    colors = {str(k): v for k, v in table.items() if _hex(v)} if isinstance(table, dict) else {}
    palette = conf("overlay.singer_palette")
    return {
        "singer_style": style if style in STYLES else "plate_color",
        "singer_single": conf("overlay.singer_single") is True,
        "singer_merged": plates == "merged",
        "singer_first": sung if _hex(sung) else KTV["sung"],
        "singer_chorus": chorus if _hex(chorus) else CHORUS_DEFAULT,
        "singer_colors": colors,
        "singer_palette": [c for c in palette if _hex(c)] if isinstance(palette, list) else [],
    }
