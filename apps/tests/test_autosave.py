"""自動存檔與崩潰後復原（design/dialogs §3.2），以及有未存變更時的詢問（dialogs §3）。"""

import sys
from pathlib import Path

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import autosave, document
from karastella_studio.app import build_main_window

ROOT = Path(__file__).resolve().parents[2]
# 合成樣本（不是歌詞）
SAMPLE = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"
SID = "0123456789abcdef" * 2


def edited(path=SAMPLE):
    s = karastella.Session.open(str(path))
    track, line, _ = s.move_selection("down")["selection"]
    s.select(track, line, "head")
    s.nudge(10)
    return s


def test_snapshot_writes_into_autosave_and_recovers(tmp_path):
    s = edited()
    with pytest.raises(ValueError):
        s.autosave_snapshot("../x", "none")
    with pytest.raises(ValueError):
        s.autosave_snapshot(SID, "project")
    written = s.autosave_snapshot(SID, "lyrics", str(SAMPLE)).write(str(tmp_path))
    assert written == tmp_path / "autosave" / f"{SID}.kstproj" and written.is_file()
    # 專案檔還沒動、文件本身的未存變更不變
    assert s.dirty and s.path == SAMPLE
    sid, origin, origin_path, saved_at = karastella.autosave_peek(str(written))
    assert (sid, origin, origin_path) == (SID, "lyrics", SAMPLE) and saved_at.endswith("Z")
    back = karastella.Session.open(str(written), workdir=str(tmp_path))
    assert back.rows(0, back.row_count()) == s.rows(0, s.row_count())
    back.recovered(str(SAMPLE), str(tmp_path))
    # 原來的歌詞檔在工作目錄外：唯讀（存檔時導向工作目錄）、算未存變更
    assert back.dirty and back.path == SAMPLE and back.outside_workdir
    # 存成專案：不帶自動存檔的資訊
    target = tmp_path / "song.ktnproj"
    back.save(str(target), str(tmp_path))
    assert not back.dirty and karastella.autosave_peek(str(target)) is None
    assert karastella.autosave_peek(str(SAMPLE)) is None
    karastella.autosave_remove(str(tmp_path), written.name)
    assert not written.exists()
    # 只刪 autosave/ 底下的一層
    with pytest.raises(karastella.SaveFailed):
        karastella.autosave_remove(str(tmp_path), "../song.ktnproj")
    assert target.exists()


def test_interval_setting(tmp_path):
    st = Settings(tmp_path / "config")
    assert autosave.interval_minutes(None) == 2
    assert autosave.interval_minutes(st) == 2
    st.save({"general.autosave_minutes": 5})
    assert autosave.interval_minutes(st) == 5
    # 範圍外的不存；手改設定檔寫了範圍外的值，照預設
    assert not st.save({"general.autosave_minutes": 0}).ok
    assert autosave.interval_minutes(st) == 5
    (tmp_path / "config" / "karastella.toml").write_text("[general]\nautosave_minutes = 0\n", encoding="utf-8")
    assert autosave.interval_minutes(Settings(tmp_path / "config")) == 2


def studio(qtbot, tmp_path, settings=None):
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    return win


def make_dirty(win):
    s = win.document.session
    track, line, _ = s.move_selection("down")["selection"]
    s.select(track, line, "head")
    s.nudge(10)


def open_sample(qtbot, win, path=SAMPLE):
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)


def own_file(win, tmp_path):
    return tmp_path / "autosave" / f"{win.autosave.session_id}.kstproj"


def test_autosave_writes_only_unsaved_and_clears_after_save(qtbot, tmp_path):
    win = studio(qtbot, tmp_path)
    a = win.autosave
    open_sample(qtbot, win)
    a.tick()
    assert not (tmp_path / "autosave").exists()
    make_dirty(win)
    a.tick()
    qtbot.waitUntil(lambda: a.file is not None, timeout=10_000)
    f = own_file(win, tmp_path)
    assert a.file[0] == f and f.is_file()
    # 沒有新的改動：不再寫
    before = f.stat().st_mtime_ns
    a.tick()
    assert not a._writing and f.stat().st_mtime_ns == before
    # 存好了：這個工作階段的那一份清掉
    assert win.document._save_to(tmp_path / "song.ktnproj")
    assert not f.exists() and a.file is None


def test_autosave_waits_while_tapping(qtbot, tmp_path):
    win = studio(qtbot, tmp_path)
    a = win.autosave
    open_sample(qtbot, win)
    make_dirty(win)
    win.tapping.state = "live"
    a.tick()
    assert a._deferred and not a._writing and not (tmp_path / "autosave").exists()
    win.tapping.state = "off"
    win.tapping.settled.emit()
    qtbot.waitUntil(lambda: a.file is not None, timeout=10_000)
    assert own_file(win, tmp_path).is_file()


