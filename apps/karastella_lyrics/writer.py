"""桌面歌詞的設定寫檔佇列：選單裡的開關、拖移過的位置、視窗大小不在畫面執行緒寫檔。

使用者觀點：磁碟忙的時候（例：另一個程式在大量寫入），按選單裡的開關以前要等寫檔做完，整個選單像卡住；現在按下去畫面
馬上照新的值走，寫檔在背後排隊做。

技術觀點：
- 一條寫檔執行緒＋佇列：照送出的順序寫，同一個鍵後寫的蓋前寫的（核心 store 每次「加鎖 → 暫存檔 → 改名」）。
  輪到一筆時，裡面的鍵若後面又排了新值就略過不寫（連按、拖曳只寫最後那一次）；整筆都略過就不碰檔。
- 還沒寫完的值放在 `unflushed`（路徑 tuple → 值；None＝改回預設），讀設定時先看它（`overlay_value`），
  所以讀檔讀到舊內容也不會跳回舊值。寫完那一筆才把設定世代加一、從 `unflushed` 拿掉（同一個鍵後面又排了新的
  就留著）。
- 核心的寫檔要放開 GIL 畫面才真的不等（`karastella-py` 的 `ConfigStore.save_settings`、`ui_state_save`）；
  沒放開時行為和以前一樣正確，只是畫面照舊等。
- 每一筆量耗時，超過 `SLOW_MS` 交給 `on_slow`（寫記錄檔，找選單卡住的原因）。
- 結束時 `flush()` 等佇列寫完（最多 `FLUSH_TIMEOUT_S` 秒），不丟掉最後的改動。
"""

import queue
import threading
import time

from PySide6.QtCore import QObject, Signal

# 超過這麼久就記一筆（建議值）
SLOW_MS = 200
# 結束時最多等佇列寫完多久
FLUSH_TIMEOUT_S = 5.0

_STOP = object()


