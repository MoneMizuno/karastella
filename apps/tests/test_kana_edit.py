"""照假名編輯（先打樁再蓋、邊打樁邊蓋）。文件是合成的（不是歌詞）；用靜音的合成 WAV、音量 0。"""

from karastella_studio import autofill_intro
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog
from test_staking import add_ruby, open_window
from test_transport import make_wav, needs_output


def test_stake_first_enters_staking_on_the_reading(qtbot, language, tmp_path):
    """先打樁再蓋：讀音顯示切成雙行、時間軸的讀音列打開、進打樁模式、游標在讀音那一列。"""
    win = open_window(qtbot, language, tmp_path)
    add_ruby(win)
    reg = win.commands
    reg.action("tag.kanaEdit.stakeFirst").trigger()
    assert reg.action("view.reading.twoLine").isChecked()
    assert reg.action("view.timeline.lanes.reading").isChecked()
    assert win.staking.active and win.staking.cursor[2] == "reading"
    assert "先打樁再蓋" in win.statusBar().currentMessage()
    win.staking.exit()


def test_stake_first_needs_lyrics(qtbot, language):
    from karastella_studio.app import build_main_window

    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.commands.action("tag.kanaEdit.stakeFirst").trigger()
    assert not win.staking.active and "沒有可依假名編輯的歌詞" in win.statusBar().currentMessage()


@needs_output
def test_cut_while_tapping_cuts_the_first_mora(qtbot, language, tmp_path, monkeypatch):
    """邊打樁邊蓋：進打點模式、對象 4；Shift＋打點鍵把游標那一站的第一拍切出來再蓋（一步復原）。"""
    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(lambda d: QDialog.DialogCode.Rejected))
    win = open_window(qtbot, language, tmp_path)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 8.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    track, line = add_ruby(win)
    s, table, tap = win.document.session, win.document.table, win.tapping
    win.editing.on_click(track, line, 0)
    table.setFocus()
    win.commands.action("tag.kanaEdit.cutWhileTapping").trigger()
    assert tap.active and tap.target == "kana"
    assert "邊打樁邊蓋" in win.statusBar().currentMessage()
    first = [t for w, t, _x, _u in s.kana_stations(track, line)[0] if w == 0]
    assert first == ["さいこう"]
    # 待命時 Shift＋F：切出「さ」再蓋（蓋的是播放頭）
    qtbot.keyClick(table, Qt.Key.Key_F, Qt.KeyboardModifier.ShiftModifier)
    parts = [t for w, t, _x, _u in s.kana_stations(track, line)[0] if w == 0]
    assert parts == ["さ", "いこう"]
    win.commands.action("edit.undo").trigger()
    parts = [t for w, t, _x, _u in s.kana_stations(track, line)[0] if w == 0]
    assert parts == ["さいこう"]
    tap.exit_mode()
