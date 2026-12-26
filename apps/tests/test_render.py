"""共用渲染模組：載得起來、掃光的位置、繪製執行緒上的掃光、純文字、scene 的檢查。"""

import os
import time
import warnings

import pytest
from karastella_qt.render.host import RenderHost, check_scene, find_item

def unit(text, start=None, end=None, font="ja"):
    u = {"runs": [{"text": text, "font": font}]}
    if start is not None:
        u.update(start=start, end=end)
    return u


# 合成的假名，不是歌詞
UNITS = [unit("あい", 1000, 1400), unit("うえ", 1400, 2000), unit("お", 2500, 3000)]


def scene(*rows):
    return {"v": 2, "state": "lyrics", "reserve": {"main_reading": 0, "simultaneous": 0, "simultaneous_reading": 0}, "rows": list(rows)}


def desktop_state():
    """畫面是不是鎖住（鎖定時 Windows 不把視窗的畫面交出去，預覽不會畫）。唯讀查詢。"""
    if os.name != "nt":
        return "（非 Windows）"
    import ctypes

    user32 = ctypes.windll.user32
    user32.OpenInputDesktop.restype = ctypes.c_void_p
    h = user32.OpenInputDesktop(0, False, 0x0001)
    if not h:
        return "輸入桌面打不開：畫面可能鎖定中"
    user32.CloseDesktop(ctypes.c_void_p(h))
    return "畫面沒有鎖定"


def wait(ms):
    from PySide6.QtCore import QEventLoop, QTimer

    loop = QEventLoop()
    QTimer.singleShot(ms, loop.quit)
    loop.exec()


@pytest.fixture
def host(qapp):
    h = RenderHost()
    h.view.resize(900, 220)
    h.view.show()
    yield h
    import shiboken6

    # 放進停靠面板之後 view 歸容器所有，視窗關掉時已經跟著刪了
    if shiboken6.isValid(h.view):
        h.view.close()
        h.view.deleteLater()
    # 刪除當場做完（不拖到下一個測試，免得舊視窗收尾和新視窗啟動疊在一起）
    from PySide6.QtCore import QCoreApplication, QEvent

    QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)


def wipe_of(host, row):
    """第 row 列掃到的位置（像素）＝外框的 x＋整行寬（外框的寬；太寬而平移的列，列本身的寬是頁寬）。"""
    frame = find_item(host.row(row), "frame")
    return frame.property("x") + frame.property("width")


def test_stepped_wipe_follows_the_clock(host):
    # 打點中跟著打點跳：沒在播放時掃光停在給的時刻
    host.show(scene({"role": "main", "units": UNITS}), 0, False)
    wait(50)
    width = host.row(0).property("implicitWidth")
    assert width > 0
    assert wipe_of(host, 0) == pytest.approx(0)
    host.sync(1400, False)
    w_first_unit = wipe_of(host, 0)
    assert 0 < w_first_unit < width
    host.sync(1700, False)
    # 第二個單位的一半
    w_mid = wipe_of(host, 0)
    host.sync(2000, False)
    w_second_unit = wipe_of(host, 0)
    assert w_mid == pytest.approx((w_first_unit + w_second_unit) / 2, abs=1)
    # 單位之間的空檔停住
    host.sync(2300, False)
    assert wipe_of(host, 0) == pytest.approx(w_second_unit)
    host.sync(5000, False)
    assert wipe_of(host, 0) == pytest.approx(width)


def test_playing_wipe_runs_on_the_render_thread(qtbot, host):
    # 播放中：主執行緒卡住時繪製執行緒照樣畫（tech-stack §3；SP5 的門檻）
    if os.environ.get("QT_QPA_PLATFORM") == "offscreen":
        pytest.skip("offscreen 沒有繪製執行緒的幀可數")
    from PySide6.QtCore import Qt

    frames = [0]
    # 一定要排隊接收：Python 函式直接接在繪製執行緒的訊號上，繪製執行緒要先拿 GIL，
    # 而主執行緒關視窗時拿著 GIL 等繪製執行緒——會死結（實測卡住）
    host.view.frameSwapped.connect(lambda: frames.__setitem__(0, frames[0] + 1), Qt.ConnectionType.QueuedConnection)
    host.show(scene({"role": "main", "units": UNITS}), 1000, True)
    # 第一幀偶爾要等好幾秒（pytest 裡約兩成，單獨跑很少；待查）：等到 15 秒，超過 2 秒時警告並記下秒數
    t0 = time.perf_counter()
    try:
        qtbot.waitUntil(lambda: host.view.isExposed() and frames[0] > 3, timeout=15000)
    except Exception as e:
        # isExposed 是 False：系統沒把視窗交出來畫（畫面鎖定、螢幕休眠等），先看這台電腦的狀態
        raise AssertionError(
            f"預覽 15 秒內沒有開始畫（{frames[0]} 幀，isExposed={host.view.isExposed()}）；{desktop_state()}"
        ) from e
    started = time.perf_counter() - t0
    if started > 2:
        warnings.warn(f"預覽開始畫花了 {started:.1f} 秒（{desktop_state()}）", stacklevel=1)
    before = frames[0]
    end = time.perf_counter() + 0.4
    while time.perf_counter() < end:
        pass
    # 卡住期間畫出的每一幀都排了一個事件；主執行緒恢復後收進來
    wait(30)
    assert frames[0] - before >= 10, frames[0] - before
    # 播完停在行尾（2 倍速：剩下 2 秒在 1 秒內跑完）
    host.sync(1000, True, 2.0)
    wait(1300)
    assert wipe_of(host, 0) == pytest.approx(host.row(0).property("implicitWidth"))


def test_sync_right_after_a_new_scene_uses_the_real_layout(host):
    # 換一份顯示視圖後立刻對時（換行的瞬間就是這樣）：單位的位置要是排好之後的，不是 0
    host.show(scene({"role": "main", "units": UNITS}), 1700, False)
    w = wipe_of(host, 0)
    width = host.row(0).property("implicitWidth")
    assert 0 < w < width


def test_roles_and_plain_text(host):
    host.show(
        scene(
            {"role": "main", "units": UNITS},
            {"role": "translation", "units": [unit("<b>not bold</b>", font="latin")]},
            {"role": "translation", "units": [unit("not bold", font="latin")]},
        ),
        0,
        False,
    )
    wait(50)
    main, marked, plain = host.row(0), host.row(1), host.row(2)
    assert main.property("wipe") is True and marked.property("wipe") is False
    assert marked.property("fontSize") < main.property("fontSize")
    # 外部文字一律純文字（robustness-and-safety §3）：標記照字面顯示，所以比去掉標記的同一句寬得多
    assert marked.property("implicitWidth") > plain.property("implicitWidth") * 1.5


