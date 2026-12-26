"""第一次啟動的說明（design/lyrics-ui §7；PV-90）：四個播放器都列出來、偵測只查存在與否、記住已顯示過、
工作目錄還沒設時請你選、記不住時寫明。"""

import sys
from pathlib import Path

import pytest


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    w = getattr(lyr, "welcome", None)
    if w is not None:
        w.close()
    lyr.close()


@pytest.mark.skipif(sys.platform != "win32", reason="播放器外掛第一次發行只有 Windows，偵測只查 Windows 的安裝位置")
def test_lists_all_four_players_and_detects_read_only(qtbot, lyr, monkeypatch):
    from karastella_lyrics import welcome

    seen = []

    def exists(p):
        seen.append(p)
        return Path(p).name == "foobar2000.exe"

    w = welcome.Welcome(lyr, exists=exists)
    qtbot.addWidget(w)
    names = [w.players.topLevelItem(i).text(0) for i in range(w.players.topLevelItemCount())]
    assert names == ["foobar2000", "AIMP", "Winamp", "VLC"]
    assert w.players.topLevelItem(0).text(1) == "已偵測到"
    assert w.players.topLevelItem(1).text(1).startswith("未偵測到")
    # 只查常見的安裝位置有沒有執行檔
    assert seen and all(Path(p).suffix == ".exe" for p in seen)


def test_shown_once_and_remembered(qtbot, lyr):
    from karastella_lyrics.welcome import shown_before

    assert not shown_before(lyr.settings)
    w = lyr.show_welcome()
    qtbot.addWidget(w)
    w.accept()
    assert shown_before(lyr.settings)
    # 其他介面狀態不被蓋掉
    state, _k, _d = lyr.settings.ui_state()
    assert state.get("lyrics_welcome_shown") is True


def test_workdir_choice_when_missing(qtbot, lyr, tmp_path):
    class Box:
        wd = None

        def reload(self):
            from karastella_qt import workdir as wdmod

            self.wd = wdmod.current(lyr.settings)

    lyr.workdir_box = Box()
    w = lyr.show_welcome()
    qtbot.addWidget(w)
    assert w.workdir_note is not None
    target = tmp_path / "work"
    target.mkdir()
    got = w.choose_workdir(pick=lambda _start: target)
    assert got is not None
    assert lyr.workdir_box.wd is not None and Path(lyr.workdir_box.wd.path) == target
    assert w.workdir_note.text() == "工作目錄已設定。"


def test_adapters_folder(tmp_path):
    from karastella_lyrics.welcome import adapters_dir

    prog = tmp_path / "studio"
    prog.mkdir()
    assert adapters_dir(prog) is None
    (tmp_path / "adapters").mkdir()
    assert adapters_dir(prog) == tmp_path / "adapters"
    (prog / "adapters").mkdir()
    assert adapters_dir(prog) == prog / "adapters"


def test_the_foobar2000_component_is_found_where_a_release_puts_it(qtbot, lyr, tmp_path, monkeypatch):
    """「用 foobar2000 開啟外掛檔」：發行版的外掛在 adapters\\foobar2000\\，開發版在最上層；都沒有時不能按、只複製資料夾。"""
    from karastella_lyrics import welcome
    from PySide6.QtWidgets import QApplication

    copied = []
    monkeypatch.setattr(type(QApplication.clipboard()), "setText", lambda _self, text: copied.append(Path(text)))
    monkeypatch.setattr(lyr, "program_dir", tmp_path, raising=False)
    folder, name = tmp_path / "adapters", welcome.PLUGIN_FILES["fb2k"]
    for sub in (None, "", welcome.PLUGIN_DIRS["fb2k"]):
        file = None if sub is None else folder / sub / name
        folder.mkdir(exist_ok=True)
        if file is not None:
            file.parent.mkdir(exist_ok=True)
            file.write_bytes(b"x")
        w = welcome.Welcome(lyr)
        qtbot.addWidget(w)
        assert w.component() == file and w.install.isEnabled() == (file is not None)
        w.copy_path()
        assert copied[-1] == (file or folder)
