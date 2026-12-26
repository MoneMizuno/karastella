"""等一件可能要一點時間的事做完，畫面不卡住（gui-style §5.1）。

`wait_for(win, fn, text)`：`fn` 在背景執行緒跑，做完回它的結果（丟出的例外照樣丟出來），呼叫的地方照樣一行一行往下寫。
0.1 秒內就好的不顯示任何東西；還沒好時跳一個「進行中」的小視窗，這段時間不能操作主視窗（文件不會被改到一半），
但視窗照樣重畫、系統不會當它沒有回應。
"""

import threading

from PySide6.QtCore import QEventLoop, Qt
from PySide6.QtWidgets import QProgressDialog

from karastella_qt import jobs

# 畫面最多等這麼久（秒）
NOW = 0.1


class _Busy(QProgressDialog):
    """進行中：不知道還要多久、不能取消（做到一半停下來沒有意義的事才用這個）。"""

    def __init__(self, win, text):
        super().__init__(text, "", 0, 0, win)
        self.setObjectName("busy")
        self.setCancelButton(None)
        self.setWindowTitle(win.windowTitle() if win is not None else "")
        self.setWindowModality(Qt.WindowModality.ApplicationModal)
        self.setWindowFlag(Qt.WindowType.WindowCloseButtonHint, False)
        self.setAutoClose(False)
        self.setAutoReset(False)

    def reject(self):
        """Esc、關閉鈕不關：做完才由 `wait_for` 收起來。"""


def wait_for(win, fn, text):
    ready, box, loop = threading.Event(), [], QEventLoop()

    def work():
        try:
            box.append((True, fn()))
        except Exception as e:  # noqa: BLE001 — 所有失敗都要回到呼叫的地方
            box.append((False, e))
        ready.set()

    jobs.run(work, lambda _r: loop.quit(), lambda _e: loop.quit())
    if not ready.wait(NOW):
        dlg = _Busy(win, text)
        dlg.show()
        while not box:
            loop.exec()
        dlg.hide()
        dlg.deleteLater()
    ok, value = box[0]
    if not ok:
        raise value
    return value
