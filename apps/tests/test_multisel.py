"""不連續的多段選取（PV-474）：Ctrl＋點選加一段、每段都畫、狀態列寫段數、不支援的指令停用、
Esc 回到一段、整段平移每段同一個量並寫明是哪幾段、複製與貼上時間逐段一對一。文件是合成的句子（不是歌詞）。"""

from karastella_studio import timeclip, transform
from karastella_studio.app import build_main_window
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QKeyEvent
from PySide6.QtWidgets import QApplication, QDialog

TEXT = (
    "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n"
    "[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"
    "[00:10.00]<00:10.00>あ<00:10.50>い<00:11.00>\n"
    "[00:12.00]<00:12.00>う<00:12.50>え<00:13.00>\n"
)


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def row(win, k):
    return win.document.session.rows(k, k + 1)[0]


def starts(win, k):
    return [u[2] for u in row(win, k)[7]]


def two_segments(win):
    """第 1 行整行、第 3 行整行（中間的第 2 行沒選）。"""
    r0, r2 = row(win, 0), row(win, 2)
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    win.document.table.stationCtrlClicked.emit(r2[1], r2[2], "head")
    win.ranges.select_to(r2[1], r2[2], "end")


def test_ctrl_click_adds_a_segment_and_locks_single_segment_commands(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    before = {cid: reg.action(cid).isEnabled() for cid in ("edit.delete", "tag.distribute", "play.selection")}
    two_segments(win)
    assert s.segment_count() == 2
    msg = win.statusBar().currentMessage()
    assert "選取 2 段，共 2 行" in msg and "第 1 行、第 3 行" in msg
    # 兩段都畫（歌詞表的範圍）；沒選的第 2 行不畫
    rng = win.document.table.model_.range
    assert row(win, 0)[2] in rng and row(win, 2)[2] in rng and row(win, 1)[2] not in rng
    # 支援多段的指令照常；其他作用在選取上的指令停用
    for cid in ("edit.copyTimes", "edit.pasteTimes", "tag.clear", "tag.shift", "tag.scale"):
        assert reg.action(cid).isEnabled(), cid
    for cid in ("edit.delete", "tag.distribute", "play.selection", "lyric.seg.merge", "tag.groupShift.plus50"):
        assert not reg.action(cid).isEnabled(), cid
    # 別的模組在多段期間把指令打開：照樣關著
    reg.action("edit.delete").setEnabled(True)
    assert not reg.action("edit.delete").isEnabled()
    # Esc 回到一段：恢復原本的狀態
    table = win.document.table
    table.setFocus()
    QApplication.sendEvent(table, QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Escape, Qt.KeyboardModifier.NoModifier))
    assert s.segment_count() == 1
    assert reg.action("edit.delete").isEnabled()  # 多段期間別的模組要它開著
    for cid in ("tag.distribute", "play.selection"):
        assert reg.action(cid).isEnabled() == before[cid], cid


