"""歌詞表標示的那一行，永遠是核心選取的那一行，而且看得到——不然「刪除行」「清除時間」會作用在另一行。文件是合成的。"""

import pytest
from karastella_studio import segmenting
from PySide6.QtWidgets import QDialog
from test_random_ops import drawn_range
from test_unfinished_typing import win  # noqa: F401


def same(w):
    s, mark = w.document.session, w.document.table.model_.selection
    core = s.selection
    assert tuple(core[:3]) == tuple(mark[:3]), f"核心 {core}、標示 {mark}"
    assert s.row_of(core[0], core[1]) is not None, "選取在看不到的列"
    return core


def pair(s):
    track = next(t for t, role, _l in s.track_list() if role == "translation")
    return track, next(r for r in s.pair_rows(track) if r[3] is not None)


def give_time(w, track, line, ms=1234):
    w.editing.on_click(track, line, "head")
    w.editing.run(lambda s: s.set_time(ms))


def answer(monkeypatch, code):
    seen = []
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(lambda _d: seen.append(1) or code))
    return seen


def test_undo_on_a_hidden_track_stays_visible(qtbot, win, monkeypatch):
    """在翻譯行改時間 → 隱藏翻譯軌 → 復原：選到看得到的主歌詞行，「刪除行」不會刪掉看不見的翻譯。"""
    s = win.document.session
    track, row = pair(s)
    give_time(win, track, row[3])
    win.editing._apply(s.set_track_hidden(track, True))
    same(win)
    win.commands.action("edit.undo").trigger()
    assert same(win)[0] != track
    count = len([r for r in s.pair_rows(track) if r[3] is not None])
    answer(monkeypatch, QDialog.DialogCode.Rejected)
    win.commands.action("lyric.deleteLine").trigger()
    assert len([r for r in s.pair_rows(track) if r[3] is not None]) == count
    win.commands.action("edit.redo").trigger()
    same(win)


@pytest.mark.parametrize("text", ["", "全部換掉的字"])
def test_cancelled_translation_keeps_the_selection(qtbot, win, monkeypatch, text):
    """翻譯面板清空或改掉一格、在影響預覽按取消：選取與標示都留在原來那一行。"""
    s = win.document.session
    track, row = pair(s)
    give_time(win, track, row[3])
    main = [r for r in s.rows(0, s.row_count()) if r[0] == "main"][1]
    win.editing.on_click(main[1], main[2], 0)
    before = same(win)
    seen = answer(monkeypatch, QDialog.DialogCode.Rejected)
    p = win.translation_panel
    at = next(i for i, r in enumerate(s.pair_rows(track)) if r[3] == row[3])
    p.table.item(at, 2).setText(text)
    if text == "":
        assert seen, "清空有時間的一行要先預覽"
        assert same(win) == before
    same(win)


@pytest.mark.parametrize("many", [True, False])
def test_cancelled_translation_does_not_leave_a_drawn_range(qtbot, win, monkeypatch, many):
    """選了一段範圍（或 Ctrl 多段）→ 清空翻譯 → 取消：核心只剩一站時，畫面也不能還畫著原來的範圍。"""
    s = win.document.session
    track, row = pair(s)
    give_time(win, track, row[3])
    mains = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    win.editing.on_click(mains[0][1], mains[0][2], 0)
    more = s.add_segment if many else s.select_to
    win.editing._apply(more(mains[2][1], mains[2][2], 0), select_only=True)
    model = win.document.table.model_
    assert model.range == drawn_range(s) != {}
    answer(monkeypatch, QDialog.DialogCode.Rejected)
    at = next(i for i, r in enumerate(s.pair_rows(track)) if r[3] == row[3])
    win.translation_panel.table.item(at, 2).setText("")
    same(win)
    assert model.range == drawn_range(s)
    # 多段時停用的指令也跟著恢復
    assert win.commands.action("lyric.deleteLine").isEnabled() == (s.segment_count() <= 1)


def test_refused_drag_keeps_the_selection(qtbot, win):
    """時間軸上拖的那一行剛好不在了：不做，選取不動。"""
    s = win.document.session
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    win.editing.on_click(rows[0][1], rows[0][2], 0)
    before = same(win)
    win.editing.drag_to(rows[1][1], 99_999, 0, 1000)
    assert same(win) == before
    # 正常的拖曳：選到拖的那一站
    win.editing.drag_to(rows[1][1], rows[1][2], 0, 4100)
    assert same(win)[:2] == (rows[1][1], rows[1][2])


def test_every_way_in_and_out_keeps_them_together(qtbot, win, monkeypatch):
    """改字、插入行、合併、刪除、復原與重做，每一步之後都一致。"""
    answer(monkeypatch, QDialog.DialogCode.Accepted)
    s = win.document.session
    track, row = pair(s)
    steps = ["lyric.insertLine.above", "lyric.insertLine.below", "edit.undo", "lyric.joinLine", "edit.undo", "lyric.deleteLine", "edit.undo", "edit.redo", "edit.undo"]
    for line in (row[0], None):
        if line is not None:
            main = next(t for t, role, _l in s.track_list() if role == "main")
            win.editing.on_click(main, line, 0)
        else:
            win.editing.on_click(track, row[3], "head")
        for cid in steps:
            win.commands.action(cid).trigger()
            same(win)
