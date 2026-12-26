"""工具 ▸ 鍵盤快捷鍵…（design/dialogs §9、D7；studio-ui §4；settings §8.9）：錄製（連 Tab 也吃）、衝突、平台保留、
還原這一項、打點鍵的實體鍵位、存檔與啟動時套用、設定裡互相衝突時改回預設。"""

import re

import pytest
from karastella_qt.settings import Settings
from karastella_studio import shortcuts, tapping
from karastella_studio.app import build_main_window
from karastella_studio.helpmenu import plain_name
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QKeyEvent, QKeySequence
from PySide6.QtWidgets import QDialog


def window(qtbot, language, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": None}

    def fake(d):
        return state["answer"](d) if state["answer"] else QDialog.DialogCode.Rejected

    monkeypatch.setattr(shortcuts.Shortcuts, "run", staticmethod(fake))
    yield state
    tapping.set_tap_keys([(t["scancode"], t["key"]) for t in shortcuts.DEFAULT_TAP])


def press(qtbot, d, key, mods=Qt.KeyboardModifier.NoModifier):
    qtbot.keyClick(d.recorder, key, mods)


def keys(win, cid):
    return [s.toString(QKeySequence.SequenceFormat.PortableText) for s in win.commands.action(cid).shortcuts()]


def test_record_conflicts_and_save(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    seen = {}

    def edit(d):
        groups = [d.tree.topLevelItem(i).text(0) for i in range(d.tree.topLevelItemCount())]
        seen["groups"] = groups
        # 沒有快捷鍵的指令：錄 Ctrl+Shift+K
        d.select("lyric.track.settings")
        d.record_current()
        assert d.recorder.active
        press(qtbot, d, Qt.Key.Key_K, Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier)
        assert not d.recorder.active and d.assign["lyric.track.settings"] == ["Ctrl+Shift+K"]
        assert d.ok.isEnabled()
        # 和全域的「開啟」重複：衝突，確定停用；還原這一項就好了
        d.select("lyric.pairTo")
        d.record_current()
        press(qtbot, d, Qt.Key.Key_O, Qt.KeyboardModifier.ControlModifier)
        assert "重複" in d.items["lyric.pairTo"].text(2) and "重複" in d.items["file.open"].text(2)
        assert "「開啟…」" in d.items["lyric.pairTo"].text(2) or "「開啟」" in d.items["lyric.pairTo"].text(2)
        assert not d.ok.isEnabled() and "有衝突" in d.status.text()
        d.undo_current()
        assert d.ok.isEnabled() and d.assign["lyric.pairTo"] == []
        # 平台保留：Alt＋字母
        d.select("lyric.pairTo")
        d.record_current()
        press(qtbot, d, Qt.Key.Key_F, Qt.KeyboardModifier.AltModifier)
        assert "助記符" in d.items["lyric.pairTo"].text(2) and not d.ok.isEnabled()
        d.clear_current()
        assert d.assign["lyric.pairTo"] == [] and d.ok.isEnabled()
        # Tab 也錄得到（錄製時吃下所有按鍵）
        d.select("lyric.track.delete")
        d.record_current()
        press(qtbot, d, Qt.Key.Key_Tab)
        assert d.assign["lyric.track.delete"] == ["Tab"]
        d.reset_current()
        assert d.assign["lyric.track.delete"] == shortcuts.default_keys(win.commands, "lyric.track.delete")
        names = [a.objectName() for a in d.build_context_menu().actions() if a.objectName()]
        seen["menu"] = names
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    win.commands.action("tools.shortcuts").trigger()
    assert seen["groups"] == ["全域", "指令面（歌詞表、時間軸）", "文字面板", "打點模式中"]
    assert seen["menu"] == ["shortcuts.menu.record", "shortcuts.menu.clear", "shortcuts.menu.reset"]
    assert keys(win, "lyric.track.settings") == ["Ctrl+Shift+K"]
    assert "快捷鍵已更新" in win.statusBar().currentMessage()
    # 只存和預設不同的
    loaded = settings.load()
    assert loaded.get("shortcuts.lyric.track.settings") == ["Ctrl+Shift+K"]
    assert loaded.get("shortcuts.file.open") is None
    # 新開的視窗照記住的
    win2 = window(qtbot, language, Settings(tmp_path / "config"))
    assert keys(win2, "lyric.track.settings") == ["Ctrl+Shift+K"]

    # 全部重設：存回預設（設定裡拿掉）
    def reset(d):
        d.reset_all()
        return QDialog.DialogCode.Accepted

    run["answer"] = reset
    win2.commands.action("tools.shortcuts").trigger()
    assert settings.load().get("shortcuts.lyric.track.settings") is None
    assert keys(win2, "lyric.track.settings") == []


def test_tap_keys_by_physical_key(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)

    def edit(d):
        d.select("tap:0")
        d.record_current()
        press(qtbot, d, Qt.Key.Key_K)
        assert d.taps[0]["key"] == int(Qt.Key.Key_K) and d.items["tap:0"].text(1) == "K"
        # 打點模式中照常要用的鍵不行；兩個打點鍵一樣也不行
        d.select("tap:1")
        d.record_current()
        press(qtbot, d, Qt.Key.Key_Space)
        assert "仍使用此鍵" in d.items["tap:1"].text(2) and not d.ok.isEnabled()
        d.record_current()
        press(qtbot, d, Qt.Key.Key_K)
        assert "相同" in d.items["tap:1"].text(2)
        d.reset_current()
        assert d.ok.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    win.commands.action("tools.shortcuts").trigger()
    k = QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_K, Qt.KeyboardModifier.NoModifier, "k")
    f = QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_F, Qt.KeyboardModifier.NoModifier, "f")
    assert tapping.is_tap_key(k) and not tapping.is_tap_key(f)
    tk = settings.load().get("shortcuts.tap_keys")
    assert tk[0]["key"] == int(Qt.Key.Key_K) and tk[1] == shortcuts.DEFAULT_TAP[1]


def test_conflicting_settings_fall_back_to_defaults(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    assert settings.save_paths([(["shortcuts", "file.open"], ["Ctrl+N"])]).ok
    win = window(qtbot, language, settings)
    assert keys(win, "file.open") == shortcuts.default_keys(win.commands, "file.open")
    assert "互相衝突" in win.statusBar().currentMessage()


def test_reserved_reasons():
    assert shortcuts.reserved_reason("Ctrl+Space")
    assert shortcuts.reserved_reason("Alt+X")
    assert shortcuts.reserved_reason("F10")
    assert shortcuts.reserved_reason("Ctrl+Alt+Left")
    assert shortcuts.reserved_reason("Ctrl+Shift+K") == ""
    assert shortcuts.reserved_reason("Alt+Shift+X") == ""


def test_names_do_not_show_the_menu_letter(qtbot, language):
    """清單裡的名稱不帶選單的字母：寫在括號裡的、英文另外寫在最前面的（「&J  First Line」）都拿掉。"""
    assert [plain_name(t) for t in ("停止(&S)", "&Open", "R&&B", "&J  First Line", "&1  +50 ms", "Gamepad Buttons… (&Y)")] == [
        "停止",
        "Open",
        "R&B",
        "First Line",
        "+50 ms",
        "Gamepad Buttons…",
    ]
    language("en")
    win = build_main_window()
    qtbot.addWidget(win)
    names = [plain_name(win.commands.base_text(c)) for c in win.commands.ids()]
    assert "First Line" in names
    assert not [n for n in names if re.match(r"\w  ", n) or n != n.strip() or "(&" in n]
