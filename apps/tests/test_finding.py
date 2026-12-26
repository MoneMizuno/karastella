"""尋找、取代、移至（design/dialogs §4）。文件是合成的（自己造的假名，不是歌詞）。"""

import re

import pytest
from karastella_studio import finding, segmenting
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel


def standard_key(std):
    """這個平台的標準鍵的第一個組合：(鍵, 修飾鍵)。"""
    combo = QKeySequence(std)[0]
    return combo.key(), combo.keyboardModifiers()

LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>ｶﾞ<00:03.50>あ<00:04.00>\n[00:05.00]ABC\n"


# 有讀音的一行（合成的）
RUBY = "[00:01.00]<00:01.00>漢<00:01.50>字<00:02.00>\n@Ruby1=漢,かん\n@Ruby2=字,かじ\n"


def open_window(qtbot, language, tmp_path, lang="zh-Hant-TW", text=LYRICS):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(text, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def texts(win):
    s = win.document.session
    return ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count())]


def where(win):
    s = win.document.session
    t, line, station = s.selection
    return s.row_of(t, line), station


@pytest.fixture
def dialogs(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    monkeypatch.setattr(finding.Finding, "run", staticmethod(fake))
    return state


def test_find_next_previous_and_wrap(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    win.editing.on_click(*win.document.session.rows(0, 1)[0][1:3], "head")
    win.commands.action("edit.find").trigger()
    d = win.finding.dialog
    assert d.isVisible() and not d.replacement.isVisible()
    d.query.setText("あ")
    d.next.click()
    assert where(win) == (0, 0) and "共 2 處" in d.status.text()
    win.commands.action("edit.findNext").trigger()
    assert where(win) == (1, 1)
    # 「找下一個」的標準鍵（Windows 是 F3）在對話框上也有效：繞回開頭
    # （對話框自己的視窗快捷鍵：對話框要是作用中的視窗；Linux 的 X11 上視窗管理員不一定替測試切過去）
    d.activateWindow()
    qtbot.waitUntil(d.isActiveWindow, timeout=3000)
    qtbot.keyClick(d.query, *standard_key(QKeySequence.StandardKey.FindNext))
    assert where(win) == (0, 0) and "繞回" in d.status.text()
    qtbot.keyClick(d.query, *standard_key(QKeySequence.StandardKey.FindPrevious))
    assert where(win) == (1, 1)
    # 全半形：預設不視為相同；勾了才找得到半形的「ｶﾞ」
    d.query.setText("ガ")
    d.next.click()
    assert "找不到" in d.status.text()
    d.width_box.setChecked(True)
    d.next.click()
    assert where(win) == (1, 0)
    # 大小寫：預設不分
    d.query.setText("abc")
    d.next.click()
    assert where(win)[0] == 2
    d.case.setChecked(True)
    d.next.click()
    assert "找不到" in d.status.text()
    d.close()


def test_replace_one_and_all(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    win.editing.on_click(*win.document.session.rows(0, 1)[0][1:3], "head")
    win.commands.action("edit.replace").trigger()
    d = win.finding.dialog
    assert d.replacement.isVisible()
    d.query.setText("あ")
    d.replacement.setText("ア")
    # 第一次按取代：先找到
    d.replace_one.click()
    assert texts(win)[0] == "あい" and where(win) == (0, 0)
    # 第二次：取代它（換掉起點字、預設保留時間 → 先給你看），再找下一處
    d.replace_one.click()
    assert texts(win)[0] == "アい" and where(win) == (1, 1)
    win.commands.action("edit.undo").trigger()
    # 全部取代：先給你看，一步復原
    d.replace_all.click()
    assert texts(win)[:2] == ["アい", "ｶﾞア"]
    assert "全部取代" in win.commands.action("edit.undo").text()
    assert "取代了 2 處" in d.status.text()
    win.commands.action("edit.undo").trigger()
    assert texts(win)[:2] == ["あい", "ｶﾞあ"]
    # 取消：不改
    dialogs["answer"] = lambda dlg: QDialog.DialogCode.Rejected
    d.replace_all.click()
    assert texts(win)[:2] == ["あい", "ｶﾞあ"]
    d.close()


def test_replace_in_readings(qtbot, language, tmp_path, dialogs):
    """範圍選「讀音」：一處一處取代、全部取代（先給你看，一份讀音一列）；一個復原步驟。"""
    win = open_window(qtbot, language, tmp_path, text=RUBY)
    s = win.document.session

    def readings():
        return [u[4] for u in s.rows(0, 1)[0][7]]

    before = readings()
    win.commands.action("edit.replace").trigger()
    d = win.finding.dialog
    d.scope.setCurrentIndex(d.scope.findData("reading"))
    d.query.setText("か")
    d.replacement.setText("が")
    d.replace_all.click()
    after = readings()
    assert before != after and "が" in str(after) and "か" not in str(after)
    assert texts(win)[0] == "漢字"
    assert "取代了 2 處" in d.status.text()
    seen = dialogs["seen"][-1]
    assert seen.tree.topLevelItemCount() == 2 and "讀音" in seen.tree.topLevelItem(0).text(2)
    win.commands.action("edit.undo").trigger()
    assert readings() == before
    d.close()


def test_hidden_tracks_are_searched_and_shown_again(qtbot, language, tmp_path, dialogs):
    """找到的在隱藏的軌上：先把那條軌勾回來再跳過去（studio-ui §1.9）。"""
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    main = s.rows(0, 1)[0]
    tid, cs = s.add_track("translation")
    win.editing._apply(cs)
    s.add_pair_line(tid, main[2], "hello")
    win.editing._apply(s.set_track_hidden(tid, True))
    win.editing.on_click(main[1], main[2], "head")
    win.commands.action("edit.find").trigger()
    d = win.finding.dialog
    d.query.setText("hello")
    d.next.click()
    assert s.hidden_tracks() == [] and s.selection[0] == tid
    # 全部取代也一樣：改得到，而且看得到
    win.editing._apply(s.set_track_hidden(tid, True))
    win.commands.action("edit.replace").trigger()
    d.replacement.setText("bye")
    d.replace_all.click()
    assert s.hidden_tracks() == [] and "bye" in texts(win)
    d.close()


def test_find_and_replace_in_source_mode(qtbot, language, tmp_path, dialogs):
    """原始碼模式：找的是那一份文字，找到的選起來；全部取代是一個復原步驟；範圍不能選。"""
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    reg.action("view.sourceMode").trigger()
    edit = win.source_mode.edit
    reg.action("edit.replace").trigger()
    d = win.finding.dialog
    assert d.isVisible() and not d.scope.isEnabled()
    before = edit.toPlainText()
    d.query.setText("<00:03")
    d.next.click()
    assert edit.textCursor().selectedText() == "<00:03" and "第 2 行" in d.status.text()
    first = edit.textCursor().selectionStart()
    d.next.click()
    assert edit.textCursor().selectionStart() > first
    d.next.click()
    assert edit.textCursor().selectionStart() == first and "繞回" in d.status.text()
    # 取代選到的那一處，再找下一處
    d.replacement.setText("<00:13")
    d.replace_one.click()
    assert edit.toPlainText().count("<00:13") == 1 and edit.textCursor().selectedText() == "<00:03"
    d.query.setText("あ")
    d.replacement.setText("ア")
    d.replace_all.click()
    assert "あ" not in edit.toPlainText() and "取代了 2 處" in d.status.text()
    edit.undo()
    assert edit.toPlainText().count("あ") == 2
    edit.undo()
    assert edit.toPlainText() == before
    d.close()


def test_goto_line_and_time(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)

    def line3(dlg):
        assert dlg.go.isDefault()
        dlg.number.setValue(9)
        assert not dlg.go.isEnabled() and "第 9 行" in dlg.status.text()
        dlg.number.setValue(3)
        assert dlg.go.isEnabled()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = line3
    win.commands.action("edit.goto").trigger()
    assert where(win) == (2, "head")

    def by_time(dlg):
        dlg.time.setText("看不懂")
        assert not dlg.go.isEnabled()
        dlg.time.setText("3.2")
        assert dlg.go.isEnabled() and dlg.by_time.isChecked()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = by_time
    win.commands.action("edit.goto").trigger()
    assert where(win) == (1, "head")


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_mnemonics_are_unique(qtbot, language, tmp_path, lang):
    win = open_window(qtbot, language, tmp_path, lang)
    for d in (finding.FindDialog(win, win.finding), finding.GotoDialog(win, win.document.session)):
        qtbot.addWidget(d)
        keys = []
        for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
            m = re.search(r"&([^&\s])", w.text())
            if m:
                keys.append(m.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, keys)