@pytest.mark.parametrize(
    "bad",
    [
        None,
        {"v": 1, "rows": []},
        scene({"role": "chorus", "units": []}),
        scene({"role": "main", "units": [{"runs": [{"text": 1, "font": "ja"}]}]}),
        scene({"role": "main", "units": [{"runs": []}]}),
        scene({"role": "main", "units": [{"runs": [{"text": "a", "font": "klingon"}]}]}),
        scene({"role": "main", "units": [{**unit("a"), "start": 5, "end": 1}]}),
        scene({"role": "main", "units": [{**unit("a"), "start": 5}]}),
        scene({"role": "main", "units": [{**unit("a"), "start": True, "end": 2}]}),
        scene({"role": "main", "units": [unit("a" * 1001)]}),
        scene(*[{"role": "main", "units": []}] * 65),
        scene({"role": "main", "slot": -1, "units": []}),
        scene({"role": "main", "singer": {"color": "red", "index": 0}, "units": []}),
        scene({"role": "main", "units": [{**unit("a"), "part": "boss"}]}),
        scene({"role": "main", "units": [{**unit("a"), "ruby": [{"from": 2, "to": 1, "runs": [{"text": "a", "font": "ja"}], "segs": [{"text": "a"}]}]}]}),
        scene({"role": "main", "units": [{**unit("a"), "ruby": [{"from": 0, "to": 1, "runs": [{"text": "a", "font": "ja"}], "segs": []}]}]}),
        {**scene(), "state": "dancing"},
        {**scene(), "countdown": {"start": 5, "end": 1}},
    ],
)
def test_bad_scenes_are_refused(bad):
    with pytest.raises(ValueError):
        check_scene(bad)


def test_preview_panel_does_not_take_focus(qtbot, host):
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QDockWidget, QLineEdit, QMainWindow

    win = QMainWindow()
    qtbot.addWidget(win)
    edit = QLineEdit()
    win.setCentralWidget(edit)
    dock = QDockWidget("preview")
    dock.setWidget(host.widget())
    win.addDockWidget(Qt.DockWidgetArea.BottomDockWidgetArea, dock)
    assert host.widget() is host.widget()
    assert host.widget().focusPolicy() == Qt.FocusPolicy.NoFocus


def test_full_v2_scene_is_accepted():
    good = {
        **scene(
            {
                "role": "main",
                "singer": {"color": "#FF8800", "index": 1},
                "end_marker": True,
                "units": [
                    {
                        **unit("漢字", 1000, 1400),
                        "ruby": [{"from": 0, "to": 2, "runs": [{"text": "かんじ", "font": "ja"}], "segs": [{"text": "かん", "start": 1000, "end": 1200}, {"text": "じ", "start": 1200, "end": 1400}]}],
                        "part": "backing",
                        "emphasis": True,
                    }
                ],
            },
            {"role": "reading", "units": [unit("かん", 1000, 1200), unit("じ", 1200, 1400)]},
            {"role": "simultaneous", "slot": 0, "units": [unit("A", font="latin")]},
        ),
        "countdown": {"start": 0, "end": 1000},
    }
    check_scene(good)


# ── 換頁在繪製端

A_UNITS = [unit("あい", 1000, 1200)]
B_UNITS = [unit("かき", 1300, 1500), unit("く", 1500, 1600)]


def row_text(item):
    """一列的文字（每個單位接起來）。"""
    return "".join(u["runs"][0]["text"] for u in item.property("units"))


def test_next_page_is_built_behind_and_hidden(host):
    host.show(scene({"role": "main", "units": A_UNITS}), 0, False)
    host.queue_next(scene({"role": "main", "units": B_UNITS}), 1300, 0, False)
    wait(30)
    assert row_text(host.row(0)) == "あい"
    assert row_text(host.next_row(0)) == "かきく"
    assert find_item(host.root, "pageA").property("opacity") == 1
    assert find_item(host.root, "pageB").property("opacity") == 0
    # 沒在播：不換頁（暫停時顯示哪一份由 Python 決定）
    wait(100)
    assert host.root.property("switches") == 0
    # 換一份視圖：排著的下一份取消
    host.show(scene({"role": "main", "units": A_UNITS}), 0, False)
    assert host.next_row(0) is None


def test_pager_is_made_only_of_animators(host):
    # 換頁那一串全是 Animator（SequentialAnimation、ParallelAnimation 只是容器）：整串在繪製執行緒上跑
    from PySide6.QtCore import QObject

    pager = host.root.findChild(QObject, "pager")
    assert pager is not None
    kinds = {o.metaObject().className() for o in pager.findChildren(QObject)}
    assert kinds, "找不到換頁的動畫"
    assert all("Animator" in k or "ParallelAnimation" in k for k in kinds), kinds


def test_a_cancelled_page_switch_never_happens(qtbot, host):
    """排著的換頁被取消（跳轉、換一份視圖）之後，不可以再換頁：繪製執行緒上的換頁動畫被停下時照樣回報 finished，
    照著換的話會換到跳轉前排的那一頁，之後和 Python 記的頁對不上、整個停住。"""
    if os.environ.get("QT_QPA_PLATFORM") == "offscreen":
        pytest.skip("offscreen 沒有繪製執行緒")
    switched = []
    host.on_page_switched(lambda: switched.append(1))
    host.show(scene({"role": "main", "units": A_UNITS}), 1000, True)
    qtbot.waitUntil(lambda: host.view.isExposed(), timeout=15000)
    # 下一份排在 1.5 秒後換；馬上「跳轉」：換一份視圖（取消排著的換頁）
    host.queue_next(scene({"role": "main", "units": B_UNITS}), 2500, 1000, True)
    wait(50)
    host.show(scene({"role": "main", "units": A_UNITS}), 1200, False)
    wait(300)
    assert switched == [] and host.root.property("switches") == 0
    assert row_text(host.row(0)) == "あい"
    # 同一份視圖重新對時（暫停）也取消
    host.queue_next(scene({"role": "main", "units": B_UNITS}), 1500, 1200, True)
    wait(50)
    host.sync(1250, False)
    wait(300)
    assert switched == [] and host.root.property("switches") == 0
    # 沒取消的照常換
    host.sync(1300, True)
    qtbot.waitUntil(lambda: len(switched) == 1, timeout=2000)
    assert host.root.property("switches") == 1


