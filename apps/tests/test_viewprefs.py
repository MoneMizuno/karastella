"""檢視選單的顯示偏好（studio-ui §2.2「檢視」；gui-style §2）：外觀、文字大小、時間格式、歌詞表欄位、全螢幕；記在設定與介面狀態。"""

import sys

from karastella_qt.settings import Settings
from karastella_qt.texts import clock_text
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_HEAD, COL_SINGER
from PySide6.QtCore import Qt
from PySide6.QtGui import QGuiApplication


def window(qtbot, language, tmp_path, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    return win


def test_clock_text():
    assert clock_text(62_500) == "01:02.500"
    assert clock_text(62_500, "seconds") == "62.500"
    assert clock_text(-1_005, "seconds") == "-1.005"
    assert clock_text(None, "seconds") == ""


def test_appearance_is_remembered(qtbot, language, tmp_path):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, tmp_path, settings)
    reg = win.commands
    assert reg.action("view.appearance.system").isChecked()
    try:
        reg.action("view.appearance.dark").trigger()
        assert reg.action("view.appearance.dark").isChecked() and not reg.action("view.appearance.system").isChecked()
        assert settings.load().get("general.appearance") == "dark"
        if hasattr(QGuiApplication.styleHints(), "colorScheme"):
            got = QGuiApplication.styleHints().colorScheme()
            # Linux（GNOME 的 XWayland、沒有平台主題）上 Qt 設不了色彩配置、回報「未知」：
            # 這裡不算失敗；其他平台一定要是深色
            if not (sys.platform.startswith("linux") and got == Qt.ColorScheme.Unknown):
                assert got == Qt.ColorScheme.Dark
        # 新開的視窗照記住的
        win2 = window(qtbot, language, tmp_path, Settings(tmp_path / "config"))
        assert win2.commands.action("view.appearance.dark").isChecked()
    finally:
        reg.action("view.appearance.system").trigger()
    assert settings.load().get("general.appearance") == "system"


def test_text_size(qtbot, language, tmp_path):
    """三區各自一份縮放（studio-ergonomics §3）：作用在有焦點的那一區，記在介面狀態、每個工作區一份；範圍 50～200。"""
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, tmp_path, settings)
    t = win.document.table
    reg, vp = win.commands, win.viewprefs
    size0 = t.font().pointSizeF()
    row0 = t.verticalHeader().defaultSectionSize()
    editor0 = win.textpanel.editor.font().pointSizeF()
    vp.focus_area = lambda: "table"
    reg.action("view.textSize.in").trigger()
    assert t.font().pointSizeF() > size0 and t.verticalHeader().defaultSectionSize() >= row0
    # 文字面板不跟著（各自一份）
    assert win.textpanel.editor.font().pointSizeF() == editor0
    assert settings.ui_state()[0]["zoom"]["tap"]["table"] == 110
    assert vp.zoom_label.text() == "表 110%" and vp.zoom_label.font().bold()
    for _ in range(20):
        reg.action("view.textSize.out").trigger()
    assert vp.scale == 50
    assert "已經是 50%" in win.statusBar().currentMessage()
    reg.action("view.textSize.reset").trigger()
    assert abs(t.font().pointSizeF() - size0) < 0.01 and vp.scale == 100
    assert not vp.zoom_label.font().bold()
    # 文字面板有焦點時：只縮文字面板
    vp.focus_area = lambda: "text"
    reg.action("view.textSize.in").trigger()
    assert win.textpanel.editor.font().pointSizeF() > editor0 and vp.scales["text"] == 110 and vp.scale == 100
    assert vp.zoom_label.text() == "文字 110%"
    # 點狀態列的比例回 100%
    from PySide6.QtCore import QPoint

    qtbot.mouseClick(vp.zoom_label, Qt.MouseButton.LeftButton, pos=QPoint(2, 2))
    assert vp.scales["text"] == 100
    # 換工作區：各記一份
    vp.focus_area = lambda: "table"
    reg.action("view.textSize.in").trigger()
    reg.action("view.workspace.proof").trigger()
    assert vp.scale == 100
    reg.action("view.workspace.tap").trigger()
    assert vp.scale == 110


