"""外掛格式的選項（extension-and-abi §2.2 X-7）：描述檔宣告的鍵照種類放成勾選、下拉、數字框。

「以指定方式重新開啟 ▸ 指定格式」放讀選項、匯出對話框放寫選項、選項「外掛」頁改兩者的預設值，都用這一組。
標籤照介面語言（描述檔給的），不帶助記符。
"""

import re

from PySide6.QtCore import Signal
from PySide6.QtWidgets import QCheckBox, QComboBox, QFormLayout, QSpinBox, QWidget


def fits(row, value):
    """記住的值還能不能用在這個選項上（外掛換了版本，鍵相同、選法可能不同）。"""
    _key, _label, kind, items, lo, hi, _now = row
    if not isinstance(value, str):
        return False
    if kind == "bool":
        return value in ("true", "false")
    if kind == "enum":
        return value in items
    return whole(value) is not None and lo <= whole(value) <= hi


def whole(text):
    """整數的寫法（外掛收的那一種：可以有負號，沒有正號、空白）；不是的回 None。"""
    return int(text) if re.fullmatch(r"-?[0-9]{1,18}", text) else None


def carried(rows, chosen):
    """`rows` 的值換成記住的（`chosen`：{鍵: 文字}）；鍵不在、值不合的照原本。"""
    if not isinstance(chosen, dict):
        return rows
    return [(*r[:6], chosen[r[0]] if fits(r, chosen.get(r[0])) else r[6]) for r in rows]


class PluginOptions(QWidget):
    changed = Signal()

    def __init__(self, prefix, parent=None):
        """`prefix`：欄位的物件名稱開頭（測試、輔助科技用）。"""
        super().__init__(parent)
        self.prefix = prefix
        self.fields = {}
        self.form = QFormLayout(self)
        self.form.setContentsMargins(0, 0, 0, 0)

    def fill(self, rows):
        """換成這些選項：[(鍵, 標籤, 種類, 清單, 最小, 最大, 現在的值)]；空的＝沒有選項。"""
        while self.form.rowCount():
            self.form.removeRow(0)
        self.fields = {}
        for key, label, kind, items, lo, hi, value in rows:
            # 標籤是外掛給的：& 照字面顯示
            text = label.replace("&", "&&")
            if kind == "bool":
                w = QCheckBox(text)
                w.setChecked(value == "true")
                w.toggled.connect(lambda _on: self.changed.emit())
                self.form.addRow("", w)
            elif kind == "enum":
                w = QComboBox()
                for item in items:
                    w.addItem(item, item)
                w.setCurrentIndex(max(0, w.findData(value)))
                w.currentIndexChanged.connect(lambda _i: self.changed.emit())
                self.form.addRow(text, w)
            else:
                w = QSpinBox()
                w.setRange(max(lo, -(2**31)), min(hi, 2**31 - 1))
                w.setValue(whole(value) or 0)
                w.valueChanged.connect(lambda _v: self.changed.emit())
                self.form.addRow(text, w)
            w.setObjectName(f"{self.prefix}.{key}")
            self.fields[key] = w

    def values(self):
        """{鍵: 文字}（勾選是 `true`／`false`）。"""
        out = {}
        for key, w in self.fields.items():
            if isinstance(w, QCheckBox):
                out[key] = "true" if w.isChecked() else "false"
            elif isinstance(w, QComboBox):
                out[key] = w.currentData()
            else:
                out[key] = str(w.value())
        return out
