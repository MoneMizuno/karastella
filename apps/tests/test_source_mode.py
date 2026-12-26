"""原始碼模式（spec/source-mode.md；PV-140）。預覽不真的叫出來：把 `SourceMode.ask` 換掉。
文件是合成的（自己造的假名，不是歌詞）。"""

import pytest
from karastella_studio.app import build_main_window

SONG = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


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


@pytest.fixture
def answers(monkeypatch):
    from karastella_studio import source_mode

    state = {"answer": "apply", "seen": []}

    def fake(self, text, can_apply):
        state["seen"].append((text, can_apply))
        return state["answer"]

    monkeypatch.setattr(source_mode.SourceMode, "ask", fake)
    return state


def times(win):
    s = win.document.session
    return [[u[2] for u in r[7]] for r in s.rows(0, s.row_count())]


def test_enter_edit_apply_and_undo(qtbot, language, tmp_path, answers):
    win = open_window(qtbot, language, tmp_path)
    sm, reg = win.source_mode, win.commands
    action = reg.action("view.sourceMode")
    assert [k.toString() for k in action.shortcuts()] == ["Ctrl+/"]
    action.trigger()
    assert sm.active and action.isChecked()
    assert win.document.stack.currentWidget() is sm.page
    # 沒改過的檔照原樣
    assert sm.edit.toPlainText() == SONG
    # 其他會改文件的指令停用，檢視照常
    assert not reg.action("lyric.seg.merge").isEnabled() and not reg.action("tag.clear").isEnabled()
    assert reg.action("view.whitespace").isEnabled()
    # 右邊的面板與時間軸也不能改（改了會被原始碼蓋掉）
    panels = [win.properties, win.reading_panel, win.translation_panel, win.textpanel]
    assert not any(p.dock.widget().isEnabled() for p in panels) and win.timeline.tapping_active()
    # 改一個時間，切回：預覽、套用
    sm.edit.setPlainText(SONG.replace("<00:01.50>い", "<00:01.60>い"))
    action.trigger()
    assert not sm.active and not action.isChecked()
    assert win.document.stack.currentWidget() is win.document.table
    assert "改了 1 行" in answers["seen"][-1][0]
    assert times(win)[0][1] == 1600
    assert reg.action("lyric.seg.merge").isEnabled() and reg.action("edit.undo").isEnabled()
    assert all(p.dock.widget().isEnabled() for p in panels) and not win.timeline.tapping_active()
    reg.action("edit.undo").trigger()
    assert times(win)[0][1] == 1500


