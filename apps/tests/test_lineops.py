"""行的指令（studio-ui §2.2「歌詞」、§3.2 S1／S5／S7）：插入行、分割行、與下一行合併、刪除行。

影響預覽不真的叫出來：把 `Segmenting.run` 換掉。文字是合成的假名，不是歌詞。
"""

import pytest
from karastella_studio import segmenting
from karastella_studio.app import build_main_window
from karastella_studio.context_menus import EMPTY, LINE, build
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog
from test_transport import make_wav, needs_output

LYRICS = "[00:01.00]<00:01.00>あ<00:01.30>い<00:01.60>う<00:02.00>\n[00:03.00]え\n"


def open_window(qtbot, language, tmp_path, text=LYRICS):
    language("zh-Hant-TW")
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
    return ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count()) if r[0] == "main"]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def dialogs(monkeypatch):
    state = {"seen": [], "answer": lambda d: QDialog.DialogCode.Rejected}

    def run(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(run))
    return state


def test_split_join_insert_delete(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    undo = reg.action("edit.undo")
    # 分割：在「い」前面斷開，直接套用
    select(win, 0, 1)
    reg.action("lyric.splitLine").trigger()
    assert texts(win) == ["あ", "いう", "え"] and "分割行" in undo.text()
    # 合併回去：沒有丟失，直接套用
    select(win, 0, 0)
    reg.action("lyric.joinLine").trigger()
    assert texts(win) == ["あいう", "え"] and not dialogs["seen"]
    # 合併會丟時間（前一行有行尾）：先給你看；取消不改
    reg.action("lyric.joinLine").trigger()
    d = dialogs["seen"][-1]
    # 前一行的行尾 2.000、後一行沒有落在單位上的行頭 3.000
    assert "將捨棄 2 個時間" in d.apply_button.text() and texts(win) == ["あいう", "え"]
    # 插入：在下方一行空的
    reg.action("lyric.insertLine.below").trigger()
    assert texts(win) == ["あいう", "", "え"] and "插入行" in undo.text()
    # 刪除空的行：直接刪
    reg.action("lyric.deleteLine").trigger()
    assert texts(win) == ["あいう", "え"]
    # 刪除有時間的行：先確認；套用
    dialogs["answer"] = lambda d: QDialog.DialogCode.Accepted
    select(win, 1, 0)
    n = len(dialogs["seen"])
    reg.action("lyric.deleteLine").trigger()
    assert len(dialogs["seen"]) == n + 1 and texts(win) == ["あいう"]
    assert "刪除行" in undo.text()
    for _ in range(5):
        undo.trigger()
    assert texts(win) == ["あいう", "え"]
    # 第一個單位不能分割：狀態列說明
    select(win, 0, 0)
    reg.action("lyric.splitLine").trigger()
    assert "第二個單位起" in win.statusBar().currentMessage()


def test_joining_lines_with_different_marks_asks_which_to_keep(qtbot, language, tmp_path, dialogs):
    """兩行的行標記不同：預覽那一列選「前一行的／後一行的」（預設前一行），照選的套用。"""
    win = open_window(qtbot, language, tmp_path, text="[00:01.00]あ\n[00:03.00]い\n[00:05.00]う\n")
    reg, s = win.commands, win.document.session
    select(win, 1, "head")
    reg.action("lyric.mark.info").trigger()
    info = lambda: s.mark_state()["info"]  # noqa: E731
    assert info() is True

    def second(d):
        box = d.tree.itemWidget(d.tree.topLevelItem(0), 6)
        assert box.currentIndex() == 0 and "請選擇保留哪一行的" in d.summary.text()
        box.setCurrentIndex(1)
        box.activated.emit(1)
        qtbot.wait(50)
        assert d.tree.itemWidget(d.tree.topLevelItem(0), 6).currentIndex() == 1
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = second
    select(win, 0, 0)
    reg.action("lyric.joinLine").trigger()
    assert texts(win)[0] == "あい"
    select(win, 0, "head")
    assert info() is True
    reg.action("edit.undo").trigger()
    assert texts(win) == ["あ", "い", "う"]
    # 照預設：留前一行的
    dialogs["answer"] = lambda d: QDialog.DialogCode.Accepted
    select(win, 0, 0)
    reg.action("lyric.joinLine").trigger()
    select(win, 0, "head")
    assert info() is False


def test_joining_with_another_group_says_where(qtbot, language, tmp_path, dialogs):
    """同時歌詞軌上，下一行在別組：影響預覽寫明併到〈軌名〉第幾行、在主歌詞第幾行那一組（studio-ui §1.9）。"""
    win = open_window(qtbot, language, tmp_path, text="[00:01.00]あ\n[00:05.00]い\n")
    s = win.document.session
    mains = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    tid, cs = s.add_track("simultaneous", name="合唱")
    win.editing._apply(cs)
    for m, text in zip(mains, ("a", "b"), strict=True):
        s.add_pair_line(tid, m[2], text)
    win.document.table.model_.reset_rows()
    line = next(r for r in s.rows(0, s.row_count()) if r[1] == tid)
    win.editing.on_click(line[1], line[2], "head")
    win.commands.action("lyric.joinLine").trigger()
    text = dialogs["seen"][-1].summary.text()
    assert "〈合唱〉 #1" in text and "第 1 行所屬的組" in text


def test_context_menus_and_empty_document(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    ids = [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in build(win, LINE).actions() if not a.isSeparator()]
    # 播放的兩項、打點模式與打點對象之後是改行的一組（studio-ui §3.2 S1）
    assert ids[2:4] == ["tag.tapMode", "menu.tag.target"]
    assert ids[4:9] == ["lyric.editLine", "menu.lyric.insertLine", "lyric.splitLine", "lyric.joinLine", "lyric.deleteLine"]
    # 新增專案（沒有行）：空白處的「插入行」接在主軌最後
    win.document.new()
    assert texts(win) == []
    names = [a.menu().objectName() if a.menu() else a.objectName() for a in build(win, EMPTY).actions() if not a.isSeparator()]
    assert names[:2] == ["edit.paste", "menu.lyric.insertLine"]
    win.commands.action("lyric.insertLine.below").trigger()
    assert texts(win) == [""]


@needs_output
def test_disabled_in_tap_mode(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    for cid in ("lyric.splitLine", "lyric.joinLine", "lyric.deleteLine", "lyric.insertLine.above"):
        assert not win.commands.action(cid).isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert win.commands.action("lyric.deleteLine").isEnabled()
