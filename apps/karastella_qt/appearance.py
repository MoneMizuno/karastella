"""深淺色（共用設定 `[general] appearance`；gui-style §2）：用 Qt 的色彩配置，不自繪主題。Studio 與桌面歌詞的視窗共用
（歌詞本身的顏色照歌詞樣式，不受影響）。"""

from PySide6.QtCore import Qt
from PySide6.QtGui import QColor, QGuiApplication, QPalette

CHOICES = ("system", "light", "dark")
# 框線：底色裡混進這麼多的文字色（淺色主題時約等於調色盤的 Mid；PV-572）
LINE_MIX = 0.37


def line_color(palette):
    """自己畫的框線、格線、空白記號的顏色。不用調色盤的 Mid：深色主題的 Mid 和底色幾乎一樣，線等於沒有。"""
    a, b = palette.color(QPalette.ColorRole.Base), palette.color(QPalette.ColorRole.Text)

    def mix(x, y):
        return round(x + (y - x) * LINE_MIX)

    return QColor(mix(a.red(), b.red()), mix(a.green(), b.green()), mix(a.blue(), b.blue()))


def color_scheme(value):
    """設定的值 → Qt 的色彩配置（跟隨系統、不認得的都是 Unknown）。"""
    return {"light": Qt.ColorScheme.Light, "dark": Qt.ColorScheme.Dark}.get(value, Qt.ColorScheme.Unknown)


def apply(value):
    """整個程式換成這一種（之後開的視窗也是）。"""
    hints = QGuiApplication.styleHints()
    if hasattr(hints, "setColorScheme"):
        hints.setColorScheme(color_scheme(value))
