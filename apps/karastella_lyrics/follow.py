"""播放器的位置 → 畫面怎麼對時（plugin-ipc §3）。只做算術，沒有 Qt，時間一律是 `karastella.mono_ms()`。

畫面（共用渲染模組）收到一次 `sync(位置, 在播, 速率)` 之後在繪製執行緒上自己往前走；每一次 sync 都會拆掉重建動畫，
所以不能每則位置都呼叫。這裡決定什麼時候要重新對時，回傳 `Sync`（呼叫端照它對時）或 None（不用動）：

- 開始、跳轉、換曲後：第二則位置到之前停在跳轉的目標（或 0），不往前推（SP8：第一段位置會先停一下）。
- 播放中 1 秒沒有新位置：停在最後推算的位置、顯示成暫停，等新位置再追（`ping` 照常來不代表位置在走）。
- 新位置和畫面的估計差不到 50 ms：不重排；記下誤差，下一次自然重排（換頁）時把速率設成 1＋誤差÷到再下一次重排的時間
  （上限 ±3%），再下一次回到 1.0——不會修過頭來回震盪。
- 畫面落後 50 ms 以上：重排往前跳。超前 50 ms～1 秒：停住，等實際位置追上再走（不倒退）。超前 1 秒以上：當作跳轉，重排往回。

- 播放器變速：位置帶了選填的 `rate`（例：VLC 調了播放速度）時，兩則位置之間照它推算、
  畫面也照它的速度走；速率變了馬上重排（why＝rate）。沒給＝照上一次的（一開始 1.0）；換曲、停止時回到 1.0。

數字都是暫定值（PV-76）。位置都是歌曲的時間（毫秒）；偏移由呼叫端另外加。
"""

from dataclasses import dataclass, replace

# 暫定，PV-76
STALL_MS = 1000.0
SMALL_MS = 50.0
AHEAD_SEEK_MS = 1000.0
MAX_RATE_DELTA = 0.03
# 播放器送來的速率收多少（範圍外的當作沒給；VLC 是 0.25～4 倍）
RATE_RANGE = (0.1, 10.0)
# 速率差這麼多才算變了（避免浮點數的抖動一直重排）
RATE_EPS = 0.001


@dataclass(frozen=True)
class Sync:
    """請畫面從 `pos`（歌曲的時間）開始；`playing`＝照時間走；`rate`＝速率。"""

    pos: float
    playing: bool
    rate: float = 1.0
    # 為什麼對時（記錄與測試用）：start、hold、resume、jump、wait、seek、stall、pause、stop
    why: str = ""
    # pos 是哪一刻的值（mono_ms）；渲染端照它補建頁花的時間。None＝交出去的這一刻
    at: float | None = None


