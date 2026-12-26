"""Linux 的播放器來源：外掛經 Unix 抽象命名空間的 socket 送來的訊息到得了 Qt 的訊號；
設定頁有「讀取桌面環境的播放器資訊」與「包含瀏覽器」。讀 D-Bus 的那一半在 crates/karastella-shell/tests/mpris_bus.rs。"""

import json
import socket
import sys

import karastella
import pytest

pytestmark = pytest.mark.skipif(not sys.platform.startswith("linux"), reason="只有 Linux 版有")


def test_a_plugin_on_the_socket_reaches_qt(qtbot):
    from karastella_lyrics.source import Source

    source = Source()
    if not source.start():
        pytest.skip("名稱已經有人用（桌面歌詞在執行？）")
    got = []
    source.track.connect(lambda e: got.append(("track", e["title"])))
    source.state.connect(lambda s, _t: got.append(("state", s)))
    source.position.connect(lambda p, _t, _r: got.append(("position", p)))
    plugin = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        plugin.connect("\0" + karastella.bridge_pipe_name())
        for m in (
            {"v": 1, "type": "hello", "player": "test"},
            {"v": 1, "type": "now_playing", "path": "/home/u/a.flac", "title": "T"},
            {"v": 1, "type": "state", "state": "play"},
            {"v": 1, "type": "position", "pos_ms": 1500, "mono_clock_ms": karastella.mono_ms()},
        ):
            plugin.sendall(json.dumps(m).encode() + b"\n")
        qtbot.waitUntil(lambda: ("position", 1500.0) in got, timeout=5_000)
        assert got[:2] == [("track", "T"), ("state", "play")]
        # 通知用過會收起來：之後的照樣到
        plugin.sendall(json.dumps({"v": 1, "type": "state", "state": "pause"}).encode() + b"\n")
        qtbot.waitUntil(lambda: ("state", "pause") in got, timeout=5_000)
    finally:
        plugin.close()
        source.close()


def test_reading_the_desktop_can_be_switched_while_running(qtbot):
    from karastella_lyrics.source import Source

    source = Source()
    if not source.start():
        pytest.skip("名稱已經有人用（桌面歌詞在執行？）")
    try:
        # 沒有匯流排也不出錯；開、關、換選項都停得下來
        for want in ((True, False), (True, False), (True, True), (False, False)):
            source.follow_desktop(*want)
    finally:
        source.close()


def test_an_unreachable_bus_is_told_once(qtbot, monkeypatch):
    from karastella_lyrics.source import Source

    monkeypatch.setenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
    source = Source()
    if not source.start():
        pytest.skip("名稱已經有人用（桌面歌詞在執行？）")
    got = []
    source.desktop.connect(got.append)
    try:
        source.follow_desktop(True, False)
        qtbot.waitUntil(lambda: bool(got), timeout=5_000)
        assert got == [False]
    finally:
        source.close()


def test_an_unreachable_bus_is_logged_and_notified_once(qtbot, language, tmp_path, monkeypatch):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    logged, told = [], []
    monkeypatch.setattr(lyr, "log", lambda sev, code, *_a, **_k: logged.append((sev, code)))
    monkeypatch.setattr(lyr, "notify_once", lambda key, text: told.append((key, text)))
    try:
        lyr.on_desktop(True)
        assert (logged, told) == ([], [])
        lyr.on_desktop(False)
        assert logged == [("warning", "ipc.desktop_unavailable")]
        assert [k for k, _ in told] == ["ipc.desktop_unavailable"] and "D-Bus" in told[0][1], told
    finally:
        lyr.close()


def test_the_settings_page_has_both_options(qtbot, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        dlg = lyr.open_settings()
        qtbot.addWidget(dlg)
        dlg.show_page("players")
        read, browsers = dlg.widgets["overlay.mpris"], dlg.widgets["overlay.mpris_browsers"]
        assert read.isChecked() and not browsers.isChecked()
        read.setChecked(False)
        assert lyr.conf("overlay.mpris") is False
        dlg.accept()
        assert settings.load().get("overlay.mpris") is False
    finally:
        lyr.close()
