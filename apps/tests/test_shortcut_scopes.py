"""Studio 的快捷鍵：鍵位、指令面的範圍、打點模式中停用的單鍵。"""

from karastella_studio import tapping
from karastella_studio.app import build_main_window
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QKeyEvent, QKeySequence


def window(qtbot, language):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    return win


def keys(win, cid):
    return [s.toString(QKeySequence.SequenceFormat.PortableText) for s in win.commands.action(cid).shortcuts()]


def test_new_keys_and_scope(qtbot, language):
    win = window(qtbot, language)
    expect = {
        "tag.clear": ["Backspace"],
        "tag.setToPlayhead": ["T"],
        "tag.setTime": ["Shift+T"],
        "play.selection": ["P"],
        "play.toSelection": ["G"],
        "play.loop.selection": ["Shift+L"],
        "lyric.insertLine.below": ["Ctrl+Return", "Ctrl+Enter"],
        "lyric.insertLine.above": ["Ctrl+Shift+Return", "Ctrl+Shift+Enter"],
        "lyric.splitLine": ["Shift+Return", "Shift+Enter"],
        "lyric.joinLine": ["Ctrl+Shift+J"],
        "lyric.seg.mergePrev": ["Shift+M"],
        "lyric.reading.toggleDisplay": ["R"],
        "edit.goto": ["Ctrl+G", "Ctrl+J"],
        "edit.findNext": ["F3"],
        "view.workspace.text": ["Ctrl+1"],
        "view.workspace.tap": ["Ctrl+2"],
        "view.workspace.proof": ["Ctrl+3"],
        "tools.validate.now": ["F7", "Ctrl+Shift+Y"],
        "tools.validate.next": ["F8", "Alt+PgDown"],
        "tools.validate.prev": ["Shift+F8", "Alt+PgUp"],
        # H-5：單組平移的修飾鍵和微調一致
        "tag.groupShift.plus50": ["Alt+]"],
        "tag.groupShift.minus50": ["Alt+["],
        "tag.groupShift.plus10": ["Alt+Shift+]"],
        "tag.groupShift.minus100": ["Ctrl+Alt+["],
        # H-4
        "tag.firstLine": ["Ctrl+Home"],
        "tag.lastLine": ["Ctrl+End"],
        "play.home": ["Alt+Home"],
    }
    for cid, want in expect.items():
        assert keys(win, cid) == want, cid
    # 字母鍵、Backspace、Enter 的指令只在指令面（歌詞表、時間軸）本身有焦點時作用，不搶文字輸入
    for cid in ("tag.clear", "tag.setToPlayhead", "play.selection", "lyric.splitLine", "lyric.reading.toggleDisplay"):
        a = win.commands.action(cid)
        assert a.shortcutContext() == Qt.ShortcutContext.WidgetShortcut, cid
        assert win.document.table in a.associatedObjects(), cid
    # 每個用到功能鍵的動作都另有不靠功能鍵的鍵（平板的皮套鍵盤沒有功能鍵）
    fkeys = {f"F{i}" for i in range(1, 13)}
    for cid in ("tools.validate.now", "tools.validate.next", "tools.validate.prev", "edit.goto"):
        ks = keys(win, cid)
        assert any(k.split("+")[-1] not in fkeys for k in ks), cid


def test_tap_mode_blocks_the_new_single_keys(qtbot, language):
    win = window(qtbot, language)
    t = win.tapping

    def ev(key, mods=Qt.KeyboardModifier.NoModifier):
        return QKeyEvent(QEvent.Type.KeyPress, key, mods)

    assert t._blocked(ev(Qt.Key.Key_T))
    assert t._blocked(ev(Qt.Key.Key_P))
    assert t._blocked(ev(Qt.Key.Key_Backspace))
    assert t._blocked(ev(Qt.Key.Key_M, Qt.KeyboardModifier.ShiftModifier))
    # 打點鍵、循環目前行、方向鍵照常
    assert not t._blocked(ev(Qt.Key.Key_F))
    assert not t._blocked(ev(Qt.Key.Key_L))
    assert not t._blocked(ev(Qt.Key.Key_Left))
    assert set(tapping.TAP_BLOCKED) >= {"tag.clear", "tag.setToPlayhead", "play.selection"}
