"""文字面板（design/tap-flow §6.2；studio-ui §2.2、§3.2 S15）。預覽不真的叫出來：把 `TextPanel.run` 換掉。
文件是合成的（自己造的假名，不是歌詞）。"""

import pytest
from karastella_studio import textpanel
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtGui import QTextOption
from PySide6.QtWidgets import QDialog

SONG = "[00:01.00]あいう\n[00:02.00]さびの行\n[00:03.00]かきく\n[00:04.00]さびの行\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(SONG, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def heads(win):
    s = win.document.session
    return [("".join(u[1] for u in r[7]), r[5]) for r in s.rows(0, s.row_count())]


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(textpanel.TextPanel, "run", staticmethod(fake))
    return state


def test_panel_follows_the_table_until_you_type(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    tp = win.textpanel
    assert not tp.dock.isVisible() and not win.commands.action("view.panel.text").isChecked()
    win.commands.action("view.panel.text").trigger()
    assert tp.dock.isVisible()
    assert tp.editor.toPlainText() == "あいう\nさびの行\nかきく\nさびの行"
    assert not win.commands.action("lyric.applyText").isEnabled()
    # 空白可視化預設開（只是顯示）
    assert tp.editor.document().defaultTextOption().flags() & QTextOption.Flag.ShowTabsAndSpaces
    # 打字：有未套用的變更
    tp.editor.setPlainText("あいう\nさびの行\nかきけ\nさびの行\nたちつ")
    assert tp.dirty and win.commands.action("lyric.applyText").isEnabled()
    # Ctrl+Enter：先給你看
    tp.editor.setFocus()
    qtbot.waitUntil(tp.editor.hasFocus, timeout=3000)

    def check(d):
        assert d.cancel.isDefault()
        assert "新增 1 行、刪除 0 行、修改 1 行" in d.summary.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = check
    qtbot.keyClick(tp.editor, Qt.Key.Key_Return, Qt.KeyboardModifier.ControlModifier)
    assert len(run["seen"]) == 1
    assert heads(win)[2] == ("かきけ", 3000) and heads(win)[3] == ("さびの行", 4000) and heads(win)[4] == ("たちつ", None)
    assert not tp.dirty
    assert "套用文字面板的變更" in win.commands.action("edit.undo").text()
    # 復原：面板跟著歌詞表
    win.commands.action("edit.undo").trigger()
    assert tp.editor.toPlainText() == "あいう\nさびの行\nかきく\nさびの行"


def test_moved_line_can_be_paired_and_discard(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    tp = win.textpanel
    tp.editor.setPlainText("さびの行\nかきく\nさびの行\nあいう")

    def pair(d):
        r = next(r for r in d.rows if r.get("options"))
        assert r["option"] == "delete" and "將捨棄 1 個時間" in d.apply_button.text()
        d._on_check(r["key"], r["options"][1][0])
        assert "將捨棄" not in d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = pair
    win.commands.action("lyric.applyText").trigger()
    assert heads(win)[3] == ("あいう", 1000)
    # 取消：不改，留著你打的
    tp.editor.setPlainText("x")
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    win.commands.action("lyric.applyText").trigger()
    assert heads(win)[0][0] == "さびの行" and tp.dirty
    # 歌詞表在你打字之後改過了：寫明
    win.commands.action("edit.undo").trigger()
    assert "已變更" in tp.note.text() and tp.editor.toPlainText() == "x"
    # 捨棄：回到歌詞表目前的文字
    win.commands.action("lyric.discardText").trigger()
    assert tp.editor.toPlainText() == "あいう\nさびの行\nかきく\nさびの行" and not tp.dirty


def test_leaving_the_document_asks_about_unapplied_text(qtbot, language, tmp_path, run, monkeypatch):
    """文字面板、讀音面板打了還沒套用：關閉、開別的檔之前先問；取消就留在這裡、字還在。存檔不問。"""
    from karastella_studio import document
    from test_panels import ime

    win = open_window(qtbot, language, tmp_path)
    tp, rp = win.textpanel, win.reading_panel
    first = win.document.session
    asked, answer = [], [False]
    monkeypatch.setattr(document, "ask_unapplied", lambda _w, panel: asked.append(panel) or answer[0])
    tp.editor.setPlainText("あいう\nたちつ")
    win.document.close()
    assert asked == [tp.dock.windowTitle()] and win.document.session is first
    assert tp.dirty and tp.editor.toPlainText() == "あいう\nたちつ"
    # 捨棄並繼續
    answer[0] = True
    win.document.close()
    assert len(asked) == 2 and win.document.session is not first and not tp.dirty
    # 讀音面板也一樣；什麼都沒打就不問
    win.document.open_path(tmp_path / "song.lrc")
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    asked.clear()
    second = win.document.session
    t, line = second.rows(0, 1)[0][1:3]
    win.editing.on_click(t, line, 0)
    ime(rp.kana, "かん")
    answer[0] = False
    win.document.new()
    assert asked == [rp.dock.windowTitle()] and win.document.session is second and rp.unapplied()
    win.textpanel.discard()
    rp.kana.setModified(False)
    asked.clear()
    win.document.close()
    assert asked == []