class SettingsWriter(QObject):
    # (序號, 種類, 成功?, 失敗的代碼, 耗時毫秒)：在寫檔執行緒送出，Qt 自動排回畫面執行緒
    _done = Signal(int, str, bool, str, float)

    def __init__(self, settings, on_failed=None, on_slow=None, parent=None):
        super().__init__(parent)
        self.settings = settings
        self.on_failed = on_failed
        self.on_slow = on_slow
        # 路徑 tuple → (序號, 值)
        self._unflushed = {}
        # 路徑 tuple → 最新排的序號（寫檔執行緒用來略過已經過時的值）
        self._latest = {}
        self._seq = 0
        self._q = queue.Queue()
        self._idle = threading.Event()
        self._idle.set()
        self._outstanding = 0
        self._lock = threading.Lock()
        self._done.connect(self._finished)
        self._thread = threading.Thread(target=self._run, name="kotonoha-settings-writer", daemon=True)
        self._thread.start()

    # ── 送出（畫面執行緒）

    def put(self, changes):
        """`{"overlay.mode": "window", "overlay.skin": None}`；None＝改回預設。"""
        return self.put_paths([(k.split("."), v) for k, v in changes.items()])

    def put_paths(self, changes):
        """鍵本身有「.」時用：`[(["overlay", "layout", "positions", sid], [x, y]), …]`。"""
        changes = [(tuple(p), v) for p, v in changes]
        seq = self._next()
        with self._lock:
            for path, _v in changes:
                self._latest[path] = seq
        for path, v in changes:
            self._unflushed[path] = (seq, v)
        items = list(zip([p for p, _v in changes], self.settings.encode_paths(changes), strict=True))

        def job():
            with self._lock:
                fresh = [item for path, item in items if self._latest.get(path) == seq]
            if not fresh:
                # 這幾個鍵後面都排了新值：這一筆不用寫
                return None
            return self.settings.write_items(fresh)

        self._put(seq, "save", job)
        return seq

    def update_ui_state(self, fn):
        """介面狀態是整份讀改寫：`fn(state) → 新的 state`，讀與寫都在寫檔執行緒做（照佇列的順序，不會讀到舊的）。"""
        seq = self._next()

        def job():
            try:
                state, _kept, _diags = self.settings.ui_state()
            except Exception:  # noqa: BLE001 — 讀不到就從空的開始，和以前一樣
                state = {}
            state = dict(state) if isinstance(state, dict) else {}
            return self.settings.save_ui_state(fn(state))

        self._put(seq, "ui_state", job)
        return seq

    def overlay_value(self, key, value):
        """讀設定時：把還沒寫完的值疊上去。`key` 是點分的鍵（例 `overlay.layout.positions`），`value` 是讀檔得到的值。
        回 (有疊到?, 結果)；結果是 None 而有疊到＝改回預設了。"""
        if not self._unflushed:
            return False, value
        want = tuple(key.split("."))
        n = len(want)
        hit = False
        # 照序號排：後寫的蓋前寫的
        for path, (_seq, v) in sorted(self._unflushed.items(), key=lambda kv: kv[1][0]):
            if path == want:
                value, hit = v, True
            elif len(path) > n and path[:n] == want:
                value = dict(value) if isinstance(value, dict) else {}
                node = value
                for part in path[n:-1]:
                    child = node.get(part)
                    child = dict(child) if isinstance(child, dict) else {}
                    node[part] = child
                    node = child
                if v is None:
                    node.pop(path[-1], None)
                else:
                    node[path[-1]] = v
                hit = True
        return hit, value

    def pending(self):
        """還沒寫完的筆數（測試與結束時看）。"""
        with self._lock:
            return self._outstanding

    def flush(self, timeout=FLUSH_TIMEOUT_S):
        """等佇列寫完；回 True＝都寫完了。寫完的結果在畫面執行緒處理（世代、`unflushed`）。"""
        ok = self._idle.wait(timeout)
        from PySide6.QtCore import QCoreApplication

        QCoreApplication.sendPostedEvents(self)
        return ok

    def close(self):
        """結束：先等寫完，再停掉執行緒。"""
        ok = self.flush()
        self._q.put(_STOP)
        self._thread.join(1.0)
        return ok

    # ── 內部

    def _next(self):
        self._seq += 1
        return self._seq

    def _put(self, seq, kind, job):
        with self._lock:
            self._outstanding += 1
            self._idle.clear()
        self._q.put((seq, kind, job))

    def _run(self):
        while True:
            item = self._q.get()
            if item is _STOP:
                return
            seq, kind, job = item
            t0 = time.perf_counter()
            try:
                saved = job()
                ok, code = bool(getattr(saved, "ok", True)), getattr(saved, "code", "") or ""
            except Exception as e:  # noqa: BLE001 — 寫檔執行緒不能默默死掉：當作沒寫成
                ok, code = False, type(e).__name__
            ms = (time.perf_counter() - t0) * 1000.0
            # 先送結果，再說寫完了：`flush` 一醒來就處理送來的結果，順序反過來時會漏掉最後一筆
            self._done.emit(seq, kind, ok, code, ms)
            with self._lock:
                self._outstanding -= 1
                if self._outstanding == 0:
                    self._idle.set()

    def _finished(self, seq, kind, ok, code, ms):
        # 這一筆排的值寫進檔了（同一個鍵後面又排了的序號比較大，不會被拿掉）：讀設定改回讀檔。沒寫成時留著（「設定只在這次執行有效」）
        if ok:
            for path in [p for p, (s, _v) in self._unflushed.items() if s == seq]:
                del self._unflushed[path]
        if kind == "save":
            self.settings.generation += 1
        if not ok and self.on_failed is not None:
            self.on_failed(code)
        if ms > SLOW_MS and self.on_slow is not None:
            self.on_slow(kind, ms)
