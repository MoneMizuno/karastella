"""整段平移、比例縮放的對話框（design/dialogs §8）。對話框不真的叫出來：把 `Transforms.run` 換掉。"""

import re

import pytest
from karastella_studio import transform
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel

LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


def open_window(qtbot, language, tmp_path, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def heads(win):
    s = win.document.session
    return [r[5] for r in s.rows(0, s.row_count())]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def run(monkeypatch):
    state = {"answer": None, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(transform.Transforms, "run", staticmethod(fake))
    return state


def test_shift_whole_song_and_refusals(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    select(win, 0, 0)

    def shift(d):
        # 沒有範圍：「選取」停用、預設本行；改成全曲、+250 ms
        assert not d.scopes.button(0).isEnabled() and d.scopes.button(1).isChecked()
        assert d.cancel.isDefault() and not d.apply.isEnabled()
        d.scopes.button(2).setChecked(True)
        d.delta.setValue(250)
        assert d.apply.isEnabled() and "2 行、8 個時間" in d.summary.text()
        # 變成負值：寫明原因、不能套用
        d.delta.setValue(-5000)
        assert not d.apply.isEnabled() and "負值" in d.summary.text()
        d.delta.setValue(250)
        return QDialog.DialogCode.Accepted

    run["answer"] = shift
    win.commands.action("tag.shift").trigger()
    assert heads(win) == [1250, 3250]
    assert "整段平移（2 行）" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    assert heads(win) == [1000, 3000]
    # 取消：不改
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    win.commands.action("tag.shift").trigger()
    assert heads(win) == [1000, 3000]


def test_scale_by_ratio_and_target_end(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    select(win, 0, 0)

    def half(d):
        d.scopes.button(2).setChecked(True)
        d.ratio.setValue(0.5)
        return QDialog.DialogCode.Accepted

    run["answer"] = half
    win.commands.action("tag.scale").trigger()
    # 固定點 1.000：3.000 → 2.000
    assert heads(win) == [1000, 2000]

    def to_end(d):
        d.scopes.button(2).setChecked(True)
        d.by_end.setChecked(True)
        d.end_edit.setText("看不懂")
        assert not d.apply.isEnabled()
        d.end_edit.setText("00:05.000")
        assert d.apply.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = to_end
    win.commands.action("tag.scale").trigger()
    # 最晚的 2.500 → 5.000：行頭 2.000 → 3.000＋（2.000−1.000）×（4.000／1.500）
    assert heads(win)[0] == 1000 and heads(win)[1] == 3667


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_dialog_mnemonics_are_unique(qtbot, language, tmp_path, lang):
    win = open_window(qtbot, language, tmp_path, lang)
    s = win.document.session
    for scale in (False, True):
        d = transform.TransformDialog(win, s, scale, True, None)
        qtbot.addWidget(d)
        keys = []
        for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
            m = re.search(r"&([^&\s])", w.text())
            if m:
                keys.append(m.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, scale, keys)


def test_bracket_keys_nudge_and_shift_the_group(qtbot, language, tmp_path, run):
    """［／］微調、Alt＋［／］單組平移（這一行連同同一組的其他軌）；A-B 循環改到 Ctrl＋Shift＋［／］；
    整段平移的對話框預設連同其他軌（暫定，PV-135）。"""
    from PySide6.QtCore import Qt

    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    table.setFocus()
    select(win, 0, 1)
    undo = win.commands.action("edit.undo")
    # ］：游標那一站晚 50 ms；Ctrl 100 ms；Shift 10 ms
    s = win.document.session
    base = s.rows(0, 1)[0][7][1][2]
    qtbot.keyClick(table, Qt.Key.Key_BracketRight)
    assert "微調" in undo.text()
    assert s.rows(0, 1)[0][7][1][2] == base + 50
    undo.trigger()
    qtbot.keyClick(table, Qt.Key.Key_BracketRight, Qt.KeyboardModifier.ControlModifier)
    assert s.rows(0, 1)[0][7][1][2] == base + 100
    undo.trigger()
    qtbot.keyClick(table, Qt.Key.Key_BracketLeft, Qt.KeyboardModifier.ShiftModifier)
    assert s.rows(0, 1)[0][7][1][2] == base - 10
    undo.trigger()
    assert s.rows(0, 1)[0][7][1][2] == base
    # 單組平移的修飾鍵和微調一致：Alt＋］晚 50 ms；Alt＋Shift＋［早 10 ms；Ctrl＋Alt＋］晚 100 ms
    qtbot.keyClick(table, Qt.Key.Key_BracketRight, Qt.KeyboardModifier.AltModifier)
    assert heads(win) == [1050, 3000]
    assert "單組平移 +50 ms" in win.statusBar().currentMessage()
    qtbot.keyClick(table, Qt.Key.Key_BracketLeft, Qt.KeyboardModifier.AltModifier | Qt.KeyboardModifier.ShiftModifier)
    assert heads(win) == [1040, 3000]
    qtbot.keyClick(table, Qt.Key.Key_BracketRight, Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.AltModifier)
    assert heads(win) == [1140, 3000]
    undo.trigger()
    undo.trigger()
    undo.trigger()
    assert heads(win) == [1000, 3000]
    # 快捷鍵掛對了
    keys = lambda cid: [k.toString() for k in win.commands.action(cid).shortcuts()]  # noqa: E731
    assert keys("play.loop.setA") == ["Ctrl+Shift+["] and keys("play.loop.setB") == ["Ctrl+Shift+]"]
    assert keys("tag.nudge.minus50") == ["["] and keys("tag.nudge.plus100") == ["Ctrl+]"]
    assert keys("tag.nudge.minus10")[0] == "Shift+["
    assert keys("play.speed.slower") == ["-"] and keys("play.speed.faster") == ["="]
    assert keys("play.loop.enable") == ["\\"] and keys("play.loop.line") == ["L", "Ctrl+\\"]

    def check(d):
        assert all(c.isChecked() for c in d.parts.values()), "預設連同其他軌"
        return QDialog.DialogCode.Rejected

    run["answer"] = check
    win.commands.action("tag.shift").trigger()
    assert run["seen"]


def test_range_and_time_list(qtbot, language, tmp_path, run):
    """範圍寫明第幾行、幾個單位；清單列出每個時間的改前改後；右鍵選單 D19：複製、複製清單。"""
    from PySide6.QtGui import QGuiApplication

    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    select(win, 0, 0)
    seen = {}

    def look(d):
        seen["zero"] = (d.where.text(), d.list.topLevelItemCount(), d.list.topLevelItem(0).text(0), d.build_context_menu().actions()[0].isEnabled())
        d.delta.setValue(100)
        seen["line"] = [[d.list.topLevelItem(i).text(c) for c in range(4)] for i in range(d.list.topLevelItemCount())]
        d.list.setCurrentItem(d.list.topLevelItem(1))
        menu = d.build_context_menu()
        seen["menu"] = [a.objectName() for a in menu.actions()]
        d.copy_current()
        seen["one"] = QGuiApplication.clipboard().text()
        d.copy_list()
        seen["all"] = QGuiApplication.clipboard().text().split("\n")
        d.scopes.button(2).setChecked(True)
        seen["song"] = (d.where.text(), d.list.topLevelItemCount(), d.more.isHidden())
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    win.commands.action("tag.shift").trigger()
    assert seen["zero"] == ("第 1 行，2 個單位", 1, "（無資料）", False)
    assert seen["line"] == [
        ["1", "行頭", "00:01.000", "00:01.100"],
        ["1", "第 1 個單位「あ」", "00:01.000", "00:01.100"],
        ["1", "第 2 個單位「い」", "00:01.500", "00:01.600"],
        ["1", "行尾", "00:02.000", "00:02.100"],
    ]
    assert seen["menu"] == ["transform.copy", "transform.copyList"]
    assert seen["one"] == "1\t第 1 個單位「あ」\t00:01.000\t00:01.100"
    assert seen["all"][0] == "行\t位置\t改前\t改後" and len(seen["all"]) == 5
    assert seen["song"] == ("共 2 行、4 個單位", 8, True)
    assert not s.dirty
