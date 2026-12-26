"""剪下、複製、貼上、刪除（studio-ui §2.2；ir-reference §11）。文件是合成的（自己造的假名，不是歌詞）。"""

import pytest
from karastella_studio import clipboard, segmenting
from karastella_studio.app import build_main_window
from PySide6.QtCore import QMimeData, Qt
from PySide6.QtGui import QGuiApplication
from PySide6.QtWidgets import QDialog
from test_transport import make_wav, needs_output

LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n[00:05.00]お\n"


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
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def texts(win):
    s = win.document.session
    return ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count())]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


def press(qtbot, win, do, tries=8):
    """做一次複製或剪下（`do`）；別的程式（例：監看剪貼簿的下載工具）佔著剪貼簿、狀態列寫「沒有複製成功」時，
    像人一樣再按一次。Studio 自己的重試與說明另有測試（`test_failed_copy_never_deletes_on_cut`）。"""
    for _ in range(tries):
        win.statusBar().clearMessage()
        do()
        if "未能複製" not in win.statusBar().currentMessage():
            return True
        qtbot.wait(300)
    return False


def clip_is(qtbot, text):
    """剪貼簿的內容變成 `text`（Windows 上別的程式（例：剪貼簿記錄）會在每次複製後短暫打開剪貼簿，馬上讀偶爾拿到空的：等一下）。"""
    qtbot.waitUntil(lambda: QGuiApplication.clipboard().text() == text, timeout=3000)
    return True


def fill(qtbot, text=None):
    """把剪貼簿換成 `text`（None＝空的）。別的程式正開著時寫不進去：等它讀完再寫（遠端桌面在跟我們要上一份內容時，
    要處理訊息它才讀得完）。"""
    cb = QGuiApplication.clipboard()

    def put():
        md = QMimeData()
        if text is not None:
            md.setText(text)
        cb.setMimeData(md)
        return cb.ownsClipboard() and (cb.text() or None) == text

    qtbot.waitUntil(put, timeout=5000)


@pytest.fixture
def dialogs(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def test_copy_puts_three_formats_and_paste_lines(qtbot, language, tmp_path, dialogs, os_clipboard):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    select(win, 0, "head")
    assert press(qtbot, win, lambda: qtbot.keyClick(table, Qt.Key.Key_C, Qt.KeyboardModifier.ControlModifier))
    assert clip_is(qtbot, "あい")
    md = QGuiApplication.clipboard().mimeData()
    assert md.hasFormat(clipboard.FRAGMENT_MIME)
    assert bytes(md.data(clipboard.LRC_MIME)).decode("utf-8").startswith("[00:01.00]<00:01.00>あ")
    assert "已複製 1 行" in win.statusBar().currentMessage()
    # 選在單位上只複製那個單位；「選取整行」之後複製整行（PV-28）
    select(win, 1, 0)
    assert press(qtbot, win, lambda: qtbot.keyClick(table, Qt.Key.Key_C, Qt.KeyboardModifier.ControlModifier))
    assert clip_is(qtbot, "う")
    win.commands.action("edit.selectLine").trigger()
    assert press(qtbot, win, lambda: qtbot.keyClick(table, Qt.Key.Key_C, Qt.KeyboardModifier.ControlModifier))
    assert clip_is(qtbot, "うえ")
    select(win, 0, "head")
    assert press(qtbot, win, lambda: qtbot.keyClick(table, Qt.Key.Key_C, Qt.KeyboardModifier.ControlModifier))
    select(win, 2, "head")
    qtbot.keyClick(table, Qt.Key.Key_V, Qt.KeyboardModifier.ControlModifier)
    assert texts(win) == ["あい", "うえ", "お", "あい"]
    assert "貼上" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    assert texts(win) == ["あい", "うえ", "お"]


def test_cut_units_and_lines(qtbot, language, tmp_path, dialogs, os_clipboard):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    # 單位：剪下「い」（時間會丟 → 先給你看，照套用）
    select(win, 0, 1)
    assert press(qtbot, win, lambda: qtbot.keyClick(table, Qt.Key.Key_X, Qt.KeyboardModifier.ControlModifier))
    assert texts(win)[0] == "あ"
    assert clip_is(qtbot, "い")
    # 貼到第二行的「う」後面
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_V, Qt.KeyboardModifier.ControlModifier)
    assert texts(win)[1] == "ういえ"
    # 整行：選第二、三行剪下（有時間 → 先給你看）
    select(win, 1, "head")
    qtbot.keyClick(table, Qt.Key.Key_Down, Qt.KeyboardModifier.ShiftModifier)
    n = len(dialogs["seen"])
    assert press(qtbot, win, win.commands.action("edit.cut").trigger)
    assert texts(win) == ["あ"] and len(dialogs["seen"]) == n + 1
    assert clip_is(qtbot, "ういえ\nお")
    # Del：刪掉剩下的那一行（取消時不刪）
    select(win, 0, "head")
    dialogs["answer"] = lambda d: QDialog.DialogCode.Rejected
    qtbot.keyClick(table, Qt.Key.Key_Delete)
    assert texts(win) == ["あ"]


