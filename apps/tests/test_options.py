"""工具 ▸ 選項…（design/dialogs §9.2；settings §8）與「工具 ▸ 重設所有提醒」：14 頁、只寫動過的欄位、
「照格式」是拿掉鍵、認不得的值沒動就不寫、外觀馬上套用、壞檔唯讀並可改名保留、寫入失敗就地寫明不關閉、校正值刪除。"""

import pytest
from karastella_qt.settings import Saved, Settings
from karastella_studio import options
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

PAGES = [
    "general",
    "appearance",
    "output",
    "editor",
    "tap",
    "timing",
    "reminders",
    "audio",
    "conventions",
    "metadata",
    "discovery",
    "plugins",
    "privacy",
    "lyrics",
]


def window(qtbot, language, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": None, "seen": {}}

    def fake(d):
        return state["answer"](d) if state["answer"] else QDialog.DialogCode.Rejected

    monkeypatch.setattr(options.Options, "run", staticmethod(fake))
    return state


def test_pages_and_only_changed_fields_are_written(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    assert settings.save({"output.subtitle_layout": "same", "general.startup_workspace": "gone"}).ok
    win = window(qtbot, language, settings)
    seen = {}

    def edit(d):
        seen["pages"] = list(d.page_keys)
        seen["count"] = d.list.count()
        # 沒寫的鍵顯示預設值
        assert d.current("general.autosave_minutes") == 2
        assert d.current("output.format") == "a2"
        # 認不得的值：顯示第一個選項，沒動就不寫
        assert d.current("general.startup_workspace") == "tap"
        assert d.changes() == {}
        d.widgets["general.autosave_minutes"].setValue(5)
        d.widgets["output.newline"].setCurrentIndex(d.widgets["output.newline"].findData("crlf"))
        # 「照格式」＝拿掉鍵
        box = d.widgets["output.subtitle_layout"]
        assert box.currentData() == "same"
        box.setCurrentIndex(box.findData(options.NONE))
        # 改了又改回去：不寫
        d.widgets["editor.show_whitespace"].setChecked(False)
        d.widgets["editor.show_whitespace"].setChecked(True)
        seen["changes"] = d.changes()
        d._ok()
        seen["accepted"] = d.result() == QDialog.DialogCode.Accepted
        return d.result()

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["pages"] == PAGES and seen["count"] == 14
    assert seen["changes"] == {"general.autosave_minutes": 5, "output.newline": "crlf", "output.subtitle_layout": None}
    assert seen["accepted"]
    loaded = settings.load()
    assert loaded.get("general.autosave_minutes") == 5
    assert loaded.get("output.newline") == "crlf"
    assert loaded.get("output.subtitle_layout") is None
    assert loaded.get("general.startup_workspace") == "gone"
    assert loaded.get("editor.show_whitespace") is None


def test_appearance_applies_at_once(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)

    def edit(d):
        d.show_page("appearance")
        box = d.widgets["general.appearance"]
        box.setCurrentIndex(box.findData("dark"))
        d.show_page("editor")
        dens = d.widgets["editor.table_density"]
        dens.setCurrentIndex(dens.findData("compact"))
        assert d.apply()
        assert "已套用" in d.message.text()
        # 套用之後再按確定：沒有新的改動
        assert d.changes() == {}
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert win.viewprefs.appearance == "dark"
    from karastella_studio import lyrics_table

    assert lyrics_table.ROW_EXTRA == lyrics_table.DENSITIES["compact"][3]
    win.document.table.set_density("standard")
    assert win.commands.action("view.appearance.dark").isChecked()
    assert settings.load().get("general.appearance") == "dark"


def test_write_failure_keeps_dialog_open(qtbot, language, tmp_path, run, monkeypatch):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    seen = {}

    def edit(d):
        monkeypatch.setattr(settings, "save", lambda changes: Saved(False, "settings.not_writable"))
        d.widgets["general.autosave_minutes"].setValue(9)
        d._ok()
        seen["result"] = d.result()
        seen["message"] = d.message.text()
        return QDialog.DialogCode.Rejected

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["result"] != QDialog.DialogCode.Accepted
    assert "settings.not_writable" in seen["message"]


def test_corrupt_settings_are_read_only(qtbot, language, tmp_path, run):
    folder = tmp_path / "config"
    settings = Settings(folder)
    (folder / "karastella.toml").write_text("[general\nbroken = ", encoding="utf-8")
    win = window(qtbot, language, settings)
    seen = {}

    def look(d):
        seen["ro"] = not d.widgets["general.autosave_minutes"].isEnabled() and not d.ok.isEnabled()
        seen["reset"] = not d.reset_corrupt.isHidden()
        seen["message"] = d.message.text()
        d.reset_corrupt.click()
        return d.result()

    run["answer"] = look
    win.commands.action("tools.options").trigger()
    assert seen["ro"] and seen["reset"] and "已毀損" in seen["message"]
    assert settings.load().writable
    assert any(p.name.startswith("karastella.toml") and p.name != "karastella.toml" for p in folder.iterdir())


def test_without_settings_folder(qtbot, language, run):
    win = window(qtbot, language, None)
    seen = {}

    def look(d):
        seen["ok"] = d.ok.isEnabled()
        seen["message"] = d.message.text()
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    win.commands.action("tools.options").trigger()
    assert not seen["ok"] and "不會儲存" in seen["message"]


def test_calibration_delete_and_reset_reminders(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    entries = [
        {"device": "dev-a", "offset_ms": -40.0, "jitter_ms": 3.0, "keyboard": "", "date": "2000-01-01"},
        {"device": "dev-b", "offset_ms": -12.5, "jitter_ms": 2.0, "keyboard": "", "date": "2000-01-02"},
    ]
    assert settings.save({"audio.calibration": entries, "reminders.stall_autofill": "never"}).ok
    win = window(qtbot, language, settings)
    seen = {}

    def edit(d):
        d.show_page("audio")
        assert d.calib.topLevelItemCount() == 2
        assert d.calib.topLevelItem(1).text(1) == "-12.5 ms"
        names = [a.objectName() for a in d.calibration_menu().actions() if a.objectName()]
        seen["menu"] = names
        d.calib.setCurrentItem(d.calib.topLevelItem(0))
        d.delete_calibration()
        # 提醒頁：目前是「不再顯示」
        box = d.widgets["reminders.stall_autofill"]
        seen["reminder"] = box.currentData()
        d._ok()
        return d.result()

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["menu"] == ["options.menu.calibrate", "options.menu.calibration.delete"]
    assert seen["reminder"] == "never"
    assert [e["device"] for e in settings.load().get("audio.calibration")] == ["dev-b"]
    # 工具 ▸ 重設所有提醒
    win.commands.action("tools.resetReminders").trigger()
    assert settings.load().get("reminders.stall_autofill") is None
    assert "1 個提醒" in win.statusBar().currentMessage()
    win.commands.action("tools.resetReminders").trigger()
    assert "沒有需要重設" in win.statusBar().currentMessage()


def test_segment_rules_and_page_entry_points(qtbot, language, tmp_path, run):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    seen = []

    def edit(d):
        seen.append(d.page_keys[d.list.currentRow()])
        if seen[-1] == "editor":
            assert d.current("editor.segment_rules") == options.SEGMENT_RULE_DEFAULTS
            d.widgets["editor.segment_rules"].boxes["hangul_word"].setChecked(True)
            d._ok()
        elif seen[-1] == "metadata":
            d.findChild(type(d.ok), "options.goto.conventions").click()
            seen.append(d.page_keys[d.list.currentRow()])
        return d.result()

    run["answer"] = edit
    # 歌詞 ▸ 切分 ▸ 切分規則設定…、時間標籤 ▸ 停留字元補完 ▸ 補完設定…
    win.commands.action("lyric.seg.rules").trigger()
    win.commands.action("tag.fill.settings").trigger()
    win.options.open("metadata")
    assert seen == ["editor", "timing", "metadata", "conventions"]
    rules = settings.load().get("editor.segment_rules")
    assert rules == {**options.SEGMENT_RULE_DEFAULTS, "hangul_word": True}
    # 切分照新的規則（segmenting 每次切分前讀設定）
    assert win.segmenting.rules()[0]["hangul_word"] is True


LYRICS = "[00:01.00]あいう\n[00:03.00]えお\n"


def test_project_scope(qtbot, language, tmp_path, run):
    import json

    from karastella_studio import tidy

    from karastella_qt.workdir import Workdir

    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    # 專案只存在工作目錄裡（沒設時「無法儲存」）
    win.workdir = Workdir(tmp_path, "ok")
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    assert not s.dirty
    seen = {}

    def edit(d):
        # 能覆寫的欄位才有範圍按鈕
        assert "options.scope.output.newline" in [b.objectName() for b in d.scope_buttons.values()]
        assert "general.autosave_minutes" not in d.scope_buttons
        assert "timing.stall_include_sokuon" not in d.scope_buttons
        assert d.scope_buttons["output.newline"].isEnabled()
        d.set_scope("timing.stall_autofill_offset_ms", "project")
        assert d.scope_buttons["timing.stall_autofill_offset_ms"].text() == "本專案"
        d.widgets["timing.stall_autofill_offset_ms"].setValue(60)
        d.set_scope("editor.segment_rules", "project")
        d.widgets["editor.segment_rules"].boxes["hangul_word"].setChecked(True)
        d.widgets["general.autosave_minutes"].setValue(4)
        seen["global"] = d.changes()
        seen["project"] = d.project_changes()
        d._ok()
        return d.result()

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["global"] == {"general.autosave_minutes": 4}
    assert seen["project"] == {"timing.stall_autofill_offset_ms": 60, "editor.segment_rules": {**options.SEGMENT_RULE_DEFAULTS, "hangul_word": True}}
    # 全域只寫了全域的；本專案的寫進文件（一個復原步驟、未存變更）
    loaded = settings.load()
    assert loaded.get("general.autosave_minutes") == 4
    assert loaded.get("timing.stall_autofill_offset_ms") is None and loaded.get("editor.segment_rules") is None
    assert json.loads(s.project_values())["timing.stall_autofill_offset_ms"] == 60
    assert s.dirty
    assert "只用在本專案的設定" in win.commands.action("edit.undo").text()
    assert tidy.stall_options(settings, s)["offset_ms"] == 60
    assert tidy.stall_options(settings, None)["offset_ms"] == 75
    assert win.segmenting.rules()[0]["hangul_word"] is True
    # 復原、重做
    win.commands.action("edit.undo").trigger()
    assert json.loads(s.project_values()) == {}
    win.commands.action("edit.redo").trigger()

    # 再打開：顯示本專案的值；改回全域就拿掉覆寫
    def back(d):
        assert d.scope_buttons["timing.stall_autofill_offset_ms"].text() == "本專案"
        assert d.current("timing.stall_autofill_offset_ms") == 60
        assert "2 項僅用於本專案" in d.message.text()
        d.set_scope("timing.stall_autofill_offset_ms", "global")
        assert d.current("timing.stall_autofill_offset_ms") == 75
        seen["back"] = (d.changes(), d.project_changes())
        d._ok()
        return d.result()

    run["answer"] = back
    win.commands.action("tools.options").trigger()
    assert seen["back"] == ({}, {"timing.stall_autofill_offset_ms": None})
    assert list(json.loads(s.project_values())) == ["editor.segment_rules"]
    # 存成專案、再開：覆寫跟著專案
    target = tmp_path / "song.ktnproj"
    assert win.document._save_to(target)
    win2 = window(qtbot, language, settings)
    win2.workdir = Workdir(tmp_path, "ok")
    win2.document.open_path(target)
    qtbot.waitUntil(lambda: not win2.document.busy, timeout=10_000)
    assert win2.segmenting.rules()[0]["hangul_word"] is True


def test_scope_needs_an_editable_document(qtbot, language, tmp_path, run):
    win = window(qtbot, language, Settings(tmp_path / "config"))
    seen = {}

    def look(d):
        seen["enabled"] = d.scope_buttons["output.format"].isEnabled()
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    win.commands.action("tools.options").trigger()
    # 新開的空白文件也能有專案覆寫；沒有文件時不行
    if win.document.session is None:
        assert not seen["enabled"]
    else:
        assert seen["enabled"]


def test_options_preview_fields(qtbot, language, tmp_path, run, cross_app_messages):
    """選項「外觀」頁的預覽欄位：讀得到開放表裡的值；改了馬上套用。"""
    from PySide6.QtCore import Qt

    settings = Settings(tmp_path / "config")
    assert settings.save({"preview.position": "top"}).ok
    win = window(qtbot, language, settings)

    def edit(d):
        d.show_page("appearance")
        assert d.widgets["preview.position"].currentData() == "top"
        assert d.widgets["preview.font_scale"].value() == 100
        box = d.widgets["preview.look"]
        box.setCurrentIndex(box.findData("compact"))
        assert d.apply()
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert win.preview.look == "compact"
    assert win.dockWidgetArea(win.preview.dock) in (Qt.DockWidgetArea.TopDockWidgetArea, Qt.DockWidgetArea.RightDockWidgetArea)


def test_reset_this_page_and_all(qtbot, language, tmp_path, run):
    """左下角「還原這一頁的預設值」「全部還原…」——都回到出廠預設值、
    先問、只改在畫面上，按確定或套用才存（拿掉那些鍵）；別頁、只用在本專案的不動。「輸出」頁頁首說明這一頁是慣用輸出設定。"""
    from PySide6.QtWidgets import QLabel

    settings = Settings(tmp_path / "config")
    assert settings.save({"output.newline": "crlf", "output.dual_fold": True, "general.autosave_minutes": 5}).ok
    win = window(qtbot, language, settings)
    seen = {}

    def edit(d):
        assert "&" not in d.reset_page_button.text() and "&" not in d.reset_all_button.text()
        d.show_page("output")
        page = d.stack.currentWidget()
        assert any("慣用輸出設定" in lab.text() for lab in page.findChildren(QLabel))
        # 取消：什麼都不動
        d._ask = lambda box: False
        d.reset_page()
        assert d.current("output.newline") == "crlf" and d.changes() == {}
        asked = []
        d._ask = lambda box: asked.append(box.text()) or True
        d.reset_page()
        assert "「輸出」頁的 2 個項目" in asked[0]
        assert d.current("output.newline") == "lf" and not d.current("output.dual_fold")
        assert d.current("general.autosave_minutes") == 5
        assert d.changes() == {"output.newline": None, "output.dual_fold": None}
        # 已經是出廠值：不問
        d._ask = lambda box: pytest.fail("不該再問")
        d.reset_page()
        assert "已是出廠預設值" in d.message.text()
        infos = []
        d._ask = lambda box: infos.append(box.informativeText()) or True
        d.reset_all()
        assert infos[0].startswith("將變更的頁面：一般")
        assert d.current("general.autosave_minutes") == 2
        seen["changes"] = d.changes()
        d._ok()
        return d.result()

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["changes"] == {"output.newline": None, "output.dual_fold": None, "general.autosave_minutes": None}
    loaded = settings.load()
    assert loaded.get("output.newline") is None and loaded.get("general.autosave_minutes") is None


def test_reset_applies_to_the_preview_and_the_screen(qtbot, language, tmp_path, run):
    """還原「外觀」「編輯」頁：即時預覽的設定（整張表存的）也拿掉，外觀與空白可視化馬上照預設值顯示。"""
    settings = Settings(tmp_path / "config")
    assert settings.save(
        {"preview.position": "top", "preview.look": "compact", "preview.size": "fixed", "preview.font_scale": 50,
         "general.appearance": "dark", "editor.show_whitespace": False}
    ).ok
    win = window(qtbot, language, settings)
    assert win.preview.position == "top" and not win.commands.action("view.whitespace").isChecked()

    def edit(d):
        d._ask = lambda box: True
        for page in ("appearance", "editor"):
            d.show_page(page)
            d.reset_page()
        d._ok()
        return d.result()

    run["answer"] = edit
    win.commands.action("tools.options").trigger()
    loaded = settings.load()
    # 預覽套用時可能把預設值寫回去：沒寫或寫的就是預設值都對
    for key, default in (("position", "right"), ("look", "follow"), ("size", "fit"), ("font_scale", 100)):
        assert loaded.get(f"preview.{key}") in (None, default), key
    assert (win.preview.position, win.preview.look, win.preview.size_mode) == ("right", "follow", "fit")
    assert win.commands.action("view.appearance.system").isChecked()
    assert win.commands.action("view.whitespace").isChecked()
