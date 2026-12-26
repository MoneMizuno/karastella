"""外部字串的注入測試（design/lyrics-ui §9.1、§12；robustness-and-safety §3、§8；PV-92）。

曲名、播放器名稱、歌詞檔名、樣式包的名稱、作者、說明、附的字型的家族名裡帶 `&`、`<b>`、換行、雙向控制字元、很長的字串：每個管道都照 §9.1 顯示——
桌面上的字一律純文字、系統匣提示截斷到約 127 字、動態選單的 `&` 寫成 `&&`、曲名與播放器名稱用隔離字元包起來、
檔名裡的雙向控制字元以可見符號顯示、換行收成一行。合成的字串，不是歌詞。
"""

import pytest

EVIL_TITLE = "<b>Bold</b> & <i>x</i>\nsecond line\r\u202eevil" + "長" * 400
EVIL_PLAYER = "Play&er <b>\n\u202e"
EVIL_FILE = "D:\\music\\song\u202eclr.lrc"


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
    lyr.close()


def test_helpers():
    from karastella_lyrics.app import FSI, PDI, isolate, one_line, visible_bidi

    assert one_line("a\nb\r\nc\td\u2028e") == "a b c d e"
    assert len(one_line("x" * 1000)) == 300 and one_line("x" * 1000).endswith("…")
    assert isolate("a\nb") == FSI + "a b" + PDI
    assert visible_bidi("song\u202eclr.lrc") == "song\u3014U+202E\u3015clr.lrc"
    # 正常的阿拉伯文、希伯來文名稱不動（只換控制字元）
    assert visible_bidi("\u0623\u063a\u0646\u064a\u0629.lrc") == "\u0623\u063a\u0646\u064a\u0629.lrc"


def test_title_player_and_file_in_every_channel(qtbot, lyr):
    from karastella_lyrics.app import FSI, TOOLTIP_MAX
    from karastella_lyrics.finder import Result

    lyr.song = {"title": EVIL_TITLE, "path": "D:\\music\\song.flac"}
    lyr.source.list = [{"conn": 1, "player": EVIL_PLAYER, "number": 1, "player_version": "1\n2", "adapter_version": "<b>"}]
    lyr.source.active_conn = 1
    lyr.result = Result("ok", lyr.song, candidate={"layer": "workdir", "path": EVIL_FILE})
    # 系統匣的提示：純文字、截斷
    lyr.update_status()
    assert len(lyr.status) <= TOOLTIP_MAX
    lines = lyr.status_lines()
    assert all("\n" not in x and "\r" not in x for x in lines)
    assert any(FSI in x for x in lines)
    joined = "".join(lines)
    assert "\u202e" not in joined.replace(FSI, "") or "U+202E" in joined
    # 桌面上的曲名一行（閒置時淡色顯示）：純文字、沒有換行
    lyr.idle_view()
    msg = lyr.overlay.host.root.property("scene").get("message")
    assert "\n" not in msg and "<b>Bold</b>" in msg
    # 控制面板的狀態：純文字
    p = lyr.show_panel()
    qtbot.addWidget(p)
    from PySide6.QtCore import Qt

    assert p.lines.textFormat() == Qt.TextFormat.PlainText
    # 動態選單（來源播放器）：& 寫成 &&、隔離字元
    from karastella_lyrics import menus
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate
    from PySide6.QtWidgets import QMenu

    m = QMenu()
    subs = {}
    fill_menu(m, menus.l1(translate), lyr.reg, dynamic=("menu.lyrics.source", "menu.lyrics.screen", "menu.lyrics.skin"), menus=subs)
    lyr._fill_dynamic(subs)
    texts = [a.text() for a in subs["menu.lyrics.source"].actions()]
    assert any("Play&&er" in t and FSI in t and "\n" not in t for t in texts)
    # 設定畫面的播放器清單與最近的錯誤
    lyr.on_adapter_log(EVIL_PLAYER, "error", "c\nx", "<b>m</b>\n" + "y" * 1000)
    dlg = lyr.open_settings("players")
    qtbot.addWidget(dlg)
    row = dlg.player_tree.topLevelItem(0)
    assert "\n" not in row.text(0) and FSI in row.text(0) and "\n" not in row.text(2)
    err = dlg.errors.topLevelItem(0)
    assert "\n" not in err.text(2) and "\n" not in err.text(3) and len(err.text(3)) <= 300
    # 改選歌詞的候選：檔名裡的雙向控制字元以可見符號顯示
    label = lyr._candidate_label({"layer": "workdir", "path": EVIL_FILE})
    assert "\u202e" not in label and "U+202E" in label


