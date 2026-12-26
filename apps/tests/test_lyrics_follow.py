"""桌面歌詞的對時規則：Follower 只做算術，這裡用假的時間逐條走過。"""

import pytest
from karastella_lyrics.follow import AHEAD_SEEK_MS, MAX_RATE_DELTA, SMALL_MS, STALL_MS, Follower


def started(at=0.0):
    """換曲、播放、兩則位置之後（開始在播）。"""
    f = Follower()
    f.track(at)
    f.set_state("play", at)
    f.position(0, at, at)
    s = f.position(100, at + 100, at + 100)
    assert s is not None and s.playing and s.why == "resume"
    return f


def test_holds_until_the_second_position_after_start_and_seek():
    f = Follower()
    assert f.track(0).pos == 0 and not f.track(0).playing
    s = f.set_state("play", 10)
    assert (s.pos, s.playing, s.why) == (0.0, False, "hold")
    # 第一則位置：還停著（播放器剛開始輸出時位置先停一下）
    assert f.position(0, 20, 20) is None
    assert f.displayed(200) == 0
    s = f.position(150, 170, 175)
    assert s.playing and s.pos == pytest.approx(155)
    # 跳轉：停在目標，第二則位置才走
    s = f.seek(30_000, 1000)
    assert (s.pos, s.playing) == (30_000, False)
    assert f.position(30_000, 1010, 1010) is None
    assert f.position(30_100, 1110, 1120).pos == pytest.approx(30_110)


def test_small_error_is_corrected_by_the_rate_at_the_next_resync():
    f = started()
    # 畫面在 100 ms 對時、照 1.0 走；實際比畫面快 30 ms（差不到 50 ms）：不重排
    assert f.position(1130, 1100, 1100) is None
    assert f.error == pytest.approx(30)
    # 換頁時：這一段（2 秒）修掉 30 ms
    rate = f.next_rate(1200, 2000)
    assert rate == pytest.approx(1 + 30 / 2000)
    # 再下一次回到 1.0
    assert f.next_rate(1300, 2000) == 1.0
    # 很大的誤差也只修 ±3%
    f.error = 10_000
    assert f.next_rate(1400, 1000) == pytest.approx(1 + MAX_RATE_DELTA)


def test_behind_jumps_ahead_waits_far_ahead_seeks():
    # 畫面落後 50 ms 以上：往前跳
    f = started()
    s = f.position(1000 + SMALL_MS + 20, 1000, 1000)
    assert (s.why, s.playing) == ("jump", True) and s.pos == pytest.approx(1070)
    # 畫面超前 50 ms～1 秒：停住等（不倒退），追上了才走
    f = started()
    s = f.position(800, 1000, 1000)
    assert (s.why, s.playing) == ("wait", False) and s.pos == pytest.approx(1000)
    assert f.position(900, 1100, 1100) is None
    assert f.tick(1150) is None
    s = f.tick(1210)
    assert s is not None and s.why == "resume" and s.pos >= 1000
    # 超前 1 秒以上：當作跳轉，往回
    f = started()
    s = f.position(1000 - AHEAD_SEEK_MS - 10, 1000, 1000)
    assert s.why == "seek" and s.playing and s.pos == pytest.approx(-10)


def test_stall_holds_and_the_next_position_resumes():
    f = started()
    assert f.tick(100 + STALL_MS - 10) is None
    s = f.tick(100 + STALL_MS + 10)
    assert (s.why, s.playing) == ("stall", False)
    held = s.pos
    # 停住之後畫面不動
    assert f.displayed(5000) == held
    s = f.position(4000, 4000, 4000)
    assert (s.why, s.playing, s.pos) == ("resume", True, 4000)


def test_pause_freezes_and_play_continues():
    f = started()
    s = f.set_state("pause", 600)
    assert (s.why, s.playing) == ("pause", False) and s.pos == pytest.approx(600)
    assert f.displayed(5000) == pytest.approx(600)
    # 暫停中不送位置；續播從暫停的地方走
    s = f.set_state("play", 5000)
    assert s.playing and s.pos == pytest.approx(600)
    # 停止：回到 0、等新的開始
    s = f.set_state("stop", 6000)
    assert (s.pos, s.playing, s.why) == (0, False, "stop")
    assert f.set_state("play", 6100).why == "hold"


def test_positions_while_paused_do_not_resync():
    f = started()
    f.set_state("pause", 600)
    assert f.position(600, 700, 700) is None
    assert f.tick(5000) is None


def test_player_rate_drives_the_estimate_and_the_view():
    """播放器變速：位置帶 rate 時照它推算、畫面照它走；速率變了馬上重排；沒給照上一次。"""
    f = started()
    # 1.5 倍：速率變了，馬上重排、畫面照 1.5 倍走
    s = f.position(200, 200, 200, rate=1.5)
    assert s is not None and s.why == "rate" and s.playing and s.rate == pytest.approx(1.5)
    assert f.actual(1200) == pytest.approx(200 + 1000 * 1.5)
    assert f.displayed(1200) == pytest.approx(200 + 1000 * 1.5)
    # 照 1.5 倍走的位置接著來：沒給 rate＝照上一次，不重排
    assert f.position(1700, 1200, 1200) is None
    assert f.position(3200, 2200, 2200, rate=1.5) is None
    # 換頁時的速率以播放器的速率為底
    assert f.next_rate(2200, 5000) == pytest.approx(1.5)
    # 範圍外的值當作沒給
    assert f.position(4700, 3200, 3200, rate=0.0) is None and f.play_rate == pytest.approx(1.5)
    # 回到原速
    s = f.position(6200, 4200, 4200, rate=1.0)
    assert s.why == "rate" and s.rate == pytest.approx(1.0)


def test_player_rate_resets_on_stop_and_new_track():
    f = started()
    f.position(200, 200, 200, rate=0.5)
    assert f.play_rate == pytest.approx(0.5)
    f.set_state("stop", 300)
    assert f.play_rate == 1.0
    f.set_state("play", 400)
    f.position(0, 400, 400, rate=2.0)
    f.track(500)
    assert f.play_rate == 1.0
