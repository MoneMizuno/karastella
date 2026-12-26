"""播放器停止後再播放（播放器沒有再送曲目）：桌面歌詞把這首的歌詞放回來（Rust 版同樣的行為）。

不開管道、不連播放器：直接呼叫 `on_track`／`on_state`／`on_position`。歌詞是合成的假名。"""

import os

import karastella
import pytest

# 播放器送的路徑：照這個平台的寫法，檔案不必存在
SONG = os.path.join(os.path.abspath(os.sep), "Music", "song.wav")
LRC = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    wd = tmp_path / "wd"
    wd.mkdir()
    (wd / "song.lrc").write_text(LRC, encoding="utf-8")
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=wd, tray=False)
    yield lyr
    lyr.close()


def test_lyrics_come_back_after_stop_and_play(qtbot, lyr):
    lyr.on_track({"path": SONG, "title": "Song"})
    qtbot.waitUntil(lambda: lyr.display is not None, timeout=5000)
    lyr.on_state("play", karastella.mono_ms())
    lyr.on_position(1200.0, karastella.mono_ms())
    qtbot.waitUntil(lambda: lyr.presenter.display is not None, timeout=3000)
    # 停止：換成曲名（照 when_player_stopped 的預設）
    lyr.on_state("stop", karastella.mono_ms())
    assert lyr.presenter.display is None
    # 再播放、播放器沒有再送曲目：歌詞放回來、照位置對時
    lyr.on_state("play", karastella.mono_ms())
    lyr.on_position(100.0, karastella.mono_ms())
    lyr.on_position(600.0, karastella.mono_ms())
    qtbot.waitUntil(lambda: lyr.presenter.display is not None and lyr.presenter.last is not None, timeout=3000)
