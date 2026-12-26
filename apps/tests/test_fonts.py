"""依文字系統換字型（字型與語系自動切換）。

- 字型表：預設清單只用有裝的、你自己設但沒裝的要記下、`zh` 當繁中、emoji 用系統的彩色字型。
- 實際用哪個字型：用同一個 `QFont`（一串字型）經 `QTextLayout` 排版，讀 `glyphRuns` 的 `rawFont`——
  日文的漢字用日文字型、繁中與簡中各用各的、缺字照清單往下找。依這台裝的字型決定，沒裝的就跳過那一項。
- 畫面：WipeLine 的每一段拿到的就是這個字型清單。
"""

import pytest
from karastella_qt.render.fonts import DEFAULT_MAP, FontTable
from test_render import host, wait  # noqa: F401 — 共用的 fixture


def installed():
    from PySide6.QtGui import QFontDatabase

    return set(QFontDatabase.families())


def used_families(font, text):
    """排版後實際用到的字型（依出現順序、去重）。"""
    from PySide6.QtGui import QTextLayout

    layout = QTextLayout(text, font)
    layout.beginLayout()
    layout.createLine()
    layout.endLayout()
    out = []
    for run in layout.glyphRuns():
        name = run.rawFont().familyName()
        if name not in out:
            out.append(name)
    return out


def need(*names):
    have = installed()
    for n in names:
        if n not in have:
            pytest.skip(f"這台沒有 {n}")


def test_defaults_skip_fonts_that_are_not_installed_without_a_notice(qtbot):
    t = FontTable(installed={"Yu Gothic UI", "Microsoft JhengHei", "Malgun Gothic"}, platform="win32")
    assert t.families("ja") == ["Yu Gothic UI"]
    assert t.families("zh-Hant") == ["Microsoft JhengHei"]
    assert t.families("zh-Hans") == []
    assert t.families("ko") == ["Malgun Gothic"]
    assert t.families("latin") == [] and t.families("other") == []
    # 核心已定好 zh 的去處；萬一還有就當繁中
    assert t.families("zh") == t.families("zh-Hant")
    # emoji 用系統的彩色 emoji 字型（這裡假裝沒裝）
    assert t.families("emoji") == []
    assert t.missing_fonts == []
    assert t.qfont("ja").families() == ["Yu Gothic UI"]
    assert DEFAULT_MAP["ja"][0] == "Noto Sans JP"


def test_your_own_fonts_replace_the_default_and_missing_ones_are_reported(qtbot):
    t = FontTable(
        user_map={"ja": ["Meiryo", "No Such Font", "Meiryo", "", 5], "latin": ["Segoe UI"], "klingon": ["X"], "ko": "Malgun Gothic"},
        installed={"Meiryo", "Segoe UI", "Malgun Gothic", "Yu Gothic UI"},
        platform="win32",
    )
    assert t.families("ja") == ["Meiryo"]
    assert t.families("latin") == ["Segoe UI"]
    # 不是清單的照預設
    assert t.families("ko") == ["Malgun Gothic"]
    assert t.missing_fonts == [("ja", "No Such Font")]


def test_emoji_uses_the_platform_color_font(qtbot):
    assert FontTable(installed={"Segoe UI Emoji"}, platform="win32").families("emoji") == ["Segoe UI Emoji"]
    assert FontTable(installed={"Apple Color Emoji"}, platform="darwin").families("emoji") == ["Apple Color Emoji"]
    assert FontTable(installed={"Noto Color Emoji"}, platform="linux").families("emoji") == ["Noto Color Emoji"]


def test_japanese_and_chinese_kanji_use_their_own_fonts(qtbot):
    t = FontTable()
    ja, hant, hans = t.families("ja"), t.families("zh-Hant"), t.families("zh-Hans")
    if not (ja and hant and hans):
        pytest.skip("這台缺日文、繁中或簡中的字型")
    kanji = "直骨道"  # 同一串漢字
    assert used_families(t.qfont("ja"), kanji) == [ja[0]]
    assert used_families(t.qfont("zh-Hant"), kanji) == [hant[0]]
    assert used_families(t.qfont("zh-Hans"), kanji) == [hans[0]]
    assert len({ja[0], hant[0], hans[0]}) == 3