def test_ctrl_wheel_zooms_each_area(qtbot, language, tmp_path):
    """歌詞表、文字面板、翻譯面板上的 Ctrl＋滾輪：一格 10%，觸控板的小段累積；歌詞表以游標下那一列為錨點。"""
    from PySide6.QtCore import QPoint, QPointF
    from PySide6.QtGui import QWheelEvent
    from PySide6.QtWidgets import QApplication

    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, tmp_path, settings)
    vp = win.viewprefs

    def wheel(widget, dy):
        pos = QPointF(10, 10)
        e = QWheelEvent(pos, widget.mapToGlobal(pos), QPoint(0, 0), QPoint(0, dy), Qt.MouseButton.NoButton,
                        Qt.KeyboardModifier.ControlModifier, Qt.ScrollPhase.NoScrollPhase, False)
        QApplication.sendEvent(widget, e)

    for _ in range(6):
        wheel(win.document.table.viewport(), 20)
    assert vp.scales["table"] == 110
    wheel(win.textpanel.editor.viewport(), -120)
    assert vp.scales["text"] == 90
    wheel(win.translation_panel.table.viewport(), 240)
    assert vp.scales["translation"] == 120
    assert vp.scales["table"] == 110


def test_native_pinch_zooms_each_area(qtbot, language, tmp_path):
    """觸控板捏合（macOS、Linux 的原生手勢）等於 Ctrl＋滾輪：放大一成＝一格，小段累積。"""
    from PySide6.QtCore import QPointF
    from PySide6.QtGui import QNativeGestureEvent, QPointingDevice
    from PySide6.QtWidgets import QApplication

    win = window(qtbot, language, tmp_path, Settings(tmp_path / "config"))
    vp = win.viewprefs

    def pinch(widget, value):
        pos = QPointF(10, 10)
        e = QNativeGestureEvent(
            Qt.NativeGestureType.ZoomNativeGesture, QPointingDevice.primaryPointingDevice(), 2, pos, pos, widget.mapToGlobal(pos), value, QPointF(0, 0), 0
        )
        QApplication.sendEvent(widget, e)

    for _ in range(5):
        pinch(win.document.table.viewport(), 0.021)
    assert vp.scales["table"] == 110
    pinch(win.textpanel.editor.viewport(), -0.101)
    assert vp.scales["text"] == 90
    pinch(win.translation_panel.table.viewport(), 0.201)
    assert vp.scales["translation"] == 120 and vp.scales["table"] == 110


def test_table_density_and_base_font(qtbot, language, tmp_path):
    """密度只改間距、不改字級；基準字型與字級照選項（studio-ergonomics §3；E-5 預設標準）。"""
    from karastella_studio import lyrics_table

    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, tmp_path, settings)
    t, vp = win.document.table, win.viewprefs
    assert lyrics_table.ROW_EXTRA == lyrics_table.DENSITIES["standard"][3]
    size0 = t.font().pointSizeF()
    row = t.verticalHeader().defaultSectionSize()
    settings.save({"editor.table_density": "compact"})
    vp.apply_table_prefs()
    assert t.verticalHeader().defaultSectionSize() < row and t.font().pointSizeF() == size0
    settings.save({"editor.table_density": "loose"})
    vp.apply_table_prefs()
    assert t.verticalHeader().defaultSectionSize() > row
    settings.save({"editor.table_density": None, "editor.table_font_size": 20})
    vp.apply_table_prefs()
    assert t.font().pointSizeF() == 20
    vp.set_scale(150, "table")
    assert t.font().pointSizeF() == 30
    settings.save({"editor.table_font_size": None})
    vp.apply_table_prefs()
    assert abs(t.font().pointSizeF() - size0 * 1.5) < 0.01
    vp.set_scale(100, "table")
    assert lyrics_table.ROW_EXTRA == lyrics_table.DENSITIES["standard"][3]


def test_time_format_and_sheet_columns(qtbot, language, tmp_path):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, tmp_path, settings)
    reg = win.commands
    assert reg.action("view.timeFormat.mmss").isChecked()
    reg.action("view.timeFormat.seconds").trigger()
    assert win.transport.time_format == "seconds" and not reg.action("view.timeFormat.mmss").isChecked()
    assert settings.load().get("editor.time_format") == "seconds"
    # 歌詞表欄位：預設都顯示；關掉行頭時間，記在介面狀態，新開的視窗照它
    t = win.document.table
    assert not t.isColumnHidden(COL_HEAD) and not t.isColumnHidden(COL_SINGER)
    reg.action("view.sheetColumns.lineTime").trigger()
    assert t.isColumnHidden(COL_HEAD) and not t.isColumnHidden(COL_SINGER)
    state, _kept, _d = settings.ui_state()
    assert state["sheet_columns"] == {"lineTime": False, "singer": True}
    win2 = window(qtbot, language, tmp_path, Settings(tmp_path / "config"))
    assert win2.document.table.isColumnHidden(COL_HEAD)
    assert win2.transport.time_format == "seconds"


def test_full_screen_toggles(qtbot, language, tmp_path):
    win = window(qtbot, language, tmp_path)
    a = win.commands.action("view.fullScreen")
    a.trigger()
    qtbot.waitUntil(win.isFullScreen, timeout=3000)
    a.trigger()
    qtbot.waitUntil(lambda: not win.isFullScreen(), timeout=3000)
