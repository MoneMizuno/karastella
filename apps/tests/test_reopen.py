"""檔案 ▸ 以指定方式重新開啟（design/dialogs §3；encoding-detection §7.1～§7.3）：指定編碼的三段清單與換掉幾處、預覽、
記住這個檔的編碼（下次開檔照用、提示列寫明）、選「自動偵測」忘記；指定格式照分數排並可記住；認不出格式時直接開指定格式；
讀不到檔案時重試；開的是專案時停用。"""

import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import document, reopen
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

TEXT = "[00:01.00]あいうえお、かきくけこ\n[00:02.00]さしすせそ、たちつてと\n"


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    work = tmp_path / "work"
    work.mkdir()
    settings = Settings(tmp_path / "config")
    win = build_main_window(config_dir=tmp_path / "config", settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    state = {"answer": None, "dialogs": []}

    def fake(d):
        state["dialogs"].append(d)
        qtbot.waitUntil(lambda: d.report is not None or d.status.text().startswith("讀不到"), timeout=10_000)
        return state["answer"](d) if state["answer"] else QDialog.DialogCode.Rejected

    monkeypatch.setattr(reopen.Reopen, "run", staticmethod(fake))
    return win, settings, work, state


def open_file(qtbot, win, path):
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy and win.document.session.path is not None, timeout=10_000)
    return win.document.session


def test_specify_encoding_remember_and_forget(qtbot, studio):
    win, settings, work, state = studio
    lrc = work / "sjis.lrc"
    lrc.write_bytes(TEXT.encode("shift_jis"))
    s = open_file(qtbot, win, lrc)
    assert win.commands.action("file.reopenAs.encoding").isEnabled()
    seen = {}

    def pick(d):
        r = d.report
        seen["detected"] = r["detected"]
        tops = [d.tree.topLevelItem(i).text(0) for i in range(d.tree.topLevelItemCount())]
        seen["sections"] = tops[1:]
        common = d.tree.topLevelItem(1)
        seen["sorted"] = [common.child(i).text(1) for i in range(common.childCount())]
        d.select("utf-8")
        seen["utf8_preview"] = d.preview.toPlainText()
        d.select("shift_jis")
        seen["preview"] = d.preview.toPlainText()
        names = [a.objectName() for a in d.build_context_menu().actions() if a.objectName()]
        seen["menu"] = names
        return QDialog.DialogCode.Accepted

    state["answer"] = pick
    win.commands.action("file.reopenAs.encoding").trigger()
    qtbot.waitUntil(lambda: not win.document.busy and win.document.session is not s, timeout=10_000)
    assert seen["detected"] == "shift_jis"
    assert seen["sections"] == ["常用", "其他編碼"]
    assert seen["sorted"][0] == "可完整解碼" and any("無法解碼" in x for x in seen["sorted"])
    assert "あいうえお" in seen["preview"] and "あいうえお" not in seen["utf8_preview"]
    assert seen["menu"] == ["reopen.menu.reopen", "reopen.menu.copy"]
    d = state["dialogs"][-1]
    assert settings.record("encoding", {"sha256": d.report["sha256"]}) == {"encoding": "shift_jis"}
    label, _conf, remembered, _f = win.document.session.source_encoding()
    assert label == "shift_jis" and not remembered
    # 下次照常開：照記住的編碼，提示列寫明並附「指定編碼…」
    s2 = open_file(qtbot, win, lrc)
    assert s2.source_encoding()[2] is True
    assert "記住的編碼" in win.document.prompt_text.text()
    assert win.document.prompt_encoding.isVisibleTo(win)

    # 選「自動偵測」並勾著記住＝忘記
    def auto(d):
        d.select(reopen.AUTO)
        return QDialog.DialogCode.Accepted

    state["answer"] = auto
    win.commands.action("file.reopenAs.encoding").trigger()
    qtbot.waitUntil(lambda: not win.document.busy and win.document.session is not s2, timeout=10_000)
    assert settings.record("encoding", {"sha256": d.report["sha256"]}) is None


def test_specify_format_ranked_and_remembered(qtbot, studio):
    win, settings, work, state = studio
    lrc = work / "a2.lrc"
    lrc.write_text("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n", encoding="utf-8")
    s = open_file(qtbot, win, lrc)
    assert s.format == "a2"
    seen = {}

    def pick(d):
        seen["first"] = d.tree.topLevelItem(0).data(0, 0x0100)
        scores = [int(d.tree.topLevelItem(i).text(1).split()[-1]) for i in range(d.tree.topLevelItemCount())]
        seen["desc"] = scores == sorted(scores, reverse=True)
        d.select("simple")
        return QDialog.DialogCode.Accepted

    state["answer"] = pick
    win.commands.action("file.reopenAs.format").trigger()
    qtbot.waitUntil(lambda: not win.document.busy and win.document.session is not s, timeout=10_000)
    assert seen["first"] == "a2" and seen["desc"]
    assert win.document.session.format == "simple"
    sha = state["dialogs"][-1].report["sha256"]
    assert settings.record("encoding", {"sha256": sha}) == {"format": "simple"}
    s2 = open_file(qtbot, win, lrc)
    assert s2.format == "simple" and s2.source_encoding()[3] is True


def test_unknown_format_opens_the_format_dialog(qtbot, studio):
    win, _settings, work, state = studio
    noise = work / "noise.srt"
    noise.write_bytes(bytes(range(256)) * 4)
    win.document.open_path(noise)
    qtbot.waitUntil(lambda: bool(state["dialogs"]), timeout=10_000)
    d = state["dialogs"][-1]
    assert d.mode == "format" and d.findChild(type(d.status), "reopen.reason") is not None


def test_cannot_read_retries(qtbot, studio, monkeypatch):
    win, _settings, work, _state = studio
    asked = []

    def answer(w, text, path, kind):
        asked.append(kind)
        return "retry" if len(asked) == 1 else "close"

    monkeypatch.setattr(document, "ask_open_failure", answer)
    win.document.open_path(work / "missing.lrc")
    qtbot.waitUntil(lambda: len(asked) == 2 and not win.document.busy, timeout=10_000)
    assert asked == ["io", "io"]


def test_disabled_without_a_lyrics_file(qtbot, studio):
    win, _settings, _work, _state = studio
    assert not win.commands.action("file.reopenAs.encoding").isEnabled()
    assert not win.commands.action("file.reopenAs.format").isEnabled()
