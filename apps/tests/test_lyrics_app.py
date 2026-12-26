"""桌面歌詞的主體（lyrics-ui §5 的各種情況用假播放器逐一觸發）。

假播放器（tools/fakeplayer/）經正式的 player-bridge 管道送訊息；桌面歌詞在測試行程裡跑（沒有系統匣）。
管道名稱整台機器只有一個：桌面歌詞在執行時這些測試略過。歌詞是合成的假名，不是歌詞。
"""

import sys

import karastella
import pytest
from test_bridge import Fake, connect, track

pytestmark = pytest.mark.skipif(sys.platform not in ("win32", "linux"), reason="macOS 還沒有播放器的通道")

LRC = "[00:00.50]<00:00.50>あ<00:01.00>い<00:01.50>\n[00:02.00]<00:02.00>う<00:02.50>え<00:03.00>\n"
LRC2 = "[00:00.50]<00:00.50>か<00:01.00>き<00:01.50>\n[00:02.00]<00:02.00>く<00:02.50>け<00:03.00>\n"


@pytest.fixture
def lyrics(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings
    from karastella_qt.workdir import Workdir

    wd = tmp_path / "work"
    wd.mkdir()
    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=lambda: Workdir(wd, "ok"), tray=False)
    lyr.workdir = wd
    lyr.start()
    if lyr.channel_busy:
        lyr.close()
        pytest.skip("管道的名稱已經有人用（桌面歌詞在執行？）")
    # 你自己的播放器裝了外掛時會連進來（外掛每 1 秒重試）：等 1.5 秒，有人連進來就略過
    from PySide6.QtCore import QEventLoop, QTimer

    loop = QEventLoop()
    QTimer.singleShot(1500, loop.quit)
    loop.exec()
    if lyr.source.list:
        lyr.close()
        pytest.skip("你自己的播放器（裝了外掛）連進來了：它送的曲目會干擾這個測試，略過")
    yield lyr
    lyr.close()


def row_text(lyr, i=0):
    item = lyr.overlay.host.row(i)
    return None if item is None else "".join(u["runs"][0]["text"] for u in item.property("units"))


def message(lyr):
    return lyr.overlay.host.root.property("scene").get("message")


def test_fake_player_drives_the_lyrics(qtbot, lyrics):
    lyr = lyrics
    (lyr.workdir / "song.lrc").write_text(LRC, encoding="utf-8")
    f = Fake("--player", "fake")
    try:
        assert f.do("meta title=Song") == "ok"
        assert f.do(f"np 4000 {track('song.wav')}") == "ok"
        assert f.do("play") == "ok"
        # 找到工作目錄的同名歌詞、建好時間軸、第二則位置之後照時間走
        qtbot.waitUntil(lambda: lyr.display is not None and lyr.presenter.last is not None and lyr.presenter.last[1], timeout=5000)
        assert lyr.result.candidate["layer"] == "workdir"
        assert row_text(lyr) in ("あい", "うえ")
        assert any("song.lrc" in s for s in lyr.status_lines())
        assert lyr.overlay.visible
        # 暫停：掃光停住；提示加「暫停」
        assert f.do("pause") == "ok"
        qtbot.waitUntil(lambda: lyr.presenter.last is not None and not lyr.presenter.last[1], timeout=3000)
        assert any("暫停" in s for s in lyr.status_lines())
        # 本首微調：提示一直寫著目前的值；換曲歸零
        lyr.adjust(30)
        assert any("+30 ms" in s for s in lyr.status_lines())
        assert lyr.total_offset() == 30
        # 播放中被改寫：重讀（去抖動之後）、提示「已重新載入」
        assert f.do("play") == "ok"
        (lyr.workdir / "song.lrc").write_text(LRC2, encoding="utf-8")
        qtbot.waitUntil(lambda: lyr.result is not None and lyr.result.reload and row_text(lyr) in ("かき", "くけ"), timeout=5000)
        assert any("已重新載入" in s for s in lyr.status_lines())
        assert f.do(f"np 4000 {track('other.wav')}") == "ok"
        qtbot.waitUntil(lambda: lyr.result is not None and lyr.result.status == "not_found", timeout=5000)
        assert lyr.adjust_ms == 0
        # 找不到歌詞：預設顯示曲名（淡色）、提示「找不到歌詞」
        assert message(lyr) == "other.wav"
        assert any("找不到歌詞" in s for s in lyr.status_lines())
        # 播放器關閉：沒有播放中的播放器
        assert f.quit() == 0
        qtbot.waitUntil(lambda: lyr.player is None, timeout=5000)
        assert any("沒有播放中的播放器" in s for s in lyr.status_lines())
    finally:
        f.kill()


