"""桌面歌詞在各種情況的樣子（lyrics-ui §4、§5）：斷線重連時保留微調、記住的螢幕不在、互動模式拿不到焦點、重新載入失敗寫原因、
外掛失敗寫外掛名稱、時間超出音檔只記錄；樣式包設的合唱色與色盤。

不開管道、不連播放器：直接呼叫 `on_track` 等（同 test_lyrics_nudge）。歌詞是合成的假名。
"""

import os

import karastella
import pytest

MUSIC = os.path.join(os.path.abspath(os.sep), "Music")
LRC = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


class Log:
    """收記錄檔的那一端：只記代碼與參數。"""

    def __init__(self):
        self.seen = []

    def event(self, _severity, code, message, **args):
        self.seen.append((code, message, args))

    def codes(self):
        return [c for c, _m, _a in self.seen]

    def close(self):
        pass


@pytest.fixture
def lyr(qapp, tmp_path, language):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    wd = tmp_path / "wd"
    wd.mkdir()
    (wd / "song.lrc").write_text(LRC, encoding="utf-8")
    x = Lyrics(Settings(tmp_path / "config"), Log(), None, tmp_path / "config", workdir=wd, tray=False)
    x.set_visible(True)
    yield x
    x.close()


def track(lyr, name="song", **more):
    lyr.on_track({"path": os.path.join(MUSIC, f"{name}.wav"), "title": name, **more})


def loaded(qtbot, lyr):
    qtbot.waitUntil(lambda: lyr.result is not None, timeout=5000)


def test_adjustment_survives_a_reconnect_of_the_same_song(qtbot, lyr):
    track(lyr)
    lyr.adjust(30)
    assert lyr.adjust_ms == 30
    # 斷線：沒有播放中的播放器；接回來還是同一首：微調保留（offset-nudge §4.3）
    lyr._no_player()
    assert lyr.song is None
    track(lyr)
    assert lyr.adjust_ms == 30
    # 接回來是別首：歸零
    lyr._no_player()
    track(lyr, "other")
    assert lyr.adjust_ms == 0


def test_a_missing_remembered_screen_is_mentioned_until_it_is_back(qtbot, lyr, monkeypatch):
    from karastella_lyrics.overlay import screen_id
    from PySide6.QtGui import QGuiApplication

    main = QGuiApplication.primaryScreen()
    lyr._active = lambda: {"player": "fb2k"}
    track(lyr)
    text = "記住的螢幕目前未連接"
    assert not any(text in x for x in lyr.status_lines())
    assert lyr.settings.save({"overlay.layout.monitor": "不在的螢幕|X|0"}).ok
    assert lyr.overlay.screen_missing()
    assert lyr.overlay.target_screen() is main
    assert any(text in x for x in lyr.status_lines())
    # 接回來了：不再寫
    assert lyr.settings.save({"overlay.layout.monitor": screen_id(main)}).ok
    assert not lyr.overlay.screen_missing()
    assert not any(text in x for x in lyr.status_lines())


def test_interactive_hint_says_to_click_first_without_focus(qtbot, lyr):
    root = lyr.overlay.host.root
    on, click = lyr._interactive_hint()
    lyr.overlay.set_interactive(True, lyr._interactive_hint())
    assert root.property("hint") == on
    # 焦點拿不到（別的程式在前面）：改成先點一下
    lyr.overlay.view.isActive = lambda: False
    lyr.overlay._focus_hint()
    assert root.property("hint") == click and "按一下歌詞" in click
    lyr.overlay.view.isActive = lambda: True
    lyr.overlay._focus_hint()
    assert root.property("hint") == on
    lyr.overlay.set_interactive(False)
    assert root.property("hint") == ""


