"""歌詞 ▸ 讀音 ▸ 我的讀音表…（design/auto-reading §2.5；PV-461～PV-464）：新增、編輯（紀錄照舊）、刪除（先確認）、
搜尋與篩選、匯出到工作目錄、匯入先預覽、壞檔與較新版本、右鍵選單、選項「編輯」頁的按鈕。對話框不真的叫出來。"""

import json

import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import reading_table
from karastella_studio.app import build_main_window


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    state = {"pairs": [], "confirm": True, "dialog": None, "import": None, "export": None}
    rt = reading_table.ReadingTable
    monkeypatch.setattr(rt, "ask_pair", staticmethod(lambda parent, title, s, r, editable: state["pairs"].pop(0)))
    monkeypatch.setattr(rt, "confirm", staticmethod(lambda parent, title, text: state["confirm"]))
    monkeypatch.setattr(rt, "run", staticmethod(lambda d: state.__setitem__("dialog", d)))
    monkeypatch.setattr(rt, "pick_import", lambda self, parent: state["import"])
    monkeypatch.setattr(rt, "pick_export", lambda self, parent: state["export"])
    return win, settings, work, state


def open_dialog(win, state):
    win.commands.action("lyric.reading.table").trigger()
    d = state["dialog"]
    assert d is not None
    return d


def rows(d):
    return [tuple(d.table.item(r, c).text() for c in range(5)) for r in range(d.table.rowCount())]


def select(d, surface, reading):
    for r in range(d.table.rowCount()):
        if d.table.item(r, 0).data(256) == (surface, reading):
            d.table.selectRow(r)
            return
    raise AssertionError((surface, reading))


def test_add_edit_delete_keep_history(qtbot, studio):
    win, settings, _work, state = studio
    # 學到的一筆（預覽套用時；這裡直接寫）
    saved, before = settings.readings_learn("宇宙", "そら", "edited", "song-a")
    assert saved.ok and before is None
    d = open_dialog(win, state)
    assert rows(d) == [("宇宙", "そら", "您修改的", "1 首", rows(d)[0][4])]
    assert d.count.text() == "1 筆（上限 20,000）"
    # 新增
    state["pairs"] = [("約束", "やくそく")]
    d.buttons["add"].click()
    # 照「最後一次」新到舊排；兩筆在同一秒附近寫入，跨秒時先後會換，這裡不看順序
    assert sorted(r[:3] for r in rows(d)) == [("宇宙", "そら", "您修改的"), ("約束", "やくそく", "您新增的")]
    # 同一組再加一次：不重複、說明
    state["pairs"] = [("約束", "やくそく")]
    d.buttons["add"].click()
    assert len(rows(d)) == 2 and "已在表中" in win.statusBar().currentMessage()
    # 編輯：只改讀音，怎麼來的與首數照舊
    select(d, "宇宙", "そら")
    state["pairs"] = [("宇宙", "ほし")]
    d.buttons["edit"].click()
    assert next(r for r in rows(d) if r[0] == "宇宙")[:4] == ("宇宙", "ほし", "您修改的", "1 首")
    # 刪除：不同意就不刪；同意才刪
    select(d, "宇宙", "ほし")
    state["confirm"] = False
    d.buttons["delete"].click()
    assert len(rows(d)) == 2
    state["confirm"] = True
    d.buttons["delete"].click()
    assert [r[0] for r in rows(d)] == ["約束"]
    entries, corrupt, newer, _ = settings.readings()
    assert [(e["surface"], e["reading"]) for e in entries] == [("約束", "やくそく")] and not corrupt and not newer


def test_search_filter_and_context_menu(qtbot, studio):
    win, settings, _work, state = studio
    settings.readings_learn("宇宙", "そら", "edited")
    settings.readings_learn("明日", "あす", "picked")
    settings.readings_add("約束", "やくそく")
    d = open_dialog(win, state)
    d.search.setText("あ")
    assert [r[0] for r in rows(d)] == ["明日"]
    d.search.setText("")
    d.how.setCurrentIndex(d.how.findData("added"))
    assert [r[0] for r in rows(d)] == ["約束"]
    d.how.setCurrentIndex(0)
    # 沒選列時：編輯、刪除不能按；右鍵選單跟著按鈕
    d.table.clearSelection()
    menu = d.build_context_menu()
    enabled = {a.objectName(): a.isEnabled() for a in menu.actions() if a.objectName()}
    assert enabled == {
        "readingTable.menu.edit": False,
        "readingTable.menu.delete": False,
        "readingTable.menu.add": True,
        "readingTable.menu.import": True,
        "readingTable.menu.export": True,
    }
    select(d, "明日", "あす")
    assert d.buttons["edit"].isEnabled() and d.buttons["delete"].isEnabled()