class Follower:
    def __init__(self):
        self.reset()

    def reset(self):
        self.state = "stop"
        # 最近一則位置：(pos_ms, mono_ms)
        self.report = None
        # 開始、跳轉、換曲後等第二則位置；hold＝那段期間停在哪裡
        self.awaiting = True
        self.hold = 0.0
        self.since = 0
        # 畫面目前的樣子：(pos, mono, rate, playing)；None＝還沒對時過
        self.shown = None
        # 超前時停住、等追上的位置
        self.wait_at = None
        self.stalled = False
        # 下一次自然重排要修的誤差（毫秒，正＝畫面落後）
        self.error = 0.0
        # 播放器的速率（位置帶的 rate；沒給過＝1.0）
        self.play_rate = 1.0

    # ── 畫面目前在哪裡

    def displayed(self, now):
        """畫面此刻顯示的位置（照最後一次對時往前推）。"""
        if self.shown is None:
            return self.hold
        pos, mono, rate, playing = self.shown
        return pos + (now - mono) * rate if playing else pos

    def actual(self, now):
        """照最近一則位置推算的實際位置；還沒有位置時是 None。"""
        if self.report is None:
            return None
        pos, mono = self.report
        return pos + (now - mono) * self.play_rate if self.state == "play" else pos

    def _apply(self, sync, now):
        if sync.playing and sync.rate == 1.0 and self.play_rate != 1.0:
            # 照時間走的對時一律用播放器的速率
            sync = replace(sync, rate=self.play_rate)
        self.shown = (sync.pos, now, sync.rate, sync.playing)
        return replace(sync, at=now)

    # ── 播放器的事件

    def track(self, now):
        """換曲：一切重來（本首微調由呼叫端管）。"""
        state = self.state
        self.reset()
        self.state = state
        return self._apply(Sync(0.0, False, why="hold"), now)

    def set_state(self, state, now):
        if state == self.state:
            return None
        if self.report is not None:
            # 位置的錨點移到這一刻：從播放變成暫停時推到這一刻（位置就停在這裡）；從暫停變成播放時從這一刻起算
            self.report = (self.actual(now), now)
        self.state = state
        self.wait_at = None
        self.stalled = False
        if state == "play":
            if self.awaiting:
                return self._apply(Sync(self.hold, False, why="hold"), now)
            return self._apply(Sync(self.actual(now) if self.report else self.hold, True, why="start"), now)
        if state == "stop":
            self.awaiting = True
            self.hold = 0.0
            self.since = 0
            self.play_rate = 1.0
            return self._apply(Sync(0.0, False, why="stop"), now)
        return self._apply(Sync(self.displayed(now), False, why="pause"), now)

    def seek(self, pos, now):
        self.awaiting = True
        self.hold = float(max(0, pos))
        self.since = 0
        self.report = (self.hold, now)
        self.wait_at = None
        self.stalled = False
        self.error = 0.0
        return self._apply(Sync(self.hold, False, why="seek"), now)

    def position(self, pos, mono, now, rate=None):
        """一則位置（`mono`＝它的時刻，外掛的 mono_clock_ms；`rate`＝播放器的速率，選填）。"""
        self.report = (float(pos), float(mono))
        self.since += 1
        changed = False
        if isinstance(rate, (int, float)) and not isinstance(rate, bool) and RATE_RANGE[0] <= rate <= RATE_RANGE[1]:
            changed = abs(float(rate) - self.play_rate) > RATE_EPS
            if changed:
                self.play_rate = float(rate)
        if self.state != "play":
            return None
        if changed and not self.awaiting:
            # 速率變了：照新的速度重排（不等誤差累積到 50 ms）
            self.stalled = False
            self.wait_at = None
            self.error = 0.0
            return self._apply(Sync(self.actual(now), True, self.play_rate, why="rate"), now)
        if self.awaiting:
            if self.since < 2:
                return None
            self.awaiting = False
            return self._apply(Sync(self.actual(now), True, why="resume"), now)
        if self.stalled:
            self.stalled = False
            return self._apply(Sync(self.actual(now), True, why="resume"), now)
        return self._compare(now)

    def _compare(self, now):
        e = self.actual(now)
        if self.wait_at is not None:
            if e >= self.wait_at:
                self.wait_at = None
                return self._apply(Sync(e, True, why="resume"), now)
            return None
        d = self.displayed(now)
        diff = e - d
        if diff >= SMALL_MS:
            self.error = 0.0
            return self._apply(Sync(e, True, why="jump"), now)
        if diff <= -AHEAD_SEEK_MS:
            self.error = 0.0
            return self._apply(Sync(e, True, why="seek"), now)
        if diff <= -SMALL_MS:
            self.wait_at = d
            return self._apply(Sync(d, False, why="wait"), now)
        self.error = diff
        return None

    def tick(self, now):
        """定時呼叫（例：每 100 ms）：播放中太久沒有位置就停住；超前停住的追上了就走。"""
        if self.state != "play" or self.awaiting or self.report is None:
            return None
        if self.wait_at is not None:
            if self.actual(now) >= self.wait_at:
                self.wait_at = None
                return self._apply(Sync(self.actual(now), True, why="resume"), now)
            return None
        if not self.stalled and now - self.report[1] > STALL_MS:
            self.stalled = True
            return self._apply(Sync(self.displayed(now), False, why="stall"), now)
        return None

    def next_rate(self, now, span_ms):
        """自然重排（換頁）時：這一段的速率。`span_ms`：到再下一次重排的時間（歌曲的時間）。
        有記下的小誤差就修在這一段（上限 ±3%），之後回到 1.0；畫面在播的樣子跟著更新。"""
        if self.shown is None or not self.shown[3]:
            return self.play_rate
        rate = self.play_rate
        if self.error and span_ms and span_ms > 0:
            rate = self.play_rate * (1.0 + max(-MAX_RATE_DELTA, min(MAX_RATE_DELTA, self.error / span_ms)))
        self.error = 0.0
        self.shown = (self.displayed(now), now, rate, True)
        return rate
