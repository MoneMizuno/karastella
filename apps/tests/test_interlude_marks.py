"""這一首的間奏設定（歌詞 ▸ 標註 ▸ 間奏 ▸）：空白行標是／不是間奏、這首的門檻；存在專案檔與這首記住的
設定（不寫進歌詞檔）、預覽跟著、桌面歌詞那一側讀得到。文件是合成的句子（不是歌詞）。"""

import json

from karastella_studio.app import build_main_window
from karastella_studio.interlude import record_has_content

# 第 2 行是空白行（到下一句 2 秒，不到預設的門檻）；第 4 行是空白行（到下一句 20 秒）
TEXT = (
    "[00:01.00]<00:01.00>あ<00:01.40>い<00:02.00>\n"
    "[00:02.00]\n"
    "[00:04.00]<00:04.00>う<00:04.40>え<00:05.00>\n"
    "[00:05.00]\n"
    "[00:25.00]<00:25.00>お<00:26.00>\n"
)
HINT = {"hint_intro": [], "hint_interlude": ["MID"], "hint_outro": []}


def open_with_settings(qtbot, language, tmp_path, name="song.lrc"):
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    config = tmp_path / "config"
    settings = Settings(config)
    win = build_main_window(config_dir=config, settings=settings)
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    # 工作目錄和設定資料夾分開（設定資料夾在工作目錄裡時，沙箱不讓專案寫在那裡）
    wd = tmp_path / "wd"
    wd.mkdir(exist_ok=True)
    p = wd / name
    if not p.exists():
        p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.workdir = type("W", (), {"path": wd, "usable": True})()
    return win, settings


def main_rows(s):
    return [r for r in s.rows(0, s.row_count()) if r[0] == "main"]


def select_main(s, k, station="head"):
    r = main_rows(s)[k]
    s.select(r[1], r[2], station)


def texts(s, t, gap=5000):
    scene, _lo, _hi = s.display_scene(t, interlude_gap_ms=gap, **HINT)
    return [r["units"][0]["runs"][0]["text"] if r["units"] and r["units"][0]["runs"] else "" for r in json.loads(scene)["rows"]]


def record_of(s, settings):
    return settings.record("lyrics", json.loads(s.song_record_key()))


def test_marks_need_a_blank_line_and_follow_into_the_display(qtbot, language, tmp_path):
    win, settings = open_with_settings(qtbot, language, tmp_path)
    s = win.document.session
    reg = win.commands
    menu = win.menus["menu.lyric.mark.interlude"]
    # 有字的行：三項停用
    select_main(s, 0)
    menu.aboutToShow.emit()
    assert not reg.action("lyric.mark.interlude.yes").isEnabled()
    # 空白行：可以標；預設是自動判斷
    select_main(s, 1)
    menu.aboutToShow.emit()
    assert reg.action("lyric.mark.interlude.yes").isEnabled()
    assert reg.action("lyric.mark.interlude.auto").isChecked()
    assert texts(s, 3000)[0] != "MID"
    reg.action("lyric.mark.interlude.yes").trigger()
    assert reg.action("lyric.mark.interlude.yes").isChecked()
    assert s.dirty and "●" in win.windowTitle()
    # 標「是」：不到門檻也算間奏（預覽用同一個 session，核心套進標記）
    assert texts(s, 3000)[0] == "MID"
    # 不進復原歷史
    assert not reg.action("edit.undo").isEnabled()
    # 長的那一段標「不是」：不顯示提示
    select_main(s, 3)
    reg.action("lyric.mark.interlude.no").trigger()
    assert texts(s, 15_000)[0] != "MID"
    rec = record_of(s, settings)
    assert rec["interlude"] == [{"at": 2000, "interlude": True}, {"at": 5000, "interlude": False}]
    # 改回自動判斷：紀錄裡只剩一項
    reg.action("lyric.mark.interlude.auto").trigger()
    assert record_of(s, settings)["interlude"] == [{"at": 2000, "interlude": True}]
    assert texts(s, 15_000)[0] == "MID"


