"""角色樣式（style.py；overlay-design §3「角色樣式」、lyrics-ui §3.3；PV-85）。"""

import pytest
from karastella_qt.render.style import FONT_BASE, KTV, clean_role, default_weights, resolve_roles, row_styles, sweep_colors


def test_defaults_follow_the_role_ratios():
    r = resolve_roles()
    assert r["main"]["size"] == FONT_BASE
    assert r["ruby"]["size"] == FONT_BASE * 0.5
    assert r["simultaneous"]["size"] == FONT_BASE * 0.8
    assert r["translation"]["size"] == pytest.approx(FONT_BASE * 0.6)
    assert r["singer"]["size"] == pytest.approx(FONT_BASE * 0.6)
    # 預設字重照字型風格（預設明體包）：主歌詞、ルビ、同時歌詞 900，翻譯與羅馬字 500，名牌 900（PV-413）
    assert all(v["weight"] == (500 if k == "translation" else 900) and v["color"] is None and v["outline"] == "#202020" for k, v in r.items())
    # 系統字型：Windows 700／400／700，Android 全部 400
    assert default_weights("system", "win32") == (700, 400, 700)
    assert default_weights("system", "android") == (400, 400, 400)
    assert default_weights("system", "darwin") == (600, 400, 600)
    assert default_weights("system", "linux") == (700, 400, 700)
    assert default_weights("gothic") == default_weights("custom") == (900, 500, 900)
    s = resolve_roles(None, default_weights("system", "win32"))
    assert (s["main"]["weight"], s["translation"]["weight"], s["singer"]["weight"]) == (700, 400, 700)


# 陰影的預設（PV-102）與主歌詞、同時歌詞的預設外框粗細（PV-439：一律 1.5）
SHADOW = {"shadow": "", "shadow_alpha": 60, "shadow_dx": 2, "shadow_dy": 2, "outline_width": 1.5}


def test_simultaneous_follows_main_except_size():
    r = resolve_roles({"main": {"size": 60, "weight": 700, "color": "#ffeeaa", "outline": ""}})
    assert r["main"] == {"size": 60.0, "weight": 700, "color": "#ffeeaa", "outline": "", "letter_spacing": 0.0, **SHADOW}
    # 沒設的跟著主歌詞，大小是主歌詞的 80%
    assert r["simultaneous"] == {"size": 48.0, "weight": 700, "color": "#ffeeaa", "outline": "", "letter_spacing": 0.0, **SHADOW}
    # 其他角色的大小也跟著主歌詞的大小，但其他欄位不跟
    assert r["ruby"]["size"] == 30.0 and r["ruby"]["weight"] == 900
    r = resolve_roles({"main": {"size": 60}, "simultaneous": {"size": 30, "color": "#000000"}})
    assert r["simultaneous"]["size"] == 30.0 and r["simultaneous"]["color"] == "#000000"


def test_bad_values_count_as_not_set():
    assert clean_role({"size": 0, "weight": 50, "color": "red", "outline": "#12345", "letter_spacing": True}) == {}
    assert clean_role({"size": 500}) == {}
    assert clean_role("x") == {}
    assert clean_role({"outline": ""}) == {"outline": ""}
    assert resolve_roles("nonsense")["main"]["size"] == FONT_BASE


def test_rows_scale_together_and_ruby_follows_the_row_size():
    r = resolve_roles({"translation": {"color": "#aabbcc"}})
    s = row_styles(r, 150, "#ffffff", "#40b0ff")
    assert s["main"]["px"] == FONT_BASE * 1.5
    assert s["next"]["px"] == pytest.approx(FONT_BASE * 1.5 * 0.85)
    assert s["main"]["ruby"]["px"] == pytest.approx(FONT_BASE * 0.5 * 1.5)
    # 同時歌詞的ルビ照同時歌詞與主歌詞的比例縮小
    assert s["simultaneous"]["ruby"]["px"] == pytest.approx(FONT_BASE * 0.5 * 1.5 * 0.8)
    # 雙行的假名行用ルビ角色、羅馬字用翻譯角色
    assert s["reading"]["px"] == pytest.approx(FONT_BASE * 0.5 * 1.5)
    assert s["romanization"]["color"] == s["translation"]["color"] == "#aabbcc"
    # 角色沒設顏色時用整體的未唱色；已唱色一律是整體的
    assert s["main"]["color"] == "#ffffff" and s["main"]["sung"] == "#40b0ff"


def test_sweep_colors():
    assert sweep_colors(None) == (KTV["text"], KTV["sung"])
    assert sweep_colors({"unsung": "#010203", "sung": "bad"}) == ("#010203", KTV["sung"])


def test_the_view_uses_the_role_styles(qapp):
    from karastella_qt.render.host import RenderHost

    from test_render import wait

    h = RenderHost()
    try:
        h.view.resize(900, 220)
        h.view.show()
        h.set_role_styles({"main": {"size": 40, "weight": 700, "color": "#112233", "outline": ""}})
        h.set_scale(150)
        h.show({"v": 2, "rows": [{"role": "main", "units": [{"runs": [{"text": "あ", "font": "ja"}], "start": 0, "end": 500}]}]}, 0, False)
        wait(30)
        row = h.row(0)
        assert row.property("fontSize") == pytest.approx(60)
        assert row.property("weight") == 700
        assert row.property("outlined") is False
        assert row.property("textColor").name() == "#112233"
        assert h.main_px() == pytest.approx(60)
    finally:
        h.view.close()
        h.view.deleteLater()
        from PySide6.QtCore import QCoreApplication, QEvent

        QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)


def test_outline_width_defaults_follow_main_and_scale():
    """外框粗細（預設 PV-439）：每個角色預設 1.5、同時歌詞跟著主歌詞；值域外當沒設；照字級等比例。"""
    r = resolve_roles()
    assert [r[k]["outline_width"] for k in ("main", "ruby", "simultaneous", "translation", "singer")] == [1.5] * 5
    r = resolve_roles({"main": {"outline_width": 4.5}, "translation": {"outline_width": 9}})
    assert r["simultaneous"]["outline_width"] == 4.5 and r["translation"]["outline_width"] == 1.5
    st = row_styles(r, 200, KTV["text"], KTV["sung"])
    assert st["main"]["outline_w"] == 9.0
