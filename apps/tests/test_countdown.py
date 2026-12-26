"""前奏倒數（overlay-design §4；PV-84）：最後 3 秒「● ● ●」每秒少一個（右邊的先消失），播放中在繪製執行緒上走。"""

import pytest
from karastella_qt.render.host import find_item
from test_render import host, wait  # noqa: F401 — 共用的 fixture


def view(countdown):
    s = {
        "v": 2,
        "reserve": {"main_reading": 0, "ruby": 0, "simultaneous": 0, "simultaneous_reading": 0},
        "rows": [{"role": "main", "units": [{"runs": [{"text": "あ", "font": "ja"}], "start": 3000, "end": 3500}]}],
    }
    if countdown:
        s["countdown"] = countdown
    return s


def shown(h):
    dots = find_item(h.root.property("frontPage"), "countdown")
    return [find_item(dots, f"dot{k}").property("opacity") for k in range(3)]


@pytest.mark.parametrize(("t", "expect"), [(-100, [0, 0, 0]), (0, [1, 1, 1]), (1500, [1, 1, 0]), (2500, [1, 0, 0]), (3000, [0, 0, 0])])
def test_dots_count_down_one_per_second(host, t, expect):  # noqa: F811
    host.show(view({"start": 0, "end": 3000}), t, False)
    wait(20)
    assert shown(host) == expect


def test_a_short_gap_starts_with_fewer_dots(host):  # noqa: F811
    # 上一行結束得晚：倒數從 1500 才開始，一開始只有兩個點
    host.show(view({"start": 1500, "end": 3000}), 1600, False)
    wait(20)
    assert shown(host) == [1, 1, 0]


def test_no_countdown_no_dots(host):  # noqa: F811
    host.show(view(None), 1000, False)
    wait(20)
    assert shown(host) == [0, 0, 0]


def test_playing_counts_down_on_the_render_thread(qtbot, host):  # noqa: F811
    # 第一次顯示要建頁、編著色器，電腦忙的時候要好幾百毫秒：先顯示一次暖機，再從第二個點剛亮不久的地方開始
    host.show(view({"start": 0, "end": 3000}), 1050, False)
    wait(50)
    host.show(view({"start": 0, "end": 3000}), 1050, True)
    wait(20)
    assert shown(host) == [1, 1, 0]
    # Animator 的值在整串動畫跑完才寫回主執行緒看得到的屬性：量「全部消失」的時刻（約 1950 ms 後，倒數結束）
    import time

    t0 = time.monotonic()
    qtbot.waitUntil(lambda: shown(host) == [0, 0, 0], timeout=4000)
    assert time.monotonic() - t0 > 1.0


def lit(h, k):
    """第 k 個點的位置在畫面上有沒有畫出點（讀視窗自己的繪製結果；Animator 途中的值主執行緒讀不到）。"""
    import os

    from PySide6.QtCore import QPointF

    if os.environ.get("QT_QPA_PLATFORM") == "offscreen":
        pytest.skip("offscreen 沒有真的繪製")
    dot = find_item(find_item(h.root.property("frontPage"), "countdown"), f"dot{k}")
    img = h.view.grabWindow()
    dpr = img.devicePixelRatio()
    p = dot.mapToScene(QPointF(dot.property("width") / 2, dot.property("height") / 2))
    cx, cy = int(p.x() * dpr), int(p.y() * dpr)
    r = int(dot.property("height") * dpr * 0.15) + 1
    sung = h.root.property("sungColor")
    for y in range(cy - r, cy + r + 1):
        for x in range(cx - r, cx + r + 1):
            c = img.pixelColor(x, y)
            if abs(c.red() - sung.red()) + abs(c.green() - sung.green()) + abs(c.blue() - sung.blue()) < 60:
                return True
    return False


def test_dots_really_disappear_one_by_one_while_playing(host):  # noqa: F811
    """播放中，倒數途中點真的一個一個消失（讀畫面）：原本三個點包在同一個 ParallelAnimation 裡，
    繪製執行緒上透明度中途不變、一直亮到換頁（看起來一直是三個點）。"""
    import time

    host.root.setProperty("alignBottom", True)
    host.view.resize(900, 320)
    # 第一次顯示要建頁、編著色器，有的環境要將近 1 秒：先顯示一次暖機，再從頭開始量
    host.show(view({"start": 0, "end": 3000}), 0, True)
    wait(300)
    t0 = time.monotonic()
    host.show(view({"start": 0, "end": 3000}), 0, True)

    def at(ms):
        """等到從開始播放算起的第 ms 毫秒（照實際經過的時間，不假設顯示不花時間）。"""
        left = ms - (time.monotonic() - t0) * 1000
        if left > 0:
            wait(int(left))

    at(400)
    assert [lit(host, k) for k in range(3)] == [True, True, True]
    at(1500)  # 約 1.5 秒：右邊的點（結束前 2 秒）已經消失
    assert [lit(host, k) for k in range(3)] == [True, True, False]
    at(2500)  # 約 2.5 秒：只剩最左邊
    assert [lit(host, k) for k in range(3)] == [True, False, False]