def test_failures_say_why(lyr):
    from karastella_lyrics.finder import Result

    def text(status, code="", args="{}"):
        return lyr._failure_text(Result(status, {}, failure=("read", code, args)))

    assert text("not_found") == "找不到歌詞"
    assert text("failed", "limit.file_size") == "歌詞檔超過上限"
    # 兩種外掛失敗分開寫，帶名稱
    bad = text("failed", "plugin.invalid_output", '{"plugin": "sample", "rule": "schema"}')
    crash = text("failed", "plugin.read_failed", '{"plugin": "sample", "reason": "crashed"}')
    assert "sample" in bad and "sample" in crash and bad != crash
    lyr._active = lambda: {"player": "fb2k"}
    lyr.on_reload_failed(Result("failed", {}, failure=("read", "limit.timeout", "{}")))
    assert lyr.extra_tip == "重新載入失敗，保留原本的歌詞：解析逾時"


def test_a_busy_computer_gets_another_try(qtbot, lyr, monkeypatch):
    """讀檔超過時間上限（電腦很忙）：自己再試，同一首最多三次；換了歌就不再試舊的。"""
    from karastella_lyrics import app
    from karastella_lyrics.finder import Result

    monkeypatch.setattr(app, "SLOW_RETRY_MS", 1)
    asked = []
    track(lyr)
    monkeypatch.setattr(lyr.finder, "find", asked.append)
    slow = Result("failed", {}, failure=("read", "limit.timeout", "{}"))
    for n in (1, 2, 3):
        lyr.on_loaded(slow)
        qtbot.waitUntil(lambda n=n: len(asked) == n, timeout=2000)
    assert all(s is lyr.song for s in asked)
    lyr.on_loaded(slow)
    qtbot.wait(30)
    assert len(asked) == 3
    # 別的原因不再試；換了歌重新算
    lyr.on_loaded(Result("failed", {}, failure=("read", "limit.file_size", "{}")))
    qtbot.wait(30)
    assert len(asked) == 3
    lyr.slow_tries = 0
    lyr.on_loaded(slow)
    lyr.song = {"path": "other"}
    qtbot.wait(30)
    assert len(asked) == 3


def test_times_beyond_the_audio_are_only_logged(qtbot, lyr):
    track(lyr, duration_ms=2_500)
    loaded(qtbot, lyr)
    got = [a for c, _m, a in lyr.logger.seen if c == "time.beyond_duration"]
    assert got == [{"time": 3_000, "count": 1}]
    # 長度夠時不記
    lyr.logger.seen.clear()
    lyr.result = None
    track(lyr, duration_ms=60_000)
    lyr._no_player()
    lyr.result = None
    track(lyr, duration_ms=60_000)
    loaded(qtbot, lyr)
    assert "time.beyond_duration" not in lyr.logger.codes()


def test_a_skin_can_set_the_chorus_color_and_the_palette(tmp_path):
    from karastella_qt import skinpack
    from karastella_qt.render import singers

    skin = {"singer_chorus_color": "#112233", "singer_palette": ["#445566", "#778899"]}

    def conf(mine):
        return lambda key: skinpack.layer(skin, key[len("overlay."):], mine.get(key))

    o = singers.options(conf({}))
    assert o["singer_chorus"] == "#112233" and o["singer_palette"] == ["#445566", "#778899"]
    # 你自己設的合唱色優先
    o = singers.options(conf({"overlay.singer_chorus_color": "#abcdef"}))
    assert o["singer_chorus"] == "#abcdef"
    s = karastella.Session.open("x.lrc", data="[00:01.00]甲：あ\n[00:02.00]甲：い\n[00:03.00]乙：う\n".encode(), config_dir=tmp_path)
    if s.singer_colors():
        by = {sid: color for sid, color, _src, _n in s.singer_colors(singer_palette=["#445566"])}
        assert "#445566" in by.values()


