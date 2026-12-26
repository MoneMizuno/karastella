"""打樁模式。文件是合成的（不是歌詞）。"""

from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_UNITS, STAKE_ROLE
from PySide6.QtCore import Qt
from test_transport import make_wav, needs_output

SONG = "[00:01.00]<00:01.00>最高<00:02.00>潮<00:03.00>\n[00:04.00]<00:04.00>あい<00:05.00>\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(SONG, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def add_ruby(win):
    """第 1 行「最高」加讀音「さいこう」（輸入ルビ的綁定；還沒分段）。"""
    s = win.document.session
    r = s.rows(0, 1)[0]
    win.editing.on_click(r[1], r[2], 0)
    assert s.ruby_target()["text"] == "最高"
    plan = s.ruby_plan(0, 2, "さいこう", None)
    win.editing._apply(s.reading_commit(plan["revision"]))
    s.tap_set_whole_readings(True)
    return r[1], r[2]


def key(qtbot, table, k, mods=Qt.KeyboardModifier.NoModifier):
    qtbot.keyClick(table, k, mods)


def test_stake_reading_and_text(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    reg, table, s = win.commands, win.document.table, win.document.session
    track, line = add_ruby(win)
    assert [x[1] for x in s.kana_stations(track, line)[0]][:1] == ["さいこう"]
    action = reg.action("tag.stakeMode")
    assert [k.toString() for k in action.shortcuts()] == ["Ctrl+Shift+T"]
    table.setFocus()
    key(qtbot, table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier)
    st = win.staking
    assert st.active and action.isChecked()
    assert table.model().index(0, COL_UNITS).data(STAKE_ROLE) == ("text", 0, 0)
    # Tab：換到讀音；→ 兩次＝「こ」前面；Enter 打樁
    key(qtbot, table, Qt.Key.Key_Tab)
    key(qtbot, table, Qt.Key.Key_Right)
    key(qtbot, table, Qt.Key.Key_Right)
    assert st.cursor[2:] == ("reading", 0, 2)
    key(qtbot, table, Qt.Key.Key_Return)
    assert [x[1] for x in s.kana_stations(track, line)[0]][:2] == ["さい", "こう"]
    assert s.reading_cuts(track, line) == [(0, 0, [2], False)]
    assert s.dirty
    # 讀音的樁也進復原：Ctrl+Z 拿掉、重做打回來
    reg.action("edit.undo").trigger()
    assert s.reading_cuts(track, line) == []
    assert "樁" in reg.action("edit.redo").text()
    reg.action("edit.redo").trigger()
    assert s.reading_cuts(track, line) == [(0, 0, [2], False)]
    # 打點鍵（F）也能打；再按一次拿掉
    key(qtbot, table, Qt.Key.Key_F)
    assert s.reading_cuts(track, line) == []
    key(qtbot, table, Qt.Key.Key_F)
    # 原文：Tab 回到原文，→ 一次＝「高」前面，打樁＝分割單位
    key(qtbot, table, Qt.Key.Key_Tab)
    key(qtbot, table, Qt.Key.Key_Right)
    assert st.cursor[2:] == ("text", 0, 1)
    key(qtbot, table, Qt.Key.Key_Return)
    units = [u[1] for u in s.rows(0, 1)[0][7]]
    assert units == ["最", "高", "潮"], units
    assert st.cursor[2:] == ("text", 1, 0)
    # 單位的開頭打樁＝和前一個單位合併；Ctrl+Z 一次回去
    key(qtbot, table, Qt.Key.Key_Return)
    assert [u[1] for u in s.rows(0, 1)[0][7]] == ["最高", "潮"]
    reg.action("edit.undo").trigger()
    assert [u[1] for u in s.rows(0, 1)[0][7]] == ["最", "高", "潮"]
    # ↓ 換行；Esc 離開
    key(qtbot, table, Qt.Key.Key_Down)
    assert st.cursor[1] != line
    key(qtbot, table, Qt.Key.Key_Escape)
    assert not st.active and not action.isChecked()
    assert table.model().index(0, COL_UNITS).data(STAKE_ROLE) is None


def test_reading_stakes_are_saved_in_the_project(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    track, line = add_ruby(win)
    s.toggle_reading_stake(track, line, 0, 0, 2)
    p = tmp_path / "song.ktnproj"
    s.save(str(p), str(tmp_path))
    assert not s.dirty
    import karastella

    back = karastella.Session.open(str(p))
    r = back.rows(0, 1)[0]
    assert back.reading_cuts(r[1], r[2]) == [(0, 0, [2], False)]


@needs_output
def test_switching_between_stake_and_tap_keeps_the_place(qtbot, language, tmp_path, monkeypatch):
    """打點 ↔ 打樁換模式時游標接在同一個字（照全假名打點：沒有讀音的「ありがとう」一個假名一站）。"""
    from karastella_qt.settings import Settings
    from karastella_studio import autofill_intro
    from PySide6.QtWidgets import QDialog

    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(lambda d: QDialog.DialogCode.Rejected))
    language("zh-Hant-TW")
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text("[00:01.00]<00:01.00>ありがとう<00:03.00>\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    win.document.table.setFocus()
    tap, st, s = win.tapping, win.staking, win.document.session
    tap.enter_mode()
    tap.set_target("kana")
    track, line = s.selection[:2]
    # 打點游標在「が」→ 打樁游標落在「が」前面
    tap.click(track, line, ("kana", 2))
    st.enter()
    assert not tap.active and st.cursor[2:] == ("text", 0, 2)
    # 打樁游標移到「と」前面 → 回到打點（4）：打點游標在「と」
    st.move(1)
    st.back_to_tap("kana")
    assert tap.active and not st.active and tuple(s.selection[2]) == ("kana", 3)
    tap.exit_mode()
