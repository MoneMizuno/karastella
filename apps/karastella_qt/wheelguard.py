"""滾輪不改沒有焦點的數字框、下拉選單、滑桿（滑鼠停在上面捲動就改到值）。

沒有焦點時，滾輪交給外層可捲動的區域（設定畫面照常往下捲）；點一下或 Tab 到那個欄位、有了焦點之後，滾輪照常調值。
`install(app)` 在 `boot.application` 裡裝一次，Studio 與桌面歌詞都用。
"""

from PySide6.QtCore import QCoreApplication, QEvent, QObject, Qt
from PySide6.QtWidgets import QAbstractScrollArea, QAbstractSpinBox, QComboBox, QSlider, QWidget

# 捲軸不擋（外層捲動時就是把滾輪交給捲軸）
GUARDED = (QAbstractSpinBox, QComboBox, QSlider)


def _guarded(obj):
    """obj 本身或它所屬的（數字框裡的輸入框）是要擋的欄位：回那個欄位；不是時 None。"""
    w = obj if isinstance(obj, QWidget) else None
    while w is not None:
        if isinstance(w, GUARDED):
            return w
        # 數字框裡面的 QLineEdit：往上找一層就好
        if not isinstance(w.parentWidget(), GUARDED):
            return None
        w = w.parentWidget()
    return None


class WheelGuard(QObject):
    _forwarding = False

    def eventFilter(self, obj, e):
        t = e.type()
        if t == QEvent.Type.Polish and isinstance(obj, GUARDED) and obj.focusPolicy() == Qt.FocusPolicy.WheelFocus:
            # 預設的 WheelFocus 會在捲動時先把焦點給它：改成點一下或 Tab 才拿焦點
            obj.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
            return False
        if t != QEvent.Type.Wheel:
            return False
        w = _guarded(obj)
        if w is None or w.hasFocus() or (w.focusProxy() is not None and w.focusProxy().hasFocus()):
            return False
        # 交給外層可捲動的區域；沒有的話就不動
        p = w.parentWidget()
        while p is not None and not isinstance(p, QAbstractScrollArea):
            p = p.parentWidget()
        if p is not None and not self._forwarding:
            self._forwarding = True
            try:
                QCoreApplication.sendEvent(p.viewport(), e)
            finally:
                self._forwarding = False
        return True


def install(app):
    """裝一次（重複呼叫不會裝第二個）；回傳那個過濾器。"""
    guard = getattr(app, "_kotonoha_wheel_guard", None)
    if guard is None:
        guard = WheelGuard(app)
        app.installEventFilter(guard)
        app._kotonoha_wheel_guard = guard
    return guard
