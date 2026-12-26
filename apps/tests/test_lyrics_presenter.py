"""桌面歌詞的呈現端（presenter.py）：交給渲染端的時間帶著「是哪一刻的值」，自然換頁時正在掃的那一句不重排
（「卡頓一下」「其中一句突然變晚、拉回去又是準的」）。不開視窗：假的渲染端只記呼叫。"""

import json

from karastella_lyrics.follow import Follower
from karastella_lyrics.presenter import Presenter


class FakeHost:
    def __init__(self):
        self.calls = []
        self.clock = None

    def on_page_switched(self, fn):
        self.switched = fn

    def show(self, scene, clock_ms, playing, rate=1.0, anchor=None):
        self.calls.append(("show", clock_ms, playing, rate, anchor))

    def queue_next(self, scene, at, clock_ms, playing, rate=1.0, anchor=None):
        self.calls.append(("queue_next", at, clock_ms, playing, rate, anchor))

    def queue_back(self, scene, at, clock_ms, playing, rate=1.0, anchor=None):
        self.calls.append(("queue_back", at, clock_ms, playing, rate, anchor))

    def sync(self, clock_ms, playing, rate=1.0, anchor=None):
        self.calls.append(("sync", clock_ms, playing, rate, anchor))


class FakeDisplay:
    """每 1000 ms 一頁。"""

    def scene_at(self, t):
        lo = (int(t) // 1000) * 1000
        return json.dumps({"v": 2, "state": "lyrics", "rows": []}), lo, lo + 1000


def setup():
    now = [5_000.0]
    host = FakeHost()
    f = Follower()
    p = Presenter(host, f, clock=lambda: now[0])
    p.set_display(FakeDisplay())
    return now, host, f, p


def test_the_clock_is_shared_and_every_call_says_when_its_time_was_taken():
    now, host, f, p = setup()
    assert host.clock() == now[0]
    f.set_state("play", now[0])
    f.position(0, now[0], now[0])
    p.apply(f.position(100, now[0], now[0]))
    kinds = [c[0] for c in host.calls]
    assert kinds == ["show", "queue_back"]
    # 兩個呼叫都帶著算時間的那一刻（建頁花的時間由渲染端補）
    assert host.calls[0][4] == now[0] and host.calls[1][5] == now[0]


def test_a_natural_page_switch_does_not_restart_the_line_being_swept():
    now, host, f, p = setup()
    f.set_state("play", now[0])
    f.position(0, now[0], now[0])
    p.apply(f.position(100, now[0], now[0]))
    host.calls.clear()
    # 換好頁（繪製端）：沒有要修的誤差 → 只補後面那一頁
    now[0] += 900
    p._switched()
    assert [c[0] for c in host.calls] == ["queue_back"]
    assert host.calls[0][1] == 2000 and host.calls[0][5] == now[0]
    # 有小誤差要用速率修：前面那一頁照新的速率重排（照樣帶著時刻）
    host.calls.clear()
    f.error = 30.0
    now[0] += 1000
    p._switched()
    assert [c[0] for c in host.calls] == ["queue_next"]
    assert host.calls[0][4] != 1.0 and host.calls[0][5] == now[0]