def test_closing_without_saving_removes_it_and_cancel_keeps_the_document(qtbot, tmp_path, monkeypatch):
    win = studio(qtbot, tmp_path)
    a = win.autosave
    open_sample(qtbot, win)
    make_dirty(win)
    a.tick()
    qtbot.waitUntil(lambda: a.file is not None, timeout=10_000)
    f = own_file(win, tmp_path)
    asked = []
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: asked.append(name) or "cancel")
    win.document.close()
    win.document.new()
    win.document.open_path(SAMPLE)
    assert asked == ["001-translation.lrc"] * 3
    assert win.document.session.dirty and f.is_file() and not win.document.busy
    # 關視窗也一樣：取消就不關
    win.show()
    assert not win.close() and win.isVisible()
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: "discard")
    old = a.session_id
    win.document.close()
    assert not win.document.session.dirty and not f.exists() and a.session_id != old


def test_save_answer_saves_first(qtbot, tmp_path, monkeypatch):
    win = studio(qtbot, tmp_path)
    target = tmp_path / "song.ktnproj"
    open_sample(qtbot, win)
    assert win.document._save_to(target)
    make_dirty(win)
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: "save")
    before = target.stat().st_mtime_ns
    win.document.new()
    assert win.document.session.path is None and target.stat().st_mtime_ns >= before
    assert karastella.Session.open(str(target), workdir=str(tmp_path)).rows(0, 1) != karastella.Session.open(str(SAMPLE)).rows(0, 1)


def write_autosave(folder, sid, origin, origin_path, session=None):
    s = session or edited()
    return s.autosave_snapshot(sid, origin, None if origin_path is None else str(origin_path)).write(str(folder))


def test_recovery_list_recover_and_later(qtbot, tmp_path):
    settings = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    a_sid, b_sid = "a" * 32, "b" * 32
    project = work / "song.ktnproj"
    edited().save(str(project), str(work))
    write_autosave(work, a_sid, "project", project)
    write_autosave(work, b_sid, "none", None)
    win = studio(qtbot, work, settings)
    seen = {}

    def pick_first(dlg):
        seen["names"] = [e.name for e in dlg.entries]
        seen["cols"] = [dlg.tree.topLevelItem(i).text(2) for i in range(dlg.tree.topLevelItemCount())]
        dlg.tree.setCurrentItem(dlg.tree.topLevelItem(0))
        dlg.recover_button.click()

    dlg = autosave.offer(win, settings, crashed=True, run=pick_first)
    assert seen["names"] == ["song.ktnproj", "未命名"]
    assert seen["cols"][1] == "從未儲存" and seen["cols"][0] not in ("從未儲存", "")
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    assert s.path == project and s.dirty and not s.outside_workdir
    # 復原的沿用那一份的工作階段 id；沒處理的那一份＝稍後再決定
    assert win.autosave.session_id == a_sid and dlg.chosen.session_id == a_sid
    pending, _ = settings.pending_autosaves()
    assert [Path(p["path"]).name for p in pending] == [f"{b_sid}.kstproj"]
    # 存回專案檔：專案檔更新、那一份清掉；待決的不動
    assert win.document.save()
    assert not (work / "autosave" / f"{a_sid}.kstproj").exists()
    assert (work / "autosave" / f"{b_sid}.kstproj").exists()
    assert karastella.autosave_peek(str(project)) is None


def test_discard_and_old_workdir(qtbot, tmp_path):
    settings = Settings(tmp_path / "config")
    old, work = tmp_path / "old", tmp_path / "work"
    old.mkdir()
    work.mkdir()
    here = write_autosave(work, "c" * 32, "lyrics", SAMPLE)
    there = write_autosave(old, "d" * 32, "none", None)
    settings.add_pending_autosave(there, "d" * 32)
    # 待決清單裡不見了的檔：拿掉
    settings.add_pending_autosave(old / "autosave" / ("e" * 32 + ".ktnproj"), "e" * 32)
    win = studio(qtbot, work, settings)
    entries = autosave.collect(settings, work)
    assert [(e.path, e.in_workdir, e.pending) for e in entries] == [(here, True, False), (there, False, True)]
    assert len(settings.pending_autosaves()[0]) == 1
    # 取消捨棄：不動
    assert not autosave.discard(win, settings, entries[0], ask=lambda w, e: False) and here.exists()
    # 工作目錄裡的：刪檔
    assert autosave.discard(win, settings, entries[0], ask=lambda w, e: True) and not here.exists()
    # 舊位置的：刪不掉，只從清單拿掉
    assert autosave.discard(win, settings, entries[1], ask=lambda w, e: True) and there.exists()
    assert settings.pending_autosaves()[0] == []
    assert autosave.offer(win, settings, crashed=False, run=lambda d: d.reject()) is None


