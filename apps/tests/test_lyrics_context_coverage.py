"""桌面歌詞的右鍵選單覆蓋清單（design/lyrics-ui §9.2 的 L3～L13、studio-ui §3.3 的 L1、L2；gui-style：右鍵選單必做）。

- 照設計文件逐列讀出來：每一列都要登錄在 `COVERAGE`（L1、L2 照 studio-ui §3.3 另外比：L1 的項目在表後的
  「L1 系統匣圖示的選單」條列，L2 在表格那一列）。
- 設計文件寫的項目（「―」分組、「／」分隔）和實際建出來的選單逐項比（去掉助記符與「…」）；選單只建出來看，不叫出來。
- 都支援 Menu 鍵：清單元件是 `CustomContextMenu`，Qt 照鍵盤的位置發同一個訊號。
"""

import re
from pathlib import Path

import pytest
from PySide6.QtCore import Qt

ROOT = Path(__file__).resolve().parents[2]
DOC = ROOT / "docs" / "design" / "lyrics-ui.md"
STUDIO_DOC = ROOT / "docs" / "design" / "studio-ui.md"

COVERAGE = {
    "L3": "test_l3_skin_list",
    "L4": "test_l4_script_fonts",
    "L5": "test_l5_discovery_order",
    "L6": "test_l6_lyrics_folders",
    "L7": "test_l7_hotkeys",
    "L8": "test_l8_players",
    "L9": "test_l9_errors",
    "L10": "test_l10_panel_is_l1",
    "L11": "test_l11_overrides",
    "L12": "test_l12_import_result",
    "L13": "test_l13_welcome_players",
}


def rows():
    text = DOC.read_text(encoding="utf-8")
    sect = text.split("### 9.2", 1)[1].split("\n- ", 1)[0]
    out = {}
    for line in sect.splitlines():
        m = re.match(r"^\|\s*(L\d+)\s*\|\s*([^|]+)\|\s*([^|]+)\|", line)
        if m:
            out[m.group(1)] = m.group(3).strip()
    return out


def clean(t):
    t = re.sub(r"\(&\w\)", "", t).replace("&", "")
    return t.replace("…", "").replace("☑", "").strip()


def expected(row):
    """「上移／下移 ― 啟用 ☑」→ [["上移", "下移"], ["啟用"]]；括號裡的說明（例：內建的停用）拿掉。"""
    row = re.sub(r"（[^）]*）", "", row)
    return [[clean(x) for x in g.split("／") if clean(x)] for g in row.split("―")]


def groups(menu):
    out = [[]]
    for a in menu.actions():
        if a.isSeparator():
            out.append([])
        else:
            out[-1].append(clean(a.text()))
    return [g for g in out if g]


def test_every_row_is_covered():
    got = rows()
    assert set(got) == set(COVERAGE), (sorted(got), sorted(COVERAGE))
    for k, v in COVERAGE.items():
        assert v in globals(), k


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    lyr.explain_panel_close = False
    yield lyr
    dlg = getattr(lyr, "settings_dialog", None)
    if dlg is not None and dlg.isVisible():
        dlg.reject()
    w = getattr(lyr, "welcome", None)
    if w is not None:
        w.close()
    lyr.close()


@pytest.fixture
def dlg(qtbot, lyr):
    d = lyr.open_settings()
    qtbot.addWidget(d)
    return d


def check(menu, key):
    assert groups(menu) == expected(rows()[key]), (key, groups(menu))
    menu.close()


def test_l4_script_fonts(dlg):
    dlg.font_tree.setCurrentItem(dlg.font_tree.topLevelItem(0).child(0))
    assert dlg.font_tree.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    check(dlg._font_menu(dlg.font_tree.rect().center()), "L4")


def test_l5_discovery_order(dlg):
    dlg.layers.setCurrentRow(1)
    assert dlg.layers.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    m = dlg._layers_menu(dlg.layers.rect().center())
    check(m, "L5")


def test_l6_lyrics_folders(dlg, tmp_path, monkeypatch):
    folder = tmp_path / "lyrics"
    folder.mkdir()
    for name in ("a", "b"):
        p = tmp_path / name
        p.mkdir()
        monkeypatch.setattr(dlg, "pick_folder", lambda p=p: str(p))
        dlg.folder_actions["add"].trigger()
    dlg.folders.setCurrentItem(dlg.folders.topLevelItem(1))
    m = dlg._folder_menu(dlg.folders.rect().center())
    up = next(a for a in m.actions() if a.objectName() == "folders.up")
    check(m, "L6")
    up.trigger()
    assert [f["path"] for f in dlg._folder_list()] == [str(tmp_path / "b"), str(tmp_path / "a")]


