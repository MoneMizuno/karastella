"""複製時間、特殊貼上（只貼時間）：A 段複製時間 → B 段（幾乎相同）特殊貼上；相同的字才貼、
對不上的不動並列出；先選平移方式、再開影響預覽；一步復原；選單與右鍵都有。文件是合成的句子（不是歌詞）。"""

import pytest
from karastella_studio import segmenting, timeclip
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

TEXT = (
    "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n"
    "[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"
    "[00:10.00]<00:10.00>あ<00:10.10>い<00:10.20>\n"
    "[00:12.00]<00:12.00>う<00:12.10>か<00:12.20>え<00:12.30>\n"
)


@pytest.fixture
def run(monkeypatch):
    state = {"mode": "target", "how": "same", "seen": [], "preview": lambda d: QDialog.DialogCode.Accepted, "ask": True, "asked": []}
    # 記住上次的選項（PV-475）是模組層的狀態：每個測試從預設起
    monkeypatch.setattr(timeclip, "LAST", {"how": "same", "mode": "target"})

    def mode_dialog(d):
        state["seen"].append(d)
        state["opened_with"] = (d.how(), d.mode())
        d.buttons[state["mode"]].setChecked(True)
        d.how_buttons[state["how"]].setChecked(True)
        return QDialog.DialogCode.Accepted

    def ask(box):
        state["asked"].append(box.informativeText())
        return state["ask"]

    monkeypatch.setattr(timeclip.TimeClipboard, "ask", staticmethod(ask))

    def preview(d):
        state["seen"].append(d)
        return state["preview"](d)

    monkeypatch.setattr(timeclip.TimeClipboard, "run", staticmethod(mode_dialog))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(preview))
    return state


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def starts(win, row):
    return [u[2] for u in win.document.session.rows(row, row + 1)[0][7]]


def test_copy_and_paste_times_between_two_almost_equal_parts(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r0, r1, r2 = (s.rows(i, i + 1)[0] for i in range(3))
    # 還沒複製：特殊貼上說明怎麼做
    win.editing.on_click(r2[1], r2[2], 0)
    reg.action("edit.pasteTimes").trigger()
    assert "尚未複製時間" in win.statusBar().currentMessage()
    # A 段：第 1 行行頭到第 2 行行尾
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r1[1], r1[2], "end")
    reg.action("edit.copyTimes").trigger()
    assert "已複製 4 個單位" in win.statusBar().currentMessage()
    # B 段第一個字：平移到它原本的時間
    win.editing.on_click(r2[1], r2[2], 0)
    seen = {}

    def preview(d):
        seen["rows"] = list(d.rows)
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    run["preview"] = preview
    reg.action("edit.pasteTimes").trigger()
    assert [d.objectName() for d in run["seen"]] == ["dialog.pasteTimes", "dialog.pasteTimesPreview"]
    assert "+9000 ms" in seen["summary"]
    assert seen["rows"][1]["choice"] == "未對上：か"
    assert starts(win, 2) == [10_000, 10_500]
    assert starts(win, 3) == [12_000, 12_100, 12_500]
    assert "特殊貼上（只貼時間）" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert starts(win, 2) == [10_000, 10_100]
    # 取消影響預覽：不改
    run["preview"] = lambda d: QDialog.DialogCode.Rejected
    win.editing.on_click(r2[1], r2[2], 0)
    reg.action("edit.pasteTimes").trigger()
    assert starts(win, 2) == [10_000, 10_100]