def test_page_switch_happens_while_the_main_thread_is_blocked(qtbot, host):
    # 主執行緒卡住（0.6 秒，跨過換頁的時刻）時：繪製執行緒照樣出幀、照時間換頁；換過去那一頁的掃光照先排好的跑完
    # （不重建、不用 Python 重排）。換頁「晚了幾幀」另外量像素。
    if os.environ.get("QT_QPA_PLATFORM") == "offscreen":
        pytest.skip("offscreen 沒有繪製執行緒")
    from PySide6.QtCore import Qt

    frames = [0]
    host.view.frameSwapped.connect(lambda: frames.__setitem__(0, frames[0] + 1), Qt.ConnectionType.QueuedConnection)
    switched = []
    host.on_page_switched(lambda: switched.append(time.perf_counter()))
    host.show(scene({"role": "main", "units": A_UNITS}), 1000, True)
    t_show = time.perf_counter()
    qtbot.waitUntil(lambda: host.view.isExposed() and frames[0] > 3, timeout=15000)
    # 下一份：1300 ms 換頁（從現在算的歌曲時間）
    now_ms = 1000 + int((time.perf_counter() - t_show) * 1000)
    host.queue_next(scene({"role": "main", "units": B_UNITS}), now_ms + 300, now_ms, True)
    before = frames[0]
    end = time.perf_counter() + 0.6
    while time.perf_counter() < end:
        pass
    # 換好的通知在主執行緒有空時才收到（設計如此：繪製端早就換了）
    qtbot.waitUntil(lambda: len(switched) > 0, timeout=2000)
    assert frames[0] - before >= 10, frames[0] - before
    assert len(switched) == 1 and host.root.property("switches") == 1
    # 前面那一頁現在是 B；換下來的那一頁清空了
    assert row_text(host.row(0)) == "かきく"
    assert host.next_row(0) is None
    # B 的掃光在換頁前就排好，卡住期間照跑：B 的最後一個字在換頁後 300 ms 結束，等它跑完停在行尾
    wait(400)
    assert wipe_of(host, 0) == pytest.approx(host.row(0).property("implicitWidth"))


def test_a_row_wider_than_the_view_pans_with_the_sweep_and_is_cut(host):
    """比頁寬的列：不換行、不縮字，在頁寬裡裁掉，整行跟著掃光平移，正在唱的地方保持在中間；開頭與結尾不移過頭
    （PV-95）。"""
    from test_ruby import call

    host.view.resize(300, 220)
    units = [unit("あいうえおかきくけこ" * 3, 0, 3000)]
    host.show(scene({"role": "main", "units": units}), 0, False)
    wait(50)
    row = host.row(0)
    full = find_item(row, "frame").property("width")
    view = row.property("viewWidth")
    assert full > view * 2, (full, view)
    assert row.property("panning") is True and find_item(row, "viewport").property("clip") is True
    assert row.property("implicitWidth") == pytest.approx(view)
    pan = find_item(row, "pan")
    # 停住不播：開頭不移；中間時掃到的地方在中間；結尾停在最右邊
    host.sync(0, False)
    assert pan.property("x") == pytest.approx(0)
    host.sync(1500, False)
    w = wipe_of(host, 0)
    assert w + pan.property("x") == pytest.approx(view / 2, abs=1)
    host.sync(3000, False)
    assert pan.property("x") == pytest.approx(view - full, abs=1)
    # 播放中排的每一段：平移在折點切開，掃到的地方（w＋平移）在折點之間一直是頁寬的一半
    steps = call(row, "plan", 0, 1)
    steps = steps.toVariant() if hasattr(steps, "toVariant") else steps
    assert sum(s["ms"] for s in steps) == 3000
    for s in steps:
        for wk, pk in ((s["w0"], s["p0"]), (s["w1"], s["p1"])):
            if view / 2 <= wk <= full - view / 2:
                assert wk + pk == pytest.approx(view / 2, abs=1)
            assert view - full - 0.5 <= pk <= 0.5


def test_a_zero_length_head_lights_only_at_its_start(host):
    """單位開頭的標點（顯示時切成開始＝結束的一段）在開始那一刻才亮：之前不能被慢慢掃過去
    （例：下一行開頭的「＜」在上一行還在唱時就被掃紅）。"""
    from test_ruby import call

    units = [unit("＜", 3000, 3000), unit("ほしぞら＞", 3000, 6000)]
    host.show(scene({"role": "main", "units": units}), 1000, True)
    wait(20)
    row = host.row(0)
    steps = call(row, "plan", 1000, 1)
    steps = steps.toVariant() if hasattr(steps, "toVariant") else steps
    # 第一段：1000 → 3000 都還沒亮（w 一直是 0），到 3000 才跳到「＜」的右緣
    first = steps[0]
    assert first["ms"] == 2000 and first["w0"] == 0 and first["w1"] == 0
    jump = steps[1]
    assert jump["ms"] == 0 and jump["w1"] > 0
    # 停住時也一樣：2999 還沒亮、3000 亮
    assert call(row, "wipeAt", 2999) == 0
    assert call(row, "wipeAt", 3000) > 0


@pytest.mark.parametrize("bottom", [True, False])
def test_the_last_row_keeps_room_below_its_baseline(host, bottom):
    """最下面一列的下面留 bottomBleed（g、y 的下緣、陰影）：貼下緣時原本對齊到視窗的底，多算的高度跑到上面、
    基線以下被視窗裁掉（例：固定位置輪替的右下那一行）。"""
    from PySide6.QtCore import QPointF

    host.root.setProperty("alignBottom", bottom)
    host.root.setProperty("align", "alternate")
    host.view.resize(900, 300)
    rows = [{"role": "main", "units": [unit("進め! Fly", 0, 1000)], "alt": False},
            {"role": "main", "units": [unit("Go now", 1000, 2000)], "alt": True}]
    host.show({"v": 2, "reserve": {"main_reading": 0, "ruby": 0, "simultaneous": 0, "simultaneous_reading": 0}, "rows": rows}, 0, False)
    wait(50)
    bleed = host.root.property("bottomBleed")
    assert bleed >= host.root.property("fontSize") * 0.2
    last = host.row(1)
    bottom_y = last.mapToScene(QPointF(0, last.property("implicitHeight"))).y()
    assert bottom_y + bleed <= host.view.height() + 0.5
    if bottom:
        assert bottom_y + bleed == pytest.approx(host.view.height(), abs=1)


@pytest.mark.parametrize("align", ["left", "center", "right", "alternate"])
@pytest.mark.parametrize("dx", [4, -4])
def test_the_shadow_and_outline_stay_inside_the_window_sideways(host, align, dx):
    """字的左右兩邊（外框的線、陰影的位移）不畫到視窗外：靠右時陰影往右 4 px 原本貼著視窗右緣被裁掉。
    每種對齊、陰影往左往右都看：字（含陰影）的左右緣都在視窗裡面、外框的線還有空間。"""
    from PySide6.QtCore import QPointF

    host.set_role_styles({"main": {"shadow": "#000000", "shadow_dx": dx, "shadow_dy": 4},
                          "translation": {"shadow": "#000000", "shadow_dx": dx, "shadow_dy": 4}})
    host.set_layout_style(align=align)
    host.view.resize(900, 300)
    rows = [{"role": "main", "units": [unit("書きたかった手紙", 0, 1000)], "alt": False},
            {"role": "translation", "units": [unit("一時之間", 0, 1000)], "alt": True}]
    host.show({"v": 2, "reserve": {"main_reading": 0, "ruby": 0, "simultaneous": 0, "simultaneous_reading": 0}, "rows": rows}, 0, False)
    wait(50)
    for i in range(2):
        row = host.row(i)
        left = row.mapToScene(QPointF(0, 0)).x()
        right = row.mapToScene(QPointF(row.property("width"), 0)).x()
        sdx = row.property("shadowDx")
        assert (sdx > 0) == (dx > 0) and abs(sdx) > 1
        lo = left + min(0, sdx) - 1
        hi = right + max(0, sdx) + 1
        assert lo >= -0.5, (align, dx, i, lo)
        assert hi <= host.view.width() + 0.5, (align, dx, i, hi)


