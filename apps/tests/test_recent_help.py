"""最近開啟（studio-ui §2.2；settings §9.2）與說明選單（dialogs §10）：鍵盤快捷鍵一覽、桌面歌詞支援的平台。文件是合成的。"""

import sys

import pytest
from karastella_qt import plain
from karastella_qt.settings import Settings
from karastella_studio import helpmenu
from karastella_studio.app import build_main_window
from PySide6.QtGui import QKeySequence
from PySide6.QtWidgets import QDialog


def native(seq):
    """這個平台畫面上的寫法（Windows、Linux：Ctrl+O、Ctrl+←；macOS：⌘O、⌘←）：照產品的 key_text。"""
    return helpmenu.key_text(QKeySequence(seq))

TEXT = "[00:01.00]あいう\n[00:03.00]えお\n"


def window(qtbot, language, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    return win


def open_file(qtbot, win, path):
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)


def test_recent_files(qtbot, language, tmp_path):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    menu = win.menus["menu.file.recent"]
    menu.aboutToShow.emit()
    names = [a.objectName() for a in menu.actions() if a.objectName()]
    assert names == ["file.recent.none", "file.recent.clear"]
    work = tmp_path / "work"
    work.mkdir()
    a = work / "a&b.lrc"
    b = work / "b.lrc"
    for p in (a, b):
        p.write_text(TEXT, encoding="utf-8")
    open_file(qtbot, win, a)
    open_file(qtbot, win, b)
    open_file(qtbot, win, a)
    assert win.recent.paths() == [str(a), str(b)]
    menu.aboutToShow.emit()
    acts = [x for x in menu.actions() if x.objectName().startswith("file.recent.") and x.objectName()[-1].isdigit()]
    assert [x.text() for x in acts] == ["&1 a&&b.lrc", "&2 b.lrc"]
    assert acts[0].toolTip() == plain.tip(a)
    # 新開的視窗照記住的清單
    win2 = window(qtbot, language, Settings(tmp_path / "config"))
    assert win2.recent.paths() == [str(a), str(b)]
    # 選了不存在的檔：拿掉並寫明
    b.unlink()
    win.recent.open(str(b))
    assert "找不到" in win.statusBar().currentMessage() and win.recent.paths() == [str(a)]
    # 選了存在的檔：開它
    win.recent.open(str(a))
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert win.document.session.path is not None
    # 清除清單
    menu.aboutToShow.emit()
    next(x for x in menu.actions() if x.objectName() == "file.recent.clear").trigger()
    assert win.recent.paths() == []


def test_recent_keeps_at_most_twenty(qtbot, language, tmp_path):
    win = window(qtbot, language)
    for i in range(25):
        win.recent.add(tmp_path / f"{i}.lrc")
    items = win.recent.paths()
    assert len(items) == 20 and items[0].endswith("24.lrc")
    menu = win.menus["menu.file.recent"]
    menu.aboutToShow.emit()
    texts = [x.text() for x in menu.actions() if x.objectName().startswith("file.recent.") and x.objectName()[-1].isdigit()]
    assert texts[0].startswith("&1 ") and texts[9].startswith("1&0 ") and texts[10].startswith("11 ")


@pytest.fixture
def seen(monkeypatch):
    out = []
    monkeypatch.setattr(helpmenu.Help, "run", staticmethod(lambda d: (out.append(d), QDialog.DialogCode.Rejected)[1]))
    return out


def test_shortcuts_list(qtbot, language, seen):
    win = window(qtbot, language)
    win.commands.action("help.shortcuts").trigger()
    d = seen[-1]
    assert d.objectName() == "dialog.shortcuts"
    text = d.text()
    groups = [d.tree.topLevelItem(i).text(0) for i in range(d.tree.topLevelItemCount())]
    assert groups == ["全域", "指令面（歌詞表、時間軸）", "打點模式中", "文字面板"]
    # 全域：開啟 Ctrl+O；指令面：合併單位 M；打點：F 或 J
    enter = helpmenu.mods("Ctrl") + ("↩" if sys.platform == "darwin" else "Enter")
    assert native("Ctrl+O") in text and "F 或 J" in text and enter in text
    surface = d.tree.topLevelItem(1)
    rows = {surface.child(k).text(0): surface.child(k).text(1) for k in range(surface.childCount())}
    assert rows.get("合併單位") == "M"
    glob = d.tree.topLevelItem(0)
    grows = {glob.child(k).text(0): glob.child(k).text(1) for k in range(glob.childCount())}
    # 方向鍵寫成箭頭、名稱不帶助記符
    assert all("(" not in n or "（" in n for n in grows) and "左鍵" not in text
    # 倒退是逗號（PV-134）；方向鍵寫成箭頭在打點模式那一組
    assert any(v.startswith(",") or v == "," for v in list(grows.values()) + list(rows.values()))
    d.copy_all()
    names = [a.objectName() for a in d.build_context_menu().actions()]
    assert names == ["help.list.copy"]


