"""匯出的預設檔名＝音檔的主檔名、「桌面歌詞會找到」的提示（dialogs §3.1；studio-ui §2.5）。
比對用歌詞探索的同一個核心函式（`karastella.discovery_match`）。"""

from types import SimpleNamespace

import karastella
import pytest


def test_discovery_match_is_the_same_rule_as_discovery():
    assert karastella.discovery_match("Song.flac", "Song.lrc") == "exact"
    # 全形半形、大小寫、多餘的空白：完全相符（char-classes §8.4）
    assert karastella.discovery_match("ｓｏｎｇ  A.mp3", "SONG A.lrc") == "exact"
    assert karastella.discovery_match("Song (Live).flac", "Song.lrc") == "fuzzy"
    assert karastella.discovery_match("Song.flac", "Other.lrc") == "name"
    assert karastella.discovery_match("Song.flac", "Song.docx") == "ext"
    assert karastella.discovery_match("Song.flac", "Song.kra") == "exact"
    assert karastella.discovery_match("Song.flac", "Song.mine", ["mine"]) == "exact"


class FakeSettings:
    def __init__(self, values):
        self.values = values

    def load(self):
        from karastella_qt.settings import Loaded

        return Loaded("ok", self.values)


def exporter(tmp_path, audio_name, values=None, path=None):
    from karastella_studio.export import Exporter

    session = SimpleNamespace(path=path, audio=lambda: {"file_name": audio_name} if audio_name else None)
    doc = SimpleNamespace(session=session, plugins=None)
    win = SimpleNamespace(workdir=SimpleNamespace(path=tmp_path, usable=True), settings_store=FakeSettings(values or {}))
    return Exporter(win, doc)


def test_default_name_follows_the_audio(tmp_path):
    ex = exporter(tmp_path, "My Song.flac", path=str(tmp_path / "draft.ktnproj"))
    assert ex.default_path("a2") == tmp_path / "My Song.lrc"
    # 沒有音檔：用原檔名
    ex = exporter(tmp_path, None, path=str(tmp_path / "draft.ktnproj"))
    assert ex.default_path("a2") == tmp_path / "draft.lrc"


@pytest.mark.parametrize(("name", "values", "expect"), [
    ("My Song.lrc", {}, "會找到它。"),
    ("Other.lrc", {}, "主檔名和音檔"),
    ("My Song.docx", {}, "副檔名"),
    ("My Song (Live).lrc", {"discovery.fuzzy_match": False}, "模糊比對已關閉"),
    ("My Song.lrc", {"discovery.order": ["sidecar", "workdir"]}, "第 2 順位"),
    ("My Song.lrc", {"discovery.order": ["sidecar"]}, "已停用工作目錄"),
])
def test_lyrics_hint(tmp_path, name, values, expect):
    ex = exporter(tmp_path, "My Song.flac", values)
    assert expect in ex.lyrics_hint(tmp_path / name)


def test_hint_outside_the_top_level_and_without_audio(tmp_path):
    ex = exporter(tmp_path, "My Song.flac")
    assert "最上層" in ex.lyrics_hint(tmp_path / "sub" / "My Song.lrc")
    assert "尚無音檔" in exporter(tmp_path, None).lyrics_hint(tmp_path / "My Song.lrc")


def test_lyrics_falls_back_to_the_settings_defaults(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        # 規格的預設（settings §8.11）：模糊比對開著；設定畫面顯示的也是它
        assert lyr.conf("discovery.fuzzy_match") is True
        assert lyr.finder.order() == ["workdir", "sidecar", "folder", "embedded"]
    finally:
        lyr.close()


def test_conventions_page_opens_lyrics_settings(qtbot, cross_app_messages, tmp_path):
    from karastella_qt.settings import Settings
    from karastella_studio.app import build_main_window

    win = build_main_window(tmp_path / "config", settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    opts = win.options
    from karastella_studio.options import OptionsDialog

    dlg = OptionsDialog(opts)
    qtbot.addWidget(dlg)
    from PySide6.QtWidgets import QPushButton

    b = dlg.findChild(QPushButton, "options.button.lyricsClear")
    assert b is not None
    b.click()
    assert cross_app_messages["launched"][-1] == ("lyrics", ["--open-settings=general"])