def test_a_missing_font_or_glyph_falls_through_the_list_in_order(qtbot):
    need("Segoe UI", "Yu Gothic UI", "Microsoft JhengHei")
    t = FontTable(user_map={"ja": ["No Such Font", "Segoe UI", "Yu Gothic UI", "Microsoft JhengHei"]})
    # 第一個沒裝；Segoe UI 有拉丁字、沒有假名與漢字 → 下一個是 Yu Gothic UI（不是更後面的繁中字型）
    assert t.families("ja") == ["Segoe UI", "Yu Gothic UI", "Microsoft JhengHei"]
    assert used_families(t.qfont("ja"), "A") == ["Segoe UI"]
    assert used_families(t.qfont("ja"), "かな漢") == ["Yu Gothic UI"]
    assert t.missing_fonts == [("ja", "No Such Font")]


def test_glyphs_no_font_in_the_list_has_are_reported_once_per_script(qtbot):
    need("Segoe UI")
    t = FontTable(user_map={"ko": ["Segoe UI"]})
    seen = []
    t.on_missing_glyph = lambda code, fams: seen.append((code, fams))
    t.check("latin", "abc")
    t.check("ko", "abc")
    assert seen == [] and t.missing_glyphs == set()
    t.check("ko", "한글")
    t.check("ko", "한")
    assert seen == [("ko", ["Segoe UI"])]
    assert t.missing_glyphs == {"ko"}
    # 系統預設（空清單）不查
    t.check("other", "한")
    assert t.missing_glyphs == {"ko"}


def test_each_run_in_the_view_gets_the_font_list_for_its_script(host):  # noqa: F811 — test_render 的 fixture（收尾時把視窗刪乾淨）
    t = FontTable(installed=installed() | {"Fake A", "Fake B"}, user_map={"ja": ["Fake A", "Yu Gothic UI"], "latin": ["Fake B"]})
    host.set_fonts(t)
    scene = {
        "v": 2,
        "rows": [
            {
                "role": "main",
                "units": [
                    {"start": 0, "end": 500, "runs": [{"text": "漢", "font": "ja"}, {"text": "A", "font": "latin"}]},
                    {"start": 500, "end": 900, "runs": [{"text": "か", "font": "ja"}]},
                ],
            }
        ],
    }
    host.show(scene, 0, False)
    row = host.row(0)
    texts = []

    def walk(item):
        if item.metaObject().className().startswith("QQuickText") and item.objectName() != "rubyProbe":
            texts.append(item)
        for c in item.childItems():
            walk(c)

    walk(row)
    # 未唱與已唱兩份，各 3 段；有外框時多一份外框色的材質（PV-417）
    copies = 3 if row.property("outlined") and row.property("outlineWidth") > 0 else 2
    assert len(texts) == 3 * copies
    fams = sorted((x.property("text"), tuple(x.property("font").families()), x.property("font").pixelSize()) for x in texts)
    size = fams[0][2]
    assert size > 0
    assert fams == sorted(
        [("漢", tuple(t.families("ja")), size), ("A", tuple(t.families("latin")), size), ("か", tuple(t.families("ja")), size)] * copies
    )


def test_runs_in_different_fonts_share_one_baseline(host):  # noqa: F811 — test_render 的 fixture
    """同一列裡不同字型的段（中日文＋拉丁字母）照同一條基線排：原本各段照自己的上緣排，拉丁字母的 g、y
    會「飛」起來。量每一段的 y＋baselineOffset 要一樣，而且高度把移下來的段包進去。"""
    t = FontTable(installed=installed())
    host.set_fonts(t)
    scene = {
        "v": 2,
        "rows": [{"role": "main", "units": [
            {"start": 0, "end": 500, "runs": [{"text": "漢字", "font": "ja"}]},
            {"start": 500, "end": 900, "runs": [{"text": "gyp", "font": "latin"}, {"text": "かな", "font": "ja"}]},
        ]}],
    }
    host.show(scene, 0, False)
    wait(50)
    row = host.row(0)
    texts = []

    def walk(item):
        if item.metaObject().className().startswith("QQuickText") and item.objectName() != "rubyProbe" and item.isVisible():
            texts.append(item)
        for c in item.childItems():
            walk(c)

    walk(row)
    assert len(texts) >= 3
    fams = {tuple(x.property("font").families()) for x in texts}
    if len(fams) < 2:
        pytest.skip("這台的拉丁字型和日文字型是同一個，量不出差別")
    baselines = {round(x.property("y") + x.property("baselineOffset"), 1) for x in texts}
    assert len(baselines) == 1, baselines
    bottom = max(x.property("y") + x.property("height") for x in texts)
    assert row.property("bodyHeight") >= bottom - 0.5