def test_menus_filled_on_opening_stay_locked(qtbot, language, tmp_path, answers):
    """打開時才決定能不能按的項目（演唱者名單、這首的間奏門檻）：原始碼模式中一樣不能用，離開後恢復。"""
    win = open_window(qtbot, language, tmp_path)
    lrc = tmp_path / "singers.lrc"
    lrc.write_text("[00:01.00]男：<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]女：<00:03.00>う<00:03.50>え<00:04.00>\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    row = win.document.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], "head")

    def enabled():
        for m in ("menu.lyric.mark", "menu.lyric.mark.singer", "menu.lyric.mark.interludeGap"):
            win.menus[m].aboutToShow.emit()
        singers = [a.isEnabled() for a in win.menus["menu.lyric.mark.singer"].actions() if a.text() in ("男", "女")]
        assert len(singers) == 2
        return singers, win.commands.action("lyric.mark.interludeGap.5").isEnabled()

    assert enabled() == ([True, True], True)
    win.commands.action("view.sourceMode").trigger()
    assert enabled() == ([False, False], False)
    win.commands.action("view.sourceMode").trigger()
    assert enabled() == ([True, True], True)


def test_the_timeline_and_quick_fixes_stay_locked_too(qtbot, language, tmp_path, answers):
    """不經過選單指令的地方：時間軸拖曳方塊、驗證面板右鍵的「清除此字讀音的時間」，原始碼模式中一樣不能改文件。"""
    from PySide6.QtCore import QPoint, Qt
    from PySide6.QtTest import QTest

    win = open_window(qtbot, language, tmp_path)
    s, view = win.document.session, win.timeline.view
    qtbot.waitUntil(lambda: view.isVisible() and view.width() > 300, timeout=5_000)

    def drag_first_edge():
        """按住第一個方塊的左緣往右拖 40 點。"""
        for area_y in range(int(view.metrics()["ruler"]) + 1, view.height()):
            for x in range(int(view.metrics()["label"]), view.width() - 60):
                area, data = view.hit(QPoint(x, area_y).toPointF())
                if area == "lane" and data is not None and data[1] == "left":
                    p = QPoint(x, area_y)
                    QTest.mousePress(view, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, p)
                    QTest.mouseMove(view, p + QPoint(20, 0))
                    QTest.mouseMove(view, p + QPoint(40, 0))
                    QTest.mouseRelease(view, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, p + QPoint(40, 0))
                    return True
        return False

    win.commands.action("view.sourceMode").trigger()
    rev = s.revision
    assert drag_first_edge()
    assert s.revision == rev
    win.commands.action("view.sourceMode").trigger()
    assert not win.source_mode.active
    assert drag_first_edge()
    assert s.revision > rev, "切回歌詞表之後照常可以拖"


def test_clearing_reading_times_from_the_validation_menu_is_off_in_source_mode(qtbot, language, tmp_path, answers):
    from PySide6.QtCore import Qt

    win = open_window(qtbot, language, tmp_path)
    lrc = tmp_path / "ruby.lrc"
    # 第一個字的第二段讀音比下一個字還晚
    lrc.write_text("[00:01.00]漢<00:01.40>字<00:01.80>です<00:02.20>\n@Ruby1=漢,か[00:05.00]ん\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    v = win.validation

    def quick():
        v.refresh()
        items = [v.tree.topLevelItem(i) for i in range(v.tree.topLevelItemCount())]
        v.tree.setCurrentItem(next(x for x in items if x.data(0, Qt.ItemDataRole.UserRole).code == "reading.after_next_tag"))
        menu = v.build_context_menu()
        acts = [a for m in menu.findChildren(type(menu)) for a in m.actions() if a.objectName() == "validation.clearUnitReadingTimes"]
        assert len(acts) == 1
        return acts[0].isEnabled()

    assert quick()
    win.commands.action("view.sourceMode").trigger()
    assert not quick()
    win.commands.action("view.sourceMode").trigger()
    assert quick()


def test_a_file_that_finishes_loading_after_switching_leaves_source_mode(qtbot, language, tmp_path, answers):
    """開檔還在背景讀的時候切進原始碼模式：讀好之後回到歌詞表、顯示新的文件，不會拿上一份的原始碼套進來。"""
    win = open_window(qtbot, language, tmp_path)
    other = tmp_path / "other.lrc"
    other.write_text("[00:05.00]<00:05.00>さ<00:05.50>し<00:06.00>\n", encoding="utf-8")
    win.document.open_path(other)
    assert win.document.busy
    win.commands.action("view.sourceMode").trigger()
    assert win.source_mode.active
    win.source_mode.edit.setPlainText("[00:09.00]べつ\n")
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert not win.source_mode.active and not win.commands.action("view.sourceMode").isChecked()
    assert win.document.stack.currentWidget() is win.document.table
    s = win.document.session
    assert [u[1] for u in s.rows(0, 1)[0][7]] == ["さ", "し"] and not s.dirty
    win.editing.on_click(*s.rows(0, 1)[0][1:3], "head")
    assert win.commands.action("lyric.insertLine.below").isEnabled(), "停用的指令恢復了"


def test_commands_stay_locked_and_come_back_as_the_modules_left_them(qtbot, language, tmp_path, answers):
    """原始碼模式中點時間軸、換讀音的顯示方式、驗證重跑：各模組會重算自己的指令能不能按。這段期間停用的一個都不打開，
    離開之後和進去之前完全一樣（該能按的能按、本來就不能按的照樣不能按）。"""
    from karastella_studio import source_mode as sm_

    win = open_window(qtbot, language, tmp_path)
    sm, reg, s = win.source_mode, win.commands, win.document.session
    row = s.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], "head")

    def states():
        return {i: reg.action(i).isEnabled() for i in reg.ids()}

    before = states()
    off = [i for i in before if not (i.startswith(sm_.ALLOWED_PREFIXES) or i in sm_.ALLOWED or i in sm_.READ_BACK)]
    assert any(before[i] for i in off) and not all(before[i] for i in off)
    reg.action("view.sourceMode").trigger()
    steps = [lambda: win.editing.on_click(row[1], row[2], "head"), win.validation.refresh, win.interlude.update_checks]
    steps += [reg.action(f"view.reading.{x}").trigger for x in ("twoLine", "none", {"dual_line": "twoLine"}.get(s.reading_display, s.reading_display))]
    for step in steps:
        step()
        assert not [i for i in off if reg.action(i).isEnabled()]
    reg.action("view.sourceMode").trigger()
    assert not sm.active
    after = states()
    assert {i: (before[i], after[i]) for i in before if before[i] != after[i]} == {}
    # 期間選了兩段又回到一段（多段選取也會停用一批指令）：離開後照樣和進去之前一樣
    reg.action("view.sourceMode").trigger()
    row2 = s.rows(1, 2)[0]
    win.multisel.add_segment(row2[1], row2[2], "head")
    assert win.multisel.count() == 2
    win.editing.on_click(row[1], row[2], "head")
    reg.action("view.sourceMode").trigger()
    after = states()
    assert {i: (before[i], after[i]) for i in before if before[i] != after[i]} == {}
    # 期間模組說不能按的，離開後就不能按
    reg.action("view.sourceMode").trigger()
    reg.action("tag.fixOrder").setEnabled(False)
    reg.action("view.sourceMode").trigger()
    assert not reg.action("tag.fixOrder").isEnabled()


