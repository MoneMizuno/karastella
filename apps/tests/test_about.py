"""說明 ▸ 關於（docs/design/branding.md §5）：名稱與版本從品牌模組取；開發版是非官方建置。"""

import pytest
from karastella_qt import brand
from karastella_studio import helpmenu, licenses
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog


@pytest.fixture
def seen(monkeypatch):
    out = []
    keep = staticmethod(lambda d: (out.append(d), QDialog.DialogCode.Rejected)[1])
    monkeypatch.setattr(helpmenu.Help, "run", keep)
    monkeypatch.setattr(licenses.Licenses, "run", keep)
    return out


@pytest.mark.parametrize(
    "lang, title, word",
    [
        ("zh-Hant-TW", "關於 Lyric Studio", "版本"),
        ("en", "About Lyric Studio", "Version"),
        ("ja", "Lyric Studio のバージョン情報", "バージョン"),
        ("ko", "Lyric Studio 정보", "버전"),
    ],
)
def test_about_shows_the_brand_and_version(qtbot, language, seen, lang, title, word):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.commands.action("help.about").trigger()
    d = seen[-1]
    assert d.objectName() == "dialog.about"
    assert d.windowTitle() == title
    # 測試不是官方建置：中性名稱、沒有中文名稱那一行、版本標「開發版」、說明這不是官方發行版
    assert d.name.text() == "Lyric Studio"
    assert d.chinese is None
    label, release = brand.version()
    assert not release
    assert d.version.text().startswith(word) and label in d.version.text()
    assert "Karastella" in d.build.text()


def test_about_buttons_open_licenses_and_privacy(qtbot, language, seen):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.commands.action("help.about").trigger()
    d = seen[-1]
    d.privacy.click()
    assert seen[-1].objectName() == "dialog.privacy"
    d.licenses.click()
    assert seen[-1].objectName() == "dialog.licenses"


@pytest.mark.parametrize(
    "lang, title, menu",
    [
        ("zh-Hant-TW", "關於 Desktop Lyrics", "關於 Desktop Lyrics(&A)"),
        ("en", "About Desktop Lyrics", None),
        ("ja", "Desktop Lyrics のバージョン情報", None),
        ("ko", "Desktop Lyrics 정보", None),
    ],
)
def test_lyrics_about_from_the_tray_menu(qtbot, language, tmp_path, monkeypatch, lang, title, menu):
    """桌面歌詞的關於：系統匣與右鍵選單「關於 {lyrics}」開同一個對話框，名稱與圖示是桌面歌詞的。"""
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    language(lang)
    seen = []
    monkeypatch.setattr(Lyrics, "run_dialog", staticmethod(lambda d: seen.append(d)))
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        a = lyr.reg.action("lyrics.about")
        if menu is not None:
            assert a.text() == menu
        a.trigger()
        d = lyr.about_dialog
        qtbot.addWidget(d)
        assert d.isVisible() and d.objectName() == "dialog.about" and d.app == "lyrics"
        assert d.windowTitle() == title
        assert d.name.text() == "Desktop Lyrics" and d.chinese is None
        # 再按一次不開第二個
        a.trigger()
        assert lyr.about_dialog is d
        # 兩個按鈕開授權與隱私說明（桌面歌詞沒有 Studio 的選單指令，直接給函式）
        d.privacy.click()
        d.licenses.click()
        assert [x.objectName() for x in seen] == ["dialog.privacy", "dialog.licenses"]
        d.close()
    finally:
        lyr.close()


def test_lyrics_settings_last_page_is_about(qtbot, language, tmp_path, monkeypatch):
    """桌面歌詞設定的最後一頁「關於」（藍圖 bp-lyrics-about-tab.png）：和系統匣的關於同一份內容、沒有「確定」。"""
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings
    from PySide6.QtWidgets import QDialogButtonBox

    language("zh-Hant-TW")
    seen = []
    monkeypatch.setattr(Lyrics, "run_dialog", staticmethod(lambda d: seen.append(d)))
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        dlg = lyr.open_settings("about")
        qtbot.addWidget(dlg)
        assert dlg.page_keys[-1] == "about"
        assert dlg.list.item(dlg.list.count() - 1).text() == "關於"
        assert dlg.list.currentRow() == dlg.list.count() - 1
        body = dlg.about
        assert body.app == "lyrics" and body.name.text() == "Desktop Lyrics" and body.chinese is None
        # 頁裡沒有自己的「確定」（用設定視窗的取消／確定）
        assert body.findChildren(QDialogButtonBox) == []
        body.privacy.click()
        body.licenses.click()
        assert [x.objectName() for x in seen] == ["dialog.privacy", "dialog.licenses"]
        dlg.reject()
    finally:
        lyr.close()
