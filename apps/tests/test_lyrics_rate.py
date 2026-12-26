"""播放器變速：player-bridge 的位置事件帶選填的 rate，桌面歌詞的對時照它推算。
事件直接交給 Source（不開管道）。"""

import karastella
import pytest


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    lyr.close()


def test_position_with_rate_drives_the_follower(lyr):
    now = karastella.mono_ms()
    lyr.source._event({"type": "state", "state": "play", "mono_clock_ms": now})
    lyr.source._event({"type": "position", "pos_ms": 1000.0, "mono_clock_ms": now})
    lyr.source._event({"type": "position", "pos_ms": 1100.0, "mono_clock_ms": now + 100, "rate": 1.5})
    assert lyr.follower.play_rate == pytest.approx(1.5)
    # 沒帶 rate：照上一次的
    lyr.source._event({"type": "position", "pos_ms": 1250.0, "mono_clock_ms": now + 200})
    assert lyr.follower.play_rate == pytest.approx(1.5)
    # 看不懂的值當作沒帶
    lyr.source._event({"type": "position", "pos_ms": 1400.0, "mono_clock_ms": now + 300, "rate": "fast"})
    assert lyr.follower.play_rate == pytest.approx(1.5)
    lyr.source._event({"type": "position", "pos_ms": 1500.0, "mono_clock_ms": now + 400, "rate": 1.0})
    assert lyr.follower.play_rate == pytest.approx(1.0)
