"""程式自己的選色器（design/dialogs §1.1：`QColorDialog` 會把自訂顏色寫進 Qt 的共用設定，在工作目錄以外）。

- 一格一格的預設顏色（PV-47）＋ `#RRGGBB` 輸入框＋預覽；什麼都不記。
- 鍵盤：Tab 在色塊與輸入框之間移動，色塊上 Space／Enter 選它；Enter 確定、Esc 取消。
"""

import re

from PySide6.QtGui import QColor
from PySide6.QtWidgets import (
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QToolButton,
    QVBoxLayout,
)

from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate

# 預設顏色（PV-47）：在淺色與深色背景上都看得清楚的幾組，加上黑白灰
PALETTE = (
    "#E53935", "#D81B60", "#8E24AA", "#5E35B1", "#3949AB", "#1E88E5",
    "#039BE5", "#00ACC1", "#00897B", "#43A047", "#7CB342", "#C0CA33",
    "#FDD835", "#FFB300", "#FB8C00", "#F4511E", "#6D4C41", "#757575",
    "#546E7A", "#000000", "#FFFFFF", "#F8BBD0", "#BBDEFB", "#C8E6C9",
)
HEX = re.compile(r"^#[0-9A-Fa-f]{6}$")


class ColorPicker(Dialog):
    def __init__(self, parent, current=None):
        super().__init__(parent)
        self.setObjectName("dialog.colorPicker")
        self.setWindowTitle(translate("ColorPicker", "選色"))
        col = QVBoxLayout(self)
        grid = QGridLayout()
        self.swatches = []
        for k, c in enumerate(PALETTE):
            b = QToolButton()
            b.setObjectName(f"color.{c[1:]}")
            b.setAccessibleName(c)
            b.setToolTip(c)
            b.setFixedSize(28, 28)
            # 色塊的底色就是那個顏色（只在這一個元件上，不是整份樣式表）
            b.setStyleSheet(f"QToolButton {{ background-color: {c}; border: 1px solid palette(mid); }}")
            b.clicked.connect(lambda _=False, x=c: self.hex.setText(x))
            grid.addWidget(b, k // 6, k % 6)
            self.swatches.append(b)
        col.addLayout(grid)
        row = QHBoxLayout()
        label = QLabel(translate("ColorPicker", "顏色(&H)："))
        self.hex = QLineEdit(current or "")
        self.hex.setObjectName("color.hex")
        self.hex.setPlaceholderText("#RRGGBB")
        label.setBuddy(self.hex)
        self.preview = QLabel()
        self.preview.setObjectName("color.preview")
        self.preview.setFixedSize(48, 24)
        self.preview.setAutoFillBackground(True)
        row.addWidget(label)
        row.addWidget(self.hex, 1)
        row.addWidget(self.preview)
        col.addLayout(row)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("ColorPicker", "取消"))
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("ColorPicker", "確定(&O)"))
        self.ok.setObjectName("color.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.hex.textChanged.connect(lambda _t: self._update())
        self._update()

    def value(self):
        """選的顏色（`#RRGGBB`，大寫）；不合格時 None。"""
        t = self.hex.text().strip()
        return t.upper() if HEX.match(t) else None

    def _update(self):
        v = self.value()
        self.ok.setEnabled(v is not None)
        pal = self.preview.palette()
        pal.setColor(self.preview.backgroundRole(), QColor(v) if v else self.palette().window().color())
        self.preview.setPalette(pal)
