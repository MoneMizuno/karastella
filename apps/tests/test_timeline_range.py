"""時間軸上拖曳出的選取範圍（studio-ui §1.9、§3.2 S10）。文件是合成的（自己造的假名，不是歌詞）。"""

from karastella_studio.app import build_main_window
from PySide6.QtCore import QPoint, QPointF, Qt
from PySide6.QtWidgets import QMenu

LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>う<00:02.40>\n[00:03.00]<00:03.00>え<00:03.60>お<00:04.20>\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1400, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    qtbot.waitExposed(win.timeline.view)
    win.timeline.mpp = 5.0
    win.timeline.t0 = 0.0
    win.timeline.view.update()
    return win


def main_lane_y(view):
    lane, y, _h, sub = view.lane_rects()[0]
    return round(y + sub / 2)


def drag(qtbot, view, x0, x1, y):
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=QPoint(x0, y))
    for x in range(x0, x1 + 1, max(1, (x1 - x0) // 6)):
        qtbot.mouseMove(view, QPoint(x, y))
    qtbot.mouseMove(view, QPoint(x1, y))
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=QPoint(x1, y))


def range_of(win):
    s = win.document.session
    r = s.selection_range()
    if r is None:
        return None
    rows = {row[2]: k for k, row in enumerate(s.rows(0, s.row_count()))}
    return [(rows[line], units) for line, units in r[1]]


def test_drag_selects_units_and_s10_menu(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    view = win.timeline.view
    y = main_lane_y(view)
    # 1.700～3.100：碰到「い」「う」「え」
    drag(qtbot, view, round(view.x_of(1700)), round(view.x_of(3100)), y)
    assert range_of(win) == [(0, (1, 2)), (1, (0, 0))]
    # 範圍上按右鍵：S10，不改選取
    sp = next(sp for sp in win.timeline.spans(0, 10_000) if sp[4] == 2 and sp[3] == win.document.session.rows(0, 1)[0][2])
    menu = win.timeline.build_context_menu(view.hit(QPointF(view.x_of((sp[5] + sp[6]) / 2), y)), (sp[5] + sp[6]) / 2)
    assert isinstance(menu, QMenu)
    ids = [a.objectName() for a in menu.actions() if not a.isSeparator()]
    assert ids == ["play.selection", "play.loop.selection", "view.timeline.zoomSelection", "tag.distribute", "tag.shift", "tag.scale", "tag.clear"]
    assert range_of(win) == [(0, (1, 2)), (1, (0, 0))]
    # 放大至選取範圍：照範圍（1.500～3.600）
    win.commands.action("view.timeline.zoomSelection").trigger()
    assert win.timeline.t0 <= 1500 and win.timeline.t0 + view.view_ms() >= 3600
    # 從波形開始拖：主軌；只點一下仍然是跳過去（沒有音訊時不跳，也不拉範圍）
    m = view.metrics()
    win.timeline.mpp, win.timeline.t0 = 5.0, 0.0
    drag(qtbot, view, round(view.x_of(3100)), round(view.x_of(4000)), m["ruler"] + m["wave"] // 2)
    assert range_of(win) == [(1, (0, 1))]
    # 空的時間：狀態列說明、範圍不變
    drag(qtbot, view, round(view.x_of(4500)), round(view.x_of(5000)), y)
    assert "沒有單位" in win.statusBar().currentMessage()
    # Esc 取消拉到一半的範圍
    x = round(view.x_of(1100))
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=QPoint(x, y))
    qtbot.mouseMove(view, QPoint(x + 40, y))
    qtbot.keyClick(view, Qt.Key.Key_Escape)
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=QPoint(x + 40, y))
    assert range_of(win) is None