def test_click_through_can_be_turned_off(qtbot, lyr):
    """「行為 ▸ 滑鼠穿透」關掉（lyrics-ui §3.1）：不在互動模式也收滑鼠、拖過的位置照記，不畫外框；視窗樣式沒有作用。"""
    from PySide6.QtCore import Qt

    view, root = lyr.overlay.view, lyr.overlay.host.root
    through = Qt.WindowType.WindowTransparentForInput
    assert view.flags() & through and not root.property("grabbable")
    lyr.save("overlay.click_through", False)
    lyr.apply_settings(["overlay.click_through"])
    assert not view.flags() & through and root.property("grabbable") and not root.property("interactive")
    # 不搶焦點照舊
    assert view.flags() & Qt.WindowType.WindowDoesNotAcceptFocus
    # 進出互動模式之後還是關著
    lyr.overlay.set_interactive(True, lyr._interactive_hint())
    lyr.overlay.set_interactive(False)
    assert not view.flags() & through
    # 拖過的位置記起來
    got = []
    lyr.overlay.position_changed.connect(lambda *a: got.append(a))
    p = view.position()
    # 程式自己擺的、系統搬的不算
    view.setPosition(p.x() + 3, p.y() - 3)
    qtbot.wait(300)
    assert not got and lyr.overlay.moved_to is None
    # 你拖的：放開之後晚一點才到的那幾筆也算
    lyr.overlay.begin_grab()
    lyr.overlay.end_grab()
    view.setPosition(p.x() + 7, p.y() - 5)
    qtbot.waitUntil(lambda: bool(got), timeout=2000)
    assert got[-1][1:] == (p.x() + 7 - lyr.overlay.target_screen().availableGeometry().x(), p.y() - 5 - lyr.overlay.target_screen().availableGeometry().y())
    # 換成視窗樣式再換回來：照設定
    lyr.overlay.set_mode("window")
    assert not root.property("grabbable")
    lyr.overlay.set_mode("ktv")
    assert root.property("grabbable") and not view.flags() & through
    lyr.save("overlay.click_through", True)
    lyr.apply_settings(["overlay.click_through"])
    assert view.flags() & through and not root.property("grabbable")


def test_open_settings_reread_what_you_have_not_touched(qtbot, lyr):
    """設定開著時另一個程式改了設定：畫面上沒動過的項目重讀、改過的照畫面上的（lyrics-ui §1）。"""
    d = lyr.open_settings()
    qtbot.addWidget(d)
    d.widgets["overlay.offset_ms"].setValue(30)
    assert lyr.settings.save({"overlay.offset_ms": 70, "overlay.lines_shown": 3, "general.appearance": "dark"}).ok
    lyr.reload_settings()
    assert d.widgets["overlay.offset_ms"].value() == 30, "改過的不動"
    assert d.widgets["overlay.lines_shown"].value() == 3
    assert d.shared["appearance"].text() == "深色"
    assert set(lyr.pending) == {"overlay.offset_ms"}, "重讀不算你改過"
    d.reject()


class OtherScreen:
    """假的第二個螢幕：在主螢幕右邊，接上、拔掉都由測試決定。"""

    def __init__(self, right_of):
        from PySide6.QtCore import QRect

        self.area = QRect(right_of.right() + 1, right_of.y(), 1280, 700)

    def name(self):
        return "FAKE"

    def model(self):
        return "Virtual"

    def serialNumber(self):
        return "1"

    def availableGeometry(self):
        return self.area


@pytest.fixture
def two_screens(lyr, monkeypatch):
    from karastella_lyrics import app, overlay
    from karastella_qt import winpos
    from PySide6.QtGui import QGuiApplication

    # 「放進螢幕裡」照真的螢幕算，會把視窗從假的螢幕搬回來
    monkeypatch.setattr(winpos, "fit", lambda _w: None)
    real = QGuiApplication.primaryScreen()
    other = OtherScreen(real.availableGeometry())
    here = [real, other]

    class Screens:
        screens = staticmethod(lambda: list(here))
        primaryScreen = staticmethod(lambda: real)

        @staticmethod
        def screenAt(p):
            return next((s for s in here if s.availableGeometry().contains(p)), None)

    monkeypatch.setattr(overlay, "QGuiApplication", Screens)
    monkeypatch.setattr(lyr, "_watch_screens", lambda: None)
    assert app.QGuiApplication is not Screens
    return real, other, here