def test_the_sung_copy_is_not_cut_above_or_below_the_text(host):
    """已唱那一份的外框只在掃到的位置左右裁，上下多留空間：有些字型宣告的上下緣比字形短（例：源樣明體丹的
    y、g、( 畫到下緣以外），照文字高度裁的話基線以下沒有掃到。平移時的裁切也一樣。"""
    host.view.resize(300, 220)
    units = [unit("あいうえおかきくけこ" * 3, 0, 3000)]
    host.show(scene({"role": "main", "units": units}), 0, False)
    wait(50)
    row = host.row(0)
    size = row.property("fontSize")
    body = row.property("bodyHeight")
    for name in ("frame", "rubyFrame"):
        frame = find_item(row, name)
        # 上下各多留至少字級的四成（裡面那一份往下移同樣的量，照樣對齊沒掃的那一份）
        bleed = row.property("bleed" if name == "frame" else "rubyBleed")
        assert bleed >= (size if name == "frame" else row.property("rubySize")) * 0.4
        assert frame.property("y") == pytest.approx(-bleed)
    frame = find_item(row, "frame")
    assert frame.property("height") == pytest.approx(body + 2 * row.property("bleed"))
    viewport = find_item(row, "viewport")
    assert viewport.property("clip") is True
    assert viewport.property("y") < 0
    assert viewport.property("y") + viewport.property("height") >= row.property("implicitHeight") + size * 0.4


def test_time_spent_building_is_added_back_while_playing(host):
    """呼叫端照某一刻（anchor）算好的時間：建頁、排字花掉的時間補回去，播放中從「現在」該在的地方開始
    （「其中一句突然變晚、拉回去又是準的」）。沒在播放時不補。"""
    now = [10_000.0]
    host.clock = lambda: now[0]
    units = [unit("あいうえおかきくけこ", 0, 1000)]
    host.show(scene({"role": "main", "units": units}), 500, False)
    wait(30)
    full = find_item(host.row(0), "frame").property("width")
    # 500 ms 時算好、已經過了 300 ms：從 800 ms 開始（掃到八成）
    host.show(scene({"role": "main", "units": units}), 500, True, anchor=now[0] - 300)
    assert wipe_of(host, 0) == pytest.approx(full * 0.8, abs=full * 0.03)
    host.sync(500, True, anchor=now[0] - 200)
    assert wipe_of(host, 0) == pytest.approx(full * 0.7, abs=full * 0.03)
    # 速率 2：過了 100 ms＝歌曲的 200 ms
    host.sync(500, True, 2.0, anchor=now[0] - 100)
    assert wipe_of(host, 0) == pytest.approx(full * 0.7, abs=full * 0.03)
    # 沒在播：停在給的時刻
    host.show(scene({"role": "main", "units": units}), 500, False, anchor=now[0] - 300)
    assert wipe_of(host, 0) == pytest.approx(full * 0.5, abs=1)


def test_a_row_adds_back_its_own_layout_time(host):
    """一列自己排版（字、基線、ルビ）花的時間也補回去：慢的電腦上換頁修小誤差、重排正在掃的那一句時，不會整句晚掉
    排版的時間。用測試用的屬性讓排版多花 300 ms。沒在播放時不補。"""
    now = [10_000.0]
    host.clock = lambda: now[0]
    units = [unit("あいうえおかきくけこ", 0, 1000)]
    host.show(scene({"role": "main", "units": units}), 500, False)
    wait(30)
    full = find_item(host.row(0), "frame").property("width")
    row = host.row(0)
    row.setProperty("debugLayoutDelayMs", 300)
    # 500 ms 那一刻算好（anchor＝現在，Python 這邊沒有要補的）；這一列排版花了 300 ms → 從 800 ms 開始
    host.sync(500, True, anchor=now[0])
    assert wipe_of(host, 0) == pytest.approx(full * 0.8, abs=full * 0.04)
    host.sync(500, False)
    assert wipe_of(host, 0) == pytest.approx(full * 0.5, abs=1)
    row.setProperty("debugLayoutDelayMs", 0)


def test_queue_back_leaves_the_sweeping_page_alone(host):
    """自然換頁後補下一份：只建後面那一頁、排它的掃光與換頁，正在掃的那一頁不重排（重排會往回跳一下）。"""
    host.show(scene({"role": "main", "units": A_UNITS}), 0, True)
    wait(30)
    front = host.row(0)
    before = front.property("syncs")
    host.queue_back(scene({"role": "main", "units": B_UNITS}), 1300, 100, True)
    wait(30)
    assert host.row(0) is front and front.property("syncs") == before
    assert row_text(host.next_row(0)) == "かきく"
    assert host.next_row(0).property("syncs") >= 1
    from PySide6.QtCore import QObject

    pager = host.root.findChild(QObject, "pager")
    assert pager.property("armed") is True
    # queue_next 照舊連前面那一頁也重排
    host.queue_next(scene({"role": "main", "units": B_UNITS}), 1300, 100, True)
    assert front.property("syncs") == before + 1


@pytest.mark.parametrize("align", ["left", "center", "right"])
def test_rows_follow_the_alignment(host, align):
    """`[overlay] align`：每一列在頁裡靠左、置中、靠右（樣式包也能設定）。"""
    short = [unit("あ", 0, 500)]
    host.set_layout_style(align, None)
    host.show(scene({"role": "main", "units": UNITS}, {"role": "main", "units": short}), 0, False)
    wait(50)
    a, b = host.row(0), host.row(1)
    col = a.parentItem()
    wa, wb = a.property("width"), b.property("width")
    assert wb < wa
    xa, xb = a.property("x"), b.property("x")
    want = {"left": (0, 0), "center": ((col.width() - wa) / 2, (col.width() - wb) / 2), "right": (col.width() - wa, col.width() - wb)}[align]
    assert (xa, xb) == pytest.approx(want, abs=0.5)
    # 不認得的值：置中
    host.set_layout_style("middle", None)
    assert host.root.property("align") == "center"


def marked(text, start, end, part=None, emphasis=False, **more):
    u = unit(text, start, end)
    if part:
        u["part"] = part
    if emphasis:
        u["emphasis"] = True
    return {**u, **more}


def style_of(**over):
    from karastella_qt.render.style import unit_styles

    return unit_styles(lambda key: over.get(key.removeprefix("overlay.")))