def test_stream_without_a_file_name_says_so(qtbot, lyrics):
    lyr = lyrics
    f = Fake("--player", "fake")
    try:
        assert f.do("meta title=Radio") == "ok"
        assert f.do("np -1 http://example.invalid/stream") == "ok"
        qtbot.waitUntil(lambda: lyr.result is not None, timeout=5000)
        assert lyr.result.status == "not_found" and lyr.result.no_filename
        assert any("沒有可比對的檔名" in s for s in lyr.status_lines())
    finally:
        f.kill()


def test_unreadable_lyrics_are_not_shown_and_say_why(qtbot, lyrics):
    lyr = lyrics
    # 內建格式讀不了的檔：`<>` 裡是純數字（duration 型，要擴充外掛；壞檔則照容錯規則照樣顯示，不在這裡）
    (lyr.workdir / "bad.lrc").write_text("[00:01.00]<500>あ<500>い<500>う\n[00:03.00]<400>え<400>お\n", encoding="utf-8")
    f = Fake("--player", "fake")
    try:
        assert f.do(f"np 4000 {track('bad.wav')}") == "ok"
        qtbot.waitUntil(lambda: lyr.result is not None, timeout=5000)
        assert lyr.result.status == "failed" and lyr.display is None
        lines = lyr.status_lines()
        assert any("無法辨識歌詞檔的格式" in s or "無法讀取歌詞檔" in s for s in lines), lines
    finally:
        f.kill()


