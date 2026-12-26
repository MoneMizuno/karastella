"""字型管理庫與字型風格（docs/design/font-library.md）。

核心的掃描（`karastella.font_scan`）換成假的：這裡測的是 Qt 端的整理（來源順序、蓋過、改用、停用、略過與找不到）、管理庫畫面
與桌面歌詞設定的字型風格。真的字型檔的掃描在核心的測試。
"""

import json

import karastella
import pytest
from karastella_qt import fontlib
from karastella_qt.render import fonts as fonts_mod


def fake_result(tmp_path):
    user = tmp_path / "config" / "fonts"
    prog = tmp_path / "program" / "fonts"
    return [
        {"source": "user", "path": str(user), "status": "ok", "files": [
            {"path": str(user / "hand.ttf"), "status": "ok", "faces": [
                {"family": "Test Hand", "local": "測試手寫", "weight": [400, 400], "scripts": ["zh-Hant", "latin"],
                 "names": {"zh-Hant": "測試手寫", "ja": "テスト手書き", "en": "Test Hand"}}]},
            {"path": str(user / "huge.ttc"), "status": "too_large"},
            {"path": str(user / "broken.ttf"), "status": "unreadable"},
            {"path": str(user / "web.woff2"), "status": "unsupported"},
        ]},
        {"source": "extra", "path": str(tmp_path / "gone"), "status": "missing", "files": []},
        {"source": "program", "path": str(prog), "status": "ok", "files": [
            {"path": str(prog / "serif.otf"), "status": "ok", "faces": [
                {"family": "Test Serif", "local": "Test Serif", "weight": [200, 900], "scripts": ["ja", "zh-Hant", "latin"]}]},
            {"path": str(prog / "hand-old.ttf"), "status": "ok", "faces": [
                {"family": "Test Hand", "local": "測試手寫", "weight": [400, 400], "scripts": ["zh-Hant"]}]},
        ]},
    ]


@pytest.fixture
def lib(tmp_path, monkeypatch):
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    calls = {"scan": [], "read": []}

    def scan(dirs):
        # 和綁定一樣嚴格：Vec<(String, PathBuf)> 只收 (str, str) 的 tuple
        assert all(isinstance(d, tuple) and len(d) == 2 and all(isinstance(x, str) for x in d) for d in dirs), dirs
        calls["scan"].append(dirs)
        return json.dumps(fake_result(tmp_path))

    def read(path):
        calls["read"].append(path)
        return b""

    monkeypatch.setattr(karastella, "font_scan", scan, raising=False)
    monkeypatch.setattr(karastella, "font_bytes", read, raising=False)
    prog = tmp_path / "program" / "fonts"
    prog.mkdir(parents=True)
    monkeypatch.setenv(fontlib.PROGRAM_FONTS_ENV, str(prog))
    lib = fontlib.Library(settings)
    monkeypatch.setattr(fontlib, "_LIBRARY", lib)
    lib.rescan(background=False)
    lib.calls = calls
    return lib


def by(rows, family, source):
    return next(r for r in rows if r.family == family and r.source == source)


def test_sources_order_shadow_prefer_disable(qapp, lib, tmp_path):
    """來源順序（你的資料夾蓋過程式附的）、改用另一份、停用、略過與無法讀取、找不到的資料夾。"""
    assert assert_dirs(lib.calls["scan"][0], tmp_path)
    rows = lib.rows(usage={"Test Serif": ["ja"]})
    hand = by(rows, "Test Hand", "user")
    old = by(rows, "Test Hand", "program")
    assert hand.winner and hand.local == "測試手寫" and hand.weights == (400,)
    assert old.state == "shadowed" and old.detail == "user"
    serif = by(rows, "Test Serif", "program")
    assert serif.state == "active" and serif.used_for == ("ja",) and serif.variable and serif.weights == (200, 900)
    problems = {r.family: (r.state, r.detail) for r in rows if not r.usable}
    assert problems["huge.ttc"] == ("skipped", "too_large")
    assert problems["broken.ttf"][0] == "unreadable"
    assert problems["web.woff2"][0] == "unsupported"
    assert problems[str(tmp_path / "gone")][0] == "missing"
    # 改用程式附的那一份
    assert lib.set_prefer("Test Hand", "program").ok
    rows = lib.rows()
    assert by(rows, "Test Hand", "program").winner and by(rows, "Test Hand", "user").state == "shadowed"
    assert by(rows, "Test Hand", "user").detail == "program"
    # 停用：字型選單不列
    assert "Test Hand" in lib.families()
    assert lib.set_disabled("Test Hand", True).ok
    assert "Test Hand" not in lib.families() and by(lib.rows(), "Test Hand", "program").state == "disabled"
    assert lib.set_disabled("Test Hand", False).ok
    assert "Test Hand" in lib.families()