def test_unit_styles_read_the_two_settings():
    """`part_style`、`emphasis_style`（PV-570）：預設淡化、底線；不認得的值照預設；高對比時不淡化。"""
    from karastella_qt.render.style import unit_styles

    base = style_of()
    assert base["fade"] < 1 and base["small"] == 1 and base["large"] == 1 and base["line"] is True
    small = style_of(part_style="dim_small", emphasis_style="large")
    assert small["fade"] < 1 and small["small"] < 1 and small["large"] > 1 and small["line"] is False
    assert style_of(part_style="plain", emphasis_style="plain") == {"fade": 1.0, "small": 1.0, "large": 1.0, "line": False}
    assert style_of(part_style=["dim"], emphasis_style="bold") == base
    assert unit_styles(lambda _k: None, high_contrast=True)["fade"] == 1.0


def test_backing_vocals_are_faded_as_one_layer_and_sweep_with_the_rest(host):
    """標成伴唱的單位：畫在另一層、整層一起變淡，主層留下空位；兩層掃到同一個地方。沒有標的歌詞不多建那一層。"""
    host.set_unit_styles(**style_of())
    host.show(scene({"role": "main", "units": UNITS}), 0, False)
    wait(30)
    assert find_item(host.row(0), "faded") is None
    units = [unit("あい", 0, 1000), marked("うえ", 1000, 2000, part="backing"), marked("お", 2000, 3000, part="chorus")]
    host.show(scene({"role": "main", "units": units}), 1500, False)
    wait(30)
    row = host.row(0)
    faded = find_item(row, "faded")
    assert faded is not None and faded.property("opacity") == pytest.approx(0.55)
    # 主層：伴唱那一個不畫（合唱、即興照樣畫），位置照留
    plain = [host.unit_item(0, i).property("opacity") for i in range(3)]
    assert plain == [1, 0, 1]
    frame, back = find_item(row, "frame"), find_item(faded, "frame")
    assert back.property("x") == pytest.approx(frame.property("x")) and back.property("width") == pytest.approx(frame.property("width"))
    # 換成不區分：那一層拿掉、位置不變
    width = row.property("implicitWidth")
    host.set_unit_styles(**style_of(part_style="plain", emphasis_style="plain"))
    wait(30)
    assert find_item(row, "faded") is None
    assert [host.unit_item(0, i).property("opacity") for i in range(3)] == [1, 1, 1]
    assert row.property("implicitWidth") == pytest.approx(width)


def test_scaled_units_keep_the_baseline_and_the_row_height(host):
    """縮小的伴唱、放大的強調：只有那個單位的寬變了；基線對齊、這一列的高度不變（換行時不跳）、掃光照新的寬。"""
    units = [marked("あい", 0, 1000), marked("うえ", 1000, 2000, part="backing"), marked("おか", 2000, 3000, emphasis=True)]
    host.set_unit_styles(**style_of(part_style="plain", emphasis_style="plain"))
    host.show(scene({"role": "main", "units": units}), 0, False)
    wait(30)
    row = host.row(0)
    before = [host.unit_item(0, i).property("width") for i in range(3)]
    height, ascent = row.property("implicitHeight"), row.property("lineAscent")
    styles = style_of(part_style="dim_small", emphasis_style="large")
    host.set_unit_styles(**styles)
    host.show(scene({"role": "main", "units": units}), 2000, False)
    wait(30)
    row = host.row(0)
    after = [host.unit_item(0, i).property("width") for i in range(3)]
    want = [before[0], before[1] * styles["small"], before[2] * styles["large"]]
    assert after == pytest.approx(want, abs=2)
    assert row.property("implicitHeight") == pytest.approx(height, abs=1) and row.property("lineAscent") == pytest.approx(ascent, abs=1)
    assert wipe_of(host, 0) == pytest.approx(after[0] + after[1], abs=1)
    # 整行都是強調：一樣高
    host.show(scene({"role": "main", "units": [marked("あい", 0, 1000, emphasis=True)]}), 0, False)
    wait(30)
    assert host.row(0).property("implicitHeight") == pytest.approx(height, abs=1.5)


def test_emphasis_gets_a_line_that_follows_the_sweep(host):
    """強調的字下面加一條線：和那個單位一樣寬、在基線下面、已唱的那一份也有（跟著掃光的裁切框一起露出來）。"""
    host.set_unit_styles(**style_of())
    units = [marked("あい", 0, 1000), marked("うえ", 1000, 2000, emphasis=True)]
    host.show(scene({"role": "main", "units": units}), 500, False)
    wait(30)
    row = host.row(0)
    lines = [find_item(host.unit_item(0, i), "emphasisLine") for i in range(2)]
    assert [x.property("visible") for x in lines] == [False, True]
    assert lines[1].property("width") == pytest.approx(host.unit_item(0, 1).property("width"))
    size = row.property("fontSize")
    assert row.property("lineAscent") < lines[1].property("y") < row.property("lineAscent") + size * 0.3
    assert 1 <= lines[1].property("height") <= size * 0.1
    sung = find_item(find_item(row, "frame"), "emphasisLine")
    assert sung is not None


def test_ease_sweeps_slow_fast_slow_within_each_unit(host):
    """`sweep_easing = "ease"`：每個單位裡慢—快—慢（正弦的緩入緩出）；Animator 是線性的，所以一個單位切成幾小段。"""
    from test_ruby import call

    units = [unit("あいうえ", 0, 1000)]
    host.show(scene({"role": "main", "units": units}), 0, False)
    wait(50)
    row = host.row(0)
    full = find_item(row, "frame").property("width")

    def steps():
        s = call(row, "plan", 0, 1)
        return s.toVariant() if hasattr(s, "toVariant") else s

    linear = steps()
    assert len(linear) == 1
    host.sync(250, False)
    assert wipe_of(host, 0) == pytest.approx(full / 4, abs=1)
    host.set_layout_style(None, "ease")
    eased = steps()
    assert len(eased) == 6 and sum(s["ms"] for s in eased) == 1000
    # 頭尾慢、中間快；終點一樣
    widths = [s["w1"] - s["w0"] for s in eased]
    assert widths[0] < widths[2] and widths[-1] < widths[3]
    assert eased[-1]["w1"] == pytest.approx(full, abs=0.5)
    host.sync(250, False)
    assert wipe_of(host, 0) < full / 4 - 5
    host.sync(500, False)
    assert wipe_of(host, 0) == pytest.approx(full / 2, abs=1)
    host.set_layout_style(None, "bogus")
    assert host.root.property("sweepEasing") == "linear"


