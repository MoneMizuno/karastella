"""軟體圖示（產生方式見 tools/make_icons.py）。官方建置用正式的圖示；其他建置用另外幾套（docs/design/branding.md §1）。

- `app_icon("studio" | "lyrics")`：視窗與工作列的圖示。
- `tray_icon`：系統匣的單色剪影。Windows 照工作列是深色或淺色換白色或深色的那一份（Windows 11 的慣例：
  工作列的顏色看 `SystemUsesLightTheme`，不是程式的淺色／深色）；macOS 用範本圖示，選單列自己上色；
  其他平台照程式的色彩配置。
"""

import sys
from pathlib import Path

import karastella
from PySide6.QtCore import Qt
from PySide6.QtGui import QGuiApplication, QIcon

HERE = Path(__file__).resolve().parent / "icons" / karastella.brand_icon_set()


def app_icon(kind):
    return QIcon(str(HERE / f"{kind}.ico"))


def _taskbar_is_light():
    """Windows：工作列是不是淺色。讀不到就當深色（Windows 11 的預設）。僅讀取登錄、不寫。"""
    try:
        import winreg

        with winreg.OpenKey(
            winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        ) as key:
            value, _kind = winreg.QueryValueEx(key, "SystemUsesLightTheme")
            return bool(value)
    except OSError:
        return False


def tray_is_light():
    """系統匣背後是不是淺色（決定用深色剪影）。"""
    if sys.platform == "win32":
        return _taskbar_is_light()
    app = QGuiApplication.instance()
    if app is None:
        return False
    return app.styleHints().colorScheme() == Qt.ColorScheme.Light


def tray_icon():
    if sys.platform == "darwin":
        icon = QIcon(str(HERE / "tray-mask.png"))
        icon.setIsMask(True)
        return icon
    return QIcon(str(HERE / ("tray-on-light.ico" if tray_is_light() else "tray-on-dark.ico")))