@pytest.mark.skipif(sys.platform != "win32", reason="\\\\主機\\共用 是 Windows 的寫法")
def test_recovering_keeps_the_audio_picked_on_another_host(qtbot, tmp_path):
    """舊工作目錄留下來的自動存檔、音檔在另一台主機的共用資料夾：復原後照樣是那個音檔，不必重新定位。"""
    settings = Settings(tmp_path / "config")
    old, work = tmp_path / "old", tmp_path / "work"
    old.mkdir()
    work.mkdir()
    at = r"\\kt-no-such-host\music\a.wav"
    # 指定那個音檔的時候就記住了那台主機
    settings.host_used(at)
    s = edited()
    s.set_audio(at, "ab" * 32, 1000)
    settings.add_pending_autosave(write_autosave(old, "d" * 32, "lyrics", SAMPLE, s), "d" * 32)
    win = studio(qtbot, work, settings)
    win.document.config_dir = str(tmp_path / "config")
    opened = []
    win.document._use = opened.append
    autosave.offer(win, settings, crashed=True, run=lambda dlg: dlg.recover_button.click())
    qtbot.waitUntil(lambda: bool(opened), timeout=10_000)
    ref = opened[0].audio()
    assert ref["held_back"] is None and at in [str(p) for p in ref["candidates"]]


def test_an_autosave_from_someone_else_does_not_reach_out(qtbot, tmp_path, monkeypatch):
    """別人給的自動存檔（原來的檔、音檔都記在沒有用過的主機上）：列出來、復原都不會連過去。"""
    settings = Settings(tmp_path / "config")
    at = r"\\kt-no-such-host\music\a.wav"
    s = edited()
    s.set_audio(at, "ab" * 32, 1000)
    write_autosave(tmp_path, "a" * 32, "project", Path(r"\\kt-no-such-host\work\p.kstproj"), s)
    looked = []
    for name in ("stat", "is_file", "exists"):
        real = getattr(Path, name)
        monkeypatch.setattr(Path, name, lambda self, *a, _real=real, **k: looked.append(str(self)) or _real(self, *a, **k))
    win = studio(qtbot, tmp_path, settings)
    win.document.config_dir = str(tmp_path / "config")
    entry = autosave.collect(settings, tmp_path)[0]
    assert (entry.origin, entry.origin_path) == ("none", None)
    autosave.offer(win, settings, crashed=True, run=lambda dlg: dlg.recover_button.click())
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    assert s.path is None and s.dirty and str(s.audio()["held_back"] or at) == at and not s.audio()["candidates"]
    assert not [x for x in looked if "kt-no-such-host" in x]
    # 用過那台主機的：照實列
    settings.host_used(at)
    write_autosave(tmp_path, "b" * 32, "project", Path(r"\\kt-no-such-host\work\p.kstproj"))
    assert "project" in [e.origin for e in autosave.collect(settings, tmp_path)]


def test_recovered_lyrics_document_saves_as_project(qtbot, tmp_path):
    settings = Settings(tmp_path / "config")
    write_autosave(tmp_path, "f" * 32, "lyrics", SAMPLE)
    win = studio(qtbot, tmp_path, settings)

    def recover(dlg):
        assert "原始歌詞檔" in dlg.where.text()
        dlg.recover_button.click()

    autosave.offer(win, settings, crashed=True, run=recover)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    assert s.path == SAMPLE and s.dirty and s.outside_workdir
    assert "原始歌詞檔" in win.document.prompt_text.text()
    assert "●" in win.windowTitle()


def test_saving_while_tapping_writes_in_the_background(qtbot, tmp_path):
    """打點中按存檔：寫檔在背景執行緒、畫面執行緒馬上回來；寫的時候又改了就仍是未存變更；
    寫的時候再按存檔，寫完接著再存一次。"""
    win = studio(qtbot, tmp_path)
    open_sample(qtbot, win)
    make_dirty(win)
    win.tapping.state = "live"
    doc = win.document
    target = tmp_path / "song.ktnproj"
    assert doc._save_to(target) and doc._saving
    qtbot.waitUntil(lambda: not doc._saving, timeout=10_000)
    assert target.is_file() and not doc.session.dirty
    # 寫的時候又改了：檔案寫好了，但仍是未存變更
    make_dirty(win)
    assert doc._save_to(target) and doc._saving
    make_dirty(win)
    qtbot.waitUntil(lambda: not doc._saving, timeout=10_000)
    assert doc.session.dirty
    # 寫的時候再按存檔：記下來，寫完接著再存一次
    assert doc._save_to(target)
    assert doc._save_to(target) and doc._save_again == target
    qtbot.waitUntil(lambda: not doc._saving and doc._save_again is None, timeout=10_000)
    assert not doc.session.dirty
    win.tapping.state = "off"


def test_undo_back_to_saved_removes_the_autosave(qtbot, tmp_path):
    """復原回到「和存檔一樣」之後，這個工作階段寫的那一份自動存檔清掉。"""
    win = studio(qtbot, tmp_path)
    a = win.autosave
    open_sample(qtbot, win)
    # 先存成專案：之後的「和存檔一樣」就是這一份
    assert win.document._save_to(tmp_path / "song.ktnproj")
    make_dirty(win)
    a.tick()
    qtbot.waitUntil(lambda: a.file is not None, timeout=10_000)
    f = own_file(win, tmp_path)
    assert f.is_file()
    # make_dirty 直接改 Session（畫面的復原鈕不知道）：直接復原
    win.document.session.undo()
    assert not win.document.session.dirty
    a.tick()
    assert not f.exists() and a.file is None