def test_deleting_units_is_called_delete(qtbot, language, tmp_path, dialogs):
    """刪掉選到的單位會丟時間：預覽的標題寫「刪除」，不寫借用的「編輯此行文字」。"""
    win = open_window(qtbot, language, tmp_path)
    dialogs["answer"] = lambda d: QDialog.DialogCode.Rejected
    select(win, 0, 1)
    win.commands.action("edit.delete").trigger()
    assert dialogs["seen"][-1].windowTitle() == "刪除（預覽）"
    assert texts(win)[0] == "あい"


def test_paste_text_from_outside_and_menus(qtbot, language, tmp_path, dialogs, os_clipboard):
    win = open_window(qtbot, language, tmp_path)
    fill(qtbot, "かきく\nけこ")
    select(win, 0, "head")
    win.commands.action("edit.paste").trigger()
    assert texts(win)[:3] == ["あい", "かきく", "けこ"]
    # 沒有時間的行照規則切
    assert len(win.document.session.rows(1, 2)[0][7]) == 3
    # 剪貼簿是空的
    fill(qtbot)
    win.commands.action("edit.paste").trigger()
    assert "沒有可貼上的" in win.statusBar().currentMessage()
    # 右鍵：單位只有複製；行有剪下、複製、貼上；空白處有貼上
    from karastella_studio.context_menus import EMPTY, LINE, UNIT, build

    def ids(items):
        return [a.objectName() for a in build(win, items).actions() if not a.isSeparator() and a.objectName()]

    assert ids(UNIT)[-3:] == ["edit.copy", "edit.copyTimes", "edit.pasteTimes"]
    assert ids(LINE)[-5:] == ["edit.cut", "edit.copy", "edit.paste", "edit.copyTimes", "edit.pasteTimes"]
    assert ids(EMPTY)[0] == "edit.paste"


def test_paste_starts_a_document(qtbot, language, os_clipboard):
    """還沒開檔時直接貼上歌詞文字（studio-ui §1.7）：歌詞表中央的說明寫著，貼了就有行。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    table = win.document.table
    assert table.empty.isVisible() and "Ctrl+V" in table.empty.text()
    fill(qtbot, "かきく\nけこ")
    win.commands.action("edit.paste").trigger()
    assert texts(win) == ["かきく", "けこ"]
    assert table.model_.rowCount() == 2 and not table.empty.isVisible()
    assert win.document.session.dirty
    # 復原到一行都沒有：說明又出現
    win.commands.action("edit.undo").trigger()
    assert texts(win) == [] and table.empty.isVisible()


@needs_output
def test_tap_mode_disables_changes(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    select(win, 0, "head")
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.active
    for cid in clipboard.CHANGES:
        assert not win.commands.action(cid).isEnabled()
    assert win.commands.action("edit.copy").isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    for cid in clipboard.CHANGES:
        assert win.commands.action(cid).isEnabled()


def test_failed_copy_never_deletes_on_cut(qtbot, language, tmp_path, dialogs, monkeypatch):
    """別的程式佔著剪貼簿、寫不進去時：寫明沒有複製成功，剪下也不刪。"""
    win = open_window(qtbot, language, tmp_path)
    monkeypatch.setattr(clipboard.Clipboard, "_put", staticmethod(lambda _clip: False))
    select(win, 0, "head")
    win.commands.action("edit.cut").trigger()
    assert texts(win) == ["あい", "うえ", "お"]
    assert "未能複製" in win.statusBar().currentMessage()
