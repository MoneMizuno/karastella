"""整理工具：行頭對齊、修正零間隔、修復逆序、停留字元補完、全曲偏移（design/dialogs §8）。
對話框不真的叫出來：把 `Tidying.run` 換掉。文件是合成的（自己造的假名，不是歌詞）。"""

import re

import pytest
from karastella_studio import tidy
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel
from test_transport import make_wav, needs_output

HEADS = "[00:05.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:02.50]<00:03.00>う<00:03.50>\n"
ZERO = "[00:01.00]<00:01.00>あ<00:02.00> <00:02.00>い<00:03.00>\n[00:04.00]<00:04.00>う<00:04.05>え<00:04.05>\n"
ORDER = "[00:01.00]<00:01.00>あ<00:01.50>い<00:01.20>う<00:02.00>え<00:03.00>\n"
STALL = "[00:01.00]<00:01.00>あ <00:02.00>い　<00:03.00>う。<00:04.00>\n"
OFFSET = "[offset:+500]\n[00:01.00]<00:01.00>あ<00:02.00>\n"


def open_window(qtbot, language, tmp_path, text, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(text, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def rows(win):
    s = win.document.session
    return s.rows(0, s.row_count())


def unit_times(win, k):
    return [u[2] for u in rows(win)[k][7]]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def run(monkeypatch):
    state = {"answer": None, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(tidy.Tidying, "run", staticmethod(fake))
    return state


def test_align_heads_preview_checks_and_quick_fix(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path, HEADS)
    # 驗證面板：行頭晚於第一個單位的那一條有快速修正
    win.validation.refresh()
    k = next(i for i, e in enumerate(win.validation.entries) if e.code == "line.head_after_first_word")
    win.validation.tree.setCurrentItem(win.validation.tree.topLevelItem(k))
    menu = win.validation.build_context_menu()
    quick = next(a.menu() for a in menu.actions() if a.menu() is not None and a.menu().objectName() == "validation.quickFix")
    assert win.commands.action("tag.alignLineHead") in quick.actions()

    def two(d):
        # 預設：晚於的勾、早於的不勾；預設按鈕是取消
        assert d.cancel.isDefault()
        assert [r["check"][1] for r in d.rows] == [True, False]
        assert "改 1 處" in d.apply_button.text()
        # 勾第二項（同一個重算路徑）
        d._on_check(1, True)
        assert "改 2 處" in d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = two
    win.commands.action("tag.alignLineHead").trigger()
    assert [r[5] for r in rows(win)] == [1000, 3000]
    assert "行頭對齊第一個單位" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    assert [r[5] for r in rows(win)] == [5000, 2500]


def test_zero_gap_skips_the_ones_that_would_not_be_later(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path, ZERO)

    def check(d):
        assert len(d.rows) == 2
        assert d.rows[0]["after"] == "00:01.925"
        # 第二處回推後不晚於前一個：略過、不能勾
        assert d.rows[1]["result"] == "skipped" and d.rows[1].get("check") is None
        return QDialog.DialogCode.Accepted

    run["answer"] = check
    win.commands.action("tag.fixDupZero").trigger()
    assert unit_times(win, 0) == [1000, 1925, 2000]
    # 取消：不改
    win.commands.action("edit.undo").trigger()
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    win.commands.action("tag.fixDupZero").trigger()
    assert unit_times(win, 0) == [1000, 2000, 2000]


def test_fix_order_choices(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path, ORDER)

    def choose(d):
        r = d.rows[0]
        assert r["option"] == "this" and [ok for _v, _t, ok in r["options"]] == [True, True, True, True]
        # 清單上有選單；Space 換到下一個（改前一個）
        assert d.tree.itemWidget(d.tree.topLevelItem(0), 6) is not None
        d.tree.setCurrentItem(d.tree.topLevelItem(0))
        d.toggle_current()
        qtbot.waitUntil(lambda: d.rows[0]["option"] == "prev", timeout=2000)
        return QDialog.DialogCode.Accepted

    run["answer"] = choose
    win.commands.action("tag.fixOrder").trigger()
    # 改前一個：「い」改成「あ」與「う」的中點；字不換位置
    assert unit_times(win, 0) == [1000, 1100, 1200, 2000]
    assert [u[1] for u in rows(win)[0][7]] == ["あ", "い", "う", "え"]
    win.commands.action("edit.undo").trigger()

    def clear(d):
        d._on_check(0, "clear")
        assert d.rows[0]["result"] == "loses" and "將捨棄 1 個時間" in d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = clear
    win.commands.action("tag.fixOrder").trigger()
    assert unit_times(win, 0) == [1000, 1500, None, 2000]


def test_stall_fill_all_selection_and_menu(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path, STALL)
    # 驗證面板列出漏編的停留字元（提醒）
    win.validation.refresh()
    assert sum(1 for e in win.validation.entries if e.code == "stall.untagged") == 3
    # S2：「あ 」後面接著沒有標籤的空白 → 右鍵有「停留字元補完 ▸」
    select(win, 0, 0)
    assert win.tidying.fillable_here()
    # 套用到選取：不開預覽，只補這個單位後面的
    win.commands.action("tag.fill.selection").trigger()
    assert run["seen"] == []
    assert [u[1] for u in rows(win)[0][7]] == ["あ", " ", "い　", "う。"]
    assert unit_times(win, 0) == [1000, 1925, 2000, 3000]
    assert "停留字元補完" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()

    def fill(d):
        assert [r["where"] for r in d.rows] == ["第 1 個單位後的「␣」", "第 2 個單位後的「□」", "第 3 個單位後的「。」"]
        d._on_check(1, False)
        assert "改 2 處" in d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = fill
    win.commands.action("tag.fill.all").trigger()
    assert [u[1] for u in rows(win)[0][7]] == ["あ", " ", "い　", "う", "。"]
    assert unit_times(win, 0) == [1000, 1925, 2000, 3000, 3925]


@needs_output
def test_disabled_in_tap_mode(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path, STALL)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    select(win, 0, 0)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.active
    for cid in tidy.IDS:
        assert not win.commands.action(cid).isEnabled()
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    for cid in tidy.IDS:
        assert win.commands.action(cid).isEnabled()


def test_offset_dialog(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path, OFFSET)
    # [offset:+500]＝提早 0.5 秒：畫面上的時間是套用偏移後的
    assert rows(win)[0][5] == 500

    def change(d):
        assert d.cancel.isDefault() and not d.apply.isEnabled()
        assert d.value.value() == -500
        d.value.setValue(-1200)
        assert "[offset:+1200]" in d.written.text()
        assert "2 個時間" in d.warn.text()
        d.value.setValue(250)
        assert d.apply.isEnabled() and d.warn.text() == ""
        return QDialog.DialogCode.Accepted

    run["answer"] = change
    win.commands.action("tag.offset").trigger()
    assert rows(win)[0][5] == 1250
    assert "全曲偏移 → +250 ms" in win.commands.action("edit.undo").text()
    win.commands.action("edit.undo").trigger()
    assert rows(win)[0][5] == 500
    assert not win.document.session.dirty


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_offset_mnemonics_are_unique(qtbot, language, tmp_path, lang):
    win = open_window(qtbot, language, tmp_path, OFFSET, lang)
    d = tidy.OffsetDialog(win, win.document.session, None)
    qtbot.addWidget(d)
    keys = []
    for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
        m = re.search(r"&([^&\s])", w.text())
        if m:
            keys.append(m.group(1).lower())
    assert len(keys) == len(set(keys)), (lang, keys)
