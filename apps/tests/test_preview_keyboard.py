"""預覽面板的鍵盤入口（studio-ui §3.2 S18、§4.1）：Tab 移得到外框、Menu 鍵與 Shift+F10 叫出同一份選單、
播放鍵在這裡也有效。"""

from karastella_studio.app import build_main_window
from PySide6.QtCore import QEvent, QPoint, Qt
from PySide6.QtGui import QContextMenuEvent, QKeyEvent


def test_keyboard_reaches_the_preview_menu_and_play_keys(qtbot, language, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    p = win.preview
    panel = p.panel
    assert panel.focusPolicy() == Qt.FocusPolicy.TabFocus
    shown = []
    monkeypatch.setattr(p, "context_menu", lambda pos=None: shown.append(pos))
    panel._on_menu = lambda pos: p.context_menu(pos)
    # Menu 鍵（鍵盤叫出的選單事件）：放在面板中間
    ev = QContextMenuEvent(QContextMenuEvent.Reason.Keyboard, QPoint(0, 0), panel.mapToGlobal(QPoint(0, 0)), Qt.KeyboardModifier.NoModifier)
    panel.contextMenuEvent(ev)
    assert shown and shown[-1] == panel.mapToGlobal(panel.rect().center())
    # Shift+F10
    panel.keyPressEvent(QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_F10, Qt.KeyboardModifier.ShiftModifier))
    assert len(shown) == 2
    # 播放鍵：預覽面板是指令面（停止、跳轉等掛在它身上；Space＝播放／暫停）
    from PySide6.QtGui import QKeySequence, QShortcut

    assert win.commands.action("play.stop") in panel.actions()
    spaces = [x for x in panel.findChildren(QShortcut) if x.key() == QKeySequence("Space")]
    assert len(spaces) == 1
    # 同一份選單有內容
    menu = p.build_context_menu()
    assert not menu.isEmpty()
