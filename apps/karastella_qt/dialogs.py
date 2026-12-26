"""對話框的共同底子（design/dialogs §1、settings §9.2）：記住大小與位置。

- 每個對話框記一份，名字照 `WINDOW_KEY`、物件名稱、類別名稱的順序取。打開時照記的放；沒記過、或那個螢幕不在了，照 Qt 的預設
  （主視窗中央）；主視窗換了螢幕時跟著它（winpos.py）。關掉（確定、取消、標題列的 ✕）時記下。
- 設定模組由程式啟動時交進來（[`use`]）；沒交時（測試、沒有設定資料夾）不記。
"""

import time

from PySide6.QtCore import QEvent, QObject, Qt
from PySide6.QtWidgets import QAbstractButton, QApplication, QDialog, QWidget

from karastella_qt import winpos

_settings = None
# 會改資料的確認出現後多久不收確認鍵（秒；dialogs §1）
CONFIRM_GUARD_S = 0.5


def use(settings):
    """之後的對話框記在哪個設定模組裡（None＝不記）。"""
    global _settings
    _settings = settings


class ConfirmGuard(QObject):
    """會改資料的確認（dialogs §1）：剛出現的 0.5 秒內、按住連發時，不收會按到按鈕的鍵——開出它的那一下多按的不會同意。
    清單自己的鍵（↑↓、Enter 跳至位置）與 Esc 照常。"""

    def __init__(self, dialog):
        super().__init__(dialog)
        self._dialog = dialog
        self._until = 0.0

    def start(self):
        self._until = time.monotonic() + CONFIRM_GUARD_S
        QApplication.instance().installEventFilter(self)

    def stop(self):
        QApplication.instance().removeEventFilter(self)

    def eventFilter(self, watched, e):
        if e.type() not in (QEvent.Type.KeyPress, QEvent.Type.ShortcutOverride):
            return False
        if not isinstance(watched, QWidget) or watched.window() is not self._dialog:
            return False
        mnemonic = bool(e.modifiers() & Qt.KeyboardModifier.AltModifier) and e.key() != Qt.Key.Key_Alt
        press = isinstance(watched, QAbstractButton) and e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Space)
        if (mnemonic or press) and (e.isAutoRepeat() or time.monotonic() < self._until):
            # 助記符：接下這個鍵，才不會走快捷鍵那一條
            e.accept()
            return True
        return False


class Dialog(QDialog):
    WINDOW_KEY = None
    # 會改資料的確認（影響預覽、刪除）
    CONFIRM = False
    _guard = None
    _placed_by_key = False

    def _window_key(self):
        return self.WINDOW_KEY or self.objectName() or type(self).__name__

    def showEvent(self, e):
        if _settings is not None and not e.spontaneous():
            again, self._placed_by_key = self._placed_by_key, True
            winpos.restore(self, _settings, self._window_key(), again)
        if self.CONFIRM and not e.spontaneous():
            if self._guard is None:
                self._guard = ConfirmGuard(self)
            self._guard.start()
        super().showEvent(e)

    def hideEvent(self, e):
        # 縮到最小時系統也送隱藏（spontaneous），那時的位置不是使用者放的
        if _settings is not None and self._placed_by_key and not e.spontaneous():
            winpos.remember(self, _settings, self._window_key())
        if self._guard is not None and not e.spontaneous():
            self._guard.stop()
        super().hideEvent(e)
