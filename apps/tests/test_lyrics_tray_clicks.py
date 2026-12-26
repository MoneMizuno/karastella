"""系統匣圖示的左鍵與連按兩下（design/lyrics-ui §3.1「行為」）。

- 預設：按一下等連按間隔過了才切換顯示；連按兩下打開控制面板，緊接著的那一次「按一下」不算。
- 「行為」頁把連按兩下設成「不做事」：按一下馬上切換。
系統匣圖示只建出來、不放上工作列（不呼叫 show）；點擊用 `activated` 的處理函式直接模擬。
"""

import pytest
from PySide6.QtWidgets import QApplication, QSystemTrayIcon

R = QSystemTrayIcon.ActivationReason


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    lyr.explain_panel_close = False
    lyr._build_tray()
    yield lyr
    dlg = getattr(lyr, "settings_dialog", None)
    if dlg is not None and dlg.isVisible():
        dlg.reject()
    if lyr.panel is not None:
        lyr.panel.hide()
    lyr.tray = None
    lyr.close()


def gap():
    return QApplication.styleHints().mouseDoubleClickInterval()


def test_click_waits_for_the_double_click_time_then_toggles(qtbot, lyr):
    visible = lyr.reg.action("lyrics.visible")
    before = visible.isChecked()
    lyr._tray_activated(R.Trigger)
    assert visible.isChecked() == before
    qtbot.waitUntil(lambda: visible.isChecked() != before, timeout=gap() + 1500)


def test_double_click_opens_the_panel_and_swallows_its_click(qtbot, lyr):
    visible = lyr.reg.action("lyrics.visible")
    before = visible.isChecked()
    lyr._tray_activated(R.Trigger)
    lyr._tray_activated(R.DoubleClick)
    lyr._tray_activated(R.Trigger)
    assert lyr.panel is not None and lyr.panel.isVisible()
    qtbot.wait(gap() + 300)
    assert visible.isChecked() == before


def test_settings_page_offers_both_and_none_makes_click_immediate(qtbot, lyr):
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("behavior")
    left = dlg.widgets["overlay.tray_left_click"]
    double = dlg.widgets["overlay.tray_double_click"]
    # 沒設過：按一下預設切換顯示、連按兩下預設開啟控制面板
    assert left.currentData() == "toggle_visible"
    assert double.currentData() == "panel"
    assert [left.itemData(i) for i in range(left.count())] == ["toggle_visible", "panel", "menu", "interactive", "settings", "none"]
    double.setCurrentIndex(double.findData("none"))
    visible = lyr.reg.action("lyrics.visible")
    before = visible.isChecked()
    lyr._tray_activated(R.Trigger)
    assert visible.isChecked() != before
    dlg.reject()