def test_times_that_move_along_are_written_in_the_preview(qtbot, language, tmp_path, run):
    """複製來沒有讀音的逐字時間、目標有：放不下時跟著開始平移，影響預覽要寫出來（不是只寫貼了幾個）。"""
    win = open_window(qtbot, language, tmp_path)
    p = tmp_path / "ruby.lrc"
    # 讀音只套在第 2 行（從 9 秒起）：「漢」的第二段讀音在 10.20
    p.write_text("[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>\n[00:10.00]<00:10.00>漢<00:10.40>字<00:10.80>\n@Ruby1=漢,か[00:00.20]ん,[00:09.00]\n", encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s, reg = win.document.session, win.commands
    r0, r1 = (s.rows(i, i + 1)[0] for i in range(2))

    def kana():
        return [x[2] for x in s.kana_stations(r1[1], r1[2])[0]][:2]

    assert kana() == [10_000, 10_200]
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    reg.action("edit.copyTimes").trigger()
    win.editing.on_click(r1[1], r1[2], 0)
    run["mode"] = "original"
    seen = {}

    def preview(d):
        seen["choice"] = d.rows[0]["choice"]
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    run["preview"] = preview
    reg.action("edit.pasteTimes").trigger()
    assert starts(win, 1) == [1_000, 1_400]
    assert kana() == [1_000, 1_200], "讀音的時間跟著移，不會留在 10 秒"
    assert "隨開始平移" in seen["choice"] and "個結束或讀音的時間隨開始平移" in seen["summary"], seen
    reg.action("edit.undo").trigger()
    assert kana() == [10_000, 10_200]


def test_menus_and_context_menus(qtbot, language, tmp_path, run):
    from karastella_studio.context_menus import LINE, MULTI, UNIT

    for menu in (LINE, UNIT, MULTI):
        assert menu[-2:] == ("edit.copyTimes", "edit.pasteTimes")
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    assert reg.action("edit.copyTimes").shortcut().toString() == "Ctrl+Shift+C"
    assert reg.action("edit.pasteTimes").shortcut().toString() == "Ctrl+Shift+V"
    # 打點模式中特殊貼上停用、複製照常
    win.timeclip.update_enabled()
    assert reg.action("edit.copyTimes").isEnabled() and reg.action("edit.pasteTimes").isEnabled()


def test_dialog_offers_how_and_four_shift_modes_and_remembers_the_last_choice(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r0, r1, r2, r3 = (s.rows(i, i + 1)[0] for i in range(4))
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    reg.action("edit.copyTimes").trigger()
    # 第 3 行行頭起照順序貼、對齊選取的那一站（行頭 10.000）：一站對一站（行頭、あ、い、行尾），不看文字
    win.editing.on_click(r2[1], r2[2], "head")
    seen = {}

    def preview(d):
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    run.update(how="order", mode="target", preview=preview)
    reg.action("edit.pasteTimes").trigger()
    dlg = run["seen"][0]
    assert dlg.findChild(type(dlg.buttons["target"]), "pasteTimes.how.order") is not None
    assert set(dlg.buttons) == {"target", "perline", "playhead", "original"}
    assert "行頭" in dlg.buttons["target"].text() and "00:10.000" in dlg.buttons["target"].text()
    assert not dlg.buttons["playhead"].isEnabled()  # 沒有載入音訊
    assert "summary" in seen, win.statusBar().currentMessage()
    assert "依順序" in seen["summary"] and "對齊選取的字" in seen["summary"]
    assert starts(win, 2) == [10_000, 10_500]  # 「い」← 複製來第三站（い 1.500）＋9 秒
    assert s.rows(2, 3)[0][10] == 11_000  # 行尾 ← 複製來第四站（行尾 2.000）＋9 秒
    # 下次打開照上次選的（PV-475）
    run["seen"].clear()
    run.update(how="same", mode="target")
    win.editing.on_click(r2[1], r2[2], 0)
    reg.action("edit.pasteTimes").trigger()
    assert run["opened_with"] == ("order", "target")


def test_no_matching_text_explains_and_offers_order(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r0, r1 = (s.rows(i, i + 1)[0] for i in range(2))
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    reg.action("edit.copyTimes").trigger()
    # 「あい」貼到「うえ」：照相同的字一個都沒對上 → 不開預覽、說明並問要不要照順序
    win.editing.on_click(r1[1], r1[2], 0)
    run["ask"] = False
    reg.action("edit.pasteTimes").trigger()
    assert len(run["asked"]) == 1 and "あい" in run["asked"][0] and "依順序貼上" in run["asked"][0]
    assert [d.objectName() for d in run["seen"]] == ["dialog.pasteTimes"]
    # 按「照順序貼」：改照順序試算、開影響預覽
    run["ask"] = True
    run["seen"].clear()
    reg.action("edit.pasteTimes").trigger()
    assert [d.objectName() for d in run["seen"]] == ["dialog.pasteTimes", "dialog.pasteTimesPreview"]


def test_single_station_is_written_directly_with_a_status_message(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r1, r2 = (s.rows(i, i + 1)[0] for i in (1, 2))
    # 只選一個單位（沒有範圍）複製＝只有那一站（第 3 行「い」的開始 10.100）
    win.editing.on_click(r2[1], r2[2], 1)
    reg.action("edit.copyTimes").trigger()
    assert s.time_clip_info()["single"]
    # 貼到第 2 行的行尾：不開對話框、直接寫，狀態列說明
    win.editing.on_click(r1[1], r1[2], "end")
    reg.action("edit.pasteTimes").trigger()
    assert run["seen"] == []
    assert s.rows(1, 2)[0][10] == 10_100
    assert win.statusBar().currentMessage() == "行尾 ← 00:10.100（Ctrl+Z 復原）"
    reg.action("edit.undo").trigger()
    assert s.rows(1, 2)[0][10] == 4_000


def test_per_line_alignment_shifts_each_line_by_its_own_head(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r0, r1, r2 = (s.rows(i, i + 1)[0] for i in range(3))
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r1[1], r1[2], "end")
    reg.action("edit.copyTimes").trigger()
    win.editing.on_click(r2[1], r2[2], "head")
    seen = {}

    def preview(d):
        seen["summary"] = d.summary.text()
        return QDialog.DialogCode.Accepted

    run.update(mode="perline", preview=preview)
    reg.action("edit.pasteTimes").trigger()
    assert "每一行對齊目標行原本的行頭" in seen["summary"] and "+9000 ms" in seen["summary"]
    assert starts(win, 2) == [10_000, 10_500]
    assert starts(win, 3) == [12_000, 12_100, 12_500]


def test_tap_paste_uses_the_moment_of_the_key_press(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r0, r2 = (s.rows(i, i + 1)[0] for i in (0, 2))
    win.editing.on_click(r0[1], r0[2], "head")
    win.ranges.select_to(r0[1], r0[2], "end")
    reg.action("edit.copyTimes").trigger()
    # 打點模式按 Ctrl+Shift+V 時，打點模式讀時鐘、交過來的時間＝複製來的第一個時間點（這裡直接給）
    win.editing.on_click(r2[1], r2[2], 0)
    win.timeclip.tap_paste(20_000)
    assert run["seen"] == []
    assert starts(win, 2) == [20_000, 20_500]
    assert win.statusBar().currentMessage().startswith("打點貼上：")
    assert "特殊貼上（只貼時間）" in reg.action("edit.undo").text()