def test_qml_text_is_plain_text():
    """桌面上的字（Qt Quick Text）一律明確指定 PlainText（預設的 AutoText 會解讀 HTML）。"""
    import re
    from pathlib import Path

    root = Path(__file__).resolve().parents[2] / "apps" / "karastella_qt" / "render"
    for qml in root.glob("*.qml"):
        src = qml.read_text(encoding="utf-8")
        # 每一個 Text { ... } 區塊都要有 textFormat: Text.PlainText
        for m in re.finditer(r"\bText \{", src):
            block = src[m.end(): m.end() + 600]
            assert "textFormat: Text.PlainText" in block, (qml.name, src[m.start(): m.start() + 120])


def evil_skin(folder, name, author, description):
    """TOML 的 \\u 跳脫寫控制與雙向字元（檔案本身是乾淨的 UTF-8）。"""
    def esc(t):
        return "".join(c if 0x20 <= ord(c) < 0x7F and c not in '"\\' else f"\\u{ord(c):04x}" for c in t)

    folder.mkdir(parents=True)
    (folder / "skin.toml").write_text(
        f'[skin]\nformat = 1\nname = "{esc(name)}"\nauthor = "{esc(author)}"\ndescription = "{esc(description)}"\n'
        "[overlay]\nopacity = 80\n",
        encoding="utf-8",
    )


def test_skin_strings_in_every_channel(qtbot, qapp, tmp_path):
    """樣式包的名稱、作者、說明、字型家族名、資料夾名：系統匣、設定畫面的清單與說明、匯入的驗證結果。"""
    from karastella_lyrics import menus
    from karastella_lyrics.app import FSI, PDI, Lyrics
    from karastella_lyrics.settings_dialog import SkinImport
    from karastella_qt import skinpack
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate
    from karastella_qt.settings import Settings
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QMenu

    work = tmp_path / "work"
    skins = work / "skins"
    evil_skin(skins / "Evil‮abc", "<b>&Bold</b> ‮evil", "<i>a&b</i>⁧", "<b>x</b> & " + "長" * 200)
    # 控制字元（換行）在名稱裡：核心拒絕整個樣式包；說明太長：那一項略過
    evil_skin(skins / "Ctl", "two\nlines", "ok", "ok")
    evil_skin(skins / "Long", "Long", "ok", "y" * 300)
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=work, tray=False)
    lyr.explain_panel_close = False
    try:
        entries = {e.folder.name: e for e in lyr.skin_list() if not e.builtin}
        evil = entries["Evil‮abc"]
        assert evil.view is not None and entries["Ctl"].view is None
        assert entries["Long"].view is not None and not entries["Long"].view.get("description")
        assert any(n.get("code") == "skin.value_ignored" for n in entries["Long"].view["notes"])
        # 系統匣：& 寫成 &&、隔離字元包起來、一行
        m = QMenu()
        subs = {}
        fill_menu(m, menus.l1(translate), lyr.reg, dynamic=("menu.lyrics.source", "menu.lyrics.screen", "menu.lyrics.skin"), menus=subs)
        lyr._fill_dynamic(subs)
        texts = [a.text() for a in subs["menu.lyrics.skin"].actions()]
        t = next(x for x in texts if "Bold" in x)
        assert "&&Bold" in t and t.startswith(FSI) and PDI in t and "\n" not in t
        # 設定畫面：清單隔離、說明是純文字、字型家族名隔離、資料夾路徑的雙向控制字元看得見
        dlg = lyr.open_settings("skins")
        qtbot.addWidget(dlg)
        row = [e.id for e in dlg.skin_entries].index(evil.id)
        dlg.skin_list.setCurrentRow(row)
        assert FSI in dlg.skin_list.item(row).text()
        assert dlg.skin_info.textFormat() == Qt.TextFormat.PlainText
        info = dlg.skin_info.text()
        assert FSI + "<i>a&b</i>" in info and "<b>x</b> &" in info
        assert "U+202E" in info.splitlines()[-1] and "‮" not in info.splitlines()[-1]
        evil.view["fonts"] = [{"file": "f.ttf", "family": "<b>Fam&ily</b>"}]
        info = dlg._skin_text(evil)
        assert FSI + "<b>Fam&ily</b>" + PDI in info
        # 匯入的驗證結果：純文字
        box = SkinImport(dlg, evil, skinpack.folder_name("Evil‮abc"), dlg.skin_entries)
        qtbot.addWidget(box)
        assert box.result.textFormat() == Qt.TextFormat.PlainText
        dlg.reject()
    finally:
        lyr.close()