def test_l7_hotkeys(dlg):
    rec = dlg.recorders["visible"]
    assert rec.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    check(dlg._hotkey_menu("visible", rec.rect().center()), "L7")


def test_l7_reset_goes_back_to_the_default(dlg, lyr, monkeypatch):
    """「重設為預設」：有預設的（叫出選單）回到預設的組合，不是清成沒有指派。"""
    from karastella_lyrics import hotkeys

    # 測試環境平常沒有預設熱鍵（conftest）：放回來，但不真的註冊
    monkeypatch.setattr(hotkeys, "DEFAULTS", {"menu": "Ctrl+Alt+Shift+L"})
    monkeypatch.setattr(lyr.hotkeys, "apply", lambda _mapping: {})
    rec = dlg.recorders["menu"]
    dlg._hotkey_recorded("menu", "")
    assert rec.keySequence().isEmpty()
    m = dlg._hotkey_menu("menu", rec.rect().center())
    reset = next(a for a in m.actions() if a.objectName() == "hotkey.default")
    assert reset.isEnabled()
    reset.trigger()
    assert rec.keySequence().toString() == "Ctrl+Alt+Shift+L"
    assert dlg.mine("overlay.hotkeys.menu") is None
    # 沒有改過的：不能重設
    m = dlg._hotkey_menu("visible", dlg.recorders["visible"].rect().center())
    assert not next(a for a in m.actions() if a.objectName() == "hotkey.default").isEnabled()


def test_translation_track_choices(dlg, lyr):
    """「顯示」頁可以選哪一條翻譯軌（lyrics-ui §3.1）：自動、常用語言、這首的翻譯軌、設定裡寫的別的值。"""
    from karastella_lyrics.settings_dialog import translation_choices

    class Song:
        def track_list(self):
            return [(1, "main", None), (2, "translation", None), (3, "translation", None)]

        def track_spec(self, tid):
            return {2: {"lang": "zh-hant", "name": None}, 3: {"lang": "fr", "name": "別人翻的"}}[tid]

    got = [v for v, _t in translation_choices(Song(), "name:以前設的")]
    assert got[0] == "auto" and "lang:zh-Hant" in got
    assert got[-3:] == ["lang:fr", "name:別人翻的", "name:以前設的"]
    assert "lang:zh-hant" not in got
    box = dlg.widgets["overlay.translation_track"]
    box.setCurrentIndex(box.findData("lang:en"))
    assert lyr.conf("overlay.translation_track") == "lang:en"


def test_l8_players(dlg, lyr):
    lyr.source.list = [{"conn": 1, "player": "fb2k", "number": 1, "player_version": "2.26", "adapter_version": "0.1.0"}]
    dlg.refresh_players()
    dlg.player_tree.setCurrentItem(dlg.player_tree.topLevelItem(0))
    m = dlg._players_menu(dlg.player_tree.rect().center())
    pin = next(a for a in m.actions() if a.objectName() == "players.pin")
    check(m, "L8")
    assert pin.isEnabled()
    pin.trigger()
    assert lyr.conf("overlay.source") == "fb2k"


def test_l9_errors(qtbot, dlg, lyr, os_clipboard):
    from conftest import copy_until

    lyr.on_adapter_log("fb2k", "error", "x.failed", "boom")
    dlg.refresh_players()
    dlg.errors.setCurrentItem(dlg.errors.topLevelItem(0))
    m = dlg._errors_menu(dlg.errors.rect().center())
    copy = next(a for a in m.actions() if a.objectName() == "errors.copy")
    check(m, "L9")
    # 系統剪貼簿可能剛好被別的程式佔著（整套一起跑時常見）：寫不進就略過、沒成功再按（conftest 的 os_clipboard、copy_until）
    assert "x.failed" in copy_until(qtbot, copy, lambda t: "x.failed" in t)


def test_l10_panel_is_l1(qtbot, lyr):
    from karastella_lyrics import menus
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate
    from PySide6.QtWidgets import QMenu

    p = lyr.show_panel()
    qtbot.addWidget(p)
    assert p.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    m = p.l1_menu()
    ref = QMenu()
    fill_menu(ref, menus.l1(translate), lyr.reg, dynamic=("menu.lyrics.source", "menu.lyrics.screen", "menu.lyrics.skin"), menus={})
    assert [a.text() for a in m.actions()] == [a.text() for a in ref.actions()]
    m.close()


def test_l13_welcome_players(qtbot, lyr):
    w = lyr.show_welcome()
    qtbot.addWidget(w)
    w.players.setCurrentItem(w.players.topLevelItem(0))
    assert w.players.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    check(w._players_menu(w.players.rect().center()), "L8")