def assert_dirs(dirs, tmp_path):
    srcs = [d[0] for d in dirs]
    return srcs == ["user", "program"] and dirs[1][1] == str(tmp_path / "program" / "fonts")


def test_only_used_families_are_loaded(qapp, lib):
    """只載入用得到的字型家族、僅讀取贏的那一份；系統字型不讀。"""
    lib.ensure_loaded(["Test Hand"])
    assert [p.split("\\")[-1].split("/")[-1] for p in lib.calls["read"]] == ["hand.ttf"]
    lib.ensure_loaded(["Test Hand"])
    assert len(lib.calls["read"]) == 1
    lib.ensure_loaded(["Segoe UI", "No Such Font"])
    assert len(lib.calls["read"]) == 1


def test_style_maps():
    """字型風格：明體／黑體在系統字型前面接字型包；自訂用你的表；舊設定檔有表沒風格＝自訂。"""
    m = fonts_mod.style_map("mincho")
    assert m["ja"][0] == "GenYoMin2 PJP" and m["zh-Hans"][0] == "Shanggu Serif TC VF"
    assert m["ja"][1:] == fonts_mod.DEFAULT_MAP["ja"]
    assert fonts_mod.style_map("gothic")["ko"][0] == "Source Han Sans KR"
    assert fonts_mod.style_map("system") == fonts_mod.DEFAULT_MAP
    assert fonts_mod.font_style(None) == "mincho"
    assert fonts_mod.font_style(None, {"ja": ["X"]}) == "custom"
    assert fonts_mod.font_style("gothic", {"ja": ["X"]}) == "gothic"
    assert fonts_mod.font_style("bogus") == "mincho"
    # 沒裝字型包時的預設（PV-415）：明體包 → 黑體包 → 系統字型；設過的照設的
    assert fonts_mod.font_style(None, None, ("mincho", "gothic")) == "mincho"
    assert fonts_mod.font_style(None, None, ("gothic",)) == "gothic"
    assert fonts_mod.font_style(None, None, ()) == "system"
    assert fonts_mod.font_style("mincho", None, ()) == "mincho"
    assert fonts_mod.font_style(None, {"ja": ["X"]}, ()) == "custom"
    # 自訂：你的表；其他風格：只有樣式包的表疊在風格上
    user, base = fonts_mod.table_inputs("custom", {"ja": ["Mine"]}, {"ja": ["Skin"]})
    assert user == {"ja": ["Mine"]} and base == fonts_mod.DEFAULT_MAP
    user, base = fonts_mod.table_inputs("mincho", {"ja": ["Mine"]}, {"ja": ["Skin"]})
    assert user == {"ja": ["Skin"]} and base["ja"][0] == "GenYoMin2 PJP"


