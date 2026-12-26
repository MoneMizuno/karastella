"""屬性面板與讀音面板（studio-ui §1.3；S12、S16）：選取的那一站的欄位、改時間（一個復原步驟）、聲部與強調、
沒有選取時的專案資訊、時間欄位的右鍵；讀音面板邊打邊預覽、套用整行假名、按鈕和選單共用同一個 QAction。
文件是合成的句子（不是歌詞）。"""

from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtGui import QFocusEvent, QInputMethodEvent
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

TEXT = "[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>です<00:02.20>\n[00:03.00]<00:03.00>明<00:03.40>日<00:03.80>\n"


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


def select(win, row, station):
    s = win.document.session
    r = s.rows(row, row + 1)[0]
    s.select(r[1], r[2], station)
    win.properties.refresh()
    win.reading_panel.refresh()
    return r


def ime(widget, text):
    """像輸入法那樣送字（QTest.keyClicks 只收 ASCII，日文字會讓行程直接結束）。"""
    e = QInputMethodEvent()
    e.setCommitString(text)
    QApplication.sendEvent(widget, e)


def test_properties_fields_and_edits(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    p = win.properties
    s = win.document.session
    select(win, 0, 1)
    assert "第 1 行第 2 個單位「字」" in p.where.text()
    assert p.time.text() == "00:01.400" and p.end.text() == "00:01.800"
    # 改時間：Enter 套用，一個復原步驟
    p.time.setText("00:01.500")
    p.apply_time()
    assert s.rows(0, 1)[0][7][1][2] == 1500 and p.time.text() == "00:01.500"
    win.commands.action("edit.undo").trigger()
    assert s.rows(0, 1)[0][7][1][2] == 1400
    # 看不懂的時間：不改、寫明
    p.time.setText("abc")
    p.apply_time()
    assert s.rows(0, 1)[0][7][1][2] == 1400 and "不是有效的時間" in win.statusBar().currentMessage()
    # 聲部、強調（和「標註」同一條路）
    p.part.setCurrentIndex(p.part.findData("backing"))
    p.apply_part(p.part.currentIndex())
    assert s.mark_state()["part"] == "backing"
    p.emphasis.click()
    assert s.mark_state()["emphasis"] is True and p.emphasis.isChecked()
    # 主軌的行沒有配對
    assert p.pair.text() == "—"
    # 時間欄位的右鍵（S12）
    names = [a.objectName() for a in p.time.build_context_menu().actions() if a.objectName()]
    assert "tag.setToPlayhead" in names and "tag.clear" in names


def test_project_info_without_selection(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.properties.refresh()
    assert win.properties.form_box.isHidden()
    assert "音檔：尚未載入" in win.properties.project.text()


def test_reading_panel_previews_and_applies(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    rp = win.reading_panel
    s = win.document.session
    select(win, 0, 0)
    assert rp.original.text() == "漢字です"
    rp.kana.setText("かんじです")
    rp.preview_plan()
    assert rp.preview.text() and rp.apply_button.isEnabled()
    rp.apply()
    assert s.kana_line_text() == "かんじです"
    # 按鈕和選單共用同一個 QAction
    from PySide6.QtWidgets import QToolButton

    ruby = rp.dock.findChild(QToolButton, "readingPanel.ruby")
    assert ruby.defaultAction() is win.commands.action("lyric.reading.ruby")


def test_reading_panel_keeps_what_you_typed_on_the_same_line(qtbot, language, tmp_path):
    """打到一半、還沒套用：別處改了歌詞、進出打點模式都留著；換到別行才放棄，狀態列說是第幾行。"""
    win = open_window(qtbot, language, tmp_path)
    rp, s = win.reading_panel, win.document.session
    select(win, 0, 0)
    before = s.kana_line_text() or ""
    ime(rp.kana, "かん")
    typed = rp.kana.text()
    assert typed != before and rp.unapplied()
    # 別處改了歌詞（同一行）
    win.editing.run(lambda x: x.set_time(1_234))
    assert rp.kana.text() == typed and rp.unapplied()
    # 進出打點模式
    tap = win.commands.action("tag.tapMode")
    tap.setChecked(True)
    assert rp.kana.text() == typed and not rp.kana.isEnabled()
    tap.setChecked(False)
    assert rp.kana.text() == typed and rp.kana.isEnabled()
    # 換到別行：說一聲
    select(win, 1, 0)
    assert "整行假名未套用" in win.statusBar().currentMessage()
    assert not rp.unapplied() and rp.kana.text() == (s.kana_line_text() or "")
    # 沒打字就換行：不說
    win.statusBar().clearMessage()
    select(win, 0, 0)
    assert win.statusBar().currentMessage() == "" and rp.kana.text() == before


def test_typed_time_without_enter_is_dropped_and_said(qtbot, language, tmp_path):
    """屬性的時間：打了沒按 Enter 就離開不算，回到目前的時間，狀態列說一聲；按 Enter 照舊套用、不說。"""
    win = open_window(qtbot, language, tmp_path)
    pp, s = win.properties, win.document.session
    select(win, 0, 0)
    old, time = pp.time.text(), s.rows(0, 1)[0][7][0][2]
    said = "時間沒有變更"
    # 焦點真的放在時間欄（不然 Enter 會被歌詞表的快捷鍵收走）
    win.commands.action("view.panel.properties").setChecked(True)
    pp.dock.raise_()
    pp.time.setFocus()
    qtbot.waitUntil(pp.time.hasFocus, timeout=3000)

    def leave(reason):
        QApplication.sendEvent(pp.time, QFocusEvent(QFocusEvent.Type.FocusOut, reason))

    pp.time.selectAll()
    QTest.keyClicks(pp.time, "0:09")
    # 切到別的程式：打到一半的留著
    leave(Qt.FocusReason.ActiveWindowFocusReason)
    assert pp.time.text() == "0:09" and said not in win.statusBar().currentMessage()
    leave(Qt.FocusReason.MouseFocusReason)
    assert pp.time.text() == old and said in win.statusBar().currentMessage()
    assert s.rows(0, 1)[0][7][0][2] == time
    # 換了選取：同樣說一聲，新的那一格填它自己的時間
    win.statusBar().clearMessage()
    pp.time.selectAll()
    QTest.keyClicks(pp.time, "0:09")
    select(win, 1, 0)
    assert said in win.statusBar().currentMessage() and pp.time.text() != "0:09"
    # 按 Enter：套用，不說
    win.statusBar().clearMessage()
    select(win, 0, 0)
    pp.time.selectAll()
    QTest.keyClicks(pp.time, "0:09")
    QTest.keyClick(pp.time, Qt.Key.Key_Return)
    leave(Qt.FocusReason.MouseFocusReason)
    assert s.rows(0, 1)[0][7][0][2] == 9_000, win.statusBar().currentMessage()
    assert said not in win.statusBar().currentMessage()


def test_panels_are_in_the_tap_workspace(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    assert win.commands.action("view.panel.properties").isChecked()
    # 打點工作區：右下屬性／讀音／翻譯／驗證分頁
    tabs = win.tabifiedDockWidgets(win.properties.dock)
    assert {win.reading_panel.dock, win.translation_panel.dock, win.validation.dock} <= set(tabs)
    win.commands.action("view.panel.reading").setChecked(False)
    assert not win.reading_panel.dock.isVisibleTo(win)


def test_timeline_reading_lane(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    tl = win.timeline
    # 還沒有讀音：沒有讀音列
    assert [lane[1] for lane in tl.lanes] == ["main"]
    select(win, 0, 0)
    win.reading_panel.kana.setText("かんじです")
    win.reading_panel.preview_plan()
    win.reading_panel.apply()
    tl.relayout()
    assert [lane[1] for lane in tl.lanes] == ["main", "reading"]
    spans = tl.reading_spans(0, 10_000)
    assert spans and all(sp[3] <= sp[4] for sp in spans)
    # 讀音列：點一塊＝選到那一段讀音
    view = tl.view
    rect = next(r for r in view.lane_rects() if r[0][1] == "reading")
    from PySide6.QtCore import QPoint, QPointF, Qt

    sp = spans[0]
    x = view.x_of((sp[3] + sp[4]) / 2)
    area, got = view.hit(QPointF(x, rect[1] + rect[2] / 2))
    assert area == "reading" and got[0][6] is not None and got[1] is None
    s = win.document.session
    qtbot.mouseClick(view, Qt.MouseButton.LeftButton, pos=QPoint(int(x), int(rect[1] + rect[2] / 2)))
    assert s.selection[2] == ("kana", sp[6])
    # 拖左緣：那一段的時間跟著改（一個復原步驟）
    x0 = int(view.x_of(sp[3]))
    y = int(rect[1] + rect[2] / 2)
    to = int(view.x_of(sp[3] + 100))
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=QPoint(x0, y))
    qtbot.mouseMove(view, QPoint(x0 + 10, y))
    qtbot.mouseMove(view, QPoint(to, y))
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=QPoint(to, y))
    got_t = s.kana_stations(sp[0], sp[1])[0][sp[6]][2]
    assert got_t is not None and abs(got_t - (sp[3] + 100)) <= 2 * tl.mpp + 1
    # 可以收起
    win.commands.action("view.timeline.lanes.reading").setChecked(False)
    assert [lane[1] for lane in tl.lanes] == ["main"]


def test_preview_keeps_room_in_the_tap_workspace(qtbot, language, tmp_path):
    # 屬性面板內容多：放在可捲動區裡，打點工作區的預覽不會被擠扁（曾擠到只剩 5 像素高）
    win = open_window(qtbot, language, tmp_path)
    win.resize(1300, 800)
    win.workspaces.switch("tap")
    # 版面套用要一點時間（macOS 實測：50 ms 時只排到一半、38 px；排好是 239 px）
    qtbot.waitUntil(lambda: win.preview.dock.height() >= 150, timeout=5000)


def test_click_times_follow_the_time_tags(qtbot, language, tmp_path):
    from test_transport import make_wav, needs_output

    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    # 每個有自己時間的單位的開始（主軌）
    assert t.click_times() == [1000.0, 1400.0, 1800.0, 3000.0, 3400.0]
    if not needs_output.args[0]:
        t.load_path(make_wav(tmp_path / "s.wav", 5.0))
        qtbot.waitUntil(lambda: t.state == "ready", timeout=10_000)
        # 開著時改時間：重新送一次（不出錯）
        win.commands.action("play.click").setChecked(True)
        select(win, 0, 1)
        win.properties.time.setText("00:01.500")
        win.properties.apply_time()
        assert 1500.0 in t.click_times()
        win.commands.action("play.click").setChecked(False)