def test_bleeds_count_the_outline_and_the_shadow_on_every_side(host):
    """PV-436（「一階一階調大陰影、外框，可視內容都不應該被裁切」）：四邊留的邊＝外框粗細＋陰影往那一邊的位移
    （ルビ也算），原本左右只算陰影、上面沒算。和 Rust 版的 ink_reach 同一套。"""
    styles = dict(host.root.property("rowStyles") or {})
    base = dict(styles.get("main") or {})
    for ow in (0, 4, 8):
        for dx, dy in ((20, 20), (-20, -20)):
            main = {**base, "outline": "#000000", "outline_w": ow, "shadow": "#202020", "shadow_dx": dx, "shadow_dy": dy}
            host.root.setProperty("rowStyles", {**styles, "main": main})
            wait(20)
            reach = lambda d: ow + max(0, d)  # noqa: E731
            assert host.root.property("leftBleed") >= 2 + reach(-dx)
            assert host.root.property("rightBleed") >= 2 + reach(dx)
            assert host.root.property("topSpace") >= 2 + reach(-dy)
            assert host.root.property("bottomBleed") >= reach(dy)
    host.root.setProperty("rowStyles", styles)


def test_alternate_puts_every_other_line_on_the_right(host):
    """對齊「左右交錯」（KTV）：沒有 alt 的列靠左、alt 的列靠右（核心照第幾行給 alt）。"""
    short = [unit("あ", 0, 500)]
    host.set_layout_style("alternate", None)
    host.show(scene({"role": "main", "units": UNITS}, {"role": "next", "alt": True, "units": short}), 0, False)
    wait(50)
    a, b = host.row(0), host.row(1)
    col = a.parentItem()
    assert col.width() == pytest.approx(host.row(0).parentItem().parentItem().width(), abs=0.5)
    # 左右各留外框的線（與陰影的位移）那一點空間，不貼死視窗邊
    assert a.property("x") == pytest.approx(host.root.property("leftBleed"), abs=0.5)
    assert b.property("x") == pytest.approx(col.width() - b.property("width") - host.root.property("rightBleed"), abs=0.5)
    assert host.root.property("align") == "alternate"


def _ruby_unit(text, a, b, kana):
    return {"runs": [{"text": text, "font": "ja"}], "start": a, "end": b,
            "ruby": [{"from": 0, "to": 1, "runs": [{"text": kana, "font": "ja"}], "segs": [{"text": kana, "start": a, "end": b}]}]}


def test_ruby_stays_inside_the_row(host):
    """比親文字寬的ルビ在行頭、行尾不凸出整行（凸出去的會被裁掉，左邊那一段還會落在已唱的裁切框裡）。"""
    from test_ruby import call

    units = [_ruby_unit("戦", 0, 500, "たたかい"), unit("うのは", 500, 1000), _ruby_unit("時", 1000, 1500, "ときどき")]
    sc = scene({"role": "main", "units": units})
    sc["reserve"]["ruby"] = 1
    host.show(sc, 0, False)
    wait(80)
    row = host.row(0)
    call(row, "layoutRuby")
    segs = row.property("rubySegs")
    segs = segs.toVariant() if hasattr(segs, "toVariant") else segs
    width = find_item(row, "frame").property("width")
    assert segs[0]["x"] >= 0
    assert segs[-1]["x"] + segs[-1]["w"] <= width + 0.5
    assert row.property("rubyExtent") == pytest.approx(width, abs=0.5)


@pytest.mark.skipif(os.environ.get("QT_QPA_PLATFORM") == "offscreen", reason="offscreen 沒有真的繪製")
def test_a_row_that_starts_later_shows_nothing_sung(host):
    """固定位置輪替時之後才唱的行也照常排掃光：開始之前一個已唱色的像素都不能有（行頭的ルビ凸出時最容易提早顯示成已唱）。"""
    from PySide6.QtCore import QPointF
    from PySide6.QtGui import QColor

    host.set_style(QColor(0, 0, 0), QColor("#ffffff"), QColor("#00ff00"))
    cur = {"role": "main", "units": [unit("あい", 0, 8000)]}
    later = {"role": "main", "cell": 1, "units": [_ruby_unit("戦", 5000, 5600, "たたかい"), unit("う", 5600, 6000)]}
    sc = scene(cur, later)
    sc["reserve"]["ruby"] = 1
    host.show(sc, 0, True)
    wait(500)
    row = host.row(1)
    p = row.mapToScene(QPointF(0, 0))
    dpr = host.view.devicePixelRatio()
    img = host.view.grabWindow()
    green = 0
    for y in range(int(p.y() * dpr), int((p.y() + row.property("height")) * dpr), 2):
        for x in range(0, img.width(), 2):
            c = img.pixelColor(x, y)
            if c.green() > 180 and c.red() < 90 and c.blue() < 90:
                green += 1
    assert green == 0


def test_countdown_dots_sit_above_the_cell_that_starts(host):
    """固定位置輪替：倒數的點畫在要開始唱的那一格（countdown.cell）上方、照那一列的位置。"""
    a = {"role": "main", "cell": 0, "units": [unit("あい", 1000, 2000)]}
    b = {"role": "main", "cell": 1, "alt": True, "units": [unit("うえ", 9000, 9500)]}
    sc = scene(a, b)
    sc["countdown"] = {"start": 6000, "end": 9000, "cell": 1}
    host.set_layout_style("alternate", None)
    host.show(sc, 7000, False)
    wait(80)
    dots = find_item(host.root, "countdown")
    row = host.row(1)
    assert dots.property("dotRow") == 1
    assert dots.property("y") < row.property("y") + row.parentItem().property("y")
    assert dots.property("x") == pytest.approx(row.property("x") + row.parentItem().property("x"), abs=0.5)


def test_hint_rows_do_not_wipe_and_the_countdown_goes_above_the_next_line(host):
    """前奏、間奏的提示：不掃光；捲動時倒數的點畫在提示下面那一句（第一個預告）上方。"""
    h = {"role": "hint", "alt": True, "units": [{"runs": [{"text": "♪", "font": "latin"}]}]}
    n = {"role": "next", "units": [unit("あい", 9000, 9500)]}
    sc = scene(h, n)
    sc["countdown"] = {"start": 6000, "end": 9000}
    host.show(sc, 7000, True)
    wait(80)
    assert host.row(0).property("wipe") is False
    dots = find_item(host.root, "countdown")
    assert dots.property("dotRow") == 1


@pytest.mark.parametrize("ruby", [False, True])
def test_a_smaller_size_is_laid_out_again(host, ruby):
    """字級變了之後（預覽框變窄、一次縮到放得下），這一列的寬、讀音的位置、停著時掃到的地方都照新的字級算：
    停在舊的寬，置中的那一行會偏左。沒有讀音的歌也一樣。"""
    from test_ruby import call

    units = [_ruby_unit("戦", 0, 500, "たたかい"), unit("うのは", 500, 1000), _ruby_unit("時", 1000, 1500, "ときどき")] if ruby else UNITS
    sc = scene({"role": "main", "units": units})
    sc["reserve"]["ruby"] = int(ruby)
    host.set_layout_style("center", None)
    host.set_scale(150)
    host.show(sc, 1000 if ruby else 1700, False)
    wait(80)
    row = host.row(0)
    swept = wipe_of(host, 0) / row.property("implicitWidth")
    assert 0.1 < swept < 0.9

    def laid():
        segs = row.property("rubySegs")
        segs = segs.toVariant() if hasattr(segs, "toVariant") else segs
        return [row.property("implicitWidth"), row.property("x"), *(v for s in segs for v in (s["x"], s["w"]))]

    seen = []
    for percent in (60, 110, 70):
        host.set_scale(percent)
        wait(80)
        now = laid()
        # 再排一次：已經照新的字級排好的話，什麼都不會變
        call(row, "layoutRuby")
        wait(20)
        assert now == pytest.approx(laid(), abs=0.5), (percent, now, laid())
        assert row.property("x") + row.property("implicitWidth") / 2 == pytest.approx(row.parentItem().width() / 2, abs=0.6)
        assert wipe_of(host, 0) / now[0] == pytest.approx(swept, abs=0.03), percent
        seen.append(now[0])
    assert seen[0] < seen[2] < seen[1]