def test_export_then_import(qtbot, studio, monkeypatch):
    win, settings, work, state = studio
    settings.readings_learn("宇宙", "そら", "edited")
    settings.readings_add("約束", "やくそく")
    d = open_dialog(win, state)
    state["export"] = work / "我的讀音表.tsv"
    d.buttons["export"].click()
    assert (work / "我的讀音表.tsv").read_text(encoding="utf-8") == "宇宙\tそら\n約束\tやくそく\n"
    # 匯入：一行已有、一行新的、一行不合規則
    src = work / "in.tsv"
    src.write_text("宇宙\tそら\n運命\tさだめ\n海\tumi\n", encoding="utf-8")
    state["import"] = src
    seen = {}
    monkeypatch.setattr(reading_table.ReadingTable, "confirm", staticmethod(lambda parent, title, text: seen.setdefault("text", text) is not None))
    d.buttons["import"].click()
    assert "新增 1 筆、已經有 1 筆、表滿了略過 0 筆。" in seen["text"] and "略過的行：3" in seen["text"]
    entries, *_ = settings.readings()
    assert {(e["surface"], e["how"]) for e in entries} == {("宇宙", "edited"), ("約束", "added"), ("運命", "imported")}


def test_corrupt_file_is_read_only_until_cleared(qtbot, studio):
    win, settings, _work, state = studio
    path = settings.path / "dictionary" / "readings.json"
    path.parent.mkdir(parents=True)
    path.write_bytes(b"{broken")
    d = open_dialog(win, state)
    assert d.banner.isVisibleTo(d) and "已毀損" in d.banner.text()
    assert not d.buttons["add"].isEnabled() and d.clear_button.isVisibleTo(d)
    d.clear_all()
    assert not d.banner.isVisibleTo(d) and d.buttons["add"].isEnabled()
    assert [p.name for p in path.parent.iterdir() if p.name.startswith("readings.json.broken-")]
    # 較新版本存的：只能看
    path.write_text(json.dumps({"version": 99, "entries": []}), encoding="utf-8")
    d.reload()
    assert "較新版本" in d.banner.text() and not d.buttons["add"].isEnabled()


def test_menu_and_options_button(qtbot, studio, monkeypatch):
    win, _settings, _work, state = studio
    assert win.commands.action("lyric.reading.table").isEnabled()
    from karastella_studio import options

    seen = {}

    def run(dlg):
        dlg.show_page("editor")
        b = dlg.findChild(type(dlg.ok), "options.button.lyric.reading.table")
        seen["enabled"] = b is not None and b.isEnabled()
        if b is not None:
            b.click()
        return 0

    monkeypatch.setattr(options.Options, "run", staticmethod(run))
    win.options.open("editor")
    assert seen["enabled"] and state["dialog"] is not None


def test_options_page_shows_the_count(qtbot, studio, monkeypatch):
    """選項「編輯」頁的讀音自動推測一組（藍圖 bp-auto-reading-options）：辭典、筆數；對話框關掉後筆數重讀。"""
    win, settings, _work, _state = studio
    from karastella_studio import options

    settings.readings_learn("宇宙", "そら", "edited")
    seen = {}

    def run(dlg):
        dlg.show_page("editor")
        lab = dlg.findChild(type(dlg.message), "options.autoReading.table")
        seen["before"] = lab.text()
        seen["dictionary"] = dlg.findChild(type(dlg.message), "options.autoReading.dictionary").text()
        # 對話框裡加了一筆（這裡直接寫）再關掉
        monkeypatch.setattr(type(win.reading_table), "open", lambda self: settings.readings_add("約束", "やくそく"))
        dlg.findChild(type(dlg.ok), "options.button.lyric.reading.table").click()
        seen["after"] = lab.text()
        return 0

    monkeypatch.setattr(options.Options, "run", staticmethod(run))
    win.options.open("editor")
    assert seen["before"].startswith("我的讀音表：1 筆，所有歌共用。")
    assert seen["dictionary"].startswith("辭典：內建（IPADIC 2.7.0）")
    assert seen["after"].startswith("我的讀音表：2 筆，所有歌共用。")
