"""讀音跟著切分與改字走（design/tap-flow §5.1；ir-reference §8）。文件是合成的（自己造的字與假名，不是歌詞）。"""

import pytest
from karastella_studio import segmenting
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

LYRICS = "@Ruby1=漢字,かんじ\n[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>です<00:02.20>\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def units(win):
    return [(u[1], u[4]) for u in win.document.session.rows(0, 1)[0][7]]


def select(win, station):
    row = win.document.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def dialogs(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Accepted, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def test_merge_and_edit_keep_or_list_readings(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    # 讀入時「かんじ」掛在「漢」、跨兩個單位
    assert units(win)[0] == ("漢", "かんじ")
    # 合併「漢」「字」：讀音照留（「字」的時間會丟 → 先給你看，照套用）
    select(win, 0)
    win.commands.action("lyric.seg.merge").trigger()
    assert units(win)[0] == ("漢字", "かんじ")
    win.commands.action("edit.undo").trigger()
    # 改不是親文字的地方：讀音照留，沒有要問的
    row = win.document.session.rows(0, 1)[0]
    n = len(dialogs["seen"])
    win.textedit.commit(row[1], row[2], "漢字ですね")
    assert units(win)[0] == ("漢", "かんじ") and len(dialogs["seen"]) == n
    # 改到親文字：讀音會丟，預覽列出
    seen = {}

    def look(d):
        seen["lost"] = [r["lost"] for r in d.rows]
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = look
    win.textedit.commit(row[1], row[2], "感字ですね")
    assert any("讀音「かんじ」" in x for x in seen["lost"])
    assert "1 份讀音" in seen["summary"]
    assert all(r is None for _t, r in units(win))
    # 復原：讀音回來
    win.commands.action("edit.undo").trigger()
    assert units(win)[0] == ("漢", "かんじ")


def test_deleting_a_covered_unit_offers_to_cut_the_reading(qtbot, language, tmp_path, dialogs):
    """R-2：刪掉被跨單位ルビ蓋到的單位（其他字沒變）時先問：拆開、取消此ルビ，或不改。"""
    win = open_window(qtbot, language, tmp_path)
    row = win.document.session.rows(0, 1)[0]
    seen = {}

    # 取消：不改
    def cancel(d):
        seen["name"] = d.objectName()
        seen["mode"] = getattr(d, "mode", None)
        return QDialog.DialogCode.Rejected

    dialogs["answer"] = cancel
    win.textedit.commit(row[1], row[2], "漢です")
    assert seen == {"name": "dialog.crossReading", "mode": "delete_tail"}
    assert units(win)[0] == ("漢", "かんじ") and len(units(win)) == 3

    # 拆開：「かん｜じ」，「かん」留在「漢」，「字」那一段拿掉
    def cut(d):
        if d.objectName() != "dialog.crossReading":
            return QDialog.DialogCode.Accepted
        assert not d.ok.isEnabled()
        d.strip.chosen = {len("かん".encode("utf-8"))}
        d.refresh()
        assert d.choice() == ("cut", 2, False) and d.keep.isHidden()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = cut
    win.textedit.commit(row[1], row[2], "漢です")
    assert units(win)[:2] == [("漢", "かん"), ("です", None)]
    win.commands.action("edit.undo").trigger()
    assert units(win)[0] == ("漢", "かんじ")

    # 取消此ルビ：照舊丟掉、先列出
    def drop(d):
        if d.objectName() == "dialog.crossReading":
            d.drop.setChecked(True)
            assert d.choice() == ("drop", 0, True)
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = drop
    win.textedit.commit(row[1], row[2], "漢です")
    assert all(r is None for _t, r in units(win))
    # 刪掉讀音的頭（「漢」）：也問，模式是 delete_head
    win.commands.action("edit.undo").trigger()
    dialogs["answer"] = cancel
    win.textedit.commit(row[1], row[2], "字です")
    assert seen["mode"] == "delete_head"