def test_a_panned_row_follows_a_width_change(host):
    """頁寬變了（拉窗、預覽面板還在調整大小）：太長的那一行照「現在」重算平移，不留在舊的頁寬算出來的位置
    （macOS 實測：預覽面板排好前先對了時，主行整行偏左約 20 px，桌面歌詞那邊沒有）。"""
    host.view.resize(300, 220)
    units = [unit("あいうえおかきくけこ" * 3, 0, 3000)]
    host.show(scene({"role": "main", "units": units}), 1500, False)
    wait(50)
    row = host.row(0)
    pan = find_item(row, "pan")
    assert row.property("panning") is True
    w = wipe_of(host, 0)
    assert w + pan.property("x") == pytest.approx(row.property("viewWidth") / 2, abs=1)
    # 暫停中拉寬：掃到的地方照樣在新頁寬的中間
    host.view.resize(420, 220)
    wait(100)
    view = row.property("viewWidth")
    assert view > 350
    assert wipe_of(host, 0) + pan.property("x") == pytest.approx(view / 2, abs=1)


def test_singer_plates_align_the_lyrics_and_change_the_sung_color(host):
    """演唱者的名牌（singer-display §4）：名牌放在句子最前面、名牌區照這一句自己的名牌（PV-435），
    兩位上下疊（一欄兩個），這一句的已唱色照核心給的。"""
    one = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#e05ba5"}], "sung": "#e05ba5"}
    two = {"role": "next", "units": UNITS, "plates": [{"name": "甲", "color": "#e05ba5"}, {"name": "乙乙乙", "color": "#2bb673"}], "sung": "#ffc20e"}
    plain = {"role": "translation", "units": [unit("x", 1000, 2000)]}
    host.show(scene(one, two, plain), 1500, False)
    wait(300)
    a, b, t = host.row(0), host.row(1), host.row(2)
    assert find_item(a, "plates").property("visible") and find_item(b, "plates").property("visible")
    # 每一句照自己的名牌留：兩位的那一句比較寬，歌詞從名牌區之後開始
    ga, gb = a.property("gutter"), b.property("gutter")
    assert 0 < ga < gb
    assert find_item(a, "viewport").property("x") == pytest.approx(ga)
    assert find_item(b, "viewport").property("x") == pytest.approx(gb)
    # 翻譯列不留名牌區
    assert t.property("gutter") == 0
    # 已唱色：演唱者的顏色；ルビ也跟著
    assert a.property("sungColor").name() == "#e05ba5"
    assert b.property("rubySung").name() == "#ffc20e"


def test_a_line_without_plates_keeps_its_place_next_to_one_with_plates(host):
    """PV-435：下一句沒有名牌時不替別句的名牌留空，換頁之後也在同一個位置；
    讀音列跟著它那一句。"""
    one = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#e05ba5"}]}
    reading = {"role": "reading", "units": UNITS}
    plain = {"role": "next", "units": UNITS}
    host.show(scene(one, reading, plain), 1500, False)
    wait(300)
    a, r, n = host.row(0), host.row(1), host.row(2)
    assert a.property("gutter") > 0
    assert r.property("gutter") == pytest.approx(a.property("gutter"))
    assert n.property("gutter") == 0
    # 換頁：剛才的下一句變成這一句，前面還是不留
    host.show(scene({**plain, "role": "main"}), 2500, False)
    wait(300)
    assert host.row(0).property("gutter") == 0


def test_plates_are_checked():
    good = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#123456"}], "sung": "#abcdef"}
    check_scene(scene(good))
    for bad in ({**good, "plates": [{"name": "", "color": "#123456"}]}, {**good, "plates": [{"name": "甲", "color": "red"}]},
                {**good, "sung": "blue"}, {**good, "plates": [{"name": "甲", "color": "#123456"}] * 9}):
        with pytest.raises(ValueError):
            check_scene(scene(bad))


def test_plates_at_the_end_on_alternate_rows(host):
    """左右交錯時靠右那一句的名牌放句尾那一邊（做法 B，待定；預設關＝做法 A）。"""
    host.set_layout_style("alternate", "linear")
    left = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#e05ba5"}]}
    right = {"role": "next", "alt": True, "units": UNITS, "plates": [{"name": "乙", "color": "#2bb673"}]}
    host.show(scene(left, right), 1500, False)
    wait(300)
    b = host.row(1)
    # 預設（A）：名牌在句首，歌詞從名牌區之後開始
    assert find_item(b, "viewport").property("x") == pytest.approx(b.property("gutter"))
    host.root.setProperty("plateEndOnAlt", True)
    wait(200)
    a, b = host.row(0), host.row(1)
    view = find_item(b, "viewport")
    assert view.property("x") == 0
    assert find_item(b, "plates").property("x") >= view.property("width")
    # 靠左的那一句照舊在句首
    assert find_item(a, "viewport").property("x") == pytest.approx(a.property("gutter"))


def test_plate_shadow_follows_the_singer_role(host):
    """名牌的陰影（PV-362）：「演唱者名牌」角色設了陰影才畫，位移照設定（照字級縮放）、顏色帶不透明度；名牌本身不動。"""
    one = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#e05ba5"}]}
    host.show(scene(one), 1500, False)
    wait(200)
    shadow = find_item(host.row(0), "plateShadow")
    assert shadow is not None and not shadow.property("visible")
    host.set_role_styles({"singer": {"shadow": "#000000", "shadow_alpha": 50, "shadow_dx": 3, "shadow_dy": 4}})
    host.show(scene(one), 1500, False)
    wait(200)
    row = host.row(0)
    shadow, plate = find_item(row, "plateShadow"), find_item(row, "plate")
    assert shadow.property("visible")
    assert shadow.property("x") > 0 and shadow.property("y") > 0
    assert shadow.property("width") == plate.property("width")
    c = shadow.property("color")
    assert c.alpha() == round(255 * 0.5) and c.red() == 0
    assert plate.property("x") == 0



