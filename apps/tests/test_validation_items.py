"""驗證面板的辨識建議與提醒（studio-ui §1.9、§3.2；S14）：開檔時辨識的建議（同時歌詞、認不出的行）列在驗證面板，
快速修正 ▸ 移到軌／依慣例辨識（定位到那一行）；「略過這一項」只用在建議、是一個復原步驟；「此類提醒不再顯示」只用在提醒類、
寫 `[reminders]`，「工具 ▸ 重設所有提醒」改回。樣本是合成的（tests/fixtures/recognize）。"""

import shutil
from pathlib import Path

from karastella_qt.settings import Settings
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt

ROOT = Path(__file__).resolve().parents[2]
SUGGEST = ROOT / "tests" / "fixtures" / "recognize" / "a2" / "004-word-timed-translation.lrc"
UNCLASSIFIED = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "006-few-english.lrc"
STALL = "[00:01.00]<00:01.00>あ <00:02.00>い　<00:03.00>う。<00:04.00>\n"


def open_window(qtbot, language, path, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.validation.refresh()
    return win


def pick(win, source=None, code=None, severity=None):
    tree = win.validation.tree
    for i in range(tree.topLevelItemCount()):
        e = tree.topLevelItem(i).data(0, Qt.ItemDataRole.UserRole)
        if e is not None and (source is None or e.source == source) and (code is None or e.code == code) and (severity is None or e.severity == severity):
            tree.setCurrentItem(tree.topLevelItem(i))
            return e
    return None


def names(menu):
    return [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in menu.actions()]


def test_suggestion_listed_with_move_and_skip(qtbot, language, tmp_path):
    src = tmp_path / SUGGEST.name
    shutil.copy(SUGGEST, src)
    win = open_window(qtbot, language, src)
    v = win.validation
    e = pick(win, source="recognize", code="recognize.suggest_simultaneous")
    assert e is not None and e.severity == "info"
    menu = v.build_context_menu()
    quick = next(a.menu() for a in menu.actions() if a.menu() is not None and a.menu().objectName() == "validation.quickFix")
    assert any(a.menu() is not None and a.menu() is win.menus["menu.lyric.moveToTrack"] for a in quick.actions())
    assert "tools.validate.skip" in names(menu) and "tools.validate.dontShow" not in names(menu)
    assert win.commands.action("tools.validate.skip").isEnabled()
    before = sum(1 for x in v.entries if x.source == "recognize")
    listed = lambda: sum(1 for x in v.entries if x.source == "recognize")  # noqa: E731
    win.commands.action("tools.validate.skip").trigger()
    assert listed() == before - 1
    # 略過是一個復原步驟：復原後建議回來、重做又不見（清單過一下才重跑）
    assert "略過辨識的建議" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    qtbot.waitUntil(lambda: listed() == before)
    win.commands.action("edit.redo").trigger()
    qtbot.waitUntil(lambda: listed() == before - 1)


def test_unclassified_offers_convention_recognition(qtbot, language, tmp_path, monkeypatch):
    src = tmp_path / UNCLASSIFIED.name
    shutil.copy(UNCLASSIFIED, src)
    win = open_window(qtbot, language, src)
    e = pick(win, source="recognize", code="recognize.unclassified")
    assert e is not None
    menu = win.validation.build_context_menu()
    quick = next(a.menu() for a in menu.actions() if a.menu() is not None and a.menu().objectName() == "validation.quickFix")
    act = next(a for a in quick.actions() if a.objectName() == "validation.recognizeHere")
    assert act.text() == win.commands.action("tools.conventions.recognize").text()
    # 開依慣例辨識的預覽、選到講這一行的那一列
    seen = []

    def run(dlg):
        it = dlg.tree.currentItem()
        e = it.data(0, Qt.ItemDataRole.UserRole)
        seen.append(e.get("choice_line") or (e.get("jump") or (None, None))[1])
        return 0

    monkeypatch.setattr(type(win.recognition), "run", staticmethod(run))
    line = e.place["line_id"]
    act.trigger()
    assert seen == [line]


def test_dont_show_reminder_kind(qtbot, language, tmp_path):
    settings = Settings(tmp_path / "config")
    lrc = tmp_path / "song.lrc"
    lrc.write_text(STALL, encoding="utf-8")
    win = open_window(qtbot, language, lrc, settings)
    v = win.validation
    assert pick(win, severity="reminder", code="stall.untagged") is not None
    assert not win.commands.action("tools.validate.skip").isEnabled()
    assert "tools.validate.dontShow" in names(v.build_context_menu())
    win.commands.action("tools.validate.dontShow").trigger()
    assert settings.load().get("reminders.stall_autofill") == "never"
    assert not any(x.code == "stall.untagged" for x in v.entries)
    win.commands.action("tools.resetReminders").trigger()
    assert settings.load().get("reminders.stall_autofill") is None
    assert any(x.code == "stall.untagged" for x in v.entries)


READING_LATE = "[00:01.00]漢<00:01.40>字<00:01.80>です<00:02.20>\n@Ruby1=漢,か[00:05.00]ん\n"


def test_reading_time_outside_the_unit_has_a_quick_fix(qtbot, language, tmp_path, monkeypatch):
    """讀音的時間落在這個字的範圍外：快速修正「清除此字讀音的時間」先開影響預覽，只清那一個字的讀音。
    樣本是合成的句子。"""
    from karastella_studio import readings, segmenting
    from PySide6.QtWidgets import QDialog

    seen = []

    def fake(d):
        seen.append(d)
        return QDialog.DialogCode.Accepted

    # 對話框不真的叫出來（影響預覽經 Segmenting.run）
    monkeypatch.setattr(readings.Readings, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    src = tmp_path / "late.lrc"
    src.write_text(READING_LATE, encoding="utf-8")
    win = open_window(qtbot, language, src)
    v = win.validation
    e = pick(win, code="reading.after_next_tag")
    assert e is not None, [x.code for x in v.entries]
    menu = v.build_context_menu()
    quick = next(a.menu() for a in menu.actions() if a.menu() is not None and a.menu().objectName() == "validation.quickFix")
    act = next(a for a in quick.actions() if a.objectName() == "validation.clearUnitReadingTimes")
    act.trigger()
    assert len(seen) == 1, "先開影響預覽"
    assert "清除了 1 個讀音的時間" in win.statusBar().currentMessage()
    v.refresh()
    assert not any(x.code in ("reading.after_next_tag", "reading.time_before_base") for x in v.entries)
    # 讀音的字留著、單位的時間不動
    s = win.document.session
    assert s.kana_stations(*s.rows(0, 1)[0][1:3])[0]
