"""把顯示時間軸交給共用渲染模組。

- 對時（Follower 的 `Sync`）：歌曲的位置減掉偏移＝歌詞的時間；取那個時刻的顯示視圖顯示，並把下一份先排在後面那一頁
  （到換頁的時刻由繪製端自己換；主執行緒卡住時照常）。
- 換好頁（主執行緒有空時收到）：補再下一份；這一次自然重排順便修小誤差（Follower.next_rate）。
- 偏移＝全域時間偏移＋播放器預設偏移＋本首微調（正值＝歌詞延後；lyrics-ui §3.4）；改了只重新對時，不重建時間軸。
- 沒有歌詞時顯示一行訊息（曲名、找不到歌詞…），或什麼都不顯示。
"""

import json

import karastella

from karastella_lyrics.follow import Sync

EMPTY_RESERVE = {"main_reading": 0, "simultaneous": 0, "simultaneous_reading": 0}


def message_scene(text, idle=False):
    """只有一行訊息的顯示視圖（idle＝淡色）。"""
    return {"v": 2, "state": "idle" if idle else "message", "message": text, "reserve": dict(EMPTY_RESERVE), "rows": []}


def blank_scene():
    return {"v": 2, "state": "idle", "reserve": dict(EMPTY_RESERVE), "rows": []}


# 設定畫面的示範文字停在哪一刻（毫秒）：唱到一半，未唱、已唱的顏色都看得到（Rust 版 present::DEMO_AT_MS 同值）
DEMO_AT_MS = 1000


class Presenter:
    def __init__(self, host, follower, clock=None):
        self.host = host
        self.follower = follower
        self.clock = clock or karastella.mono_ms
        # 補建頁時間用同一個時鐘（Sync.at 是這個時鐘的時刻）
        host.clock = self.clock
        self.display = None
        self.offset = 0.0
        self.cur_hi = None
        self.next_hi = None
        self.syncs = 0
        self.last = None
        # 最後一次顯示的訊息（設定畫面關掉、樣式改了時照原樣再顯示一次）
        self.last_message = ("", False)
        self.demo = None
        host.on_page_switched(self._switched)

    # ── 內容

    def set_display(self, display):
        """換一份顯示時間軸（換曲、重讀、改了顯示的設定）；None＝沒有歌詞。之後呼叫端照目前的狀態對時一次。"""
        self.display = display
        self.cur_hi = self.next_hi = None

    def show_message(self, text, idle=False):
        self.display = None
        self.cur_hi = self.next_hi = None
        self.last_message = (text, idle)
        if self.demo is not None:
            # 設定畫面開著：沒有歌詞時顯示示範文字（lyrics-ui §1）
            self.host.show(self.demo, DEMO_AT_MS, False)
            return
        self.host.show(message_scene(text, idle) if text else blank_scene(), 0, False)

    def set_demo(self, scene):
        """設定畫面開著時的示範文字（None＝關掉）；有歌詞時照常顯示歌詞。"""
        self.demo = scene
        self.refresh()

    def refresh(self):
        """照目前的內容重畫（字型、樣式改了）：有歌詞照目前的位置重新對時，沒有就再顯示一次訊息或示範文字。"""
        if self.display is not None:
            if self.follower.shown is not None:
                self.resync()
            return
        text, idle = self.last_message
        if self.demo is not None:
            self.host.show(self.demo, DEMO_AT_MS, False)
        else:
            self.host.show(message_scene(text, idle) if text else blank_scene(), 0, False)

    def set_offset(self, ms):
        """偏移改了：照畫面目前的位置重新對時（不重建時間軸）。"""
        self.offset = float(ms)
        self.resync()

    def resync(self):
        f = self.follower
        if f.shown is None:
            return
        now = self.clock()
        self.apply(Sync(f.displayed(now), bool(f.shown[3]), f.shown[2], why="resync", at=now))

    # ── 對時

    def lyric_time(self, song_pos):
        return round(song_pos - self.offset)

    def apply(self, sync):
        """照 Follower 的決定對時。"""
        if sync is None or self.display is None:
            return
        t = self.lyric_time(sync.pos)
        # sync.pos 是哪一刻的值：建頁、排字花的時間由渲染端補回去（host.py「建頁花的時間補回去」）
        at = sync.at if sync.at is not None else self.clock()
        scene, _lo, hi = self.display.scene_at(t)
        self.host.show(json.loads(scene), t, sync.playing, sync.rate, anchor=at)
        self.syncs += 1
        self.last = (t, sync.playing, sync.rate, sync.why)
        self.cur_hi = hi
        self._queue(t, sync.playing, sync.rate, at, front=False)

    def _queue(self, t, playing, rate, at, front):
        """下一份排在後面那一頁。front＝前面那一頁也照 t 重排（速率改了）；否則前面那一頁照原本排的繼續跑。"""
        if self.cur_hi is None or self.display is None:
            self.next_hi = None
            return
        scene, _lo, hi = self.display.scene_at(self.cur_hi)
        if front:
            self.host.queue_next(json.loads(scene), self.cur_hi, t, playing, rate, anchor=at)
        else:
            self.host.queue_back(json.loads(scene), self.cur_hi, t, playing, rate, anchor=at)
        self.next_hi = hi

    def _switched(self):
        """繪製端換好頁了：再下一份排上去；這一段順便修小誤差。"""
        if self.display is None:
            return
        f = self.follower
        now = self.clock()
        self.cur_hi = self.next_hi
        playing = f.shown is not None and bool(f.shown[3])
        span = (self.cur_hi - self.lyric_time(f.displayed(now))) if self.cur_hi is not None else 0
        rate = f.next_rate(now, span) if playing else 1.0
        t = self.lyric_time(f.displayed(now))
        if self.cur_hi is None:
            self.next_hi = None
            if rate != 1.0:
                self.host.sync(t, playing, rate, anchor=now)
            return
        # 速率沒變：正在掃的那一句不重排（重排會讓它往回跳一下、晚掉建頁的時間），只補後面那一頁
        self._queue(t, playing, rate, now, front=rate != 1.0)