def test_library_dialog(qtbot, language, lib, tmp_path, monkeypatch):
    """管理庫畫面：清單與狀態、篩選、停用／啟用、改用、右鍵選單、加入字型、額外資料夾。"""
    from karastella_qt.fontlib_dialog import FontLibraryDialog

    language("zh-Hant-TW")
    d = FontLibraryDialog(None, lib.settings, usage={"Test Serif": ["ja", "latin"]})
    qtbot.addWidget(d)
    texts = {(d.tree.topLevelItem(i).text(0), d.tree.topLevelItem(i).text(1)): d.tree.topLevelItem(i).text(4)
             for i in range(d.tree.topLevelItemCount())}
    assert texts[("Test Serif", "程式附的")] == "使用中（日文、拉丁字母）"
    assert texts[("測試手寫", "程式附的")] == "已被「您的資料夾」覆蓋"
    assert texts[("huge.ttc", "您的資料夾")] == "略過：超過 64 MB"
    assert texts[("broken.ttf", "您的資料夾")] == "無法讀取（略過）"
    assert texts[(str(tmp_path / "gone"), "額外資料夾")] == "找不到"
    row = next(i for i in range(d.tree.topLevelItemCount()) if d.tree.topLevelItem(i).text(0) == "Test Serif")
    assert d.tree.topLevelItem(row).text(2) == "200–900" and d.tree.topLevelItem(row).text(3) == "日・中・拉丁"
    # 篩選
    d.search.setText("test serif")
    assert [r.family for r in d.shown] == ["Test Serif"]
    d.search.clear()
    d.source_box.setCurrentIndex(d.source_box.findData("user"))
    assert {r.source for r in d.shown} == {"user"}
    d.source_box.setCurrentIndex(0)
    d.active_only.setChecked(True)
    assert [r.family for r in d.shown] == ["Test Serif"]
    d.active_only.setChecked(False)
    d.script_box.setCurrentIndex(d.script_box.findData("ja"))
    assert all("ja" in r.scripts for r in d.shown)
    d.script_box.setCurrentIndex(0)

    def pick(family, source):
        i = next(i for i, r in enumerate(d.shown) if r.family == family and r.source == source)
        d.tree.setCurrentItem(d.tree.topLevelItem(i))

    # 被蓋過的那一份：改用這一份
    pick("Test Hand", "program")
    assert d.actions["prefer"].isEnabled()
    menu = d._menu(d.tree.visualItemRect(d.tree.currentItem()).center())
    assert [a.objectName() for a in menu.actions() if not a.isSeparator()] == [
        "fontLibrary.disable", "fontLibrary.prefer", "fontLibrary.reveal", "fontLibrary.copy", "fontLibrary.add", "fontLibrary.rescan"]
    menu.close()
    d.actions["prefer"].trigger()
    assert fontlib.preferred(lib.settings) == {"Test Hand": "program"}
    pick("Test Hand", "user")
    assert d.current().state == "shadowed"
    # 停用、啟用（按鈕的字跟著換）
    pick("Test Serif", "program")
    assert d.actions["disable"].text() == "停用(&D)"
    d.actions["disable"].trigger()
    assert "Test Serif" in fontlib.disabled(lib.settings)
    pick("Test Serif", "program")
    assert d.current().state == "disabled" and d.actions["disable"].text() == "啟用(&D)"
    d.actions["disable"].trigger()
    assert "Test Serif" not in fontlib.disabled(lib.settings)
    # 壞檔：不能停用、不能改用
    pick("broken.ttf", "user")
    assert not d.actions["disable"].isEnabled() and not d.actions["prefer"].isEnabled()
    # 加入字型：經設定模組複製（這裡換成假的）、成功就重新掃描
    added = []
    monkeypatch.setattr(lib.settings, "add_font", lambda p: (added.append(p), (True, "new.ttf"))[1], raising=False)
    monkeypatch.setattr(d, "pick_font_files", lambda: [str(tmp_path / "a.ttf"), str(tmp_path / "b.otf")])
    n = len(lib.calls["scan"])
    lib.rescan = lambda background=True, _r=lib.rescan: _r(background=False)
    d.actions["add"].trigger()
    assert added == [str(tmp_path / "a.ttf"), str(tmp_path / "b.otf")] and len(lib.calls["scan"]) > n
    # 有檔沒加進去：寫檔名與原因
    monkeypatch.setattr(lib.settings, "add_font", lambda p: (False, "unsupported" if p.endswith("a.ttf") else "io.denied"), raising=False)
    d.actions["add"].trigger()
    assert d.note.text() == "有 2 個檔案未加入：a.ttf（不支援的格式）、b.otf（無法讀取（略過））"
    # 額外資料夾：加入、上移下移、移除（存在 [fonts] extra_dirs）
    monkeypatch.setattr(d, "pick_extra_folder", lambda: str(tmp_path / "x1"))
    d.extra_actions["add"].trigger()
    monkeypatch.setattr(d, "pick_extra_folder", lambda: str(tmp_path / "x2"))
    d.extra_actions["add"].trigger()
    assert fontlib.extra_dirs(lib.settings) == [str(tmp_path / "x1"), str(tmp_path / "x2")]
    assert d.extra_list.currentRow() == 1 and not d.extra_actions["down"].isEnabled()
    d.extra_actions["up"].trigger()
    assert fontlib.extra_dirs(lib.settings) == [str(tmp_path / "x2"), str(tmp_path / "x1")]
    assert [x[0] for x in lib.calls["scan"][-1]] == ["user", "extra", "extra", "program"]
    m = d._extra_menu(d.extra_list.visualItemRect(d.extra_list.currentItem()).center())
    assert [a.objectName() for a in m.actions() if not a.isSeparator()] == [
        "fontLibrary.extra.add", "fontLibrary.extra.remove", "fontLibrary.extra.up", "fontLibrary.extra.down"]
    m.close()
    d.extra_actions["remove"].trigger()
    assert fontlib.extra_dirs(lib.settings) == [str(tmp_path / "x1")]


