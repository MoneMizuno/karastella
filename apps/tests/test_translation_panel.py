"""「翻譯」面板（studio-ui §1.9、S17）：逐行新增與修改、翻譯整行一個單位、同時歌詞照切分規則切、清空＝刪除、
未配對的行排在所屬那一組後面、焦點在面板時的目前軌。對話框不真的叫出來（換掉 run）。樣本是自動分軌的合成樣本。"""

import shutil
from pathlib import Path

import pytest
from karastella_studio import segmenting, textedit, tracks
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QDialog

SAMPLE = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    shutil.copy(SAMPLE, p)
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.commands.action("view.panel.translation").setChecked(True)
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(tracks.Tracks, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    if hasattr(textedit.TextEditing, "run"):
        monkeypatch.setattr(textedit.TextEditing, "run", staticmethod(fake))
    return state


def cells(panel):
    t = panel.table
    return [tuple(t.item(r, c).text() for c in range(3)) for r in range(t.rowCount())]


def track_lines(win, track):
    s = win.document.session
    return [r for r in s.rows(0, s.row_count()) if r[1] == track]


def test_panel_lists_edits_and_deletes_translations(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    panel = win.translation_panel
    s = win.document.session
    assert not panel.dock.isHidden()
    tr = panel.track()
    assert tr is not None and panel.track_box.count() == 1
    rows = cells(panel)
    mains = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    assert len(rows) == len(mains)
    # 每一列：主歌詞的行號、文字、配到它的翻譯（樣本最後一行主歌詞沒有翻譯：那一格空著）
    texts = ["".join(u[1] for u in r[7]) for r in track_lines(win, tr)]
    assert [r[2] for r in rows] == texts + [""] * (len(mains) - len(texts))
    assert [r[0] for r in rows] == [str(m[3]) for m in mains]
    # 改第一列：翻譯整行一個單位、時間不動
    panel.table.item(0, 2).setText("edited line")
    first = track_lines(win, tr)[0]
    assert "".join(u[1] for u in first[7]) == "edited line" and len(first[7]) == 1
    assert cells(panel)[0][2] == "edited line"
    assert win.commands.action("edit.undo").isEnabled()
    # 清空第二列＝刪除那一行（有自己的時間：先開影響預覽，照套用）
    n = len(track_lines(win, tr))
    seen = len(run["seen"])
    panel.table.item(1, 2).setText("")
    assert len(track_lines(win, tr)) == n - 1
    assert len(run["seen"]) == seen + 1
    # 那一列變成空的，可以重新輸入：新增配對到那一行主歌詞的行
    assert cells(panel)[1][2] == ""
    panel.table.item(1, 2).setText("again")
    assert len(track_lines(win, tr)) == n
    assert s.line_pair(tr, track_lines(win, tr)[1][2]) == mains[1][2]


def test_simultaneous_track_entry_and_current_track(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    panel = win.translation_panel
    s = win.document.session
    reg = win.commands
    reg.action("lyric.track.addSimultaneous").trigger()
    assert panel.track_box.count() == 2
    sim = s.track_list()[-1][0]
    panel.track_box.setCurrentIndex(panel.track_box.findData(sim))
    assert all(r[2] == "" for r in cells(panel))
    # 同時歌詞照切分規則切成單位、配到那一行
    panel.table.item(2, 2).setText("たちつてと")
    lines = track_lines(win, sim)
    assert len(lines) == 1 and len(lines[0][7]) > 1
    mains = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    assert s.line_pair(sim, lines[0][2]) == mains[2][2]
    assert "新增配對行" in reg.action("edit.undo").text()
    # 焦點在面板：軌設定作用在面板選的軌
    panel.table.setFocus()
    seen = {}

    def look(d):
        seen["role"] = d.role.currentData()
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    reg.action("lyric.track.settings").trigger()
    assert seen["role"] == "simultaneous"
    # S17：軌 ▸、顯示同時歌詞軌 ▸
    subs = [a.menu().objectName() for a in panel.build_track_menu().actions() if a.menu() is not None]
    assert subs == ["menu.lyric.track", "menu.view.simultaneous"]
    # 復原：同時歌詞軌回到空的
    reg.action("edit.undo").trigger()
    assert track_lines(win, sim) == [] and all(r[2] == "" for r in cells(panel))


def test_unpaired_rows_and_no_tracks(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    panel = win.translation_panel
    s = win.document.session
    reg = win.commands
    tr = panel.track()
    # 第二行翻譯改成不配對：它有自己的開始（和主行同時）→ 照時間仍在第二組，列在第二行主歌詞後面、標未配對
    t1 = track_lines(win, tr)[1]
    win.editing.on_click(t1[1], t1[2], "head")

    def unpair(d):
        d.target.setCurrentIndex(d.target.findData(None))
        return QDialog.DialogCode.Accepted

    run["answer"] = unpair
    reg.action("lyric.pairTo").trigger()
    rows = cells(panel)
    at = next(i for i, r in enumerate(rows) if r[0] == "未配對")
    assert rows[at - 1][2] == ""
    # 刪掉翻譯軌：面板寫明沒有軌
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.track.delete").trigger()
    assert panel.track() is None and panel.track_box.count() == 0
    assert not panel.note.isHidden() and not panel.table.isEnabled()


def test_enter_then_down_moves_to_the_next_line(qtbot, language, tmp_path):
    """照手冊：輸入翻譯、按 Enter、按 ↓，就在下一行接著打，不必再用滑鼠點。新增與修改都一樣。"""
    win = open_window(qtbot, language, tmp_path)
    panel, s = win.translation_panel, win.document.session
    tid, cs = s.add_track("translation", name="新的")
    win.editing._apply(cs)
    panel.track_box.setCurrentIndex(panel.track_box.findData(tid))
    table = panel.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    for words in (("one", "two", "three"), ("uno", "dos", "tres")):
        table.setCurrentCell(0, 2)
        for w in words:
            assert QApplication.focusWidget() is table
            qtbot.keyClicks(table, w[0])
            editor = QApplication.focusWidget()
            assert editor is not table
            qtbot.keyClicks(editor, w[1:])
            qtbot.keyClick(editor, Qt.Key.Key_Return)
            qtbot.wait(20)
            assert table.hasFocus(), "焦點回到清單"
            qtbot.keyClick(table, Qt.Key.Key_Down)
        assert [table.item(r, 2).text() for r in range(3)] == list(words)
