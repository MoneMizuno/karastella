"""自己畫的框線在深淺兩種主題都看得見（gui-style §2、§7；PV-572），警示圖示不會把行號擠到時間上面，換色時圖示跟著換。"""

import pytest
from karastella_qt import appearance
from karastella_qt.appearance import line_color
from karastella_studio.app import build_main_window
from karastella_studio.lyrics_table import COL_NUMBER
from PySide6.QtGui import QPalette


def luminance(c):
    def f(v):
        v /= 255
        return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4

    return 0.2126 * f(c.red()) + 0.7152 * f(c.green()) + 0.0722 * f(c.blue())


def contrast(a, b):
    x, y = sorted((luminance(a), luminance(b)), reverse=True)
    return (x + 0.05) / (y + 0.05)


@pytest.fixture
def scheme():
    yield appearance.apply
    appearance.apply("system")


@pytest.mark.parametrize("name", ["light", "dark"])
def test_lines_stand_out_from_the_background(qtbot, qapp, scheme, name):
    scheme(name)
    qapp.processEvents()
    pal = qapp.palette()
    line = line_color(pal)
    for role in (QPalette.ColorRole.Base, QPalette.ColorRole.Window):
        assert contrast(line, pal.color(role)) > 2, (name, role, line.name())


def test_a_warning_icon_does_not_push_the_line_number_over_the_time(qtbot, language, tmp_path):
    """行號欄一律留圖示的位置：有警示、沒有警示時一樣寬，行號與圖示都放得下。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1200, 700)
    win.show()
    p = tmp_path / "a.lrc"
    good = "[00:01.00]<00:01.00>か<00:01.50>き<00:02.00>\n[00:03.00]<00:03.00>く<00:03.50>け<00:04.00>\n"
    p.write_text(good, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    table = win.document.table
    plain = table.columnWidth(COL_NUMBER)
    row = win.document.session.rows(1, 2)[0]
    table.model_.set_problems({(row[1], row[2]): ("warning", ["x"], {0: "warning"})})
    assert table.columnWidth(COL_NUMBER) == plain
    assert plain >= table.sizeHintForColumn(COL_NUMBER)
    # 沒問題的那一列也夠寬：寬是照最寬的行號加圖示留的
    assert plain > table.fontMetrics().horizontalAdvance("2") + 16


def test_the_zoom_signs_follow_a_change_of_scheme(qtbot, qapp, language, scheme):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    bar = win.timeline.zoom_bar

    def ink():
        im = bar.in_button.icon().pixmap(16, 16).toImage()
        return max((im.pixelColor(x, y) for x in range(im.width()) for y in range(im.height())), key=lambda c: c.alpha())

    for name in ("dark", "light", "dark"):
        scheme(name)
        qtbot.waitUntil(lambda: contrast(ink(), qapp.palette().color(QPalette.ColorRole.Window)) > 4, timeout=3000)
