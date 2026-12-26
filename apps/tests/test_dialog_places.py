"""對話框記住大小與位置（design/dialogs §1、settings §9.2；karastella_qt/dialogs.py、winpos.py）。"""

from pathlib import Path

import pytest
from karastella_qt import dialogs
from karastella_qt.dialogs import Dialog
from karastella_qt.settings import Settings


class Sample(Dialog):
    pass


@pytest.fixture
def remembered(tmp_path):
    settings = Settings(str(tmp_path))
    dialogs.use(settings)
    yield settings
    dialogs.use(None)


def test_a_dialog_comes_back_where_it_was_left(qtbot, remembered):
    d = Sample()
    qtbot.addWidget(d)
    d.show()
    d.setGeometry(120, 140, 420, 260)
    d.close()
    again = Sample()
    qtbot.addWidget(again)
    again.show()
    g = again.geometry()
    assert (g.x(), g.y(), g.width(), g.height()) == (120, 140, 420, 260)


def test_each_dialog_keeps_its_own_place(qtbot, remembered):
    a, b = Sample(), Sample()
    a.setObjectName("sample.a")
    b.setObjectName("sample.b")
    for d, x in ((a, 100), (b, 300)):
        qtbot.addWidget(d)
        d.show()
        d.setGeometry(x, 200, 400, 250)
        d.close()
    state, _kept, _diags = remembered.ui_state()
    assert {k: v["x"] for k, v in state["windows"].items()} == {"sample.a": 100, "sample.b": 300}


def test_fields_it_does_not_know_are_kept(qtbot, remembered):
    """較新的版本多寫的欄位，不因為再記一次位置而不見；不再最大化時拿掉「最大化」。"""
    state, _kept, _diags = remembered.ui_state()
    state["windows"] = {"sample.a": {"x": 1, "later": "留著", "max": True}}
    assert remembered.save_ui_state(state).ok
    d = Sample()
    d.setObjectName("sample.a")
    qtbot.addWidget(d)
    d.show()
    d.setGeometry(100, 200, 400, 250)
    d.close()
    got = remembered.ui_state()[0]["windows"]["sample.a"]
    assert got["later"] == "留著" and got["x"] == 100 and "max" not in got


def test_a_dialog_follows_the_main_window_to_another_screen(qtbot, remembered, monkeypatch):
    """上次和主視窗在同一個螢幕、主視窗現在換了螢幕：開在主視窗中央（大小照記的）；同一個對話框再打開時也一樣。
    使用者自己放在別的螢幕的，照放的。"""
    from karastella_qt import winpos
    from PySide6.QtWidgets import QMainWindow

    here = winpos._screens()
    name, real = next(iter(here.items()))
    # 只有一個螢幕的電腦上也驗得到：假裝另外還有一個
    monkeypatch.setattr(winpos, "_screens", lambda: {**here, "另一個螢幕": real})
    main = QMainWindow()
    qtbot.addWidget(main)
    main.setGeometry(200, 160, 800, 600)
    main.show()

    def left_on(screen, with_main):
        state, _kept, _diags = remembered.ui_state()
        entry = {"screen": screen, "x": 30, "y": 60, "w": 300, "h": 200}
        state["windows"] = {"sample.a": entry if with_main is None else {**entry, "with_main": with_main}}
        assert remembered.save_ui_state(state).ok

    def opened(d=None):
        if d is None:
            d = Sample(main)
            d.setObjectName("sample.a")
            qtbot.addWidget(d)
        d.show()
        g = d.geometry()
        near = (g.center() - main.frameGeometry().center()).manhattanLength() < 60
        return d, near, (g.x(), g.y(), g.width(), g.height())

    for with_main in (True, None):
        left_on("另一個螢幕", with_main)
        d, near, g = opened()
        assert near and g[2:] == (300, 200)
        d.close()
        # 關掉時記的是現在的螢幕、和主視窗在一起
        got = remembered.ui_state()[0]["windows"]["sample.a"]
        assert got["screen"] == name and got["with_main"] is True
    left_on("另一個螢幕", False)
    d, near, g = opened()
    assert not near and g == (30, 60, 300, 200)
    # 同一個對話框再打開：留在原本的地方；主視窗換了螢幕才跟過去
    d.close()
    d.setGeometry(40, 70, 300, 200)
    _, near, g = opened(d)
    assert not near and g[:2] == (40, 70)
    d.hide()
    left_on("另一個螢幕", True)
    assert opened(d)[1]


def test_moving_the_main_window_away_keeps_the_dialog_with_it(qtbot, remembered, monkeypatch):
    """對話框開著時搬走的是主視窗：對話框沒有動過，下次照樣跟著主視窗。自己把對話框搬到別的螢幕的才算分開。"""
    from karastella_qt import winpos
    from PySide6.QtWidgets import QMainWindow

    main = QMainWindow()
    qtbot.addWidget(main)
    main.show()
    at = {"main": "左", "dialog": "左"}
    monkeypatch.setattr(winpos, "_screen_name", lambda w: at["main" if w is main else "dialog"])

    def closed(**moved):
        """在左邊的螢幕打開，開著時照 `moved` 搬，關掉之後記了什麼。"""
        at.update(main="左", dialog="左")
        d = Sample(main)
        d.setObjectName("sample.b")
        qtbot.addWidget(d)
        d.show()
        at.update(moved)
        d.close()
        got = remembered.ui_state()[0]["windows"]["sample.b"]
        return got["screen"], got["with_main"]

    assert closed() == ("左", True)
    assert closed(main="右") == ("左", True)
    assert closed(dialog="右") == ("右", False)
    assert closed(main="右", dialog="右") == ("右", True)


def test_nothing_is_written_without_settings(qtbot, tmp_path):
    dialogs.use(None)
    d = Sample()
    qtbot.addWidget(d)
    d.show()
    d.close()
    assert not list(Path(tmp_path).iterdir())


def test_a_confirm_dialog_ignores_the_key_that_opened_it(qtbot, monkeypatch):
    """會改資料的確認（dialogs §1）：剛出現的半秒內按 Enter、助記符都不算同意；之後照常。"""
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QPushButton, QVBoxLayout

    now = [100.0]
    monkeypatch.setattr(dialogs.time, "monotonic", lambda: now[0])

    class Confirm(Dialog):
        CONFIRM = True

        def __init__(self):
            super().__init__()
            self.hits = 0
            b = self.button = QPushButton("刪除(&D)")
            b.clicked.connect(self.hit)
            QVBoxLayout(self).addWidget(b)

        def hit(self):
            self.hits += 1

    d = Confirm()
    qtbot.addWidget(d)
    d.show()
    d.button.setFocus()
    qtbot.keyClick(d.button, Qt.Key.Key_Return)
    qtbot.keyClick(d.button, Qt.Key.Key_Space)
    qtbot.keyClick(d.button, Qt.Key.Key_D, Qt.KeyboardModifier.AltModifier)
    assert d.hits == 0
    now[0] += 0.6
    qtbot.keyClick(d.button, Qt.Key.Key_Space)
    assert d.hits == 1
    # 關掉之後不再攔別的視窗的鍵
    d.close()
    assert d._guard is None or not d.isVisible()
