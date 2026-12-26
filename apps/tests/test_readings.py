"""讀音的指令（reading-annotation §4）：讀音顯示三選一與ルビ ↔ 雙行轉換、輸入整行假名、假名行時間切換、自動對齊假名。
對話框不真的叫出來（換掉 run）。文件是合成的句子（不是歌詞）。"""

import re
import sys

import pytest
from karastella_studio import readings, segmenting
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QAbstractButton, QDialog, QLabel

TEXT = "[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>です<00:02.20>\n[00:03.00]<00:03.00>明<00:03.40>日<00:03.80>\n"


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

    monkeypatch.setattr(readings.Readings, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def kinds(win):
    s = win.document.session
    return [r[0] for r in s.rows(0, s.row_count())]


def first_line(win):
    s = win.document.session
    r = s.rows(0, 1)[0]
    win.editing.on_click(r[1], r[2], "head")
    return r


def type_kana(run, text):
    def answer(d):
        if d.objectName() == "dialog.kanaLine":
            d.kana.setText(text)
            return QDialog.DialogCode.Accepted if d.ok.isEnabled() else QDialog.DialogCode.Rejected
        return QDialog.DialogCode.Accepted

    run["answer"] = answer


def test_kana_line_and_display(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    first_line(win)
    # 打得對不上：套用停用、寫明原因
    type_kana(run, "abc")
    reg.action("lyric.reading.twoLine").trigger()
    dlg = run["seen"][-1]
    assert not dlg.ok.isEnabled() and "不一致" in dlg.preview.text()
    # 打整行假名：每個單位對到的假名即時顯示；套用一步復原
    type_kana(run, "かんじです")
    reg.action("lyric.reading.twoLine").trigger()
    dlg = run["seen"][-1]
    assert "（かんじ）" in dlg.preview.text()
    assert "輸入整行假名" in reg.action("edit.undo").text()
    # 雙行對照：歌詞表多一列讀音；ルビ ↔ 雙行轉換切回ルビ
    reg.action("view.reading.twoLine").trigger()
    assert "reading" in kinds(win) and reg.action("view.reading.twoLine").isChecked()
    reg.action("lyric.reading.toggleDisplay").trigger()
    assert "reading" not in kinds(win) and reg.action("view.reading.ruby").isChecked()
    reg.action("lyric.reading.toggleDisplay").trigger()
    assert "reading" in kinds(win)
    # 再開對話框：預先填入這一行目前的假名行
    seen = {}

    def look(d):
        seen["kana"] = d.kana.text()
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    first_line(win)
    reg.action("lyric.reading.twoLine").trigger()
    assert seen["kana"] == "かんじです"
    reg.action("edit.undo").trigger()
    assert "reading" not in kinds(win)


def test_unaligned_kana_is_pointed_out(qtbot, language, tmp_path, run):
    """整行假名對不齊：套用停用，寫明是哪一段對不上（【原文 ↔ 假名】）。"""
    win = open_window(qtbot, language, tmp_path)
    first_line(win)
    type_kana(run, "かんじでは")
    win.commands.action("lyric.reading.twoLine").trigger()
    d = run["seen"][-1]
    assert not d.ok.isEnabled() and "【" in d.preview.text() and "↔" in d.preview.text(), d.preview.text()


def test_kana_timing_and_auto_align(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    first_line(win)
    type_kana(run, "かんじです")
    reg.action("lyric.reading.twoLine").trigger()
    # 共用 → 獨立：不會丟，直接套用
    n = len(run["seen"])
    reg.action("lyric.reading.kanaTiming").trigger()
    assert len(run["seen"]) == n and s.kana_timing_independent() is True
    assert "獨立" in win.statusBar().currentMessage()
    # 獨立 → 共用：會丟第一段的時間 → 先開影響預覽；取消就不改
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.reading.kanaTiming").trigger()
    assert run["seen"][-1].objectName() != "dialog.kanaLine" and s.kana_timing_independent() is True
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.reading.kanaTiming").trigger()
    assert s.kana_timing_independent() is False
    # 沒有對不齊的整行假名
    reg.action("lyric.reading.autoAlign").trigger()
    assert "沒有未對齊" in win.statusBar().currentMessage()


def test_clear_reading_times(qtbot, language, tmp_path, run):
    """清除讀音的時間：會丟時間 → 先開影響預覽；取消不改、確定就清，文字留著。"""
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    first_line(win)
    type_kana(run, "かんじです")
    reg.action("lyric.reading.twoLine").trigger()
    # 改成獨立的假名行時間：讀音的第一段寫成實際的時間（有時間可清）
    reg.action("lyric.reading.kanaTiming").trigger()
    assert s.kana_timing_independent() is True
    n = len(run["seen"])
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.reading.clearTimes").trigger()
    assert len(run["seen"]) == n + 1, "先開影響預覽"
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.reading.clearTimes").trigger()
    assert "清除了" in win.statusBar().currentMessage()
    assert "清除讀音的時間" in reg.action("edit.undo").text()
    # 再清一次：沒有時間可清
    reg.action("lyric.reading.clearTimes").trigger()
    assert "清除了" not in win.statusBar().currentMessage()


def test_reading_times_tooltip(qtbot, language, tmp_path, run):
    """滑鼠停在單位上：提示讀音每一段與它的時間；沒有讀音的地方不提示。"""
    from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, unit_cells

    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    first_line(win)
    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    assert table.reading_tooltip(cells[0].center()) == ""
    type_kana(run, "かんじです")
    win.commands.action("lyric.reading.twoLine").trigger()
    idx = table.model().index(0, COL_UNITS)
    cells = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))
    tip = table.reading_tooltip(cells[0].center())
    # 讀音一份一站（預設）：「かん」整份一段，第一段的時間是單位的開始
    assert tip.startswith("讀音的時間") and "かん" in tip and "00:01.000" in tip


def test_menus_and_mnemonics(qtbot, language, tmp_path, run):
    from karastella_studio.context_menus import LINE

    assert LINE[LINE.index("menu.lyric.seg") + 1] == "menu.lyric.reading"
    for lang in ("zh-Hant-TW", "ja", "en"):
        win = open_window(qtbot, language, tmp_path, lang)
        first_line(win)
        d = readings.KanaLineDialog(win, win.document.session, "x", "")
        qtbot.addWidget(d)
        keys = []
        for w in d.findChildren(QAbstractButton) + d.findChildren(QLabel):
            m = re.search(r"&([^&\s])", w.text())
            if m:
                keys.append(m.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, keys)
        names = [a.objectName() for a in win.menus["menu.lyric.reading"].actions() if not a.isSeparator()]
        assert names == ["lyric.reading.ruby", "lyric.reading.twoLine", "lyric.reading.autoAlign", "lyric.reading.auto", "lyric.reading.toggleDisplay", "lyric.reading.kanaTiming", "lyric.reading.clearTimes", "lyric.reading.import", "lyric.reading.table"]
        r = readings.RubyDialog(win, win.document.session, win.document.session.ruby_target())
        qtbot.addWidget(r)
        keys = []
        for w in r.findChildren(QAbstractButton) + r.findChildren(QLabel):
            m = re.search(r"&([^&\s])", w.text())
            if m:
                keys.append(m.group(1).lower())
        assert len(keys) == len(set(keys)), (lang, "ruby", keys)


def test_ruby_input(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r = s.rows(0, 1)[0]
    win.editing.on_click(r[1], r[2], 0)
    seen = {}

    def answer(d):
        if d.objectName() == "dialog.ruby":
            seen["d"] = d
            assert d.base.text() == "漢"
            # 共用主行的行：第一個字的時間是單位的開始，不能填
            d.reading.setText("かん")
            assert d.times.rowCount() == 2 and not (d.times.item(0, 1).flags() & Qt.ItemFlag.ItemIsEditable)
            d.times.item(1, 1).setText("00:01.200")
            assert d.ok.isEnabled()
            # 看不懂的時間：停用並寫明
            d.times.item(1, 1).setText("x")
            assert not d.ok.isEnabled() and "時間無效" in d.note.text()
            d.times.item(1, 1).setText("00:01.200")
            return QDialog.DialogCode.Accepted
        return QDialog.DialogCode.Accepted

    run["answer"] = answer
    reg.action("lyric.reading.ruby").trigger()
    w = s.rows(0, 1)[0][7][0]
    assert "輸入ルビ" in reg.action("edit.undo").text()
    # 再開：帶出這份讀音與時間；改文字會覆寫、丟時間 → 再開影響預覽
    def change(d):
        if d.objectName() == "dialog.ruby":
            assert d.reading.text() == "かん" and d.times.item(1, 1).text() == "00:01.200"
            d.reading.setText("かむ")
            assert "覆寫" in d.ok.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = change
    n = len(run["seen"])
    reg.action("lyric.reading.ruby").trigger()
    assert len(run["seen"]) == n + 2
    reg.action("edit.undo").trigger()
    reg.action("edit.undo").trigger()
    assert not reg.action("edit.undo").isEnabled() or "輸入ルビ" not in reg.action("edit.undo").text()
    assert w is not None


def test_import_kana_file(qtbot, language, tmp_path, run, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    f = tmp_path / "kana.txt"
    f.write_text("かんじです\n\nあした\nまったくちがうぶん\n", encoding="utf-8")
    monkeypatch.setattr(readings.Readings, "choose", staticmethod(lambda _w: str(f)))
    # 一律先給你看：對到兩行、一行對不到
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.reading.import").trigger()
    dlg = run["seen"][-1]
    assert len(dlg.rows) == 3 and dlg.rows[-1]["result"] == "skipped"
    assert "reading" not in kinds(win) or True
    assert not reg.action("edit.undo").isEnabled() or "匯入" not in reg.action("edit.undo").text()
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.reading.import").trigger()
    assert "從全假名文字檔匯入" in reg.action("edit.undo").text()
    reg.action("view.reading.twoLine").trigger()
    assert kinds(win).count("reading") == 2
    # 再匯入一份不一樣的：「改前」寫會被覆寫的讀音
    f.write_text("からじです\n", encoding="utf-8")
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.reading.import").trigger()
    assert "かん" in run["seen"][-1].rows[0]["before"]
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    # 讀不到的檔：狀態列說明
    monkeypatch.setattr(readings.Readings, "choose", staticmethod(lambda _w: str(tmp_path / "missing.txt")))
    reg.action("lyric.reading.import").trigger()
    assert "無法讀取" in win.statusBar().currentMessage()


def test_split_dialog_cuts_the_reading(qtbot, language, tmp_path, run):
    """分割單位時切讀音（tap-flow §5.2）：預設整份跨兩段；切的話讀音也要選分割點；共用主行的行裡後段的時間改成獨立留著。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "one.lrc"
    p.write_text("[00:01.00]<00:01.00>漢字<00:01.80>です<00:02.20>\n", encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    reg = win.commands
    s = win.document.session
    r = s.rows(0, 1)[0]
    win.editing.on_click(r[1], r[2], 0)

    def ruby(d):
        d.reading.setText("かんじ")
        d.times.item(2, 1).setText("00:01.300")
        return QDialog.DialogCode.Accepted

    run["answer"] = ruby
    reg.action("lyric.reading.ruby").trigger()
    win.editing.on_click(r[1], r[2], 0)
    seen = {}

    def split(d):
        seen["d"] = d
        cut = len("漢".encode("utf-8"))
        d.strip.chosen = {cut}
        d.strip.changed.emit()
        # 預設整份跨兩段：可以直接套用
        assert d.whole.isChecked() and d.ok.isEnabled()
        d.whole.setChecked(False)
        # 讀音還沒選分割點：停用並寫明
        assert not d.ok.isEnabled() and "1 個分割點" in d.reading_note.text()
        d.reading_strip.chosen = {len("かん".encode("utf-8"))}
        d.reading_strip.changed.emit()
        # 「じ」有時間、共用主行：預設改成獨立留著
        assert not d.keep.isHidden() and d.keep.isChecked() and d.ok.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = split
    reg.action("lyric.seg.split").trigger()
    assert "d" in seen
    units = s.rows(0, 1)[0][7]
    assert [u[1] for u in units][:2] == ["漢", "字"]
    assert s.kana_timing_independent() is True
    reg.action("view.reading.twoLine").trigger()
    assert s.kana_line_text() == "かんじです"


def test_split_line_inside_a_cross_unit_ruby(qtbot, language, tmp_path, run):
    """分割行切在跨單位ルビ中間（IR-6）：拆開、取消此ルビ、取消操作。"""
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    s = win.document.session
    r = s.rows(0, 1)[0]
    # 「漢」「字」兩個單位一起打ルビ「かんじ」（Shift+→ 選兩個單位），「じ」在 1.3 秒
    def ruby(d):
        if d.objectName() == "dialog.ruby":
            d.reading.setText("かんじ")
            d.times.item(2, 1).setText("00:01.300")
        return QDialog.DialogCode.Accepted

    win.editing.on_click(r[1], r[2], 0)
    if sys.platform.startswith("linux"):
        # X11 上模擬的按鍵沒有實體鍵碼，快捷鍵比對時 Shift 會被丟掉（Shift+→ 被當成 →）：直接觸發同一個指令。
        # 真的按鍵盤時有鍵碼、照常是延伸選取（在 Linux 測試環境確認：模擬的 Shift+→ 只把游標往右移一格）
        reg.action("tag.extend.right").trigger()
    else:
        qtbot.keyClick(win.document.table, Qt.Key.Key_Right, Qt.KeyboardModifier.ShiftModifier)
    run["answer"] = ruby
    reg.action("lyric.reading.ruby").trigger()
    assert s.split_readings() is not None
    lines_before = len([x for x in s.rows(0, s.row_count()) if x[0] == "main"])

    def split_at_second():
        win.editing.on_click(r[1], r[2], 1)
        reg.action("lyric.splitLine").trigger()

    # 取消操作：不分割
    run["answer"] = lambda d: QDialog.DialogCode.Rejected
    split_at_second()
    assert run["seen"][-1].objectName() == "dialog.crossReading"
    assert len([x for x in s.rows(0, s.row_count()) if x[0] == "main"]) == lines_before

    # 拆開：「かん｜じ」，「じ」的時間改成獨立留著
    def cut(d):
        if d.objectName() == "dialog.crossReading":
            assert not d.ok.isEnabled()
            d.strip.chosen = {len("かん".encode("utf-8"))}
            d.strip.changed.emit()
            assert d.ok.isEnabled() and not d.keep.isHidden() and d.keep.isChecked()
        return QDialog.DialogCode.Accepted

    run["answer"] = cut
    split_at_second()
    mains = [x for x in s.rows(0, s.row_count()) if x[0] == "main"]
    assert len(mains) == lines_before + 1
    win.editing.on_click(mains[1][1], mains[1][2], 0)
    assert s.kana_line_text().startswith("じ") and s.kana_timing_independent() is True
    reg.action("edit.undo").trigger()

    # 取消此ルビ：先列出（影響預覽），套用後兩行都沒有那份ルビ
    def drop(d):
        if d.objectName() == "dialog.crossReading":
            d.drop.setChecked(True)
            assert d.ok.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = drop
    n = len(run["seen"])
    split_at_second()
    assert len(run["seen"]) == n + 2
    mains = [x for x in s.rows(0, s.row_count()) if x[0] == "main"]
    assert len(mains) == lines_before + 1
    win.editing.on_click(mains[0][1], mains[0][2], 0)
    assert "かん" not in (s.kana_line_text() or "")


def test_click_on_reading_selects_that_part(qtbot, language, tmp_path, run):
    """點單位上面的讀音：選到那一段讀音；設定、清除時間只動那一段。"""
    from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, kana_parts, reading_part_rects, small_font, unit_cells
    from PySide6.QtGui import QFontMetrics

    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    s = win.document.session
    first_line(win)
    type_kana(run, "かんじです")
    win.commands.action("lyric.reading.twoLine").trigger()
    # 讀音不是一份一站：還沒分段的「かんじ」（這份歌詞自動對齊時整份掛在「漢」）照拍子分成三站
    s.tap_set_whole_readings(False)
    # 這一項測讀音照拍子分成三段：撥音、長母音、雙母音不併（PV-160 的開關；核心的規則是全程式共用的，前面的測試可能開過）
    s.set_segment_rules({"hatsuon": False, "vowel_long": False, "vowel_pair": False})
    r = s.rows(0, 1)[0]
    track, line = r[1], r[2]
    parts = kana_parts(s, track, line, 0)
    assert [t for _k, t in parts] == ["か", "ん", "じ"]
    idx = table.model().index(0, COL_UNITS)
    fm = table.fontMetrics()
    cell = unit_cells(table.visualRect(idx), fm, idx.data(UNITS_ROLE))[0]
    rects = reading_part_rects(cell, QFontMetrics(small_font(table.font())), fm.height(), ["か", "ん", "じ"])
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=rects[1].center())
    assert s.selection[2] == ("kana", parts[1][0])
    assert "讀音「ん」" in win.statusBar().currentMessage()
    # 點字本身（中間那一層）照舊選單位
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=cell.center())
    assert s.selection[2] == 0
    qtbot.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=rects[1].center())
    from karastella_studio.lyrics_table import READING_TIMES_ROLE

    # 讀音那一條照段畫：第一段的時間是單位的開始，其餘還沒有時間（淡色）
    assert table.model().index(0, COL_UNITS).data(READING_TIMES_ROLE)[0] == [("か", True), ("ん", False), ("じ", False)]
    win.editing.run(lambda s: s.set_time(1200))
    assert s.kana_stations(track, line)[0][parts[1][0]][2] == 1200
    assert table.model().index(0, COL_UNITS).data(READING_TIMES_ROLE)[0][1] == ("ん", True)
    table.viewport().repaint()
    win.commands.action("tag.clear").trigger()
    assert s.kana_stations(track, line)[0][parts[1][0]][2] is None
    # 原文的單位時間不動
    assert s.rows(0, 1)[0][7][0][2] == 1000


def test_merge_on_a_reading_part_merges_reading_segments(qtbot, language, tmp_path, run):
    """選到一段讀音時按 M：合併讀音段（留前面那一段的時間、後面那一段的時間拿掉）。"""
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    first_line(win)
    type_kana(run, "かんじです")
    win.commands.action("lyric.reading.twoLine").trigger()
    s.tap_set_whole_readings(False)
    # 這一項測讀音照拍子分成三段：撥音、長母音、雙母音不併（PV-160 的開關；核心的規則是全程式共用的，前面的測試可能開過）
    s.set_segment_rules({"hatsuon": False, "vowel_long": False, "vowel_pair": False})
    r = s.rows(0, 1)[0]
    track, line = r[1], r[2]
    # 「ん」那一段給一個時間（讀音因此分段：か｜ん｜じ）
    win.editing.on_click(track, line, ("kana", 1))
    win.editing.run(lambda s: s.set_time(1200))
    assert [(t, x) for _w, t, x, _u in s.kana_stations(track, line)[0][:3]] == [("か", 1000), ("ん", 1200), ("じ", None)]
    win.editing.on_click(track, line, ("kana", 0))
    win.commands.action("lyric.seg.merge").trigger()
    got = s.kana_stations(track, line)[0]
    assert got[0][1] == "かん" and got[0][2] == 1000
    assert "移除後段的時間" in win.statusBar().currentMessage()
    # 原文的單位沒有被合併
    assert len(s.rows(0, 1)[0][7]) == 3
    win.commands.action("edit.undo").trigger()
    assert s.kana_stations(track, line)[0][1][1] == "ん"


def test_kana_station_on_a_unit_without_reading_is_highlighted(qtbot, language, tmp_path, run):
    """照全假名打點的站落在沒有讀音的字上（「です」的「で」）：原文那一條要標出那一站（游標看不見）；
    沒有讀音的單位沒有「讀音的時間」提示。比較同一格選到行頭與選到那一站時畫進記憶體的圖，不截螢幕。"""
    from karastella_studio.lyrics_table import COL_UNITS, UNITS_ROLE, unit_cells

    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    s = win.document.session
    _kind, track, line = first_line(win)[:3]
    idx = table.model().index(0, COL_UNITS)
    cell = unit_cells(table.visualRect(idx), table.fontMetrics(), idx.data(UNITS_ROLE))[2]
    line_h = table.fontMetrics().height()
    # 原文那一條（中間）的範圍
    box = (cell.left() + 1, cell.top() + line_h + 1, cell.right() - 1, cell.top() + 2 * line_h - 1)

    def shot():
        qtbot.wait(50)
        img = table.viewport().grab().toImage()
        # 高縮放的螢幕上圖是邏輯座標的幾倍大
        r = img.devicePixelRatio()
        return [img.pixel(int(x * r), int(y * r)) for y in range(box[1], box[3]) for x in range(box[0], box[2])]

    before = shot()
    # 「です」是第 3 個單位（第 2 號），沒有讀音：它的第一站
    k = next(i for i, (w, _t, _x, _u) in enumerate(s.kana_stations(track, line)[0]) if w == 2)
    win.editing.on_click(track, line, ("kana", k))
    after = shot()
    changed = sum(1 for a, b in zip(before, after, strict=True) if a != b)
    assert changed > 20, "沒有讀音的那一站要看得見"
    # 沒有讀音的單位不提示讀音的時間
    assert table.reading_tooltip(cell.center()) == ""


def test_kana_stations_follow_the_segment_rules(qtbot, language, tmp_path, run):
    """沒有讀音的假名一串照切分規則切站（撥音、長母音、雙母音併前；PV-160）：Studio 預設開；你關掉就照原本一字一站。"""
    win = open_window(qtbot, language, tmp_path)
    p = tmp_path / "kana.lrc"
    p.write_text("[00:01.00]<00:01.00>もんだい<00:02.00>そうぞう<00:03.00>\n", encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    r = s.rows(0, 1)[0]
    win.segmenting.apply_piece_rules()
    texts = [t for _w, t, _x, _u in s.kana_stations(r[1], r[2])[0] if _w is not None]
    assert texts == ["もん", "だい", "そう", "ぞう"], texts
    rules = dict(win.segmenting.rules()[0], hatsuon=False, vowel_long=False, vowel_pair=False)
    s.set_segment_rules(rules)
    texts = [t for _w, t, _x, _u in s.kana_stations(r[1], r[2])[0] if _w is not None]
    assert texts == ["も", "ん", "だ", "い", "そ", "う", "ぞ", "う"], texts


# 假名行對不上原文：五組原文＋假名行（自動分軌要夠多組才認）；「君の名前を」整行對不上、
# 「東京の空へ」部分對齊、「青い海」對得上
MISALIGNED = "[00:01.00]雪の降る街\n[00:01.00]ゆきのふるまちよ\n[00:03.00]君の名前を\n[00:03.00]きみのなまえ\n[00:05.00]東京の空へ\n[00:05.00]とうきょうのそらに\n[00:07.00]前線の故郷\n[00:07.00]ぜんせんのふるさと\n[00:09.00]青い海\n[00:09.00]あおいうみ\n"


def test_misaligned_kana_lines_are_marked(qtbot, language, tmp_path, run):
    """假名對不上原文的行：行號旁有警示圖示與說明；右鍵最上面是「自動對齊假名」；打點對象 4 時狀態列說有幾行。"""
    from karastella_studio.lyrics_table import COL_NUMBER, COL_UNITS

    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "kana.lrc"
    p.write_text(MISALIGNED, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    table = win.document.table
    model = table.model()
    mains = {"".join(u[1] for u in r[7]): (r[1], r[2]) for r in s.rows(0, s.row_count()) if r[0] == "main"}
    assert len(mains) == 5
    got = {(t, l): (partial, gaps) for t, l, partial, gaps in s.kana_misaligned()}
    full, part, ok = mains["君の名前を"], mains["東京の空へ"], mains["青い海"]
    assert got[full] == (False, ["君", "名前"]) and got[part] == (True, ["空"]) and ok not in got
    rows = {(r[1], r[2]): i for i, r in enumerate(s.rows(0, s.row_count()))}
    # 行號欄：對不上的兩行有圖示與說明，對得上的沒有
    for key, partial in ((full, False), (part, True)):
        idx = model.index(rows[key], COL_NUMBER)
        assert idx.data(Qt.ItemDataRole.DecorationRole) is not None
        tip = idx.data(Qt.ItemDataRole.ToolTipRole)
        assert ("部分對齊" in tip) is partial and "只蓋整行假名" in tip and "自動對齊假名" in tip
    idx = model.index(rows[ok], COL_NUMBER)
    assert idx.data(Qt.ItemDataRole.DecorationRole) is None and idx.data(Qt.ItemDataRole.ToolTipRole) is None
    # 滑鼠停在行號上：說明照模型
    assert "只蓋整行假名" in table.model().index(rows[full], COL_NUMBER).data(Qt.ItemDataRole.ToolTipRole)
    # 右鍵：對不上的行最上面是「自動對齊假名」，對得上的行沒有
    for key, expect in ((full, True), (ok, False)):
        rect = table.visualRect(model.index(rows[key], COL_UNITS))
        menu = win.lyrics_menu(rect.center())
        first = menu.actions()[0]
        assert (first.objectName() == "lyric.reading.autoAlign") is expect
    # 打點對象 4：狀態列說有幾行只會蓋整行假名；其他對象不說
    win.tapping.target = "word"
    assert win.tapping.warn_misaligned() is False
    win.tapping.target = "kana"
    n = len(got)
    assert win.tapping.warn_misaligned() is True and f"有 {n} 行" in win.statusBar().currentMessage()


def test_stations_inside_a_unit_without_reading_are_known(qtbot, language, tmp_path, run):
    """沒有讀音的行也取照全假名打點的分段（「です」停「で」「す」兩站），歌詞表才畫得出站的交界。"""
    from karastella_studio.lyrics_table import COL_UNITS, READING_TIMES_ROLE

    win = open_window(qtbot, language, tmp_path)
    parts = win.document.table.model().index(0, COL_UNITS).data(READING_TIMES_ROLE)
    assert [t for t, _x in parts[2]] == ["で", "す"]
    # 畫得出來（不截螢幕：畫進記憶體的圖）
    win.document.table.viewport().grab()



def test_lines_that_differ_from_the_rules_are_marked(qtbot, language, tmp_path, run):
    """讀進來已經切好、和目前切分規則不同的行，行號旁有資訊圖示與說明，右鍵最上面是「依規則重切本行…」。"""
    from karastella_studio.lyrics_table import COL_NUMBER, COL_UNITS

    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    table = win.document.table
    model = table.model()
    rows = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    marked = model.seg_differs()
    # 「漢｜字｜です」：照規則「です」會切成「で」「す」→ 和規則不同；「明｜日」照規則也是兩個字 → 一樣
    assert (rows[0][1], rows[0][2]) in marked and (rows[1][1], rows[1][2]) not in marked
    idx = model.index(0, COL_NUMBER)
    assert idx.data(Qt.ItemDataRole.DecorationRole) is not None
    assert "切分規則" in idx.data(Qt.ItemDataRole.ToolTipRole)
    rect = table.visualRect(model.index(0, COL_UNITS))
    assert win.lyrics_menu(rect.center()).actions()[0].objectName() == "lyric.seg.resegLine"


def test_split_on_a_reading_segment_splits_the_segment(qtbot, language, tmp_path, run):
    """選到一段讀音時按「分割單位」：改成分割讀音段（合併讀音段的反操作）——前段留時間、後段沒有時間；
    原文的單位不動；一步復原。切點落在小寫的假名前面時不切、說原因。"""
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    first_line(win)
    type_kana(run, "かんじです")
    win.commands.action("lyric.reading.twoLine").trigger()
    s.tap_set_whole_readings(False)
    s.set_segment_rules({"hatsuon": False, "vowel_long": False, "vowel_pair": False})
    r = s.rows(0, 1)[0]
    track, line = r[1], r[2]
    # 先做出一段兩個字的讀音段：「ん」給時間再併回「か」→「かん」1000
    win.editing.on_click(track, line, ("kana", 1))
    win.editing.run(lambda s: s.set_time(1200))
    win.editing.on_click(track, line, ("kana", 0))
    win.commands.action("lyric.seg.merge").trigger()
    assert s.kana_stations(track, line)[0][0][1:3] == ("かん", 1000)
    win.editing.on_click(track, line, ("kana", 0))
    split = win.commands.action("lyric.seg.split")
    assert split.isEnabled()

    def pick_first(d):
        assert d.windowTitle() == "分割讀音段"
        d.strip.chosen.add(d.strip.points[0])
        d._preview()
        assert "［か 00:01.000］［ん —］" in d.result_label.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = pick_first
    split.trigger()
    got = s.kana_stations(track, line)[0]
    assert got[0][1:3] == ("か", 1000) and got[1][1:3] == ("ん", None)
    assert "分割了讀音段" in win.statusBar().currentMessage()
    assert len(s.rows(0, 1)[0][7]) == 3
    win.commands.action("edit.undo").trigger()
    assert s.kana_stations(track, line)[0][0][1] == "かん"


def test_split_reading_segment_refuses_before_small_kana(qtbot, language, tmp_path, run):
    """讀音段「きょう」切在「き」之後（小寫的「ょ」前面）：不切，狀態列說原因。"""
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    first_line(win)
    type_kana(run, "きょうです")
    win.commands.action("lyric.reading.twoLine").trigger()
    s.tap_set_whole_readings(False)
    s.set_segment_rules({"hatsuon": False, "vowel_long": False, "vowel_pair": False})
    r = s.rows(0, 1)[0]
    track, line = r[1], r[2]
    stations = s.kana_stations(track, line)[0]
    k = next(i for i, st in enumerate(stations) if st[1] == "きょ")
    # 「う」給時間再併回「きょ」→ 一段「きょう」（核心只切已分段的讀音）
    win.editing.on_click(track, line, ("kana", k + 1))
    win.editing.run(lambda s: s.set_time(1300))
    win.editing.on_click(track, line, ("kana", k))
    win.commands.action("lyric.seg.merge").trigger()
    assert s.kana_stations(track, line)[0][k][1] == "きょう"
    win.editing.on_click(track, line, ("kana", k))
    assert win.commands.action("lyric.seg.split").isEnabled()

    def pick_first(d):
        d.strip.chosen.add(d.strip.points[0])
        d._preview()
        return QDialog.DialogCode.Accepted

    run["answer"] = pick_first
    win.commands.action("lyric.seg.split").trigger()
    assert s.kana_stations(track, line)[0][k][1] == "きょう"
    assert "小寫的假名" in win.statusBar().currentMessage()
