"""標註（studio-ui §2.2「歌詞 ▸ 標註 ▸」；dialogs §6「管理演唱者」）：演唱者、聲部、強調、結尾標記、資訊行、管理演唱者、選色器。
對話框不真的叫出來（換掉 Marks.run、Marks.pick_color）。文件是合成的句子（不是歌詞）。"""

import re
import shutil
from pathlib import Path

import pytest
from karastella_qt.colorpicker import ColorPicker
from karastella_studio import marks
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel

TEXT = "[00:01.00]<00:01.00>あ<00:01.40>い<00:01.80>\n[00:03.00]<00:03.00>う<00:03.40>え<00:03.80>\n"
SAMPLE = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def open_window(qtbot, language, tmp_path, text=TEXT, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    if text is None:
        shutil.copy(SAMPLE, p)
    else:
        p.write_text(text, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(marks.Marks, "run", staticmethod(fake))
    monkeypatch.setattr(marks.Marks, "pick_color", staticmethod(lambda _p, _c: "#00FF00"))
    return state


def mains(win):
    s = win.document.session
    return [r for r in s.rows(0, s.row_count()) if r[0] == "main"]


def singer_menu(win):
    m = win.menus["menu.lyric.mark.singer"]
    m.aboutToShow.emit()
    return [a for a in m.actions() if not a.isSeparator()]


def add_singers(win, run, names):
    """管理演唱者：一個一個新增。"""
    queue = list(names)

    def answer(d):
        if d.objectName() == "dialog.singers":
            for _ in names:
                d.add()
            return QDialog.DialogCode.Accepted
        if d.objectName() == "dialog.singer":
            d.name.setText(queue.pop(0))
            d.kind.setCurrentIndex(d.kind.findData("person"))
        return QDialog.DialogCode.Accepted

    run["answer"] = answer
    win.commands.action("lyric.mark.singer.manage").trigger()


def test_singers_on_lines_and_the_manager(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    add_singers(win, run, ["A", "B"])
    assert [x[1] for x in s.singers()] == ["A", "B"]
    a, b = (x[0] for x in s.singers())
    rows = mains(win)
    win.editing.on_click(rows[0][1], rows[0][2], "head")
    acts = singer_menu(win)
    assert [x.objectName() for x in acts] == [f"lyric.mark.singer.{a}", f"lyric.mark.singer.{b}", "lyric.mark.singer.none", "lyric.mark.singer.manage"]
    acts[0].trigger()
    assert "標註演唱者" in reg.action("edit.undo").text()
    assert s.mark_state()["singers"][0] == (a, True)
    # 範圍（兩行）：有的有、有的沒有 →「（部分）」
    win.editing.on_click(rows[0][1], rows[0][2], 0)
    qtbot.keyClick(win.document.table, Qt.Key.Key_Down, Qt.KeyboardModifier.ShiftModifier)
    assert s.selection_range() is not None
    assert s.mark_state()["singers"][0] == (a, None)
    assert "（部分）" in singer_menu(win)[0].text()
    # 演唱者「無」
    win.editing.on_click(rows[0][1], rows[0][2], "head")
    reg.action("lyric.mark.singer.none").trigger()
    assert s.mark_state()["singers"][0] == (a, False)
    reg.action("edit.undo").trigger()
    # 刪除：先說明用到幾行；預設按鈕是取消
    seen = {}

    def delete(d):
        if d.objectName() == "dialog.singers":
            d.table.selectRow(0)
            d.change_color()
            assert d.rows()[0][3] == "#00FF00"
            d.table.selectRow(0)
            d.delete()
            return QDialog.DialogCode.Accepted
        if d.objectName() == "dialog.singerDelete":
            seen["text"] = d.findChild(QLabel, "singerDelete.text").text()
            assert d.cancel.isDefault()
        return QDialog.DialogCode.Accepted

    run["answer"] = delete
    reg.action("lyric.mark.singer.manage").trigger()
    assert "1 行" in seen["text"]
    assert [x[1] for x in s.singers()] == ["B"]
    assert s.mark_state()["singers"] == [(b, False)]
    # 刪除、改色各一步復原
    reg.action("edit.undo").trigger()
    reg.action("edit.undo").trigger()
    assert [x[1] for x in s.singers()] == ["A", "B"] and s.singers()[0][3] is None
    assert s.mark_state()["singers"][0] == (a, True)


def test_parts_emphasis_and_line_marks(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    rows = mains(win)
    win.editing.on_click(rows[0][1], rows[0][2], 1)
    reg.action("lyric.mark.part.backing").trigger()
    win.menus["menu.lyric.mark.part"].aboutToShow.emit()
    assert reg.action("lyric.mark.part.backing").isChecked()
    assert not reg.action("lyric.mark.part.none").isChecked()
    # 選在行頭（整行的單位）：聲部不同 → 都不勾
    win.editing.on_click(rows[0][1], rows[0][2], "head")
    win.menus["menu.lyric.mark.part"].aboutToShow.emit()
    assert not any(reg.action(c).isChecked() for c in marks.PARTS)
    reg.action("lyric.mark.emphasis").trigger()
    assert s.mark_state()["emphasis"] is True and reg.action("lyric.mark.emphasis").isChecked()
    reg.action("lyric.mark.ending").trigger()
    reg.action("lyric.mark.info").trigger()
    st = s.mark_state()
    assert st["end"] is True and st["info"] is True
    reg.action("lyric.mark.info").trigger()
    assert s.mark_state()["info"] is False
    assert "資訊行" in reg.action("edit.undo").text()


def test_translation_rows_are_not_marked_and_menus(qtbot, language, tmp_path, run):
    from karastella_studio.context_menus import LINE, MULTI, UNIT

    assert LINE[LINE.index("menu.lyric.reading") + 1] == "menu.lyric.mark"
    assert "menu.lyric.mark" in UNIT and "menu.lyric.reading" in UNIT
    assert MULTI[MULTI.index("menu.lyric.mark") + 1] == "menu.lyric.moveToTrack"
    win = open_window(qtbot, language, tmp_path, text=None)
    s = win.document.session
    t = [r for r in s.rows(0, s.row_count()) if r[0] == "translation"][0]
    win.editing.on_click(t[1], t[2], "head")
    win.commands.action("lyric.mark.emphasis").trigger()
    assert "翻譯、羅馬字軌" in win.statusBar().currentMessage()


def test_color_picker(qtbot):
    d = ColorPicker(None, "#123456")
    qtbot.addWidget(d)
    assert d.value() == "#123456" and d.ok.isEnabled()
    d.hex.setText("red")
    assert d.value() is None and not d.ok.isEnabled()
    d.swatches[0].click()
    assert d.value() == "#E53935"


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_dialog_mnemonics_are_unique(qtbot, language, tmp_path, run, lang):
    win = open_window(qtbot, language, tmp_path, lang=lang)
    m = win.marks
    for d in (marks.SingerDialog(win, m), marks.SingersDialog(win, m), ColorPicker(win, None)):
        qtbot.addWidget(d)
        keys = []
        for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
            g = re.search(r"&([^&\s])", w.text())
            if g:
                keys.append(g.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, d.objectName(), keys)


def test_the_manager_shows_auto_colors_and_where_they_come_from(qtbot, language, tmp_path, run):
    """管理演唱者的顏色欄：沒設顏色的也有色塊，寫出顏色從哪來。"""
    text = "".join(f"[00:{2 * i + 1:02d}.00]<00:{2 * i + 1:02d}.00>あ<00:{2 * i + 1:02d}.50>\n" for i in range(6))
    win = open_window(qtbot, language, tmp_path, text=text)
    s = win.document.session
    ids = {}
    for name, color, kind in (("A", None, "person"), ("B", None, "person"), ("C", "#FF5050", "person"), ("全員", None, "all"), ("D", None, "person")):
        ids[name] = win.marks.apply(lambda x, a=(name, color, kind): x.add_singer(a[0], color=a[1], kind=a[2]), returns_id=True)
    for r, name in zip(mains(win), ["A", "B", "A", "C", "全員", "B"]):
        win.editing.on_click(r[1], r[2], "head")
        win.marks.apply(lambda x, i=ids[name]: x.toggle_singer(i))
    seen = {}

    def look(d):
        if d.objectName() == "dialog.singers":
            for row in range(d.table.rowCount()):
                item = d.table.item(row, 2)
                seen[d.table.item(row, 0).text()] = (item.text(), item.data(Qt.ItemDataRole.UserRole + 1), item.icon().isNull())
        return QDialog.DialogCode.Accepted

    run["answer"] = look
    win.commands.action("lyric.mark.singer.manage").trigger()
    # A、B 各兩句，A 先出場 → A 是第一位（已唱色）、B 用色盤第 1 色；C 自己設的寫色碼；全員用合唱色；D 未演唱、沒有色塊
    assert seen["A"] == ("自動・已唱色", "first", False)
    assert seen["B"] == ("自動（第 1 色）", "palette", False)
    assert seen["C"][1:] == ("own", False) and seen["C"][0].lower() == "#ff5050"
    assert seen["全員"] == ("自動・合唱色", "chorus", False)
    assert seen["D"] == ("自動（未演唱）", "unused", True)
    # 桌面歌詞設定的「名字 → 顏色」
    win.preview._singers = {**(getattr(win.preview, "_singers", None) or {}), "singer_colors": {"b": "#123456"}}
    win.commands.action("lyric.mark.singer.manage").trigger()
    assert seen["B"] == ("桌面歌詞設定", "table", False)


def test_the_order_can_be_fixed_and_moved(qtbot, language, tmp_path, run):
    """管理演唱者：上移、下移改順序；勾選＝第一位與自動的顏色照這張表的順序（singer-display V-3），一步復原。"""
    win = open_window(qtbot, language, tmp_path)
    s, m = win.document.session, win.marks
    ids = [m.apply(lambda s, n=n: s.add_singer(n), returns_id=True) for n in ("甲", "乙")]
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    for r in rows[:2]:
        win.editing.on_click(r[1], r[2], "head")
        m.apply(lambda s: s.toggle_singer(ids[1]))
    d = marks.SingersDialog(win, m)
    qtbot.addWidget(d)
    names = lambda: [d.table.item(r, 0).text() for r in range(d.table.rowCount())]  # noqa: E731
    assert names() == ["甲", "乙"] and not d.by_list.isChecked()
    assert not d.up_button.isEnabled() and not d.down_button.isEnabled(), "還沒選"
    d.table.selectRow(0)
    assert d.up_button.isEnabled() and d.down_button.isEnabled()
    # 移動：先排成現在的名次（唱兩句的乙在前），再把甲往前；勾選跟著打開
    d.move_row(True)
    assert names() == ["甲", "乙"] and d.by_list.isChecked() and s.singers_by_list
    assert d.current()[1] == "甲" and not d.up_button.isEnabled() and d.down_button.isEnabled()
    assert "變更演唱者的順序" in win.commands.action("edit.undo").text()
    # 不照這個順序：回到照句數
    d.by_list.click()
    assert not s.singers_by_list
    win.commands.action("edit.undo").trigger()
    win.commands.action("edit.undo").trigger()
    assert not s.singers_by_list
