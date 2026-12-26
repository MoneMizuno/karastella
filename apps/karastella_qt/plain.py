"""外部字串（檔名、路徑、歌詞、曲目資訊）照字面顯示（robustness-and-safety §3）。

- 訊息框：`QMessageBox` 的靜態函式會自動判斷文字格式，檔名裡的 `<b>` 會變成粗體；一律用這裡的 `warning`、`information`、
  `question`（自建的訊息框，明確指定純文字）。
- 工具提示：沒有格式設定、一律自動判斷；外部字串先經 `tip` 轉成已跳脫的文字。
`tools/check_py_text.py` 檢查產品程式有沒有漏掉。
"""

from PySide6.QtGui import Qt
from PySide6.QtWidgets import QMessageBox

_B = QMessageBox.StandardButton


def _show(icon, parent, title, text, buttons, default):
    box = QMessageBox(icon, title, text, buttons, parent)
    box.setTextFormat(Qt.TextFormat.PlainText)
    if default != _B.NoButton:
        box.setDefaultButton(default)
    try:
        return _B(box.exec())
    finally:
        # 有上層視窗的不會自己刪，留著會越積越多
        box.deleteLater()


def warning(parent, title, text):
    return _show(QMessageBox.Icon.Warning, parent, title, text, _B.Ok, _B.NoButton)


def information(parent, title, text):
    return _show(QMessageBox.Icon.Information, parent, title, text, _B.Ok, _B.NoButton)


def question(parent, title, text, buttons=_B.Yes | _B.No, default=_B.NoButton):
    return _show(QMessageBox.Icon.Question, parent, title, text, buttons, default)


def confirm(parent, title, text, act, cancel, icon=QMessageBox.Icon.Question):
    """問要不要做一件事：按鈕直接寫那個動作與取消，預設是取消（dialogs §1）；按了動作回 True。"""
    box = QMessageBox(icon, str(title), str(text), QMessageBox.StandardButton.NoButton, parent)
    box.setTextFormat(Qt.TextFormat.PlainText)
    go = box.addButton(str(act), QMessageBox.ButtonRole.AcceptRole)
    no = box.addButton(str(cancel), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(no)
    box.setEscapeButton(no)
    # 會改資料的確認：開出它的那一下多按的、按住連發的不會同意（dialogs §1）
    from karastella_qt.dialogs import ConfirmGuard  # 用到才載入：那邊的模組比較大

    guard = ConfirmGuard(box)
    guard.start()
    try:
        box.exec()
        return box.clickedButton() is go
    finally:
        guard.stop()
        box.deleteLater()


def tip(text):
    """工具提示用：跳脫後的文字，保留換行、長的可以折行；空的回空字串（不顯示提示）。"""
    text = str(text) if text else ""
    return Qt.convertFromPlainText(text, Qt.WhiteSpaceMode.WhiteSpaceNormal) if text else ""