def test_platforms(qtbot, language, seen, monkeypatch):
    win = window(qtbot, language)
    monkeypatch.setattr(helpmenu, "current_platform", lambda: "windows")
    win.commands.action("help.platforms").trigger()
    d = seen[-1]
    assert d.objectName() == "dialog.platforms" and d.tree.topLevelItemCount() == 6
    first = d.tree.topLevelItem(0)
    assert first.text(0) == "Windows 11" and first.font(0).bold()
    assert not d.tree.topLevelItem(1).font(0).bold()
    assert helpmenu.current_platform.__name__ == "<lambda>"


@pytest.mark.parametrize(
    "lang, marker",
    [("zh-Hant-TW", "不會自行連線到網際網路"), ("ja", "自らインターネットに接続することはありません"), ("en", "No connections to the internet"), ("ko", "스스로 인터넷에 연결하지 않음")],
)
def test_privacy_notice_in_each_language(qtbot, language, seen, lang, marker):
    # 說明 ▸ 隱私說明：照介面語言顯示那一份；四份都寫到設定資料夾、作業系統自己記的、解除安裝
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.commands.action("help.privacy").trigger()
    d = seen[-1]
    assert d.objectName() == "dialog.privacy"
    text = d.text()
    assert marker in text
    assert "%LOCALAPPDATA%\\Karastella\\" in text and "LastVisitedPidlMRU" in text and "installed-adapters.json" in text
    # 產品名稱照 brand 代入（branding §1；測試不是官方建置：中性名稱），不留佔位、不出現開發代號
    assert not any(p in text for p in ("{app}", "{studio}", "{lyrics}")) and "kotonoha" not in text.lower()
    assert "Lyric Studio" in text and "Desktop Lyrics" in text and "karastella" in text


def test_privacy_files_match_each_other():
    # 四份的段落數一樣（改內容時四份一起改）
    from karastella_qt import privacy

    counts = {lang: privacy.path(lang).read_text(encoding="utf-8").count("\n\n") for lang in ("zh-Hant-TW", "ja", "en", "ko")}
    assert len(set(counts.values())) == 1, counts
    # 設定資料夾裡會記住路徑、檔名或你加的內容的，每一種語言都要寫到（settings §2 的表）
    for lang in counts:
        text = privacy.path(lang).read_text(encoding="utf-8")
        for name in ("karastella.toml", "cache", "dictionary", "fonts"):
            assert name in text, (lang, name)


def test_quick_start_uses_current_shortcuts(qtbot, language, monkeypatch):
    from karastella_studio import helpmenu
    from karastella_studio.app import build_main_window
    from PySide6.QtGui import QKeySequence

    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    seen = {}
    monkeypatch.setattr(helpmenu.Help, "run", staticmethod(lambda d: seen.setdefault("text", d.text())))
    # F1（HelpContents）：打得開使用手冊就不開說明視窗；沒有手冊時退回內建的說明
    opened = []
    monkeypatch.setattr(helpmenu.Help, "open_manual", staticmethod(lambda: opened.append(1) or True))
    assert win.commands.action("help.contents").shortcuts()
    win.commands.action("help.contents").trigger()
    assert opened == [1] and not seen
    monkeypatch.setattr(helpmenu.Help, "open_manual", staticmethod(lambda: False))
    win.commands.action("help.contents").trigger()
    text = seen["text"]
    for title in ("開檔與工作目錄", "打點", "切分與改字", "讀音與翻譯", "匯出"):
        assert title in text
    assert native("Ctrl+Shift+O") in text and native("Ctrl+T") in text and "實體鍵位" in text
    # 改了快捷鍵就照新的寫
    win.commands.action("tag.tapMode").setShortcut(QKeySequence("Ctrl+Shift+T"))
    seen.clear()
    win.commands.action("help.contents").trigger()
    assert native("Ctrl+Shift+T") in seen["text"]