def test_plate_ruby_grows_the_plate_upwards(host):
    """名牌的讀音（singer-display §3.7）：讀音畫在名牌裡、名字上方，只有漢字那一段標；名牌往上長高，
    下緣和名字的位置不動，歌詞不移動；「讀音大小」0＝不顯示（同 Rust 版）。名字與讀音是合成的。"""
    ruby = [{"text": "甲乙", "rt": "こうおつ"}, {"text": "ナナシ"}]
    plain = {"role": "main", "units": UNITS, "plates": [{"name": "甲乙ナナシ", "color": "#e05ba5"}]}
    marked = {**plain, "plates": [{"name": "甲乙ナナシ", "color": "#e05ba5", "ruby": ruby}]}

    def plate_box(row):
        plate = find_item(row, "plate")
        box = plate.parentItem()
        # 下緣照主歌詞那一條的上緣量（讀音那一條在它上面）
        top = box.mapToItem(row, 0, 0).y() - row.property("rubyHeight")
        return box.property("height"), top + box.property("height")

    host.set_role_styles({"singer": {"ruby_scale": 0}})
    host.show(scene(plain), 1500, False)
    wait(200)
    row = host.row(0)
    h0, bottom0 = plate_box(row)
    host.show(scene(marked), 1500, False)
    wait(200)
    # 0＝不顯示：和沒有讀音一樣
    row = host.row(0)
    assert plate_box(row)[0] == pytest.approx(h0)
    assert all(not t.property("visible") for t in find_all(row, "plateRuby"))
    host.set_role_styles({})
    host.show(scene(marked), 1500, False)
    wait(200)
    row = host.row(0)
    h1, bottom1 = plate_box(row)
    assert h1 > h0
    assert bottom1 == pytest.approx(bottom0, abs=1)
    rts = [t.property("text") for t in find_all(row, "plateRuby")]
    assert rts == ["こうおつ", ""]
    names = [t.property("text") for t in find_all(row, "plateName")]
    assert names == ["甲乙", "ナナシ"]
    # 長出來的那截佔讀音那一條（同 Rust 版留讀音列）；歌詞左右不動，從名牌區之後開始
    assert row.property("rubyHeight") > 0
    assert find_item(row, "viewport").property("x") == pytest.approx(row.property("gutter"))
    # 讀音在名字上方、名牌裡
    rt = find_all(row, "plateRuby")[0]
    nm = find_all(row, "plateName")[0]
    assert rt.mapToItem(row, 0, 0).y() < nm.mapToItem(row, 0, 0).y()
    assert rt.mapToItem(row, 0, 0).y() >= bottom1 + row.property("rubyHeight") - h1 - 0.5


def find_all(item, name):
    """照 objectName 找全部（樹的先後順序）。"""
    out = [item] if item.objectName() == name else []
    for c in item.childItems():
        out += find_all(c, name)
    return out


def test_plate_ruby_is_checked():
    good = {"role": "main", "units": UNITS, "plates": [{"name": "甲", "color": "#123456", "ruby": [{"text": "甲", "rt": "こう"}]}]}
    check_scene(scene(good))
    for ruby in ([{"text": "", "rt": "こう"}], [{"text": "甲", "rt": 3}], "甲", [{"rt": "こう"}]):
        with pytest.raises(ValueError):
            check_scene(scene({**good, "plates": [{"name": "甲", "color": "#123456", "ruby": ruby}]}))


def test_unsung_white_text_has_no_colour_fringes(host):
    """還沒唱的白字邊緣不帶次像素（ClearType）的藍、橙細邊：預覽與桌面歌詞用灰階反鋸齒（boot.prepare 的
    QSG_DISTANCEFIELD_ANTIALIASING=gray）。外框改成材質之後主文字不再帶 Text.Outline 樣式，次像素的彩邊就出來了
    （彩邊會被當成已唱色）。深色底、白字、時刻在第一個字開始之前：畫面上不該有任何有色的像素。"""
    import numpy as np
    from PySide6.QtGui import QColor, QImage

    if desktop_state() != "畫面沒有鎖定" and os.name == "nt":
        pytest.skip(desktop_state())
    host.set_style(QColor(16, 16, 16), QColor("#ffffff"), QColor("#40b0ff"))
    host.set_role_styles({"main": {"outline": "#202020", "outline_width": 3}})
    host.view.resize(900, 220)
    # 合成的英數與假名，不是歌詞
    host.show(scene({"role": "main", "units": [unit("Lyrics あいう", 5000, 6000, font="latin")]}), 0, False)
    wait(300)
    img = host.view.grabWindow().convertToFormat(QImage.Format.Format_RGBA8888)
    w, h = img.width(), img.height()
    a = np.frombuffer(img.constBits(), dtype=np.uint8).reshape(h, img.bytesPerLine())[:, : w * 4].reshape(h, w, 4).astype(int)
    r, g, b = a[..., 0], a[..., 1], a[..., 2]
    ink = (r > 0x80) | (g > 0x80) | (b > 0x80)
    assert ink.sum() > 500, "沒畫出字"
    chroma = (np.maximum(np.maximum(r, g), b) - np.minimum(np.minimum(r, g), b)) > 40
    assert int(chroma.sum()) == 0, f"有 {int(chroma.sum())} 個有色的像素（次像素彩邊）"


CREDIT = {"icon": "pen", "label": "作詞", "names": [{"runs": [{"text": "甲", "font": "ja"}]}]}
CAST = {"icon": "mask", "label": "", "names": [{"runs": [{"text": "乙", "font": "ja"}], "cv": "丙"}]}


def test_credit_plates_replace_the_info_line(host):
    """製作資訊名牌：資訊行換成一列名牌、原文的字不畫；名牌式與字幕式都畫得出來。"""
    info = {"role": "main", "units": UNITS, "credits": [CREDIT, CAST]}
    lyric = {"role": "next", "units": UNITS}
    for caption in (False, True):
        host.set_credit_style(caption)
        host.show(scene(info, lyric), 1500, False)
        wait(300)
        a, b = host.row(0), host.row(1)
        strip = find_item(a, "credits")
        assert strip.property("visible") and strip.property("caption") is caption
        assert strip.property("width") > 0
        # 原文的字不畫：這一列的寬就是名牌那一列；一般歌詞照舊
        assert a.property("implicitWidth") == pytest.approx(strip.property("width"))
        assert not find_item(b, "credits").property("visible")


def test_credit_plates_are_checked():
    good = {"role": "main", "units": UNITS, "credits": [CREDIT]}
    check_scene(scene(good))
    for bad in (
        {**good, "credits": [{**CREDIT, "icon": "rocket"}]},
        {**good, "credits": [{**CREDIT, "names": []}]},
        {**good, "credits": [{**CREDIT, "names": [{"runs": [{"text": "甲", "font": "?"}]}]}]},
        {**good, "credits": [CREDIT] * 17},
        {**good, "credits": [{**CREDIT, "label": "x" * 65}]},
    ):
        with pytest.raises(ValueError):
            check_scene(scene(bad))
