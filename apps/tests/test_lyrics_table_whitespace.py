"""歌詞表的空白可視化（editor-design §2.1；看不見的東西用顯示輔助）。
文件是合成的（自己造的假名，不是歌詞）。"""

from karastella_qt.settings import Settings
from karastella_studio.app import build_main_window

# 「あ 」：單位裡有一個半形空白；「い　う」：全形空白
SONG = "[00:01.00]<00:01.00>あ <00:02.00>い　う<00:03.00>\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(SONG, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def grab(win):
    t = win.document.table
    t.viewport().repaint()
    return t.viewport().grab().toImage()


def test_toggle_and_style_follow_the_menu_and_options(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    act = win.commands.action("view.whitespace")
    assert act.isChecked() and table.units_delegate.whitespace == "dot"
    on = grab(win)
    act.setChecked(False)
    assert table.units_delegate.whitespace is None
    off = grab(win)
    # 真的有畫出不一樣的東西（空白的位置多了記號）
    assert on != off
    act.setChecked(True)
    # 選項改樣式：歌詞表跟著換
    assert win.options.write({"editor.whitespace_style": "box"})
    assert table.units_delegate.whitespace == "box"
    box = grab(win)
    assert box != on
    # 「不畫」＝和關掉一樣
    assert win.settings_store.save({"editor.whitespace_style": "none"}).ok
    win.textpanel._show_whitespace(True)
    assert table.units_delegate.whitespace is None


def test_startup_follows_the_show_whitespace_setting(qtbot, language, tmp_path):
    """啟動時照設定檔的 [editor] show_whitespace：關的就不勾、歌詞表不畫；沒寫時照預設開。"""
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    assert settings.save({"editor.show_whitespace": False}).ok
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    assert not win.commands.action("view.whitespace").isChecked()
    assert win.document.table.units_delegate.whitespace is None
    other = build_main_window(settings=Settings(tmp_path / "config2"))
    qtbot.addWidget(other)
    assert other.commands.action("view.whitespace").isChecked()
    assert other.document.table.units_delegate.whitespace == "dot"