def test_open_folder_only_opens_folders(tmp_path, monkeypatch):
    from karastella_lyrics.settings_dialog import open_folder
    from PySide6.QtGui import QDesktopServices

    opened = []
    monkeypatch.setattr(QDesktopServices, "openUrl", lambda url: opened.append(url.toLocalFile()) or True)
    f = tmp_path / "x.lrc"
    f.write_text("x", encoding="utf-8")
    # 檔案：開上一層，不開檔案本身
    assert open_folder(f)
    assert Path(opened[-1]) == tmp_path
    assert not open_folder(tmp_path / "missing" / "y.lrc")
    assert not open_folder(None)


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en", "ko"])
def test_mnemonics_unique_in_every_language(qtbot, language, tmp_path, lang):
    """設定畫面每一頁、控制面板、第一次啟動：四種語言的助記符都不重複（lyrics-ui §12）。"""
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings
    from PySide6.QtWidgets import QAbstractButton, QLabel

    language(lang)
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    lyr.explain_panel_close = False
    try:
        d = lyr.open_settings()
        qtbot.addWidget(d)
        scopes = [d.stack.widget(i) for i in range(d.stack.count())]
        scopes.append(lyr.show_panel())
        scopes.append(lyr.show_welcome())
        for w in scopes:
            letters = []
            for x in w.findChildren(QLabel) + w.findChildren(QAbstractButton):
                if not x.isVisibleTo(w) and x.parent() is not w:
                    continue
                m = re.search(r"&(\w)", x.text().replace("&&", ""))
                if m:
                    letters.append(m.group(1).upper())
            assert len(letters) == len(set(letters)), (lang, w.objectName(), sorted(letters))
        d.reject()
    finally:
        lyr.close()


# ── L1、L2（studio-ui §3.3）與樣式包的 L3、L11、L12


def strip_parens(t):
    """拿掉全形括號裡的說明（可以巢狀：「中文（繁）」在子選單的括號裡）。"""
    while True:
        u = re.sub(r"（[^（）]*）", "", t)
        if u == t:
            return t
        t = u


def studio_row(key):
    for line in STUDIO_DOC.read_text(encoding="utf-8").splitlines():
        m = re.match(r"^\|\s*" + key + r"\s*\|\s*([^|]+)\|\s*([^|]+)\|", line)
        if m:
            return m.group(2).strip()
    raise AssertionError(key)


def studio_l1():
    """L1（系統匣）的項目：studio-ui §3.3 表後的「L1 系統匣圖示的選單」條列。

    每一項是一組（組之間是分隔線），「第 N 組：」後面的字或下一層的各項是這一組的項目；
    接回表格的寫法（組之間「 ― 」、組內「／」），交給 `top_level`。
    """
    lines = STUDIO_DOC.read_text(encoding="utf-8").splitlines()
    i = next(i for i, line in enumerate(lines) if line.startswith("L1 系統匣圖示的選單")) + 1
    while not lines[i].strip():
        i += 1
    groups = []
    while i < len(lines) and lines[i].startswith(("- ", "  - ")):
        line = lines[i]
        if line.startswith("- "):
            head = re.sub(r"^- 第 \d+ 組：", "", line)
            groups.append([head] if head else [])
        else:
            groups[-1].append(line[4:])
        i += 1
    assert groups, "studio-ui §3.3 找不到 L1 的條列"
    return " ― ".join("／".join(g) for g in groups)


def top_level(row):
    """L1 那一列的最上層：子選單的內容（▸（…））拿掉，「▸」「☑」也拿掉。"""
    from karastella_qt import brand

    row = brand.substitute(strip_parens(row)).replace("▸", "").replace("☑", "")
    return [[clean(x) for x in g.split("／") if clean(x)] for g in row.split("―")]


def l1_menu(lyr, subs):
    from karastella_lyrics import menus
    from karastella_lyrics.app import DYNAMIC_MENUS
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate
    from PySide6.QtWidgets import QMenu

    m = QMenu()
    fill_menu(m, menus.l1(translate), lyr.reg, dynamic=DYNAMIC_MENUS, menus=subs)
    lyr._fill_dynamic(subs)
    return m


def test_l1_tray_matches_the_design(lyr):
    subs = {}
    m = l1_menu(lyr, subs)
    assert groups(m) == top_level(studio_l1())
    # 模式 ▸ 三項；樣式包 ▸ 清單最後是「管理…」
    mode = next(a.menu() for a in m.actions() if a.menu() is not None and a.menu().title() == subs["menu.lyrics.mode"].title())
    assert [clean(a.text()) for a in mode.actions()] == ["透明 KTV", "視窗樣式", "視窗置頂"]
    assert clean(subs["menu.lyrics.skin"].actions()[-1].text()) == "管理"
    # 系統匣本身用的就是這一份
    assert lyr.reg.action("lyrics.settings") in m.actions()


