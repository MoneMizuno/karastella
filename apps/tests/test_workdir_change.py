"""變更工作目錄前的未存變更（design/dialogs §3）：先存到目前位置／直接變更（改動保留，之後存到新位置）／取消；
目前位置無法使用時只給後兩個並寫明原因；換了之後，不在新位置的檔變唯讀（存檔時導向新位置）。"""

import pytest
from karastella_qt import workdir
from karastella_qt.settings import Settings
from karastella_studio import document
from karastella_studio.app import build_main_window, setup_workdir

LYRICS = "[00:01.00]あいう\n[00:03.00]えお\n"


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    old = tmp_path / "old"
    new = tmp_path / "new"
    old.mkdir()
    new.mkdir()
    settings = Settings(tmp_path / "config")
    assert settings.save({"general.workdir": str(old)}).ok
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    # main 接的工作目錄（狀態列、檔案 ▸ 工作目錄 ▸）
    setup_workdir(win, settings)
    assert win.workdir.path == old and win.workdir.usable
    win.show()
    lrc = old / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    track, line, _ = s.move_selection("down")["selection"]
    s.select(track, line, "head")
    win.editing.run(lambda s: s.nudge(10))
    assert s.dirty and not s.outside_workdir
    state = {"asked": [], "chosen": 0}

    def choose(parent, st, start=None, **_kw):
        state["chosen"] += 1
        assert st.save({"general.workdir": str(new)}).ok
        return new

    monkeypatch.setattr(workdir, "choose", choose)

    def ask(w, name, reason=None):
        state["asked"].append((name, reason))
        return state["answer"]

    monkeypatch.setattr(document, "ask_unsaved_workdir", ask)
    return win, state, old, new


def test_cancel_keeps_the_old_folder(studio):
    win, state, old, _new = studio
    state["answer"] = "cancel"
    win.commands.action("file.workdir.change").trigger()
    assert state["asked"] == [("song.lrc", None)] and state["chosen"] == 0
    assert win.workdir.path == old


def test_keep_changes_and_the_file_becomes_outside(studio):
    win, state, _old, new = studio
    state["answer"] = "keep"
    win.commands.action("file.workdir.change").trigger()
    s = win.document.session
    assert state["chosen"] == 1 and win.workdir.path == new
    # 改動保留；舊位置的檔在新位置之外：唯讀，存檔時導向新位置
    assert s.dirty and s.outside_workdir
    assert "唯讀" in win.windowTitle()


def test_unusable_folder_gives_the_reason(studio):
    win, state, old, _new = studio
    win.workdir = workdir.Workdir(old, "missing")
    state["answer"] = "keep"
    win.commands.action("file.workdir.change").trigger()
    name, reason = state["asked"][0]
    assert name == "song.lrc" and "不存在" in reason
    assert state["chosen"] == 1


def test_clean_document_is_not_asked(studio):
    win, state, _old, new = studio
    win.commands.action("edit.undo").trigger()
    assert not win.document.session.dirty
    win.commands.action("file.workdir.change").trigger()
    assert state["asked"] == [] and win.workdir.path == new


def test_saving_without_a_usable_folder_offers_to_change_it(studio, monkeypatch):
    """工作目錄不能用時存檔：說明原因，可以當場變更（dialogs §1）；變更好了就接著存。"""
    from karastella_qt import plain

    win, state, old, new = studio
    state["answer"] = "keep"
    # 原本的工作目錄不見了
    old.rename(old.with_name("moved"))
    win.workdir.refresh() if hasattr(win.workdir, "refresh") else None
    seen = []

    def confirm(_parent, title, text, act, *_rest, **_kw):
        seen.append((title, act))
        return True

    monkeypatch.setattr(plain, "confirm", confirm)
    monkeypatch.setattr(type(win.workdir), "usable", property(lambda self: self.path == new))
    wd = win.document._need_workdir()
    assert seen == [("無法儲存", "變更工作目錄…(&C)")]
    assert wd is not None and wd.path == new and state["chosen"] == 1


def test_changing_the_folder_while_saving_saves_to_the_new_one(studio, monkeypatch):
    """存檔時目錄不能用，當場換了一個：這份專案在新位置之外，改走另存（不寫舊的路徑、不再跳一次「無法儲存」）。"""
    win, state, old, new = studio
    doc = win.document
    assert doc._save_to(old / "song.kstproj")
    s = doc.session
    win.editing.run(lambda s: s.nudge(10))
    assert s.dirty and not s.outside_workdir
    win.workdir = workdir.Workdir(old, "missing")
    state["answer"] = "keep"
    monkeypatch.setattr(document.plain, "confirm", lambda *_a, **_k: True)
    failed = []
    monkeypatch.setattr(doc, "_save_failed", lambda path, e: failed.append(path))
    monkeypatch.setattr(document.filedlg, "file_save", lambda _w, **kw: (str(new / kw["file_name"]), 0, False))
    assert doc.save()
    assert failed == [] and state["chosen"] == 1
    assert (new / "song.kstproj").is_file() and s.path == new / "song.kstproj" and not s.dirty