def test_song_gap_is_remembered_and_used_by_the_preview(qtbot, language, tmp_path):
    win, settings = open_with_settings(qtbot, language, tmp_path)
    s = win.document.session
    reg = win.commands
    win.menus["menu.lyric.mark.interludeGap"].aboutToShow.emit()
    assert reg.action("lyric.mark.interludeGap.default").isChecked()
    reg.action("lyric.mark.interludeGap.20").trigger()
    assert s.interlude_gap() == 20000
    assert reg.action("lyric.mark.interludeGap.20").isChecked()
    assert win.preview._timing()["interlude_gap_ms"] == 20000
    assert record_of(s, settings)["interlude_gap_ms"] == 20000
    # 再開一次同一個檔：照紀錄（不算未存變更）
    win2, _ = open_with_settings(qtbot, language, tmp_path)
    s2 = win2.document.session
    assert s2.interlude_gap() == 20000 and not s2.dirty
    reg.action("lyric.mark.interludeGap.default").trigger()
    assert s.interlude_gap() is None
    assert record_of(s, settings) is None
    assert not record_has_content({})


def test_singer_colors_follow_into_the_record(qtbot, language, tmp_path):
    """「管理演唱者」改的顏色記進這首記住的設定（singer-display §3.4）：再開同一個歌詞檔就是那個顏色；復原也跟著。"""
    wd = tmp_path / "wd"
    wd.mkdir()
    (wd / "sing.lrc").write_text("[00:01.00]甲：あ\n[00:03.00]乙：い\n", encoding="utf-8")
    win, settings = open_with_settings(qtbot, language, tmp_path, name="sing.lrc")
    s = win.document.session
    names = [x[1] for x in s.singers()]
    assert names == ["甲", "乙"]
    sid, name, reading, _color, kind = s.singers()[1]
    win.marks.apply(lambda x: x.edit_singer(sid, name, reading=reading, color="#12ab34", kind=kind))
    assert record_of(s, settings)["singer_colors"] == {"乙": "#12ab34"}
    win2, _ = open_with_settings(qtbot, language, tmp_path, name="sing.lrc")
    s2 = win2.document.session
    assert [x[3] for x in s2.singers()] == [None, "#12ab34"] and not s2.dirty
    win.commands.action("edit.undo").trigger()
    assert record_of(s, settings) is None


def test_marks_are_saved_in_the_project_not_in_the_lyrics(qtbot, language, tmp_path):
    win, settings = open_with_settings(qtbot, language, tmp_path)
    s = win.document.session
    select_main(s, 1)
    # 選單打開時才更新能不能按（實際操作一定先打開選單）
    win.menus["menu.lyric.mark.interlude"].aboutToShow.emit()
    win.commands.action("lyric.mark.interlude.yes").trigger()
    assert s.dirty
    proj = tmp_path / "wd" / "song.ktnproj"
    assert win.document._save_to(proj)
    assert not s.dirty
    # 歌詞檔本身沒變（不寫進 LRC）
    assert (tmp_path / "wd" / "song.lrc").read_text(encoding="utf-8") == TEXT
    # 專案檔裡有：拿掉紀錄再開專案，照專案的
    assert settings.forget("lyrics", json.loads(s.song_record_key())).ok
    win2, _ = open_with_settings(qtbot, language, tmp_path, name="song.ktnproj")
    s2 = win2.document.session
    select_main(s2, 1)
    assert s2.interlude_state() == (True, False)
    assert not s2.dirty


def test_marks_show_in_the_singer_column(qtbot, language, tmp_path):
    """歌詞表的演唱者欄看得到空白行的標記（PV-111）。"""
    from karastella_studio.lyrics_table import COL_SINGER

    win, _settings = open_with_settings(qtbot, language, tmp_path)
    s = win.document.session
    reg = win.commands
    model = win.document.table.model_
    target = main_rows(s)[1]
    blank = s.row_of(target[1], target[2])

    def cell():
        return model.data(model.index(blank, COL_SINGER))

    menu = win.menus["menu.lyric.mark.interlude"]
    before = cell()
    select_main(s, 1)
    menu.aboutToShow.emit()
    menu.aboutToShow.emit()
    reg.action("lyric.mark.interlude.yes").trigger()
    assert cell() not in (before, "", None) and cell() != "—"
    yes_text = cell()
    menu.aboutToShow.emit()
    reg.action("lyric.mark.interlude.no").trigger()
    assert cell() not in (yes_text, before, "", None)
    menu.aboutToShow.emit()
    reg.action("lyric.mark.interlude.auto").trigger()
    assert cell() == before