def test_two_segments_in_one_line_paint_only_what_is_selected(qtbot, language, tmp_path):
    """同一行裡選兩段（第 1 個與最後一個單位）：中間沒選到的單位不畫，歌詞表與時間軸一樣。"""
    from karastella_studio.multisel import merged_range

    win = open_window(qtbot, language, tmp_path)
    p = tmp_path / "long.lrc"
    p.write_text("[00:01.00]<00:01.00>か<00:01.50>き<00:02.00>く<00:02.50>け<00:03.00>\n", encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    track, line = row(win, 0)[1], row(win, 0)[2]
    last = len(starts(win, 0)) - 1
    assert last == 3
    win.editing.on_click(track, line, 0)
    win.multisel.add_segment(track, line, last)
    assert s.segment_count() == 2
    got = merged_range(s)
    assert got[0] == track and got[1][line] == ((0, 0), (last, last))
    inside = win.timeline.range_units()
    assert [inside(track, line, k) for k in range(last + 1)] == [True] + [False] * (last - 1) + [True]
    assert win.document.table.model_.range[line] == ((0, 0), (last, last))


def test_ctrl_click_on_a_selected_segment_removes_it(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    two_segments(win)
    r0 = row(win, 0)
    win.document.table.stationCtrlClicked.emit(r0[1], r0[2], 0)
    assert s.segment_count() == 1


def test_shift_dialog_names_the_segments_and_moves_each_by_the_same_amount(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    seen = {}

    def answer(d):
        seen["note"] = d.findChild(type(d.summary), "transform.segments").text()
        assert d.scopes.button(0).isEnabled() and d.scopes.button(0).isChecked()
        d.delta.setValue(-100)
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(transform.Transforms, "run", staticmethod(answer))
    two_segments(win)
    win.commands.action("tag.shift").trigger()
    assert "選取的 2 段——第 1 行、第 3 行（共 2 行）" in seen["note"] and "每一段平移相同的量" in seen["note"]
    assert starts(win, 0) == [900, 1400]
    assert starts(win, 1) == [3000, 3500]  # 沒選的行不動
    assert starts(win, 2) == [9900, 10_400]


def test_copy_and_paste_times_segment_by_segment(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    monkeypatch.setattr(timeclip, "LAST", {"how": "same", "mode": "target"})
    two_segments(win)
    reg.action("edit.copyTimes").trigger()
    assert s.time_clip_info()["segments"] == 2

    monkeypatch.setattr(timeclip.TimeClipboard, "run", staticmethod(lambda d: QDialog.DialogCode.Accepted))
    monkeypatch.setattr(win.segmenting, "run", lambda d: QDialog.DialogCode.Accepted)
    # 目標只選一段：段數不同，擋下並說明
    r1 = row(win, 1)
    win.editing.on_click(r1[1], r1[2], 0)
    reg.action("edit.pasteTimes").trigger()
    assert "段數" in win.statusBar().currentMessage()


def test_ctrl_drag_on_the_timeline_adds_a_segment(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    r0 = row(win, 0)
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    # 時間軸主軌上 Ctrl＋拖過 9.9～11.1 秒（第 3 行的「あ」「い」）：加成第二段
    win.timeline.select_band(0, 9_900.0, 11_100.0, add=True)
    assert s.segment_count() == 2
    assert "選取 2 段" in win.statusBar().currentMessage()
    inside = win.timeline.range_units()
    r2 = row(win, 2)
    assert inside(r0[1], r0[2], 0) and inside(r2[1], r2[2], 1) and not inside(r2[1], row(win, 1)[2], 0)


def test_ctrl_drag_from_inside_a_selected_segment_keeps_and_joins_it(qtbot, language, tmp_path):
    """Ctrl＋拖曳的起點落在已選的段裡：不取消那一段，從那裡拖出去的接上；歌詞表與時間軸一樣。"""
    from karastella_studio.multisel import merged_range
    from PySide6.QtCore import QPointF
    from PySide6.QtGui import QMouseEvent
    from test_table_marks import cell

    win = open_window(qtbot, language, tmp_path)
    s, table = win.document.session, win.document.table

    def mouse(kind, pos, buttons=Qt.MouseButton.LeftButton):
        button = Qt.MouseButton.NoButton if kind == QEvent.Type.MouseMove else Qt.MouseButton.LeftButton
        e = QMouseEvent(kind, QPointF(pos), QPointF(table.viewport().mapToGlobal(pos)), button, buttons, Qt.KeyboardModifier.ControlModifier)
        QApplication.sendEvent(table.viewport(), e)

    two_segments(win)
    lines = [row(win, k)[2] for k in range(4)]
    whole = {lines[0]: ((0, 1),), lines[1]: ((0, 1),), lines[2]: ((0, 1),)}
    # 歌詞表：從第 1 行的第 2 個單位拖到第 2 行的第 2 個單位
    start, end = cell(table, 0, 1).center(), cell(table, 1, 1).center()
    mouse(QEvent.Type.MouseButtonPress, start)
    assert s.segment_count() == 1, "按下的那一刻先當成取消"
    mouse(QEvent.Type.MouseMove, cell(table, 1, 0).center())
    mouse(QEvent.Type.MouseMove, end)
    mouse(QEvent.Type.MouseButtonRelease, end, Qt.MouseButton.NoButton)
    assert merged_range(s)[1] == whole
    assert [len(x) for x in s.segment_spans()] == [2, 1]
    # 時間軸：從第 1 行中間拖到第 2 行結束
    two_segments(win)
    win.timeline.select_band(0, 1_600.0, 3_900.0, add=True)
    assert merged_range(s)[1] == whole


def test_leaving_the_segments_on_a_translation_line_keeps_its_commands_off(qtbot, language, tmp_path):
    """多段選取之後直接點翻譯行：整行讀音的指令照翻譯行的條件停用（不是照多段之前記下的狀態）。"""
    from pathlib import Path

    win = open_window(qtbot, language, tmp_path)
    source = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"
    win.document.open_path(source)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    rows = [s.rows(k, k + 1)[0] for k in range(s.row_count())]
    main = [r for r in rows if r[0] == "main"][:2]
    trans = next(r for r in rows if r[0] == "translation")
    win.editing.on_click(main[0][1], main[0][2], "head")
    twoline = win.commands.action("lyric.reading.twoLine")
    assert twoline.isEnabled()
    win.document.table.stationCtrlClicked.emit(main[1][1], main[1][2], "head")
    assert s.segment_count() == 2 and not twoline.isEnabled()
    win.editing.on_click(trans[1], trans[2], "head")
    assert s.segment_count() == 1 and not twoline.isEnabled()
    win.editing.on_click(main[0][1], main[0][2], "head")
    assert twoline.isEnabled()
