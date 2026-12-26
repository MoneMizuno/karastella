"""桌面歌詞的設定寫檔佇列（`karastella_lyrics.writer`）：畫面不等寫檔、順序不亂、沒寫完的值先生效、
寫不進去時保留這次執行的值、慢的記一筆、結束時寫完。

用一個會慢的替身包住核心的設定資料夾（Python 的 sleep 會放開 GIL，模擬磁碟忙）。
"""

import time

import karastella
from karastella_lyrics.writer import SettingsWriter
from karastella_qt.settings import Settings


class SlowStore:
    """包住核心的 ConfigStore：寫入前先等 `delay` 秒；`fail` 為 True 時丟寫不進去。"""

    def __init__(self, real, delay=0.0):
        self._real = real
        self.delay = delay
        self.fail = False
        self.writes = []

    def save_settings(self, items):
        time.sleep(self.delay)
        if self.fail:
            raise karastella.SettingsNotSaved("settings.not_writable", "測試：寫不進去")
        self.writes.append(items)
        return self._real.save_settings(items)

    def ui_state_save(self, state):
        time.sleep(self.delay)
        return self._real.ui_state_save(state)

    def __getattr__(self, name):
        return getattr(self._real, name)


def make(tmp_path, delay=0.0, **kw):
    st = Settings(tmp_path / "config")
    slow = SlowStore(st._store, delay)
    st._store = slow
    return st, slow, SettingsWriter(st, **kw)


def test_submit_does_not_wait_and_values_apply_at_once(qtbot, tmp_path):
    st, slow, w = make(tmp_path, delay=0.15)
    t0 = time.perf_counter()
    for i in range(5):
        w.put({"overlay.font_scale": 100 + i})
    w.put({"overlay.mode": "window"})
    # 6 筆各 0.15 秒＝0.9 秒；送出不等
    assert time.perf_counter() - t0 < 0.1
    assert w.overlay_value("overlay.font_scale", None) == (True, 104)
    assert w.overlay_value("overlay.mode", "ktv") == (True, "window")
    # 沒碰到的鍵照讀檔的值
    assert w.overlay_value("overlay.topmost", True) == (False, True)
    gen = st.generation
    assert w.flush()
    assert w.pending() == 0 and st.generation == gen + 6
    loaded = st.load()
    assert loaded.get("overlay.font_scale") == 104 and loaded.get("overlay.mode") == "window"
    # 寫完之後不再疊
    assert w.overlay_value("overlay.font_scale", 104) == (False, 104)
    # 同一個鍵的舊值輪到時已經過時就略過：font_scale 的 5 筆最多寫第一筆與最後一筆，加上 mode 那一筆
    assert len(slow.writes) <= 3
    w.close()


def test_same_key_keeps_the_last_while_older_finish(qtbot, tmp_path):
    st, _slow, w = make(tmp_path, delay=0.05)
    w.put({"overlay.font_scale": 120})
    w.put({"overlay.font_scale": 130})
    # 第一筆寫完時第二筆還在排：還是看到 130
    qtbot.waitUntil(lambda: w.pending() == 1, timeout=5_000)
    qtbot.wait(10)
    assert w.overlay_value("overlay.font_scale", 120) == (True, 130)
    assert w.flush()
    assert st.load().get("overlay.font_scale") == 130
    w.close()


def test_nested_paths_with_dots_in_the_key(qtbot, tmp_path):
    st, _slow, w = make(tmp_path, delay=0.05)
    sid = "DISPLAY1.dell-27"
    w.put_paths([(["overlay", "layout", "positions", sid], [10, 20])])
    w.put_paths([(["overlay", "layout", "widths", sid], 800)])
    hit, pos = w.overlay_value("overlay.layout.positions", {"other": [1, 2]})
    assert hit and pos == {"other": [1, 2], sid: [10, 20]}
    hit, layout = w.overlay_value("overlay.layout", None)
    assert hit and layout == {"positions": {sid: [10, 20]}, "widths": {sid: 800}}
    # 改回預設（None）＝從表裡拿掉
    w.put_paths([(["overlay", "layout", "widths", sid], None)])
    hit, widths = w.overlay_value("overlay.layout.widths", {sid: 800, "x": 1})
    assert hit and widths == {"x": 1}
    assert w.flush()
    assert st.load().get("overlay.layout.positions") == {sid: [10, 20]}
    w.close()


def test_failed_write_keeps_the_value_for_this_run(qtbot, tmp_path):
    failed = []
    st, slow, w = make(tmp_path, on_failed=failed.append)
    slow.fail = True
    w.put({"overlay.mode": "window"})
    assert w.flush()
    assert failed == ["settings.not_writable"]
    # 設定只在這次執行有效：記憶體裡照新值
    assert w.overlay_value("overlay.mode", "ktv") == (True, "window")
    assert st.load().get("overlay.mode") is None
    w.close()


def test_slow_writes_are_reported(qtbot, tmp_path):
    slow_calls = []
    _st, _slow, w = make(tmp_path, delay=0.25, on_slow=lambda what, ms: slow_calls.append((what, ms)))
    w.put({"overlay.topmost": False})
    assert w.flush()
    assert len(slow_calls) == 1 and slow_calls[0][0] == "save" and slow_calls[0][1] >= 200
    w.close()


def test_ui_state_is_read_modify_write_in_order(qtbot, tmp_path):
    st, _slow, w = make(tmp_path, delay=0.05)
    assert st.save_ui_state({"keep": 1}).ok
    w.update_ui_state(lambda s: {**s, "lyrics_window": {"v": 1, "screens": {"a": [0, 0, 100, 50]}}})
    w.update_ui_state(lambda s: {**s, "lyrics_window": {"v": 1, "screens": {"a": [5, 5, 100, 50]}}})
    assert w.flush()
    state, _kept, _diags = st.ui_state()
    assert state["keep"] == 1 and state["lyrics_window"]["screens"]["a"] == [5, 5, 100, 50]
    w.close()


def test_close_waits_for_the_queue(qtbot, tmp_path):
    st, _slow, w = make(tmp_path, delay=0.1)
    w.put({"overlay.font_scale": 140})
    assert w.close()
    assert st.load().get("overlay.font_scale") == 140


def test_stale_values_for_the_same_key_are_skipped(qtbot, tmp_path):
    """連按（例：調寬度 200 次）：輪到一筆時同一個鍵後面又排了新值就不寫，只寫最後那一次。"""
    st, slow, w = make(tmp_path, delay=0.05)
    for i in range(20):
        w.put({"overlay.font_scale": 100 + i})
    w.put({"overlay.mode": "window", "overlay.font_scale": 150})
    assert w.flush()
    # 第一筆已經在寫的那一次之外，中間的都略過；最後那一筆寫兩個鍵
    assert len(slow.writes) <= 3
    loaded = st.load()
    assert loaded.get("overlay.font_scale") == 150 and loaded.get("overlay.mode") == "window"
    w.close()