def test_unchanged_discard_and_keep_editing(qtbot, language, tmp_path, answers):
    win = open_window(qtbot, language, tmp_path)
    sm, action = win.source_mode, win.commands.action("view.sourceMode")
    # 沒改：直接切回、不問
    action.trigger()
    action.trigger()
    assert not sm.active and answers["seen"] == []
    # 繼續編輯：留在原始碼
    action.trigger()
    sm.edit.setPlainText(SONG.replace("<00:03.50>え", "<00:03.70>え"))
    answers["answer"] = "edit"
    action.trigger()
    assert sm.active and action.isChecked()
    # 放棄修改：回到歌詞表，文件不動
    answers["answer"] = "discard"
    action.trigger()
    assert not sm.active
    assert times(win)[1][1] == 3500


def test_tapping_blocks_entering_and_saving_reads_back_first(qtbot, language, tmp_path, answers, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    sm, reg = win.source_mode, win.commands
    action = reg.action("view.sourceMode")
    # 打點模式中不能進（打點要有音檔；這裡直接當成在打點中）
    with monkeypatch.context() as m:
        m.setattr(type(win.tapping), "active", property(lambda self: True))
        action.trigger()
        assert not sm.active and not action.isChecked()
        assert "打點模式" in win.statusBar().currentMessage()
    # 原始碼模式中要關檔：先讀回（選繼續編輯＝不關）
    action.trigger()
    sm.edit.setPlainText(SONG.replace("<00:01.50>い", "<00:01.70>い"))
    answers["answer"] = "edit"
    assert win.document.confirm_unsaved() is False
    assert sm.active
    # 選套用：讀回之後才問存不存
    answers["answer"] = "apply"
    assert sm.leave_for_other() is True
    assert not sm.active and times(win)[0][1] == 1700


def test_saving_and_exporting_stay_available_and_read_back_first(qtbot, language, tmp_path, answers, monkeypatch):
    """原始碼模式中存檔、另存、匯出照常：先讀回（套用或放棄），再做那件事；選「繼續編輯」就不做。"""
    from karastella_studio import export

    win = open_window(qtbot, language, tmp_path)
    sm, reg = win.source_mode, win.commands
    done = []
    monkeypatch.setattr(type(win.document), "_refuse_read_only", lambda self: done.append("save") or True)

    class Dialog:
        def __init__(self, *a):
            done.append("export")

        def exec(self):
            return 0

    monkeypatch.setattr(export, "ExportDialog", Dialog)
    for cid, what in (("file.save", "save"), ("file.saveAs", "save"), ("file.export", "export"), ("file.quickExport", "export")):
        reg.action("view.sourceMode").trigger()
        assert sm.active
        assert reg.action(cid).isEnabled(), cid
        assert not reg.action("tag.distribute").isEnabled(), "其他會改文件的照樣停用"
        text = sm.edit.toPlainText()
        sm.edit.setPlainText(text + "[00:09.00]さいご\n")
        # 繼續編輯：不做
        answers["answer"] = "edit"
        reg.action(cid).trigger()
        assert sm.active and done == [], cid
        # 放棄修改：回到歌詞表，再做那件事
        answers["answer"] = "discard"
        reg.action(cid).trigger()
        assert not sm.active and done == [what], cid
        done.clear()


def test_live_check_marks_lines_that_cannot_be_read(qtbot, language, tmp_path, answers):
    win = open_window(qtbot, language, tmp_path)
    sm = win.source_mode
    win.commands.action("view.sourceMode").trigger()
    sm.check()
    assert "錯誤" not in sm.bar.text()
    # 第 3 行：時間標籤壞掉（讀取器當成文字，報「看起來像標籤」的提示）
    sm.edit.setPlainText(SONG + "[00:99.xx]<00:05.00>お\n")
    sm.check()
    assert sm.problem_rows == [3], sm.bar.text()
    assert "無法解析之處" in sm.bar.text() and "提示 1" in sm.bar.text()
    assert len(sm.edit.extraSelections()) == 1
