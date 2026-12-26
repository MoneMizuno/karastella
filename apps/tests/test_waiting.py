"""等背景做完、畫面不卡住（karastella_qt/waiting.py；gui-style §5.1）：很快就好的不跳視窗；慢的跳「進行中」、期間畫面照樣在跑、
Esc 關不掉；背景丟的例外照樣丟出來。"""

import threading

import pytest
from karastella_qt import waiting
from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QApplication, QMainWindow
from PySide6.QtTest import QTest


@pytest.fixture
def win(qtbot):
    w = QMainWindow()
    qtbot.addWidget(w)
    return w


def busy():
    return next((w for w in QApplication.topLevelWidgets() if w.objectName() == "busy" and w.isVisible()), None)


def test_a_quick_one_shows_nothing(win, monkeypatch):
    monkeypatch.setattr(waiting, "NOW", 30)
    monkeypatch.setattr(waiting, "_Busy", lambda *_a: pytest.fail("不該跳視窗"))
    assert waiting.wait_for(win, lambda: 7, "正在…") == 7


def test_a_slow_one_keeps_the_window_alive(win, monkeypatch):
    monkeypatch.setattr(waiting, "NOW", 0.02)
    go, seen = threading.Event(), []

    def look():
        dlg = busy()
        assert dlg is not None and dlg.labelText() == "正在做"
        # Esc 不會關掉
        QTest.keyClick(dlg, Qt.Key.Key_Escape)
        seen.append(dlg.isVisible())
        go.set()

    QTimer.singleShot(50, look)
    assert waiting.wait_for(win, lambda: go.wait(20) and 8, "正在做") == 8
    assert seen == [True] and busy() is None


def test_errors_come_back(win, monkeypatch):
    def bad():
        raise OSError("讀不了")

    with pytest.raises(OSError, match="讀不了"):
        waiting.wait_for(win, bad, "正在…")
    monkeypatch.setattr(waiting, "NOW", 0)
    with pytest.raises(OSError, match="讀不了"):
        waiting.wait_for(win, bad, "正在…")