def test_l2_body_is_l1_plus_end_interactive(qtbot, lyr):
    exp = top_level(studio_l1()) +[[clean(x) for x in strip_parens(studio_row("L2")).split("＋")[1].split("／")]]
    assert groups(lyr.l2) == exp
    # 和 L1 是同一組 QAction
    assert lyr.l2.actions()[0] is lyr.reg.action("lyrics.visible")
    # 視窗樣式：互動模式與結束互動模式停用
    lyr.set_mode("window")
    assert not lyr.reg.action("lyrics.interactive").isEnabled()
    assert not lyr.reg.action("lyrics.interactive.end").isEnabled()
    lyr.set_mode("ktv")
    assert lyr.reg.action("lyrics.interactive.end").isEnabled()


@pytest.mark.parametrize("mode", ["window", "interactive"])
def test_l2_from_the_keyboard(qtbot, lyr, mode):
    """Menu 鍵、Shift+F10：視窗樣式與互動模式都叫得出 L2，選單出在視窗裡（不跟著滑鼠）。"""
    from PySide6.QtCore import QEvent
    from PySide6.QtGui import QGuiApplication, QKeyEvent

    if mode == "window":
        lyr.set_mode("window")
        lyr.overlay.show()
    else:
        lyr.reg.action("lyrics.interactive").trigger()
    view = lyr.overlay.view
    qtbot.waitExposed(view)
    asked = []
    lyr.overlay.context_menu.connect(asked.append)
    root = lyr.overlay.host.root
    root.forceActiveFocus()
    for key, mods in ((Qt.Key.Key_Menu, Qt.KeyboardModifier.NoModifier), (Qt.Key.Key_F10, Qt.KeyboardModifier.ShiftModifier)):
        if view.activeFocusItem() is not None:
            QGuiApplication.sendEvent(view, QKeyEvent(QEvent.Type.KeyPress, key, mods))
            lyr.overlay._key_menu_at = -1.0
        else:
            # 視窗拿不到焦點（例如測試時別的視窗在前面）：直接送 QML 的訊號，驗後半段
            root.keyMenuRequested.emit()
            lyr.overlay._key_menu_at = -1.0
    assert len(asked) == 2
    # Windows 上的 Qt 把 Shift+F10 轉成「鍵盤叫出的右鍵選單」事件送給視窗；Menu 鍵兩種都會有，只叫一次
    from PySide6.QtCore import QPoint
    from PySide6.QtGui import QContextMenuEvent

    lyr.overlay._key_menu_at = -1.0
    QGuiApplication.sendEvent(view, QContextMenuEvent(QContextMenuEvent.Reason.Keyboard, QPoint(5, 5), view.mapToGlobal(QPoint(5, 5)), Qt.KeyboardModifier.NoModifier))
    QGuiApplication.sendEvent(view, QContextMenuEvent(QContextMenuEvent.Reason.Keyboard, QPoint(5, 5), view.mapToGlobal(QPoint(5, 5)), Qt.KeyboardModifier.NoModifier))
    assert len(asked) == 3
    g = view.geometry()
    assert all(g.contains(p) for p in asked), (g, asked)
    lyr.l2.close()


def test_l3_skin_list(dlg):
    dlg.show_page("skins")
    dlg.skin_list.setCurrentRow(0)
    m = dlg._skin_menu(dlg.skin_list.visualItemRect(dlg.skin_list.item(0)).center())
    check(m, "L3")
    # 內建的：刪除…停用
    assert not dlg.skin_actions["delete"].isEnabled()
    assert dlg.skin_list.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu


def test_l11_overrides(qtbot, dlg, os_clipboard):
    from conftest import copy_until

    dlg.show_page("skins")
    dlg.change("overlay.opacity", 60)
    dlg._fill_overrides()
    assert dlg.override_list.topLevelItemCount() >= 1
    assert dlg.override_list.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    m = dlg._override_menu(dlg.override_list.visualItemRect(dlg.override_list.topLevelItem(0)).center())
    check(m, "L11")
    # 先放一段不是設定的字，才分得出這次有沒有複製成功
    from PySide6.QtGui import QGuiApplication

    QGuiApplication.clipboard().setText("kotonoha-before")
    got = copy_until(qtbot, dlg.override_actions["copy"], lambda t: bool(t) and t != "kotonoha-before")
    assert got and got != "kotonoha-before"


def test_l12_import_result(qtbot, dlg, tmp_path):
    from karastella_lyrics.settings_dialog import SkinImport
    from karastella_qt import skinpack

    e = skinpack.load(skinpack.DEFAULT_ID, None, [])
    box = SkinImport(dlg, e, "x", [])
    qtbot.addWidget(box)
    assert box.result.contextMenuPolicy() == Qt.ContextMenuPolicy.CustomContextMenu
    check(box._menu(box.result.rect().center()), "L12")