def test_unplugging_a_display_keeps_what_you_chose(qtbot, lyr, two_screens):
    """歌詞在第二個螢幕上，拔掉時系統把視窗搬到主螢幕：不當成你拖的；主螢幕照它自己的位置擺，接回來時回到原本的地方。"""
    from karastella_lyrics.overlay import screen_id

    real, other, here = two_screens
    o, view = lyr.overlay, lyr.overlay.view
    lyr.save("overlay.click_through", False)
    lyr.apply_settings(["overlay.click_through"])
    lyr.set_screen(other)
    o.show()
    at = other.area.topLeft()
    o.begin_grab()
    view.setPosition(at.x() + 30, at.y() + 40)
    qtbot.waitUntil(lambda: (lyr.settings.load().get("overlay.layout.positions") or {}).get(screen_id(other)) == [30, 40], timeout=3000)
    o.end_grab()
    o._grab_until = None
    here.remove(other)
    m = real.availableGeometry()
    view.setPosition(m.x() + 5, m.y() + 5)
    lyr._screens_changed()
    qtbot.waitUntil(lambda: not lyr._screens_settle.isActive(), timeout=3000)
    lyr.flush_settings()
    assert o.target_screen() is real and m.contains(view.geometry().center())
    assert view.position().y() > m.y() + 100, "主螢幕照錨點（下面），不是系統搬到的地方"
    conf = lyr.settings.load()
    assert conf.get("overlay.layout.monitor") == screen_id(other), "選的螢幕不變"
    assert list(conf.get("overlay.layout.positions")) == [screen_id(other)]
    here.append(other)
    lyr._screens_changed()
    qtbot.waitUntil(lambda: not lyr._screens_settle.isActive(), timeout=3000)
    assert (view.x() - at.x(), view.y() - at.y()) == (30, 40)
    o.hide()


def test_unplugging_a_display_in_window_style(qtbot, lyr, two_screens):
    """視窗樣式：同樣的情形，系統搬的那一次不記；你自己拖過去的照記。"""
    from karastella_lyrics.overlay import screen_id

    real, other, here = two_screens
    o, view = lyr.overlay, lyr.overlay.view
    lyr.set_screen(other)
    o.set_mode("window")
    o.show()
    qtbot.wait(100)
    at = other.area.topLeft()
    view.setPosition(at.x() + 50, at.y() + 60)
    qtbot.waitUntil(lambda: (o.window_places.get(screen_id(other)) or [])[:2] == [50, 60], timeout=3000)
    m = real.availableGeometry()
    # 視窗先被搬走、螢幕的通知才到（反過來時搬過去的那個螢幕已經是要顯示的，不會記）
    view.setPosition(m.x() + 60, m.y() + 70)
    qtbot.waitUntil(lambda: screen_id(real) in o.window_places, timeout=3000)
    here.remove(other)
    lyr._screens_changed()
    assert not lyr._mon_save.isActive()
    qtbot.waitUntil(lambda: not lyr._screens_settle.isActive(), timeout=3000)
    lyr.flush_settings()
    assert lyr.settings.load().get("overlay.layout.monitor") == screen_id(other)
    assert o.target_screen() is real
    here.append(other)
    lyr._screens_changed()
    qtbot.waitUntil(lambda: not lyr._screens_settle.isActive(), timeout=3000)
    assert o.target_screen() is other and (view.x() - at.x(), view.y() - at.y()) == (50, 60)
    # 你自己拖到主螢幕（螢幕沒有變）：停一下就記成要顯示的螢幕
    o._hop = None
    view.setPosition(m.x() + 80, m.y() + 90)
    qtbot.waitUntil(lambda: lyr._mon_save.isActive(), timeout=3000)
    qtbot.waitUntil(lambda: not lyr._mon_save.isActive(), timeout=3000)
    lyr.flush_settings()
    assert lyr.settings.load().get("overlay.layout.monitor") == screen_id(real)
    o.hide()
