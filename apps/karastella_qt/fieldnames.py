"""報讀軟體念得出每個欄位的名稱（gui-style §7）。

標籤帶助記符的欄位，Qt 從標籤（buddy）取得名稱。標籤沒有助記符的欄位、清單、只有圖示的按鈕沒有名稱，
報讀軟體只會念「下拉方塊」「清單」。這裡在視窗打開時補上，畫面不變。依序取：
自己設的名稱 → 同一列前面的標籤或選項按鈕（表單的標籤、上面那一行的標籤）→ 工具提示的第一行 → 提示字 →
所在的群組、面板的標題 → 視窗標題。一整句的說明、只有數字的標籤不當成名稱。
只有圖示的按鈕只取工具提示：按鈕上的字之後可能會換，先寫死反而念錯。
"""

import re

from PySide6.QtCore import QEvent, QObject
from PySide6.QtGui import QAccessible
from PySide6.QtWidgets import (
    QAbstractButton,
    QAbstractItemView,
    QAbstractSpinBox,
    QCheckBox,
    QComboBox,
    QDockWidget,
    QFormLayout,
    QGridLayout,
    QGroupBox,
    QHeaderView,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QRadioButton,
    QSlider,
    QTextEdit,
    QWidget,
)

KINDS = (QComboBox, QAbstractSpinBox, QLineEdit, QPlainTextEdit, QTextEdit, QSlider, QAbstractItemView, QAbstractButton)
# Qt 自己組出來的零件：下拉清單的彈出清單、選單列與工具列的「更多」按鈕、分頁列
PARTS = {"QComboBoxPrivateContainer", "QMenuBar", "QTabBar", "QToolBarExtension", "QMenuBarExtension", "QTableCornerButton", "QCalendarWidget"}


def spoken(text):
    """標籤的字 → 念的字：拿掉助記符、標記、結尾的冒號；只留第一行。"""
    text = re.sub(r"<[^>]+>", "", text or "").strip().split("\n", 1)[0]
    text = re.sub(r"\s*[（(]&.[)）]", "", text).replace("&&", "＆").replace("&", "").replace("＆", "&")
    return text.strip().rstrip("：:").strip()


def short_label(text):
    """適合當名稱的標籤：有字母或文字、不是一整句說明。"""
    text = spoken(text)
    return text if re.search(r"[^\W\d_]", text) and len(text) <= 40 and not re.search(r"[。；]", text) else ""


def fields(window):
    """視窗裡要有名稱的欄位：不含它底下另外的視窗，也不含組合元件裡面的零件（錄按鍵的框除外）。"""
    for w in window.findChildren(QWidget):
        name = w.objectName()
        if not isinstance(w, KINDS) or isinstance(w, QHeaderView) or type(w).__name__ in PARTS or (name.startswith("qt_") and name != "qt_keysequenceedit_lineedit"):
            continue
        p = w.parentWidget()
        while p is not None and p is not window and not p.isWindow() and not isinstance(p, (QComboBox, QAbstractSpinBox, QLineEdit)) and type(p).__name__ not in PARTS:
            p = p.parentWidget()
        if p is window:
            yield w


def is_named(w):
    face = QAccessible.queryAccessibleInterface(w)
    return face is None or bool((face.text(QAccessible.Text.Name) or "").strip())


def _path(layout, w):
    """`w` 在版面裡的位置：[(那一層版面, 第幾項)…]，由外到內；不在這個版面裡時 None。"""
    for i in range(layout.count()):
        item = layout.itemAt(i)
        if item.widget() is w:
            return [(layout, i)]
        if item.layout() is not None and (rest := _path(item.layout(), w)) is not None:
            return [(layout, i), *rest]
    return None


def _label(item, same_row=True):
    w = item.widget() if item is not None else None
    if isinstance(w, QLabel) or (same_row and isinstance(w, (QRadioButton, QCheckBox))):
        return short_label(w.text())
    return ""


def _beside(layout, i):
    """同一列前面的標籤；沒有時看上一行只有標籤的那一列。"""
    if isinstance(layout, QFormLayout):
        row, _role = layout.getItemPosition(i)
        return _label(layout.itemAt(row, QFormLayout.ItemRole.LabelRole)) or (_label(layout.itemAt(row - 1, QFormLayout.ItemRole.SpanningRole), False) if row else "")
    if isinstance(layout, QGridLayout):
        row, col, _rs, _cs = layout.getItemPosition(i)
        for c in range(col - 1, -1, -1):
            if text := _label(layout.itemAtPosition(row, c)):
                return text
        return _label(layout.itemAtPosition(row - 1, col), False) if row else ""
    return _label(layout.itemAt(i - 1)) if i else ""


def guess(w):
    """這個欄位的名稱（取不到是空字串）。"""
    if isinstance(w, QAbstractButton):
        return spoken(w.text()) or spoken(w.toolTip())
    p = w.parentWidget()
    child = w
    while p is not None:
        if p.layout() is not None and (path := _path(p.layout(), child)) is not None:
            for layout, i in reversed(path):
                if text := _beside(layout, i):
                    return text
        if p.isWindow() or isinstance(p, (QGroupBox, QDockWidget)):
            break
        child, p = p, p.parentWidget()
    if text := spoken(w.toolTip()):
        return text
    if isinstance(w, (QLineEdit, QPlainTextEdit, QTextEdit)) and (text := short_label(w.placeholderText())):
        return text
    p = w.parentWidget()
    while p is not None:
        if text := spoken(p.title() if isinstance(p, QGroupBox) else p.windowTitle() if isinstance(p, QDockWidget) or p.isWindow() else ""):
            return text
        p = p.parentWidget()
    return ""


def name_fields(window):
    """補上視窗裡沒有名稱的欄位；回傳還是沒有名稱的（看不見的按鈕不算：字與圖示用到時才設）。"""
    left = []
    for w in fields(window):
        if is_named(w):
            continue
        if text := guess(w):
            w.setAccessibleName(text)
        elif not (isinstance(w, QAbstractButton) and w.isHidden()):
            left.append(w)
    return left


class _Namer(QObject):
    """每個視窗打開時補一次（後來才加的欄位，下次打開時補）。"""

    def eventFilter(self, o, e):
        if e.type() == QEvent.Type.Show and isinstance(o, QWidget) and o.isWindow() and not e.spontaneous():
            name_fields(o)
        return False


def install(app):
    if app.property("karastella.fieldnames") is None:
        f = _Namer(app)
        app.installEventFilter(f)
        app.setProperty("karastella.fieldnames", True)