def test_channel_taken_is_reported(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics

    squatter = karastella.BridgeServer.start()
    if squatter is None:
        pytest.skip("管道的名稱已經有人用（桌面歌詞在執行？）")
    try:
        lyr = Lyrics(None, None, None, None, workdir=None, tray=False)
        lyr.start()
        try:
            assert lyr.channel_busy
            assert lyr.status_lines() == ["無法接收播放器資訊：通道被其他程式佔用"]
        finally:
            lyr.close()
    finally:
        squatter.close()


def _raw_client(first_line):
    """測試自己當外掛：直接開正式的管道送一行（hello），讀回 welcome。"""
    import json

    pipe = connect()
    pipe.write(json.dumps(first_line).encode() + b"\n")
    got = b""
    while not got.endswith(b"\n"):
        got += pipe.read(1)
    return pipe, json.loads(got)


def test_protocol_version_mismatch_says_which_side_to_update(qtbot, lyrics):
    lyr = lyrics
    # 外掛比桌面歌詞新（v9）：請更新桌面歌詞
    pipe, welcome = _raw_client({"v": 9, "type": "hello", "player": "fb2k"})
    try:
        assert welcome["accepted"] is False and welcome["reason"] == "version"
        qtbot.waitUntil(lambda: bool(lyr.source.outdated()), timeout=3000)
        lines = lyr.status_lines()
        assert "請更新桌面歌詞" in lines and "沒有播放中的播放器" in lines
        # 被拒絕的連線不在來源清單裡：另外列出來、不能選
        from PySide6.QtWidgets import QMenu

        menu = QMenu()
        lyr._fill_dynamic_now({"menu.lyrics.source": menu})
        last = menu.actions()[-1]
        assert "（請更新桌面歌詞）" in last.text() and not last.isEnabled()
        # 更新過、連上了：不再說版本不符
        lyr.source._event({"type": "sources", "sources": [{"player": "fb2k", "conn": 7}]})
        assert not lyr.source.outdated()
        lyr.source._event({"type": "sources", "sources": []})
        assert lyr.status_lines() == ["沒有播放中的播放器"]
    finally:
        pipe.close()


def test_plugin_that_stops_responding_times_out(qtbot, lyrics):
    lyr = lyrics
    gone = []
    lyr.source.disconnected.connect(lambda conn, reason: gone.append(reason))
    # 送完 hello 之後不再送任何東西（連 ping 都沒有）：5 秒後斷線
    pipe, welcome = _raw_client({"v": 1, "type": "hello", "player": "quiet"})
    try:
        assert welcome["accepted"] is True
        qtbot.waitUntil(lambda: "timeout" in gone, timeout=9000)
        qtbot.waitUntil(lambda: lyr.player is None, timeout=3000)
    finally:
        pipe.close()


def test_stopped_player_shows_the_title_dimmed(qtbot, lyrics):
    lyr = lyrics
    (lyr.workdir / "song.lrc").write_text(LRC, encoding="utf-8")
    f = Fake("--player", "fake")
    try:
        assert f.do("meta title=Song") == "ok"
        assert f.do(f"np 4000 {track('song.wav')}") == "ok"
        assert f.do("play") == "ok"
        qtbot.waitUntil(lambda: lyr.display is not None and lyr.presenter.last is not None and lyr.presenter.last[1], timeout=5000)
        assert f.do("stop") == "ok"
        # 停止：預設淡色顯示曲名一行（PV-79）、提示「已停止」
        qtbot.waitUntil(lambda: lyr.play_state == "stop", timeout=3000)
        scene = lyr.overlay.host.root.property("scene")
        assert scene.get("state") == "idle" and scene.get("message") == "Song"
        assert any("已停止" in s for s in lyr.status_lines())
    finally:
        f.kill()


def test_a_crashed_player_does_not_leave_its_lyrics_when_another_is_connected(qtbot, lyrics):
    """正在播的播放器當掉（沒有先送停止），另一個還連著、但沒在放歌：來源清單不是空的，舊歌一樣要清掉。"""
    lyr = lyrics
    (lyr.workdir / "song.lrc").write_text(LRC, encoding="utf-8")
    playing, idle = Fake("--player", "fake"), Fake("--player", "other")
    try:
        qtbot.waitUntil(lambda: len(lyr.source.list) == 2, timeout=5000)
        assert playing.do("meta title=Song") == "ok"
        assert playing.do(f"np 4000 {track('song.wav')}") == "ok"
        assert playing.do("play") == "ok"
        qtbot.waitUntil(lambda: lyr.display is not None and lyr.presenter.last is not None and lyr.presenter.last[1], timeout=5000)
        playing.kill()
        qtbot.waitUntil(lambda: lyr.song is None, timeout=9000)
        assert [s["player"] for s in lyr.source.list] == ["other"]
        assert lyr.display is None and lyr.play_state == "stop"
        assert not message(lyr) and row_text(lyr) is None
        # 另一個開始放歌：照常顯示
        assert idle.do("meta title=Song") == "ok"
        assert idle.do(f"np 4000 {track('song.wav')}") == "ok"
        assert idle.do("play") == "ok"
        qtbot.waitUntil(lambda: lyr.display is not None and lyr.player == "other", timeout=5000)
    finally:
        playing.kill()
        idle.kill()


def test_startup_notices_each_once(qapp, tmp_path):
    # 啟動時要你處理的（lyrics-ui §5）：不需要通道，直接看通知了哪些（沒有系統匣時記在 notified）
    from karastella_lyrics.app import Lyrics
    from karastella_qt.workdir import Workdir

    lyr = Lyrics(None, None, None, None, workdir=None, tray=False)
    lyr.startup_notices(Workdir(tmp_path, "missing"), None, "ok")
    assert {"settings.workdir_unavailable", "settings.not_writable"} <= lyr.notified
    lyr2 = Lyrics(None, None, None, None, workdir=None, tray=False)
    lyr2.startup_notices(Workdir(tmp_path, "read_only:denied"), type("R", (), {"detectable": True})(), "corrupt")
    assert "settings.workdir_unavailable" in lyr2.notified and "settings.corrupt" in lyr2.notified
    assert "settings.not_writable" not in lyr2.notified
    # 一切正常：什麼都不通知
    lyr3 = Lyrics(None, None, None, None, workdir=None, tray=False)
    lyr3.startup_notices(Workdir(tmp_path, "ok"), type("R", (), {"detectable": True})(), "ok")
    assert not lyr3.notified


def test_remembered_items_that_no_longer_match_are_mentioned_once(qapp):
    from karastella_lyrics.app import Lyrics
    from karastella_lyrics.finder import Result

    class Session:
        def record_report(self):
            return (False, 3, 2)

    lyr = Lyrics(None, None, None, None, workdir=None, tray=False)
    r = Result("failed", {"title": "T"}, candidate={"layer": "workdir", "path": "C:\\w\\a.lrc"}, session=Session(), failure=("read", "x", "{}"))
    lyr.on_loaded(r)
    lyr.on_loaded(r)
    # 提示一次（同一個歌詞檔第二次讀到不再重複；系統匣的提示在有來源時附在最後）
    assert lyr.extra_tip == "此歌曲記住的還原項目中有 2 項無法對應，已略過。"
    lyr.extra_tip = None
    lyr.on_loaded(r)
    assert lyr.extra_tip is None
