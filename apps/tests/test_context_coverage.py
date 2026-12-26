"""右鍵選單覆蓋清單（studio-ui §3.2 S1～S27、design/dialogs §11 D1～D19；gui-style：右鍵選單必做，列入驗收）。

- `COVERAGE`：清單上每一項由哪一個測試確認。清單照設計文件逐列讀出來比：文件多了一項、這裡沒登錄就失敗。
- 其他檔案沒有測到的項目在這裡測：S4、S6、S11、S13、S15、S16、S19／S20、S21、S25、D1、D3、D4、D9、D13、D17。
  選單只建出來看項目，不叫出來（不跑 exec）。文件是合成的句子（不是歌詞）。
"""

import re
from pathlib import Path

import pytest
from karastella_studio import options
from karastella_studio.app import build_main_window
from karastella_studio.autosave import Entry, RecoveryDialog
from karastella_studio.impact import CHOOSE, LOSES, ImpactPreview
from karastella_studio.marks import SingersDialog
from karastella_studio.metainfo import MetaDialog
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog, QDockWidget, QLineEdit, QMenu, QTreeWidget

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
THIS = "test_context_coverage.py"

COVERAGE = {
    "S1": ("test_timeline.py", "test_context_menus_use_the_shared_actions"),
    "S2": ("test_timeline.py", "test_context_menus_use_the_shared_actions"),
    "S3": ("test_ranges.py", "test_shift_click_select_all_clear_and_merge"),
    "S4": (THIS, "test_reading_row_and_header"),
    "S5": ("test_tracks.py", "test_translation_row_menu"),
    "S6": (THIS, "test_reading_row_and_header"),
    "S7": ("test_timeline.py", "test_context_menus_use_the_shared_actions"),
    "S8": ("test_timeline.py", "test_context_menus_use_the_shared_actions"),
    "S9": ("test_timeline.py", "test_context_menus_use_the_shared_actions"),
    "S10": ("test_timeline_range.py", "test_drag_selects_units_and_s10_menu"),
    "S11": (THIS, "test_loop_region_and_properties_text"),
    "S12": ("test_panels.py", "test_properties_fields_and_edits"),
    "S13": (THIS, "test_loop_region_and_properties_text"),
    "S14": ("test_validation.py", "test_filters_steps_menu_and_tapping"),
    "S15": (THIS, "test_text_and_reading_panels"),
    "S16": (THIS, "test_text_and_reading_panels"),
    "S17": ("test_translation_panel.py", "test_simultaneous_track_entry_and_current_track"),
    "S18": ("test_preview.py", "test_preview_panel_and_menu"),
    "S19": (THIS, "test_window_transport_and_prompt"),
    "S20": (THIS, "test_window_transport_and_prompt"),
    "S21": (THIS, "test_window_transport_and_prompt"),
    "S22": ("test_statusbar.py", "test_fields_menu_persist_and_context"),
    "S23": ("test_tracks.py", "test_move_menus_on_rows"),
    "S24": ("test_tracks.py", "test_show_and_hide_tracks"),
    "S25": (THIS, "test_window_transport_and_prompt"),
    "S26": ("test_tappad.py", "test_both_places_and_the_context_menu"),
    "S27": ("test_quicktap.py", "test_the_same_menu_everywhere_on_the_page"),
    "D1": (THIS, "test_impact_preview_menu"),
    "D2": ("test_batch.py", "test_context_menu_copy_and_quit_confirm"),
    "D3": (THIS, "test_credits_and_singers"),
    "D4": (THIS, "test_credits_and_singers"),
    "D5": ("test_pluginsdlg.py", "test_list_toggle_and_paths"),
    "D6": ("test_pluginsdlg.py", "test_list_toggle_and_paths"),
    "D7": ("test_shortcuts.py", "test_record_conflicts_and_save"),
    "D8": ("test_options.py", "test_calibration_delete_and_reset_reminders"),
    "D9": (THIS, "test_options_reminders_and_readonly_lists"),
    "D10": ("test_workspaces.py", "test_save_restore_rename_delete_and_startup"),
    "D11": ("test_align.py", "test_move_and_split_groups"),
    "D12": ("test_align.py", "test_scan_table_and_apply"),
    "D13": (THIS, "test_recovery_list_menu"),
    "D14": ("test_profiles.py", "test_manage_rename_delete_export_import"),
    "D15": ("test_metabatch.py", "test_tidy_writes_same_name_and_format"),
    "D16": ("test_reopen.py", "test_specify_encoding_remember_and_forget"),
    "D17": (THIS, "test_options_reminders_and_readonly_lists"),
    "D18": ("test_reading_table.py", "test_search_filter_and_context_menu"),
    "D19": ("test_transform.py", "test_range_and_time_list"),
}


