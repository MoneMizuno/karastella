"""外部字串照字面顯示（robustness-and-safety §3）：訊息框是純文字、工具提示先跳脫。"""

import pytest
from karastella_qt import plain
from PySide6.QtCore import Qt
from PySide6.QtGui import QTextDocument
from PySide6.QtWidgets import QLabel, QMessageBox

NASTY = "<b>a</b> & <img src=x> &amp; '{{ }}'"


@pytest.mark.real_message_boxes
def test_message_boxes_are_plain_text(qtbot, monkeypatch):
    seen = []

    def fake_exec(box):
        labels = [w for w in box.findChildren(QLabel) if w.text() == NASTY]
        seen.append((box.text(), box.textFormat(), [w.textFormat() for w in labels], box.standardButtons(), box.defaultButton()))
        return QMessageBox.StandardButton.Yes.value

    monkeypatch.setattr(QMessageBox, "exec", fake_exec)
    plain.warning(None, "標題", NASTY)
    plain.information(None, "標題", NASTY)
    b = QMessageBox.StandardButton
    assert plain.question(None, "標題", NASTY, b.Yes | b.Cancel, b.Cancel) == b.Yes
    for text, fmt, labels, _buttons, _default in seen:
        assert text == NASTY and fmt == Qt.TextFormat.PlainText
        assert labels and all(f == Qt.TextFormat.PlainText for f in labels)
    assert seen[2][3] == b.Yes | b.Cancel and seen[2][4] is not None


def test_tooltip_text_reads_back_literally():
    doc = QTextDocument()
    doc.setHtml(plain.tip(NASTY + "\n第二行"))
    assert doc.toPlainText() == (NASTY + "\n第二行") or doc.toPlainText().replace("\u2028", "\n") == NASTY + "\n第二行"
    assert plain.tip("") == "" and plain.tip(None) == ""
