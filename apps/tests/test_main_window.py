"""主視窗骨架：模組載得起來、指令只建一次、選單的助記符不重複。"""

import re

import karastella
import pytest
from karastella_qt.commands import Command, Registry
from karastella_studio.app import build_main_window

MNEMONIC = re.compile(r"&(.)")


def mnemonic(text):
    m = MNEMONIC.search(text.replace("&&", ""))
    return m.group(1).upper() if m else None


def test_module_is_the_release_shape():
    assert karastella.__version__
    # 發行版不含量測用的類別（testing 版才有對話框探針）
    assert not hasattr(karastella, "SpikeDoc")
    assert hasattr(karastella, "file_open")


def test_each_command_has_one_action(qtbot):
    win = build_main_window()
    qtbot.addWidget(win)
    reg = win.commands
    for cid in reg.ids():
        assert reg.action(cid) is reg.action(cid)
        assert reg.action(cid).objectName() == cid
    with pytest.raises(ValueError):
        reg.register(Command("file.quit"))
    # 不在選單目錄裡的指令不能登錄（先定三語的文字與助記符）
    with pytest.raises(ValueError):
        reg.register(Command("x.not_in_catalog"))


def test_menu_mnemonics_are_unique(qtbot):
    win = build_main_window()
    qtbot.addWidget(win)
    bar = win.menuBar()
    tops = [a.text() for a in bar.actions()]
    keys = [mnemonic(t) for t in tops]
    assert None not in keys and len(set(keys)) == len(keys), tops
    for a in bar.actions():
        items = [x.text() for x in a.menu().actions() if not x.isSeparator()]
        keys = [mnemonic(t) for t in items]
        assert None not in keys and len(set(keys)) == len(keys), items


def test_registry_is_independent_per_owner(qtbot):
    texts = {"x.one": "一(&1)"}
    a, b = Registry(texts), Registry(texts)
    a.register(Command("x.one"))
    b.register(Command("x.one"))
    assert a.action("x.one") is not b.action("x.one")
