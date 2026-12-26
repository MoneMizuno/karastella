"""觸控打點鈕（design/tablet-adaptation §2；studio-ui §3.2 S26）：按下的瞬間蓋章、兩手輪流、兩種放法、開關與右鍵選單。

蓋章換成計次的假函式：不用音訊也測得到「按一下算幾次」；真的蓋章由 test_tapping.py 測。
"""

import pytest
from karastella_qt.settings import Settings
from karastella_studio.app import build_main_window
from karastella_studio.tappad import StampArea
from karastella_studio.tapping import OFF, STANDBY, SUSPENDED
from PySide6.QtCore import QPoint, Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QLineEdit
from test_tapping import open_window
from test_transport import needs_output


@pytest.fixture(scope="session")
def screen(qapp):
    return QTest.createTouchDevice()


@pytest.fixture
def area(qtbot):
    hits = []
    w = StampArea(lambda: hits.append(sorted(w.lit())), ["左", "右"])
    w.hits = hits
    w.resize(400, 100)
    qtbot.addWidget(w)
    w.show()
    qtbot.waitExposed(w)
    return w


def test_a_mouse_press_counts_once_at_the_moment_it_goes_down(qtbot, area):
    qtbot.mousePress(area, Qt.MouseButton.LeftButton, pos=QPoint(40, 50))
    # 按下就算、亮的是左邊那一塊；放開不再算
    assert len(area.hits) == 1 and area.lit() == {0}
    qtbot.mouseRelease(area, Qt.MouseButton.LeftButton, pos=QPoint(40, 50))
    assert len(area.hits) == 1 and area.lit() == set()
    # 快打時的「連按兩下」一樣算一次；右鍵不算；中間的縫也算
    qtbot.mouseDClick(area, Qt.MouseButton.LeftButton, pos=QPoint(360, 50))
    n = len(area.hits)
    assert n >= 2
    qtbot.mousePress(area, Qt.MouseButton.RightButton, pos=QPoint(40, 50))
    assert len(area.hits) == n
    qtbot.mouseClick(area, Qt.MouseButton.LeftButton, pos=QPoint(200, 50))
    assert len(area.hits) == n + 1
    area.setEnabled(False)
    qtbot.mouseClick(area, Qt.MouseButton.LeftButton, pos=QPoint(40, 50))
    assert len(area.hits) == n + 1


def test_alternating_hands_count_every_finger(qtbot, area, screen):
    """兩手輪流快打：前一指還沒離開、後一指就按下去，後一指那一下馬上就算；放開、移動、按住都不再算。"""
    left, right = QPoint(60, 50), QPoint(340, 50)
    QTest.touchEvent(area, screen).press(1, left, area).commit()
    assert len(area.hits) == 1 and area.lit() == {0}
    QTest.touchEvent(area, screen).stationary(1).press(2, right, area).commit()
    assert len(area.hits) == 2 and area.lit() == {0, 1}
    QTest.touchEvent(area, screen).release(1, left, area).stationary(2).commit()
    assert len(area.hits) == 2 and area.lit() == {1}
    QTest.touchEvent(area, screen).press(3, left, area).stationary(2).commit()
    QTest.touchEvent(area, screen).move(3, left + QPoint(4, 2), area).stationary(2).commit()
    assert len(area.hits) == 3
    QTest.touchEvent(area, screen).release(3, left, area).release(2, right, area).commit()
    QApplication.processEvents()
    # 觸控之後不會再補一次滑鼠的按下
    assert len(area.hits) == 3 and area.lit() == set()


def test_both_places_and_the_context_menu(qtbot, language, tmp_path):
    """平常不出現；打點模式開著、開關打開時照設定出現在最下面或控制列。開關記在介面狀態，電腦上預設關。"""
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.resize(1200, 800)
    win.show()
    qtbot.waitExposed(win)
    pad, tap = win.tap_pad, win.tapping
    seen = lambda: (pad.bar.isVisible(), pad.button.isVisible())
    assert not pad.action.isChecked() and seen() == (False, False)
    pad.action.trigger()
    assert settings.ui_state()[0]["tap_pad"] is True
    assert seen() == (False, False)  # 打點模式還沒開
    tap.state = STANDBY
    tap.stateChanged.emit(STANDBY)
    assert seen() == (True, False)
    # 沒有音訊：變淡、按了不作用
    assert not pad.pads.isEnabled()
    # 橫跨整個視窗、在狀態列上面
    strip = pad.strip.mapTo(win, QPoint(0, 0))
    assert strip.x() <= 12 and pad.strip.width() >= win.width() - 24
    assert strip.y() + pad.strip.height() <= win.statusBar().y() + 1
    # 收起只留標題那一列；展開回來
    tall = pad.strip.height()
    pad.fold.click()
    qtbot.waitUntil(lambda: pad.strip.height() < tall / 2, timeout=3000)
    assert "展開" in pad.fold.text()
    pad.fold.click()
    assert pad.pads.isVisible() and "收起" in pad.fold.text()
    # 還原工作區把它藏起來時會自己回來
    pad.bar.hide()
    qtbot.waitUntil(lambda: pad.bar.isVisible(), timeout=3000)
    # 換到控制列
    assert settings.save({"editor.tap_pad": "toolbar"}).ok
    pad.reload_settings()
    # 工具列等到排版時才顯示新的一項
    qtbot.waitUntil(lambda: seen() == (False, True), timeout=3000)
    assert pad.button.hints[0] == "F／J" and pad.pads.hints[0].endswith("F")
    menu = pad.build_context_menu()
    ids = [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in menu.actions() if not a.isSeparator()]
    assert ids == ["tag.tapMode", "menu.tag.target", "view.panel.tapPad"]
    tap.state = OFF
    tap.stateChanged.emit(OFF)
    qtbot.waitUntil(lambda: seen() == (False, False), timeout=3000)


@needs_output
def test_pressing_the_pad_stamps_and_keeps_tapping(qtbot, language, tmp_path):
    """按打點鈕和按打點鍵同一條路：蓋下去、焦點不變、不擱置；擱置中按下去先回到歌詞表再蓋。"""
    win = open_window(qtbot, language, tmp_path)
    tap, pad, table = win.tapping, win.tap_pad, win.document.table
    pad.action.setChecked(True)
    win.commands.action("tag.tapMode").trigger()
    assert tap.state == STANDBY and pad.bar.isVisible() and pad.pads.isEnabled()
    got = []
    tap.stamped.connect(got.append)
    qtbot.mousePress(pad.pads, Qt.MouseButton.LeftButton, pos=QPoint(30, 30))
    qtbot.mouseRelease(pad.pads, Qt.MouseButton.LeftButton, pos=QPoint(30, 30))
    assert len(got) == 1 and table.hasFocus() and tap.state == STANDBY
    box = QLineEdit(win)
    box.show()
    box.setFocus()
    qtbot.waitUntil(lambda: tap.state == SUSPENDED, timeout=3000)
    qtbot.mousePress(pad.pads, Qt.MouseButton.LeftButton, pos=QPoint(30, 30))
    qtbot.mouseRelease(pad.pads, Qt.MouseButton.LeftButton, pos=QPoint(30, 30))
    assert len(got) == 2 and table.hasFocus() and tap.state == STANDBY
    win.commands.action("tag.tapMode").trigger()
    assert not pad.bar.isVisible()
