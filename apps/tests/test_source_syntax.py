"""原始碼模式的語法上色與時間（source-mode §7；PV-350、PV-351）。文字是合成的（自己造的假名與英文字母，不是歌詞）。"""

from karastella_studio import source_syntax as sx
from karastella_studio.app import build_main_window
from PySide6.QtCore import QPoint, Qt
from PySide6.QtGui import QPalette

LRC = "[ti:t]\n[00:01.00]<00:01.00>あ<00:01.50>い\n[00:03:50]う\n[01:02.345][01:10.000]え\n"
SRT = "1\n00:00:01,000 --> 00:00:02,000\nab\ncd\n\n2\n00:00:03,500 --> 00:00:04,000\nef\n"
ASS = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}a{\\k50}b\n"


def test_tag_values_in_every_lrc_spelling():
    line = "[00:01.5]<00:01.50>a<00:01.500>b[00:03:50]"
    assert [ms for _s, _e, ms in sx.time_spans(line)] == [1500, 1500, 1500, 3500]
    # 欄位：點在標籤裡
    assert sx.ms_at(line, 3) == 1500 and sx.ms_at(line, line.index("a")) is None


def test_line_times_lrc_srt_ass():
    assert sx.line_times(LRC) == [(1000, 1, 1), (3500, 2, 2), (62345, 3, 3), (70000, 3, 3)]
    # SRT：整個 cue（時間行到空行之前）
    assert sx.line_times(SRT) == [(1000, 1, 3), (3500, 6, 7)]
    assert sx.line_times(ASS) == [(1000, 1, 1)]
    assert sx.ms_at(SRT.split("\n")[1], 20) == 2000


def test_current_line():
    e = sx.line_times(LRC)
    assert sx.current(e, 500) is None
    assert sx.current(e, 1000)[1] == 1 and sx.current(e, 3499)[1] == 1 and sx.current(e, 3500)[1] == 2
    assert sx.current(e, 99_000)[1] == 3


def test_singer_prefix_needs_a_full_width_colon():
    assert sx.prefix_span("[00:01.00]ab：cd") == (10, 13)
    # 半形冒號、太長、沒有行頭時間：不認（PV-350）
    assert sx.prefix_span("[00:01.00]ab: cd") is None
    assert sx.prefix_span("[00:01.00]" + "a" * 17 + "：x") is None
    assert sx.prefix_span("ab：cd") is None


def open_source(qtbot, language, tmp_path, text=LRC):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(text, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.commands.action("view.sourceMode").trigger()
    assert win.source_mode.active
    return win


def formats_of(edit, line):
    """(開始, 長度, 字色)：格式物件在迴圈外就被釋放了，當場取出顏色。"""
    block = edit.document().findBlockByNumber(line)
    return [(r.start, r.length, r.format.foreground().color()) for r in block.layout().formats()]


def test_highlight_uses_the_palette(qtbot, language, tmp_path):
    win = open_source(qtbot, language, tmp_path)
    edit = win.source_mode.edit
    text = edit.toPlainText().split("\n")
    i = next(n for n, line in enumerate(text) if line.startswith("[00:01"))
    fmts = formats_of(edit, i)
    link = edit.palette().color(QPalette.ColorRole.Link)
    assert any(s == 0 and c == link for s, _n, c in fmts)
    m = next(n for n, line in enumerate(text) if line.startswith("[ti:"))
    dim = edit.palette().color(QPalette.ColorRole.PlaceholderText)
    assert any(c == dim for _s, _n, c in formats_of(edit, m))


def test_current_line_follows_the_playhead(qtbot, language, tmp_path):
    win = open_source(qtbot, language, tmp_path)
    sm = win.source_mode
    text = sm.edit.toPlainText().split("\n")
    i = next(n for n, line in enumerate(text) if line.startswith("[00:01"))
    sm._follow(1200.0)
    assert sm.current_rows() == (i, i)
    assert any(sel.cursor.blockNumber() == i for sel in sm.edit.extraSelections())
    sm._follow(0.0)
    assert sm.current_rows() is None and sm.edit.extraSelections() == []


def test_ctrl_click_on_a_tag_without_audio_says_why(qtbot, language, tmp_path):
    win = open_source(qtbot, language, tmp_path)
    sm = win.source_mode
    text = sm.edit.toPlainText().split("\n")
    i = next(n for n, line in enumerate(text) if line.startswith("[00:01"))
    # 不在時間上：不處理（照一般的點擊）
    assert not sm.jump_at(i, text[i].index("あ"))
    assert sm.jump_at(i, 2)
    assert "尚未載入音訊" in win.statusBar().currentMessage()
    # 真的用滑鼠：按住 Ctrl 點在那一行開頭的標籤上
    block = sm.edit.document().findBlockByNumber(i)
    r = sm.edit.blockBoundingGeometry(block).translated(sm.edit.contentOffset())
    win.statusBar().clearMessage()
    qtbot.mouseClick(sm.edit.viewport(), Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ControlModifier, QPoint(int(r.left()) + 12, int(r.center().y())))
    assert "尚未載入音訊" in win.statusBar().currentMessage()
