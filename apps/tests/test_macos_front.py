"""macOS 上畫面測試要在前景才拿得到鍵盤焦點（conftest 的 `_front_on_macos`）；這一項只在 macOS 跑。"""

import sys

import pytest

pytestmark = pytest.mark.skipif(sys.platform != "darwin", reason="只有 macOS 要把測試的程式帶到前景")


def test_the_test_process_is_in_front(qtbot):
    import conftest
    from PySide6.QtWidgets import QLineEdit

    assert conftest._macos_bring_to_front()
    box = QLineEdit()
    qtbot.addWidget(box)
    box.show()
    box.activateWindow()
    box.setFocus()
    qtbot.waitUntil(box.hasFocus, timeout=5000)
