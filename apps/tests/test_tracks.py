"""軌的指令：新增、軌設定、刪除目前軌、配對到行（studio-ui §1.9；design/dialogs §6）。
對話框不真的叫出來：把 `Tracks.run`、`Segmenting.run` 換掉。樣本是自動分軌的合成樣本（主歌詞＋翻譯，不是歌詞）。"""

import re
import shutil
from pathlib import Path

import pytest
from karastella_studio import segmenting, tracks
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel

SAMPLE = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def open_window(qtbot, language, tmp_path, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    shutil.copy(SAMPLE, p)
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def kinds(win):
    return [lane[1] for lane in win.document.session.timeline_lanes()]


def rows(win, kind):
    s = win.document.session
    return [r for r in s.rows(0, s.row_count()) if r[0] == kind]


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(tracks.Tracks, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def test_add_track_settings_and_refusals(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    assert kinds(win) == ["main", "translation"]

    def add(d):
        assert d.scheme.isHidden()
        d.name.setText("和聲")
        d.order.setValue(1)
        return QDialog.DialogCode.Accepted

    run["answer"] = add
    reg.action("lyric.track.addSimultaneous").trigger()
    # 排序 1：放在第一條非主軌
    assert kinds(win) == ["main", "simultaneous", "translation"]
    assert "新增軌" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert kinds(win) == ["main", "translation"]
    # 語言標籤不合格：狀態列說明、不新增
    def bad(d):
        d.lang.setText("中文")
        return QDialog.DialogCode.Accepted

    run["answer"] = bad
    reg.action("lyric.track.addRomanization").trigger()
    assert "語言標籤" in win.statusBar().currentMessage() and kinds(win) == ["main", "translation"]
    # 選在主歌詞：軌設定是主軌（種類固定、沒有排序），刪除停用
    m = rows(win, "main")[0]
    win.editing.on_click(m[1], m[2], "head")
    assert not reg.action("lyric.track.delete").isEnabled() and not reg.action("lyric.pairTo").isEnabled()

    def main_settings(d):
        assert not d.role.isEnabled() and d.order.isHidden()
        d.lang.setText("ja")
        return QDialog.DialogCode.Accepted

    run["answer"] = main_settings
    reg.action("lyric.track.settings").trigger()
    assert s.track_spec()["lang"] == "ja"
    # 選在翻譯列：軌設定改成羅馬字（拼寫系統）
    t = rows(win, "translation")[0]
    win.editing.on_click(t[1], t[2], "head")
    assert reg.action("lyric.track.delete").isEnabled() and reg.action("lyric.pairTo").isEnabled()

    def to_roman(d):
        d.role.setCurrentIndex(d.role.findData("romanization"))
        assert not d.scheme.isHidden()
        d.scheme.setCurrentText("pinyin")
        return QDialog.DialogCode.Accepted

    run["answer"] = to_roman
    reg.action("lyric.track.settings").trigger()
    assert kinds(win) == ["main", "romanization"] and s.track_spec()["scheme"] == "pinyin"
    # 改回翻譯：拼寫系統會拿掉 → 先給你看（取消就不改）
    def back(d):
        # 第二個是影響預覽：照套用
        if d.objectName() == "dialog.track":
            d.role.setCurrentIndex(d.role.findData("translation"))
        return QDialog.DialogCode.Accepted

    n = len(run["seen"])
    run["answer"] = back
    reg.action("lyric.track.settings").trigger()
    preview = run["seen"][-1]
    assert len(run["seen"]) == n + 2 and preview.objectName() == "dialog.impact"
    assert kinds(win) == ["main", "translation"]


def test_delete_current_track_and_pair(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    mains = rows(win, "main")
    t0, t1 = rows(win, "translation")[:2]
    # 配對到行：第二行的翻譯改配對到第一行；原本配對第一行的會改成不配對（對話框先寫明）
    win.editing.on_click(t1[1], t1[2], "head")

    def pair(d):
        d.target.setCurrentIndex(d.target.findData(mains[0][2]))
        assert "#1" in d.note.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = pair
    reg.action("lyric.pairTo").trigger()
    assert s.line_pair(t1[1], t1[2]) == mains[0][2] and s.line_pair(t0[1], t0[2]) is None
    assert "配對到行" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert s.line_pair(t1[1], t1[2]) == mains[1][2]
    # 刪除目前軌：確認對話框寫明行數；取消不刪；刪了選取回到所屬的主歌詞行
    win.editing.on_click(t1[1], t1[2], "head")
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.track.delete").trigger()
    dlg = run["seen"][-1]
    assert dlg.objectName() == "dialog.trackDelete" and dlg.cancel.isDefault()
    assert kinds(win) == ["main", "translation"]
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.track.delete").trigger()
    assert kinds(win) == ["main"]
    assert s.selection[:2] == (mains[1][1], mains[1][2])
    reg.action("edit.undo").trigger()
    assert kinds(win) == ["main", "translation"]


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_dialog_mnemonics_are_unique(qtbot, language, tmp_path, lang):
    win = open_window(qtbot, language, tmp_path, lang)
    s = win.document.session
    main = [(r[2], r[3], "x") for r in rows(win, "main")]
    for d in (
        tracks.TrackDialog(win, "romanization", 1),
        tracks.TrackDialog(win, "simultaneous", 1, moving=True),
        tracks.TrackDialog(win, "main", 0, spec=s.track_spec()),
        tracks.DeleteDialog(win, "x", 1, 1, 2),
        tracks.PairDialog(win, s, main, None),
    ):
        qtbot.addWidget(d)
        keys = []
        for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
            m = re.search(r"&([^&\s])", w.text())
            if m:
                keys.append(m.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, d.objectName(), keys)


def test_translation_row_menu(qtbot, language, tmp_path):
    """S5：翻譯列的右鍵選單有配對到行與軌 ▸。"""
    from karastella_studio.context_menus import TRANSLATION, build

    win = open_window(qtbot, language, tmp_path)
    t = rows(win, "translation")[0]
    win.editing.on_click(t[1], t[2], "head")
    ids = [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in build(win, TRANSLATION).actions() if not a.isSeparator()]
    assert ids == ["lyric.editLine", "lyric.deleteLine", "menu.lyric.moveToTrack", "lyric.pairTo", "menu.lyric.track", "menu.view.translation"]
    sub = win.menus["menu.lyric.track"]
    names = [a.objectName() for a in sub.actions() if not a.isSeparator()]
    assert names[:3] == ["lyric.track.addTranslation", "lyric.track.addRomanization", "lyric.track.addSimultaneous"]
    assert "lyric.track.settings" in names and "lyric.track.delete" in names


def move_menu(win):
    """叫出「移到軌 ▸」（aboutToShow 填內容）：回傳項目的 objectName（分隔線是 None）。"""
    menu = win.menus["menu.lyric.moveToTrack"]
    menu.aboutToShow.emit()
    return [None if a.isSeparator() else a.objectName() for a in menu.actions()]


def test_move_to_track_applies_directly_and_undoes(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    mains = rows(win, "main")
    t1 = rows(win, "translation")[1]
    win.editing.on_click(t1[1], t1[2], "head")
    # 子選單：其他的軌（這裡只有主軌）、分隔線、新的軌…
    assert move_menu(win) == [f"lyric.moveToTrack.{mains[0][1]}", None, "lyric.moveToTrack.new"]
    n = len(run["seen"])
    win.menus["menu.lyric.moveToTrack"].actions()[0].trigger()
    # 沒有丟失、也不用選：不開對話框，直接套用；照時間插在第二行主歌詞後面
    assert len(run["seen"]) == n
    order = [r[2] for r in rows(win, "main")]
    assert order == [mains[0][2], mains[1][2], t1[2], mains[2][2], mains[3][2]]
    assert s.selection[:2] == (mains[0][1], t1[2])
    assert "移到軌" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert [r[2] for r in rows(win, "main")] == [r[2] for r in mains]
    assert s.line_pair(t1[1], t1[2]) == mains[1][2]
    # 選在主歌詞：子選單是其他的軌，照軌的排序（隱藏的軌也列）
    win.editing.on_click(mains[0][1], mains[0][2], "head")
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.track.addSimultaneous").trigger()
    sim = s.track_list()[-1][0]
    win.editing.on_click(mains[0][1], mains[0][2], "head")
    assert move_menu(win) == [f"lyric.moveToTrack.{t1[1]}", f"lyric.moveToTrack.{sim}", None, "lyric.moveToTrack.new"]
    # 打點模式中停用（打點模式要音訊：直接看 update_enabled 的結果）
    reg.action("tag.tapMode").blockSignals(True)
    reg.action("tag.tapMode").setChecked(True)
    reg.action("tag.tapMode").blockSignals(False)
    win.tracks.update_enabled()
    assert not win.menus["menu.lyric.moveToTrack"].menuAction().isEnabled()
    assert not reg.action("lyric.moveToTrack.new").isEnabled()


def test_move_to_new_track_preview_cancel_and_choices(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    mains = rows(win, "main")
    t1 = rows(win, "translation")[1]
    win.editing.on_click(mains[1][1], mains[1][2], "head")
    seen = {}

    def answer(d):
        if d.objectName() == "dialog.track":
            # 從「新的軌…」開啟：種類預設同時歌詞，按鈕是新增並移過去
            assert d.role.currentData() == "simultaneous" and "新增並移過去" in d.ok.text()
            return QDialog.DialogCode.Accepted
        seen["preview"] = d
        return seen.get("answer", QDialog.DialogCode.Rejected)

    run["answer"] = answer
    reg.action("lyric.moveToTrack.new").trigger()
    # 第二行主歌詞和別的行不重疊 → 不配對；它的翻譯改不過去 → 先開影響預覽；取消時新的軌也不建立
    dlg = seen["preview"]
    assert dlg.objectName() == "dialog.moveToTrack"
    assert len(dlg.rows) == 1 and dlg.rows[0]["option"] == "unpair"
    assert kinds(win) == ["main", "translation"]
    # 改選刪除、套用：翻譯那一行刪掉，新軌與搬移一步復原
    def choose_delete(d):
        if d.objectName() == "dialog.track":
            return QDialog.DialogCode.Accepted
        d._on_check(("orphan", t1[2]), "delete")
        assert d.rows[0]["option"] == "delete"
        return QDialog.DialogCode.Accepted

    run["answer"] = choose_delete
    reg.action("lyric.moveToTrack.new").trigger()
    # 新軌排在最後（時間軸上同時歌詞排在翻譯前面）
    assert [r for _t, r, _l in s.track_list()] == ["main", "translation", "simultaneous"]
    assert kinds(win) == ["main", "simultaneous", "translation"]
    assert all(r[2] != t1[2] for r in rows(win, "translation"))
    assert [r[2] for r in rows(win, "simultaneous")] == [mains[1][2]]
    reg.action("edit.undo").trigger()
    assert kinds(win) == ["main", "translation"]
    assert [r[2] for r in rows(win, "main")] == [r[2] for r in mains]
    assert s.line_pair(t1[1], t1[2]) == mains[1][2]


def test_realign_simultaneous_track(qtbot, language, tmp_path, run):
    """重新對齊到行：主軌上停用；翻譯軌沒有要改的時寫明；同時歌詞軌開預覽、取消勾選的列保留、套用一步復原。"""
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    mains = rows(win, "main")
    win.editing.on_click(mains[0][1], mains[0][2], "head")
    assert not reg.action("lyric.track.realign").isEnabled()
    t = rows(win, "translation")[0]
    win.editing.on_click(t[1], t[2], "head")
    assert reg.action("lyric.track.realign").isEnabled()
    n = len(run["seen"])
    reg.action("lyric.track.realign").trigger()
    # 翻譯軌：開檔時已經照時間配好了，沒有要改的、不開預覽
    assert len(run["seen"]) == n and "無需變更" in win.statusBar().currentMessage()
    # 第二行主歌詞搬到新的同時歌詞軌（搬的時候和別的行不重疊 → 不配對）
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    win.editing.on_click(mains[1][1], mains[1][2], "head")
    reg.action("lyric.moveToTrack.new").trigger()
    sim_line = rows(win, "simultaneous")[0]
    assert s.line_pair(sim_line[1], sim_line[2]) is None
    win.editing.on_click(sim_line[1], sim_line[2], "head")
    # 搬走之後第一行主歌詞的有效結束延到下一行 → 重新對齊會配到第一行：預覽一列，取消勾選時沒有要改的
    seen = {}

    def preview(d):
        seen["d"] = d
        assert d.objectName() == "dialog.realign"
        assert len(d.rows) == 1 and d.rows[0]["check"][1] is True
        d._on_check(("keep", sim_line[2]), False)
        assert not d.apply_button.isEnabled() and d.rows[0]["check"][1] is False
        d._on_check(("keep", sim_line[2]), True)
        assert d.apply_button.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = preview
    reg.action("lyric.track.realign").trigger()
    assert "d" in seen
    assert s.line_pair(sim_line[1], sim_line[2]) == mains[0][2]
    assert "重新對齊到行" in reg.action("edit.undo").text()
    # 再做一次：沒有要改的，不開預覽
    n = len(run["seen"])
    reg.action("lyric.track.realign").trigger()
    assert len(run["seen"]) == n and "無需變更" in win.statusBar().currentMessage()
    reg.action("edit.undo").trigger()
    assert s.line_pair(sim_line[1], sim_line[2]) is None


def test_realign_translation_track(qtbot, language, tmp_path, run):
    """翻譯軌的重新對齊：配錯的翻譯照時間配回開始相同的主歌詞行；取消勾選保留；一步復原。"""
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    mains = rows(win, "main")
    t = rows(win, "translation")[0]
    assert s.line_pair(t[1], t[2]) == mains[0][2]
    # 把第一行翻譯配到最後一行主歌詞（沒有翻譯的那一行）
    win.editing.on_click(t[1], t[2], "head")
    win.editing._apply(s.pair_to(mains[-1][2]))
    assert s.line_pair(t[1], t[2]) == mains[-1][2]
    seen = {}

    def preview(d):
        seen["rows"] = list(d.rows)
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = preview
    win.editing.on_click(t[1], t[2], "head")
    reg.action("lyric.track.realign").trigger()
    assert len(seen["rows"]) == 1 and "先依時間" in seen["summary"]
    assert seen["rows"][0]["choice"] == "重新配對"
    assert s.line_pair(t[1], t[2]) == mains[0][2]
    assert "重新對齊到行" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert s.line_pair(t[1], t[2]) == mains[-1][2]


def test_move_menus_on_rows(qtbot, language, tmp_path, run):
    """S1、S3、S23 有移到軌 ▸；S23 另在它後面多配對到行，最後是軌 ▸、顯示同時歌詞軌 ▸。"""
    from karastella_studio.context_menus import LINE, MULTI, SIMULTANEOUS

    assert LINE[LINE.index("lyric.deleteLine") + 1] == "menu.lyric.moveToTrack"
    assert "menu.lyric.moveToTrack" in MULTI
    at = SIMULTANEOUS.index("menu.lyric.moveToTrack")
    assert SIMULTANEOUS[at + 1] == "lyric.pairTo" and SIMULTANEOUS[-3:] == ("menu.lyric.track", None, "menu.view.simultaneous")
    win = open_window(qtbot, language, tmp_path)
    m = rows(win, "main")[1]
    win.editing.on_click(m[1], m[2], "head")
    # 搬到新的同時歌詞軌之後，那一列的右鍵選單是 S23
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg = win.commands
    reg.action("lyric.moveToTrack.new").trigger()
    sim = rows(win, "simultaneous")[0]
    table = win.document.table
    r = win.document.session.row_of(sim[1], sim[2])
    rect = table.visualRect(table.model().index(r, 0))
    menu = win.lyrics_menu(rect.center())
    names = [a.objectName() or (a.menu().objectName() if a.menu() else "") for a in menu.actions() if not a.isSeparator()]
    assert names[names.index("menu.lyric.moveToTrack") + 1] == "lyric.pairTo"
    assert names[-2:] == ["menu.lyric.track", "menu.view.simultaneous"]


def view_menu(win, mid):
    menu = win.menus[mid]
    menu.aboutToShow.emit()
    return menu.actions()


def test_show_and_hide_tracks(qtbot, language, tmp_path, run):
    """檢視 ▸ 顯示翻譯軌 ▸／顯示同時歌詞軌 ▸：歌詞表與時間軸跟著變、選取回到主歌詞行、不算未存變更；跳至時勾回來。"""
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    mains = rows(win, "main")
    t = rows(win, "translation")[1]
    tid = t[1]
    # 沒有同時歌詞軌：只有一個停用的說明
    acts = view_menu(win, "menu.view.simultaneous")
    assert len(acts) == 1 and not acts[0].isEnabled()
    acts = view_menu(win, "menu.view.translation")
    assert [a.objectName() for a in acts] == [f"view.translation.{tid}"] and acts[0].isChecked()
    win.editing.on_click(t[1], t[2], "head")
    acts[0].setChecked(False)
    assert rows(win, "translation") == []
    assert kinds(win) == ["main"]
    assert [lane[1] for lane in win.timeline.lanes] == ["main"]
    # 選取回到它所屬的主歌詞行；不算未存變更、不進復原
    assert s.selection[:2] == (mains[1][1], mains[1][2])
    assert not s.dirty
    assert not win.commands.action("edit.undo").isEnabled()
    assert not view_menu(win, "menu.view.translation")[0].isChecked()
    # 跳至隱藏的軌上的行（尋找、驗證、移至都走這裡）：先勾回來
    win.editing.on_click(t[1], t[2], "head")
    assert len(rows(win, "translation")) > 1
    assert s.selection[:2] == (t[1], t[2])
    assert view_menu(win, "menu.view.translation")[0].isChecked()
    # 時間軸的翻譯列右鍵（S24）有顯示翻譯軌 ▸
    lane = next(lane for lane in win.timeline.lanes if lane[1] == "translation")
    win.timeline.context_lane = lane
    menu = win.timeline.build_context_menu(("lane", None), 0.0)
    subs = [a.menu().objectName() for a in menu.actions() if a.menu() is not None]
    assert "menu.view.translation" in subs
    # 另有軌 ▸（studio-ui §3.2 S24），先選到這條軌上、點的位置附近的那一行（軌的指令作用在這條軌）
    assert subs[-1] == "menu.lyric.track"
    assert s.selection[0] == tid
    first = rows(win, "translation")[0]
    assert s.selection[1] == first[2]
    win.timeline.build_context_menu(("label", None), float(rows(win, "translation")[1][5]) + 1)
    assert s.selection[1] == rows(win, "translation")[1][2]


def test_follow_main_copies_heads_to_translation_lines(qtbot, language, tmp_path, run):
    """翻譯行的時間照主行：翻譯行有自己的（錯的）時間 → 照抄配對主行的行頭；先開預覽、一步復原；
    主歌詞軌上停用。"""
    import karastella

    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    m = rows(win, "main")[0]
    win.editing.on_click(m[1], m[2], "head")
    win.tracks.update_enabled()
    assert not reg.action("lyric.track.followMain").isEnabled()
    t = rows(win, "translation")[0]
    win.editing.on_click(t[1], t[2], "head")
    # 翻譯行讀進來的時間比曲子還長（例：04:40.900）
    win.editing.run(lambda s: s.set_time(280_900))
    win.tracks.update_enabled()
    assert reg.action("lyric.track.followMain").isEnabled()
    seen = {}

    def preview(d):
        seen["name"] = d.objectName()
        seen["rows"] = list(d.rows)
        return QDialog.DialogCode.Accepted

    run["answer"] = preview
    reg.action("lyric.track.followMain").trigger()
    assert seen["name"] == "dialog.followMain"
    assert any("04:40.900" in r["before"] for r in seen["rows"])
    assert "翻譯行的時間依主行" in reg.action("edit.undo").text()
    with pytest.raises(karastella.EditRefused):
        s.follow_main_plan()
    reg.action("edit.undo").trigger()
    assert s.follow_main_plan()["changed"] >= 1
