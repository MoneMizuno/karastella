"""滾輪不改沒有焦點的數字框（karastella_qt.wheelguard）。"""

from karastella_qt import wheelguard
from PySide6.QtCore import QPoint, QPointF, Qt
from PySide6.QtGui import QWheelEvent
from PySide6.QtWidgets import QApplication, QScrollArea, QSpinBox, QVBoxLayout, QWidget


def wheel(w, up=True):
    delta = QPoint(0, 120 if up else -120)
    e = QWheelEvent(QPointF(5, 5), QPointF(w.mapToGlobal(QPoint(5, 5))), QPoint(), delta, Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier, Qt.ScrollPhase.NoScrollPhase, False)
    QApplication.sendEvent(w, e)


def test_wheel_only_changes_a_focused_spin_box(qtbot, qapp):
    guard = wheelguard.install(qapp)
    try:
        area = QScrollArea()
        inner = QWidget()
        col = QVBoxLayout(inner)
        spin = QSpinBox()
        spin.setRange(0, 100)
        spin.setValue(50)
        col.addWidget(spin)
        for _ in range(30):
            col.addWidget(QSpinBox())
        area.setWidget(inner)
        area.resize(200, 150)
        qtbot.addWidget(area)
        area.show()
        qtbot.waitExposed(area)
        # 預設的 WheelFocus 改成點一下或 Tab 才拿焦點
        assert spin.focusPolicy() == Qt.FocusPolicy.StrongFocus
        # 沒有焦點：值不變，外層往下捲
        bar = area.verticalScrollBar()
        before = bar.value()
        wheel(spin, up=False)
        assert spin.value() == 50 and bar.value() > before
        # 有焦點：照常調值
        spin.setFocus()
        qtbot.waitUntil(spin.hasFocus, timeout=2000)
        wheel(spin, up=True)
        assert spin.value() == 51
    finally:
        qapp.removeEventFilter(guard)
        qapp._kotonoha_wheel_guard = None
