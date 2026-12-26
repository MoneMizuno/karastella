"""背景工作（開檔等可能要一點時間的事不在主執行緒做）。

`run(fn, on_done, on_error)`：`fn` 在 Qt 的執行緒池裡跑（核心的呼叫會放開 GIL），結果經訊號回到主執行緒。
同一時間只跑一個時，由呼叫端自己擋（例：開檔中不能再開）。
"""

from PySide6.QtCore import QObject, QRunnable, QThreadPool, Signal


class _Relay(QObject):
    done = Signal(object)
    failed = Signal(object)


class _Job(QRunnable):
    def __init__(self, fn, relay):
        super().__init__()
        self._fn = fn
        self._relay = relay

    def run(self):
        try:
            result = self._fn()
        except Exception as e:  # noqa: BLE001 — 所有失敗都要回到主執行緒顯示，不能在背景執行緒默默消失
            self._relay.failed.emit(e)
            return
        self._relay.done.emit(result)


_alive = set()


def run(fn, on_done, on_error):
    relay = _Relay()
    _alive.add(relay)

    def finish(slot, value):
        _alive.discard(relay)
        relay.deleteLater()
        slot(value)

    relay.done.connect(lambda r: finish(on_done, r))
    relay.failed.connect(lambda e: finish(on_error, e))
    QThreadPool.globalInstance().start(_Job(fn, relay))
