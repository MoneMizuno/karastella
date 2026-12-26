"""輸入法組字中（還沒確定）的字：要讀輸入框的內容之前，先請輸入法把它交出來。

Qt 在焦點離開之前會呼叫 `QInputMethod.commit()`，但 Windows 的外掛沒有實作它（空的），組字中的字到焦點換過去之後才送回原來的
輸入框——「離開就套用」的格子這時已經讀完、收掉了，那幾個字就不見。Windows 上送得出來的是 `reset()`；macOS 與 Linux 的
`reset()` 是丟掉，所以只在 Windows 用。
"""

import sys

from PySide6.QtCore import QEvent, QObject
from PySide6.QtGui import QGuiApplication
from PySide6.QtWidgets import QStyledItemDelegate


def finish():
    """組字中的字交給目前有焦點的輸入框；沒有在組字時什麼都不做。"""
    im = QGuiApplication.inputMethod()
    im.commit()
    if sys.platform == "win32":
        im.reset()


class Guard(QObject):
    """裝在輸入框上（`installEventFilter`），補 Windows 上 Qt 沒做的三件事：
    - 焦點要離開之前先交字：離開就讀內容、收掉的格子才拿得到組字中的字。
    - 在同一個框裡按滑鼠之前先交字：不然游標先移過去，組字中的字會跑到按的位置。
    - 交字還沒處理完又來一次的不收：交字時的檢查停用了有焦點的按鈕之類的，焦點再移一次，Qt 會把同一段再送一次。"""

    def __init__(self, parent=None):
        super().__init__(parent)
        self._busy = False

    def eventFilter(self, box, e):
        t = e.type()
        if t in (QEvent.Type.FocusAboutToChange, QEvent.Type.MouseButtonPress):
            finish()
        elif t == QEvent.Type.InputMethod and e.commitString():
            if self._busy:
                return True
            self._busy = True
            try:
                box.event(e)
            finally:
                self._busy = False
            return True
        return False


def guard(box):
    """在這個輸入框裝上 `Guard`，回同一個輸入框。"""
    box.installEventFilter(Guard(box))
    return box


class CellDelegate(QStyledItemDelegate):
    """表格的格子：編輯框離開就讀內容、收掉，一樣要先交字。"""

    def createEditor(self, parent, option, index):
        box = super().createEditor(parent, option, index)
        return box if box is None else guard(box)