def listed(doc, prefix):
    text = (ROOT / "docs" / "design" / doc).read_text(encoding="utf-8")
    return re.findall(rf"^\| ({prefix}\d+) \|", text, flags=re.MULTILINE)


def test_every_listed_surface_has_a_test():
    ids = listed("studio-ui.md", "S") + listed("dialogs.md", "D")
    assert len(ids) == 27 + 19 and len(set(ids)) == len(ids)
    assert set(ids) == set(COVERAGE), sorted(set(ids) ^ set(COVERAGE))
    for sid, (name, fn) in COVERAGE.items():
        src = (HERE / name).read_text(encoding="utf-8")
        assert re.search(rf"^def {fn}\(", src, flags=re.MULTILINE), (sid, name, fn)


def names(menu):
    """選單的項目：動作用 objectName，子選單用子選單的 objectName；分隔線略過。"""
    assert isinstance(menu, QMenu)
    return [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in menu.actions() if not a.isSeparator()]


def open_window(qtbot, language, tmp_path, text):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(text, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


RUBY = "@Ruby1=漢字,かんじ\n[00:01.00]<00:01.00>漢字<00:01.80>です<00:02.20>\n[00:03.00]<00:03.00>明<00:03.40>日<00:03.80>\n"
PLAIN = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


def test_reading_row_and_header(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, RUBY)
    s = win.document.session
    table = win.document.table
    win.commands.action("view.reading.twoLine").trigger()
    reading = next(i for i, r in enumerate(s.rows(0, s.row_count())) if r[0] == "reading")
    owner = s.rows(reading, reading + 1)[0]
    # S4：讀音列——先選到那一行，讀音 ▸ ― 讀音顯示 ▸
    rect = table.visualRect(table.model().index(reading, 1))
    assert names(win.lyrics_menu(rect.center())) == ["menu.lyric.reading", "menu.view.reading"]
    assert s.selection[:2] == (owner[1], owner[2])
    # S6：欄位標題
    assert table.horizontalHeader().contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    assert names(win.header_menu()) == ["menu.view.sheetColumns", "menu.view.reading", "menu.view.simultaneous", "menu.view.translation"]


def test_loop_region_and_properties_text(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, PLAIN)
    tl, t = win.timeline, win.transport
    # S11：A-B 循環區裡（時間尺、波形）
    t.loop_a, t.loop_b = 1000.0, 3000.0
    assert names(tl.build_context_menu(("wave", None), 2000.0)) == ["play.loop.enable", "play.loop.clear", "play.loop.line"]
    assert names(tl.build_context_menu(("ruler", None), 1500.0)) == ["play.loop.enable", "play.loop.clear", "play.loop.line"]
    # 循環區外：S8
    assert names(tl.build_context_menu(("wave", None), 3500.0))[0] == "context.playHere"
    # S13：屬性的其他文字欄位用 Qt 內建的文字選單（不另做）
    p = win.properties
    for w in [p.reading] + [e for e in p.form_box.findChildren(QLineEdit) if e is not p.time]:
        assert w.contextMenuPolicy() == Qt.ContextMenuPolicy.DefaultContextMenu, w.objectName()
    assert p.reading.textInteractionFlags() & Qt.TextInteractionFlag.TextSelectableByMouse


def test_text_and_reading_panels(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, RUBY)
    # S15：Qt 內建的文字選單 ― 套用／捨棄 ― 空白可視化
    got = names(win.textpanel.build_context_menu())
    assert got[-3:] == ["lyric.applyText", "lyric.discardText", "view.whitespace"]
    assert len(got) > 3  # 前面是 Qt 內建的項目
    # S16：Qt 內建的文字選單 ― 讀音 ▸
    rp = win.reading_panel
    assert rp.kana.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    got = names(rp.build_context_menu())
    assert got[-1] == "menu.lyric.reading" and len(got) > 1


def test_window_transport_and_prompt(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, PLAIN)
    # S19、S20：Qt 預設清單（各面板與工具列的開關）＋ 工作區 ▸
    assert win.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    menu = win.window_menu()
    toggles = [a for a in menu.actions() if not a.isSeparator() and a.menu() is None]
    dock_toggles = {d.toggleViewAction() for d in win.findChildren(QDockWidget)}
    assert dock_toggles and dock_toggles <= set(toggles)
    assert names(menu)[-1] == "menu.view.workspace"
    # S21：時間顯示、速度
    for w in (win.transport.time_label, win.transport.speed_box):
        assert w.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    assert names(win.transport_menu()) == ["menu.view.timeFormat", "menu.play.speed"]
    # S25：開檔後的提示列
    assert win.document.prompt.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    # S25：另有「指定每組的角色…」
    assert names(win.prompt_menu()) == ["tools.conventions.openResults", "tools.conventions.revert", "tools.conventions.roles", "lyric.reading.auto"]


def test_impact_preview_menu(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    calls = []
    d = ImpactPreview(win, "t", jump=lambda target: calls.append(("jump", target)), on_check=lambda key, value: calls.append((key, value)))
    qtbot.addWidget(d)
    base = {"line": 1, "where": "w", "before": "a", "after": "b", "lost": "—", "jump": (0, 0, "head")}
    rows = [
        dict(base, result=CHOOSE, choice="保留這個時間", check=("k1", True)),
        dict(base, result=LOSES, choice="保留這個時間", check=("k2", False)),
        dict(base, result=CHOOSE, choice="—", check=None, key="k3", options=[("a", "改這一個", True), ("b", "不處理", True), ("c", "清除", False)], option="a"),
    ]
    d.set_rows(rows, "s", 1)
    # 有勾選的列：跳至位置 ― 這一列的勾選 ― 全部勾選／全部取消勾選 ― 只看會丟的 ― 複製／複製清單
    d.tree.setCurrentItem(d.tree.topLevelItem(0))
    menu = d.build_context_menu()
    assert names(menu) == ["impact.jump", "impact.toggle", "impact.checkAll", "impact.uncheckAll", "impact.menu.onlyLosses", "impact.copy", "impact.copyList"]
    toggle = next(a for a in menu.actions() if a.objectName() == "impact.toggle")
    assert toggle.isCheckable() and toggle.isChecked() and toggle.text() == "保留這個時間"
    # 全部勾選：只改狀態不同的列（下一輪才呼叫）
    d.set_all_checks(True)
    qtbot.waitUntil(lambda: ("k2", True) in calls, timeout=2000)
    assert ("k1", True) not in calls
    # 有選值的列：選值 ▸（不能選的停用、目前的值勾著）
    d.tree.setCurrentItem(d.tree.topLevelItem(2))
    menu = d.build_context_menu()
    assert names(menu)[:2] == ["impact.jump", "impact.menu.option"]
    sub = next(a.menu() for a in menu.actions() if a.menu() is not None)
    assert [(a.text(), a.isChecked(), a.isEnabled()) for a in sub.actions()] == [("改這一個", True, True), ("不處理", False, True), ("清除", False, False)]
    sub.actions()[1].trigger()
    qtbot.waitUntil(lambda: ("k3", "b") in calls, timeout=2000)
    # 只看會丟的：跟著對話框上的勾選
    only = next(a for a in d.build_context_menu().actions() if a.objectName() == "impact.menu.onlyLosses")
    only.trigger()
    assert d.only_losses.isChecked()
    # 沒有能勾的列：不出現全部勾選
    d.set_rows([dict(base, result=LOSES, choice="—", check=None)], "s", 1)
    assert "impact.checkAll" not in names(d.build_context_menu())


CREDITS = "[ti:Song]\n[00:01.00]Song\n[00:02.00]作詞：X\n[00:03.00]作曲：Y\n[00:04.00]歌手：A、B\n[00:06.00]あい\n"


def test_credits_and_singers(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, CREDITS)
    # D3：新增 ― 刪除 ― 上移／下移
    d = MetaDialog(win, win.document.session.meta_spec())
    qtbot.addWidget(d)
    n = d.credits.rowCount()
    assert n >= 2
    d.credits.setCurrentCell(0, 2)
    menu = d.build_credits_menu()
    assert names(menu) == ["meta.menu.add", "meta.menu.remove", "meta.menu.up", "meta.menu.down"]
    state = {a.objectName(): a.isEnabled() for a in menu.actions() if a.objectName()}
    assert state == {"meta.menu.add": True, "meta.menu.remove": True, "meta.menu.up": False, "meta.menu.down": True}
    first = d._rows()[0]
    next(a for a in menu.actions() if a.objectName() == "meta.menu.down").trigger()
    assert d._rows()[1] == first and d.credits.currentRow() == 1
    d.move_credit(-1)
    assert d._rows()[0] == first
    next(a for a in d.build_credits_menu().actions() if a.objectName() == "meta.menu.add").trigger()
    assert d.credits.rowCount() == n + 1
    # D4：新增 ― 刪除 ― 變更顏色（沒有選到演唱者時刪除、變更顏色停用）
    sd = SingersDialog(win, win.marks)
    qtbot.addWidget(sd)
    sd.table.clearSelection()
    sd.table.setCurrentItem(None)
    menu = sd.build_menu()
    assert names(menu) == ["singers.menu.add", "singers.menu.delete", "singers.menu.color", "singers.menu.up", "singers.menu.down"]
    if sd.current() is None:
        assert [a.isEnabled() for a in menu.actions() if a.objectName()] == [True, False, False, False, False]


@pytest.fixture
def run_options(monkeypatch):
    state = {"answer": None}
    monkeypatch.setattr(options.Options, "run", staticmethod(lambda d: state["answer"](d)))
    return state


def test_options_reminders_and_readonly_lists(qtbot, language, tmp_path, run_options):
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    assert settings.save({"reminders.stall_autofill": "never"}).ok
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    seen = {}

    def edit(d):
        # D9：詢問／不再顯示 ― 全部重設
        d.show_page("reminders")
        box = d.widgets["reminders.stall_autofill"]
        assert box.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
        menu = d.reminder_menu(box)
        seen["d9"] = names(menu)
        seen["checked"] = [a.objectName() for a in menu.actions() if a.isChecked()]
        next(a for a in menu.actions() if a.objectName() == "options.menu.reminder.ask").trigger()
        seen["after"] = box.currentData()
        # D17：只顯示的清單（歌詞探索、外掛）
        seen["d17"] = {}
        for page, name in (("discovery", "options.discovery"), ("plugins", "options.plugins")):
            d.show_page(page)
            tree = d.findChild(QTreeWidget, name)
            seen["d17"][name] = (tree.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu, names(d.readonly_menu(tree)))
        return QDialog.DialogCode.Rejected

    run_options["answer"] = edit
    win.commands.action("tools.options").trigger()
    assert seen["d9"] == ["options.menu.reminder.ask", "options.menu.reminder.never", "options.menu.reminder.resetAll"]
    assert seen["checked"] == ["options.menu.reminder.never"]
    assert seen["after"] == "ask"
    assert seen["d17"] == {
        "options.discovery": (True, ["options.discovery.copy"]),
        "options.plugins": (True, ["options.plugins.copy"]),
    }


def test_recovery_list_menu(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    e = Entry(tmp_path / "autosave" / "a.ktnproj", "sid", "lyrics", tmp_path / "a.lrc", "2000-01-01T00:00:00Z", True, False)
    d = RecoveryDialog(None, [e], True, lambda _e: None)
    qtbot.addWidget(d)
    # D13：復原 ― 捨棄… ― 開啟所在資料夾
    menu = d.build_context_menu()
    assert names(menu) == ["recoveryDialog.menu.recover", "recoveryDialog.menu.discard", "recoveryDialog.menu.open"]
    assert all(a.isEnabled() for a in menu.actions() if a.objectName())
    assert d.tree.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    # 沒有選到：都停用
    empty = RecoveryDialog(None, [], True, lambda _e: None)
    qtbot.addWidget(empty)
    assert not any(a.isEnabled() for a in empty.build_context_menu().actions() if a.objectName())
