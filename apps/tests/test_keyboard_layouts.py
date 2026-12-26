"""三種鍵盤配置的打點鍵（studio-ui §4.4）。

不安裝鍵盤配置：合成帶掃描碼（Windows 的 nativeScanCode）的按鍵事件，模擬同一個實體鍵在 Dvorak、AZERTY、JIS 上
送出的字。打點鍵照實體鍵位（預設是 QWERTY 的 F、J 那兩個位置，掃描碼 0x21、0x24）：在 Dvorak 上那兩個位置送出 U、H，
仍然是打點鍵；Dvorak 上真正寫著 F 的鍵（實體在 QWERTY 的 Y，0x15）不是。AZERTY 與 JIS 的那兩個位置照樣是 F、J。
"""

import sys

import pytest
from karastella_studio import tapping
from karastella_studio.app import build_main_window
from karastella_studio.tapping import LIVE, STANDBY
from PySide6.QtCore import QCoreApplication, QEvent, Qt
from PySide6.QtGui import QKeyEvent
from test_transport import make_wav, needs_output

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="掃描碼照 Windows 的 nativeScanCode")

# （配置, [(掃描碼, 送出的字)]：左打點鍵的位置、右打點鍵的位置、不是打點鍵的位置）
LAYOUTS = {
    "dvorak": [(0x21, Qt.Key.Key_U, True), (0x24, Qt.Key.Key_H, True), (0x15, Qt.Key.Key_F, False), (0x23, Qt.Key.Key_D, False)],
    "azerty": [(0x21, Qt.Key.Key_F, True), (0x24, Qt.Key.Key_J, True), (0x10, Qt.Key.Key_A, False), (0x1E, Qt.Key.Key_Q, False)],
    "jis": [(0x21, Qt.Key.Key_F, True), (0x24, Qt.Key.Key_J, True), (0x79, Qt.Key.Key_Henkan, False), (0x70, Qt.Key.Key_Hiragana_Katakana, False)],
}


def key_event(kind, scancode, key):
    text = chr(int(key)).lower() if int(key) < 0x80 else ""
    return QKeyEvent(kind, int(key), Qt.KeyboardModifier.NoModifier, scancode, 0, 0, text)


@pytest.mark.parametrize("layout", sorted(LAYOUTS))
def test_tap_keys_follow_the_physical_position(layout):
    tapping.set_tap_keys([(0x21, int(Qt.Key.Key_F)), (0x24, int(Qt.Key.Key_J))])
    for scancode, key, expect in LAYOUTS[layout]:
        e = key_event(QEvent.Type.KeyPress, scancode, key)
        assert tapping.is_tap_key(e) is expect, (layout, hex(scancode), key)


@needs_output
@pytest.mark.parametrize("layout", sorted(LAYOUTS))
def test_stamping_in_tap_mode_on_each_layout(qtbot, language, tmp_path, layout):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]う\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.state in (STANDBY, LIVE)
    s = win.document.session
    before = s.revision
    scancode, key, _ = LAYOUTS[layout][0]
    for kind in (QEvent.Type.KeyPress, QEvent.Type.KeyRelease):
        QCoreApplication.sendEvent(table, key_event(kind, scancode, key))
    # 左打點鍵的位置：蓋了一下
    assert s.revision == before + 1 and "蓋章" in win.commands.action("edit.undo").text()
    # 不是打點鍵的位置：不蓋
    scancode, key, _ = LAYOUTS[layout][2]
    rev = s.revision
    for kind in (QEvent.Type.KeyPress, QEvent.Type.KeyRelease):
        QCoreApplication.sendEvent(table, key_event(kind, scancode, key))
    assert s.revision == rev
    qtbot.keyClick(table, Qt.Key.Key_Escape)
