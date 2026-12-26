"""讀檔期間舊文件又被改了：換上新文件前再問一次，不默默丟掉那些改動。

背景讀檔用替身延後完成，好在「讀檔中」那一段確定地改舊文件。
"""

from pathlib import Path

import pytest
from karastella_qt.workdir import Workdir
from karastella_studio import document
from karastella_studio.app import build_main_window

ROOT = Path(__file__).resolve().parents[2]
# 合成樣本（不是歌詞）
FIRST = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"
SECOND = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "002-romaji-english.lrc"


def studio(qtbot, tmp_path):
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    return win


def make_dirty(win):
    s = win.document.session
    track, line, _ = s.move_selection("down")["selection"]
    s.select(track, line, "head")
    s.nudge(10)


@pytest.fixture
def deferred(monkeypatch):
    """把背景工作攔下來，由測試決定什麼時候完成；`pending` 裡放了一個 None 之後才開始攔（先開第一個檔要照常）。"""
    pending = []
    real = document.jobs.run

    def run(work, done, failed):
        if pending and pending[0] is None:
            pending.pop(0)
        elif not pending:
            real(work, done, failed)
            return
        pending.append((work, done, failed))

    monkeypatch.setattr(document.jobs, "run", run)

    def finish():
        work, done, failed = pending.pop(0)
        try:
            result = work()
        except Exception as e:  # noqa: BLE001 — 照 jobs.run 的契約轉給 failed
            failed(e)
            return
        done(result)

    return pending, finish


def open_first(qtbot, win):
    win.document.open_path(FIRST)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert not win.document.session.dirty


def test_edit_during_loading_asks_again_and_cancel_keeps_it(qtbot, tmp_path, monkeypatch, deferred):
    win = studio(qtbot, tmp_path)
    open_first(qtbot, win)
    pending, finish = deferred
    asked = []
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: asked.append(name) or "cancel")
    old = win.document.session
    pending.append(None)
    win.document.open_path(SECOND)
    # 開的時候舊文件沒有變更：不問
    assert asked == [] and win.document.busy and len(pending) == 1
    make_dirty(win)
    finish()
    assert asked == [FIRST.name]
    # 取消：留在舊文件、改動還在，剛讀好的那一份不用
    assert win.document.session is old and old.dirty and not win.document.busy
    assert FIRST.name in win.windowTitle()


def test_edit_during_loading_discard_switches(qtbot, tmp_path, monkeypatch, deferred):
    win = studio(qtbot, tmp_path)
    open_first(qtbot, win)
    pending, finish = deferred
    asked = []
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: asked.append(name) or "discard")
    old = win.document.session
    pending.append(None)
    win.document.open_path(SECOND)
    make_dirty(win)
    finish()
    assert asked == [FIRST.name]
    assert win.document.session is not old and SECOND.name in win.windowTitle()


def test_no_edit_during_loading_does_not_ask(qtbot, tmp_path, monkeypatch, deferred):
    win = studio(qtbot, tmp_path)
    open_first(qtbot, win)
    pending, finish = deferred
    asked = []
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: asked.append(name) or "cancel")
    pending.append(None)
    win.document.open_path(SECOND)
    finish()
    assert asked == [] and SECOND.name in win.windowTitle()


def test_already_asked_changes_are_not_asked_twice(qtbot, tmp_path, monkeypatch, deferred):
    """開檔時已經問過（選了不儲存），讀檔期間沒有新的修改：不再問第二次。"""
    win = studio(qtbot, tmp_path)
    open_first(qtbot, win)
    make_dirty(win)
    pending, finish = deferred
    asked = []
    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: asked.append(name) or "discard")
    pending.append(None)
    win.document.open_path(SECOND)
    assert asked == [FIRST.name]
    finish()
    assert asked == [FIRST.name] and SECOND.name in win.windowTitle()
