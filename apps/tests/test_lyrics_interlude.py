"""前奏、間奏、尾奏的提示與互動模式調整寬度。
歌詞是合成的英文字母，不用任何真實歌詞；僅讀取自己視窗的位置與畫面物件，不截取畫面。"""

import json

import pytest
from karastella_qt.render.host import find_item

# A 在 6 秒（前奏 6 秒）、B 之後有空白行、到 C 之前 12 秒（間奏）、C 之後有空白行（尾奏）
LRC = "[00:06.00]A\n[00:07.00]B\n[00:08.00]\n[00:20.00]C\n[00:21.00]\n"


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


def texts(scene):
    return ["".join(r["text"] for u in row["units"] for r in u["runs"]) for row in scene["rows"]]


def build(session, **kw):
    return session.display(duration_ms=60_000, **kw)


def session_of(tmp_path, text=LRC):
    import karastella

    p = tmp_path / "song.lrc"
    p.write_text(text, encoding="utf-8")
    return karastella.Session.open(str(p))


def test_hint_texts_follow_the_setting():
    from karastella_qt.render import hints

    assert hints.texts("note") == (["♪"], ["♪"], ["♪"])
    assert hints.texts("none") == ([], [], [])
    intro, mid, outro = hints.texts("cheer")
    assert len(intro) == 1 and len(mid) == 3 and len(outro) == 1
    intro, mid, outro = hints.texts("slogan")
    assert len(mid) == 4 and intro == mid[:1] and outro == mid[-1:]
    # 兩組標語：預設的那組是新名稱意象，官方建置才署名；另一組不帶名稱
    from karastella_qt import brand

    assert all(s.endswith("——歌籟") == brand.OFFICIAL for s in mid)
    intro, plain, outro = hints.texts("slogan_plain")
    assert len(plain) == 4 and intro == plain[:1] and outro == plain[-1:]
    assert not set(plain) & set(mid) and not any("歌籟" in s for s in plain)
    assert [v for v, _ in hints.kind_labels()] == list(hints.KINDS)
    # 自訂：{title}、{artist} 換掉，控制字元收成空白、截到 40 字；空的照預設
    assert hints.texts("custom", "{title}／{artist}", "T\nx", "Ar") == (["T x／Ar"], ["T x／Ar"], ["T x／Ar"])
    assert hints.texts("custom", "x" * 100)[0][0] == "x" * hints.CUSTOM_MAX
    assert hints.texts("custom", "  ") == (["♪"], ["♪"], ["♪"])
    assert hints.texts("bogus") == (["♪"], ["♪"], ["♪"])
    # 門檻：這一首另外設的優先，不合的值照全域、再不合照預設
    conf = {"overlay.interlude_gap_ms": 8000}.get
    assert hints.options(conf)["interlude_gap_ms"] == 8000
    assert hints.options(conf, song_gap=3000)["interlude_gap_ms"] == 3000
    assert hints.options(conf, song_gap=True)["interlude_gap_ms"] == 8000
    assert hints.options({"overlay.interlude_gap_ms": 10}.get)["interlude_gap_ms"] == hints.DEFAULT_GAP_MS


def test_the_core_shows_the_hint_rows_and_the_render_checks_accept_them(tmp_path):
    from karastella_qt.render import hints
    from karastella_qt.render.host import check_scene

    s = session_of(tmp_path)
    d = build(s, **hints.options({"overlay.interlude_hint": "position"}.get))
    for t, want in ((1000, ["前奏", "A"]), (6500, ["A", "B"]), (9000, ["間奏", "C"]), (30_000, ["尾奏"])):
        scene = json.loads(d.scene_at(t)[0])
        check_scene(scene)
        assert texts(scene) == want, t
        if want[0] in ("前奏", "間奏", "尾奏"):
            assert scene["rows"][0]["role"] == "hint"
    # 不顯示：照舊
    d = build(s, **hints.options({"overlay.interlude_hint": "none"}.get))
    assert texts(json.loads(d.scene_at(9000)[0])) == ["B", "C"]


def test_settings_page_and_song_gap_menu(qtbot, lyr):
    lyr.open_settings("display")
    dlg = lyr.settings_dialog
    for key in ("overlay.interlude_gap_ms", "overlay.interlude_hint", "overlay.interlude_hint_text", "timing.stall_untagged_safe_render"):
        assert key in dlg.widgets, key
    box = dlg.widgets["overlay.interlude_hint"]
    box.setCurrentIndex(box.findData("cheer"))
    assert lyr.conf("overlay.interlude_hint") == "cheer"
    dlg.widgets["overlay.interlude_gap_ms"].setValue(8)
    assert lyr.conf("overlay.interlude_gap_ms") == 8000
    safe = dlg.widgets["timing.stall_untagged_safe_render"]
    safe.setCurrentIndex(safe.findData(False))
    assert lyr.conf("timing.stall_untagged_safe_render") is False
    dlg.reject()
    # 這首的間奏門檻：依音檔記住；「照設定」拿掉
    lyr.song = {"path": "D:/music/x.flac", "title": "x"}
    lyr.reg.action("lyrics.gap.10").trigger()
    from karastella_lyrics.app import audio_key

    assert lyr.settings.record("audio", audio_key(lyr.song))["interlude_gap_ms"] == 10000
    lyr._sync_gap_checks()
    assert lyr.reg.action("lyrics.gap.10").isChecked()
    lyr.reg.action("lyrics.gap.default").trigger()
    assert "interlude_gap_ms" not in (lyr.settings.record("audio", audio_key(lyr.song)) or {})


def test_interactive_width_steps_resets_and_is_remembered_per_screen(qtbot, lyr):
    from karastella_lyrics.overlay import WIDTH_MIN_PX, WIDTH_STEP_PX, screen_id

    o = lyr.overlay
    o.show()
    o.place()
    w0 = o.view.geometry().width()
    c0 = o.view.geometry().center().x()
    # 不在互動模式：不動
    o.step_width(-1)
    assert o.view.geometry().width() == w0
    o.set_interactive(True)
    o.step_width(-1)
    g = o.view.geometry()
    assert g.width() == w0 - WIDTH_STEP_PX
    assert abs(g.center().x() - c0) <= 1
    sid = screen_id(o.target_screen())
    qtbot.waitUntil(lambda: (lyr.settings.load().get("overlay.layout.widths") or {}).get(sid) == w0 - WIDTH_STEP_PX, timeout=3000)
    # 把手（互動模式才有）
    assert find_item(o.host.root, "resize_left") is not None
    # 最窄
    for _ in range(200):
        o.step_width(-1)
    assert o.view.geometry().width() == min(WIDTH_MIN_PX, o.target_screen().availableGeometry().width())
    # 重設寬度（右鍵選單）：回到「最大寬度」
    lyr.reg.action("lyrics.resetWidth").trigger()
    assert o.view.geometry().width() == w0
    qtbot.waitUntil(lambda: sid not in (lyr.settings.load().get("overlay.layout.widths") or {}), timeout=3000)
    o.set_interactive(False)
    assert find_item(o.host.root, "resize_left") is None