def test_lyrics_settings_font_style(qtbot, language, lib, tmp_path, monkeypatch):
    """桌面歌詞設定「字型與語系」：字型風格（黑體要有黑體包才出現）、選自訂才出現逐文字系統的表、從原本的風格開始；
    「管理字型…」打開管理庫。"""
    from karastella_lyrics.app import Lyrics
    from karastella_lyrics.settings_dialog import SettingsDialog
    from PySide6.QtWidgets import QPushButton

    language("zh-Hant-TW")
    lyr = Lyrics(lib.settings, None, None, tmp_path / "config", workdir=None, tray=False)
    d = SettingsDialog(lyr)
    qtbot.addWidget(d)
    box = d.style_box
    assert [box.itemData(i) for i in range(box.count())] == ["mincho", "system", "custom"]
    # 測試的字型庫沒有明體包：沒設過字型風格＝系統字型（PV-415）
    assert box.currentData() == "system" and d.font_tree.isHidden()
    box.setCurrentIndex(box.findData("mincho"))
    assert lyr.conf("overlay.font_style") == "mincho"
    box.setCurrentIndex(box.findData("custom"))
    assert not d.font_tree.isHidden()
    m = lyr.conf("overlay.script_font_map")
    assert m["ja"][0] == "GenYoMin2 PJP" and lyr.conf("overlay.font_style") == "custom"
    box.setCurrentIndex(box.findData("system"))
    assert d.font_tree.isHidden() and lyr.conf("overlay.font_style") == "system"
    # 管理字型…
    seen = []
    monkeypatch.setattr(SettingsDialog, "run_library", staticmethod(lambda dlg: seen.append(dlg.objectName())))
    d.findChild(QPushButton, "lyricsSettings.fonts.manage").click()
    assert seen == ["dialog.fontLibrary"]
    d.reject()
    lyr.close()


def test_gothic_shows_up_with_the_pack(qtbot, language, lib, tmp_path, monkeypatch):
    """黑體包的三個字型家族都掃到時，字型風格多一個「黑體」。"""
    from karastella_lyrics.app import Lyrics
    from karastella_lyrics.settings_dialog import SettingsDialog

    language("zh-Hant-TW")
    monkeypatch.setattr(fontlib.Library, "families", lambda self: ["Test Serif", *fonts_mod.pack_families("gothic")])
    lyr = Lyrics(lib.settings, None, None, tmp_path / "config", workdir=None, tray=False)
    d = SettingsDialog(lyr)
    qtbot.addWidget(d)
    box = d.style_box
    assert [box.itemData(i) for i in range(box.count())] == ["mincho", "gothic", "system", "custom"]
    d.reject()
    lyr.close()


@pytest.mark.skipif(not hasattr(karastella, "font_scan"), reason="綁定還沒有 font_scan")
def test_real_core_scan(qapp, tmp_path, monkeypatch):
    """用真的核心掃描（不換成假的）：呼叫的型別對、還沒建立的使用者資料夾不算問題、不是字型的檔不列、壞的字型檔標無法讀取。"""
    from karastella_qt.settings import Settings

    prog = tmp_path / "program-fonts"
    prog.mkdir()
    (prog / "OFL.txt").write_text("license", encoding="utf-8")
    (prog / "manifest.json").write_text("{}", encoding="utf-8")
    (prog / "web.woff2").write_bytes(b"wOF2" + b"\0" * 60)
    (prog / "broken.ttf").write_bytes(b"\0\1\0\0" + b"\xff" * 60)
    monkeypatch.setenv(fontlib.PROGRAM_FONTS_ENV, str(prog))
    lib = fontlib.Library(Settings(tmp_path / "config"))
    monkeypatch.setattr(fontlib, "_LIBRARY", lib)
    lib.rescan(background=False)
    assert isinstance(lib.result, list), lib.result
    assert [d["source"] for d in lib.result] == ["user", "program"]
    assert all(not str(p).startswith(chr(92) * 2 + "?") for _s, p in fontlib.scan_dirs(lib.settings))
    problems = {r.family: r.state for r in lib.problem_rows()}
    assert problems == {"web.woff2": "unsupported", "broken.ttf": "unreadable"}, problems
    # 加入字型時核心不收的：回為什麼
    assert lib.settings.add_font(str(prog / "web.woff2")) == (False, "unsupported")
    assert lib.settings.add_font(str(prog / "broken.ttf")) == (False, "bad_font")


@pytest.mark.parametrize(("lang", "want"), [("zh-Hant-TW", "測試手寫"), ("ja", "テスト手書き"), ("en", "Test Hand"), ("ko", "測試手寫")])
def test_names_follow_the_ui_language(qapp, language, lib, lang, want):
    """字型家族的名稱照目前的介面語言挑（PV-187）；那個語言沒有就用核心挑的那一個（local），再沒有用字型家族名。"""
    language(lang)
    rows = lib.rows()
    assert by(rows, "Test Hand", "user").display == want
    # 程式附的那一份沒有 names：用 local
    assert by(rows, "Test Hand", "program").display == "測試手寫"
    # 系統字型沒有 local 以外的名稱：用字型家族名
    sys_row = next(r for r in rows if r.source == "system")
    assert sys_row.display == sys_row.family
