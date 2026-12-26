"""編輯曲目資訊（design/dialogs §6；ir-reference §4.2）。對話框不真的叫出來（換掉 MetaInfo.run、Segmenting.run）。文件是合成的。"""

import re

import pytest
from karastella_studio import metainfo, segmenting
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QAbstractButton, QCheckBox, QDialog, QLabel

TEXT = "[ti:Old]\n[ti:Dup]\n[ar:A／B]\n[00:01.00]あ\n[00:03.00]い\n"


def open_window(qtbot, language, tmp_path, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(metainfo.MetaInfo, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def test_edit_metadata(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session

    def edit(d):
        if d.objectName() == "dialog.meta":
            assert d.title.text() == "Old"
            assert d.artists.toPlainText().splitlines() == ["A", "B"]
            d.title.setText("New")
            d.artists.setPlainText("A\nB\nC")
            d.add_credit("lyrics", None, "L")
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    reg.action("lyric.meta.edit").trigger()
    # 重複的 [ti:] 刪掉 → 先開影響預覽
    kinds = [d.objectName() for d in run["seen"]]
    assert kinds[0] == "dialog.meta" and len(kinds) == 2
    spec = s.meta_spec()
    assert spec["title"] == "New" and spec["artists"] == ["A", "B", "C"]
    assert spec["credits"] == [("lyrics", None, "L")]
    assert "編輯曲目資訊" in reg.action("edit.undo").text()
    # 沒有改：狀態列說明、不開預覽
    n = len(run["seen"])
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.meta.edit").trigger()
    assert len(run["seen"]) == n + 1 and "沒有變" in win.statusBar().currentMessage()
    reg.action("edit.undo").trigger()
    assert s.meta_spec()["title"] == "Old"


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_dialog_mnemonics_are_unique(qtbot, language, tmp_path, run, lang):
    win = open_window(qtbot, language, tmp_path, lang)
    d = metainfo.MetaDialog(win, win.document.session.meta_spec())
    qtbot.addWidget(d)
    keys = []
    for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
        m = re.search(r"&([^&\s])", w.text())
        if m:
            keys.append(m.group(1).lower())
    assert len(keys) == len(set(keys)), (lang, keys)


INFO = "[ti:Song]\n[00:01.00]Song\n[00:02.00]作詞：X\n[00:03.00]作曲：Y\n[00:04.00]歌手：A、B\n[00:06.00]あ◆い\n[00:08.00]う\n"


def open_info(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "info.lrc"
    p.write_text(INFO, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def codes(win):
    return [t[2] for t in win.document.session.validate(markers=["◆", "■", "➡"])]


def test_display_lines_follow_only_when_asked(qtbot, language, tmp_path, run):
    """勾「一併更新顯示行」：對應的那一行換值、先開影響預覽；沒有勾的不動；一次復原。"""
    win = open_info(qtbot, language, tmp_path)
    s = win.document.session
    assert s.meta_spec()["info_lines"][:2] == ["Song", "作詞：X"]
    state = {"update": False}

    def edit(d):
        if d.objectName() == "dialog.meta":
            assert d.update_lines.isEnabled() and not d.update_lines.isChecked()
            d.update_lines.setChecked(state["update"])
            for r in range(d.credits.rowCount()):
                if d.credits.item(r, 2).text() == "X":
                    d.credits.item(r, 2).setText("Z")
        return QDialog.DialogCode.Accepted

    run["answer"] = edit
    reg = win.commands
    reg.action("lyric.meta.edit").trigger()
    assert [d.objectName() for d in run["seen"]] == ["dialog.meta"]
    assert ("lyrics", None, "Z") in s.meta_spec()["credits"] and s.meta_spec()["info_lines"][1] == "作詞：X"
    s.undo()
    state["update"] = True
    reg.action("lyric.meta.edit").trigger()
    assert [d.objectName() for d in run["seen"][1:]] == ["dialog.meta", "dialog.impact"]
    row = next(r for r in run["seen"][-1].rows if r["where"] == "顯示行")
    assert (row["before"], row["after"], row["line"]) == ("作詞：X", "作詞：Z", "2")
    assert s.meta_spec()["info_lines"][1] == "作詞：Z"
    s.undo()
    assert s.meta_spec()["info_lines"][1] == "作詞：X" and ("lyrics", None, "X") in s.meta_spec()["credits"]


def test_meta_tools_and_checks(qtbot, language, tmp_path, run):
    win = open_info(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    spec = s.meta_spec()
    assert spec["title_display"] == "Song" and spec["artists"] == []
    c = codes(win)
    assert "meta.missing_artist_album" in c and "text.legacy_marker" in c and "meta.title_mismatch" not in c
    # 改了標題 → 和顯示標題不同；同步 [ti]（先開影響預覽）
    p = s.meta_plan(title="Other", title_display="Song", artists=[], album=None, credits=spec["credits"])
    s.meta_commit(p["revision"])
    assert "meta.title_mismatch" in codes(win)
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    n = len(run["seen"])
    reg.action("lyric.meta.syncTitle").trigger()
    assert len(run["seen"]) == n + 1 and s.meta_spec()["title"] == "Song"
    assert "meta.title_mismatch" not in codes(win)
    # 由資訊區塊補齊：演唱者照「歌手」拆開
    reg.action("lyric.meta.fillArtistAlbum").trigger()
    assert s.meta_spec()["artists"] == ["A", "B"]
    # 清除舊檔標記：先預覽、時間跟著字
    reg.action("lyric.meta.clearLegacy").trigger()
    assert run["seen"][-1].rows[0]["after"] == "あい"
    assert "text.legacy_marker" not in codes(win)
    assert "清除舊檔標記" in reg.action("edit.undo").text()
    reg.action("lyric.meta.clearLegacy").trigger()
    assert "沒有舊檔標記" in win.statusBar().currentMessage()
    # 快速修正接到這三個
    from karastella_studio.tidy import QUICK_FIX

    assert QUICK_FIX["text.legacy_marker"] == "lyric.meta.clearLegacy"
    assert QUICK_FIX["meta.title_mismatch"] == "lyric.meta.syncTitle"
    assert QUICK_FIX["meta.missing_artist_album"] == "lyric.meta.fillArtistAlbum"


def test_boundary_marker_splits_and_strip_on_open(qtbot, language, tmp_path, run):
    """清除舊檔標記的預覽可以勾「在切分記號的位置切開單位」；選項開著時，開歌詞檔就清除，一步復原。"""
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    f = tmp_path / "old.lrc"
    f.write_text("[00:01.00]<00:01.00>あ➡い<00:01.90>◆う<00:02.50>\n", encoding="utf-8")

    def units():
        s = win.document.session
        return [u[1] for u in s.rows(0, 1)[0][7]]

    win.document.open_path(f)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert units() == ["あ➡い", "◆う"]
    seen = {}

    def look(d):
        box = d.findChild(QCheckBox, "legacy.split")
        seen["before"] = (box.isHidden(), box.isChecked(), d.rows[0]["after"])
        box.setChecked(True)
        seen["after"] = d.rows[0]["after"]
        return QDialog.DialogCode.Accepted

    run["answer"] = look
    win.commands.action("lyric.meta.clearLegacy").trigger()
    assert seen == {"before": (False, False, "あいう"), "after": "あ｜いう"}
    assert units() == ["あ", "い", "う"]
    # 開檔時自動清除
    assert settings.save({"legacy.strip_on_import": True}).ok
    win.commands.action("edit.undo").trigger()
    win.document.session.mark_saved() if hasattr(win.document.session, "mark_saved") else None
    win.document.new()
    win.document.open_path(f)
    qtbot.waitUntil(lambda: not win.document.busy and win.document.session.dirty, timeout=10_000)
    assert units() == ["あ", "い", "う"]
    assert "已清除舊檔的臨時記號：1 行" in win.statusBar().currentMessage()
    win.commands.action("edit.undo").trigger()
    assert units() == ["あ➡い", "◆う"]
