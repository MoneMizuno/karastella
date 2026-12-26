"""桌面歌詞的視窗樣式（overlay-design §1）：換模式不重啟、旗標與背景、置頂、互動模式停用、
關閉鈕＝隱藏、依螢幕記住位置與大小、換回透明 KTV。僅讀取自己視窗的旗標與位置，不截取畫面。"""

import pytest
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QCloseEvent, QGuiApplication


@pytest.fixture
def make(qapp, tmp_path):
    made = []

    def make_one():
        from karastella_lyrics.app import Lyrics
        from karastella_qt.settings import Settings

        settings = Settings(tmp_path / "config")
        lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
        made.append(lyr)
        return lyr

    yield make_one
    for lyr in made:
        lyr.close()


def flags(lyr):
    return lyr.overlay.view.flags()


def test_switching_modes_changes_flags_and_background_without_restarting(qtbot, make):
    lyr = make()
    v = lyr.overlay.view
    assert lyr.overlay.mode == "ktv"
    assert flags(lyr) & Qt.WindowType.FramelessWindowHint and flags(lyr) & Qt.WindowType.WindowTransparentForInput
    view_before = v
    lyr.reg.action("lyrics.mode.window").trigger()
    assert lyr.overlay.mode == "window" and lyr.conf("overlay.mode") == "window"
    assert lyr.overlay.view is view_before
    assert not flags(lyr) & Qt.WindowType.FramelessWindowHint
    assert not flags(lyr) & Qt.WindowType.WindowTransparentForInput
    assert flags(lyr) & Qt.WindowType.WindowType_Mask == Qt.WindowType.Window
    # 背景：跟著系統的視窗色、不透明度 100%
    assert v.color().alpha() == 255
    assert v.color().rgb() == QGuiApplication.palette().window().color().rgb()
    # 視窗樣式時互動模式停用、置頂可以勾
    assert not lyr.reg.action("lyrics.interactive").isEnabled()
    assert lyr.reg.action("lyrics.mode.topmost").isEnabled()
    lyr.overlay.set_interactive(True)
    assert not lyr.overlay.interactive
    # 換回透明 KTV
    lyr.reg.action("lyrics.mode.ktv").trigger()
    assert lyr.overlay.mode == "ktv"
    assert flags(lyr) & Qt.WindowType.WindowTransparentForInput
    assert flags(lyr) & Qt.WindowType.WindowType_Mask == Qt.WindowType.Tool
    assert v.color().alpha() == 0
    assert lyr.reg.action("lyrics.interactive").isEnabled()
    assert not lyr.reg.action("lyrics.mode.topmost").isEnabled()


def test_opacity_and_topmost(qtbot, make):
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    assert lyr.settings.save({"overlay.opacity": 50}).ok
    lyr.apply_settings(["overlay.opacity"])
    assert lyr.overlay.view.color().alpha() == 128
    # 下限 20%
    lyr.overlay.set_window_style(opacity=5)
    assert lyr.overlay.view.color().alpha() == 51
    assert not flags(lyr) & Qt.WindowType.WindowStaysOnTopHint
    lyr.reg.action("lyrics.mode.topmost").trigger()
    assert lyr.conf("overlay.topmost") is True
    assert flags(lyr) & Qt.WindowType.WindowStaysOnTopHint


def test_close_button_hides_instead_of_quitting(qtbot, make):
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_visible(True)
    qtbot.waitUntil(lyr.overlay.view.isVisible, timeout=3000)
    QGuiApplication.sendEvent(lyr.overlay.view, QCloseEvent())
    qtbot.waitUntil(lambda: not lyr.overlay.view.isVisible(), timeout=3000)
    # 回到事件迴圈才存（分得出是使用者關的，不是程式正在結束）
    qtbot.waitUntil(lambda: not lyr.reg.action("lyrics.visible").isChecked(), timeout=3000)
    assert lyr.conf("overlay.visible") is False


def test_window_place_is_remembered_per_screen(qtbot, make):
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_visible(True)
    v = lyr.overlay.view
    qtbot.waitUntil(v.isVisible, timeout=3000)
    avail = v.screen().availableGeometry()
    v.setGeometry(avail.left() + 70, avail.top() + 90, 640, 200)
    qtbot.waitUntil(lambda: v.geometry().width() == 640, timeout=3000)
    # 停下來 0.5 秒後存進介面狀態（在背景寫）
    qtbot.waitUntil(lambda: "lyrics_window" in lyr.settings.ui_state()[0], timeout=5000)
    state, _kept, _diags = lyr.settings.ui_state()
    places = state["lyrics_window"]["screens"]
    assert state["lyrics_window"]["v"] == 1
    from karastella_lyrics.overlay import screen_id

    got = places[screen_id(v.screen())]
    assert got[2:] == [640, 200]
    want = v.geometry()
    lyr.close()
    # 重開：同一個螢幕、同一個位置與大小
    again = make()
    assert again.overlay.mode == "window"
    again.set_visible(True)
    qtbot.waitUntil(again.overlay.view.isVisible, timeout=3000)
    qtbot.waitUntil(lambda: again.overlay.view.geometry() == want, timeout=3000)


def test_window_mode_does_not_resize_to_content(qtbot, make):
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_visible(True)
    v = lyr.overlay.view
    qtbot.waitUntil(v.isVisible, timeout=3000)
    avail = v.screen().availableGeometry()
    v.setGeometry(avail.left() + 50, avail.top() + 50, 700, 400)
    qtbot.waitUntil(lambda: v.geometry().height() == 400, timeout=3000)
    lyr.overlay._fit()
    lyr.overlay.host.root.setProperty("contentHeight", 33.0)
    qtbot.wait(50)
    assert v.geometry().height() == 400


def test_high_contrast_overrides_colors_with_the_system_palette(qtbot, make):
    """高對比：未唱＝系統的文字色、已唱＝醒目提示色、外框＝視窗色；視窗樣式的背景不透明。
    自動測試不改你的系統設定：用設定的「開」代替系統的高對比主題。"""
    from PySide6.QtGui import QPalette

    lyr = make()
    assert lyr.settings.save({"overlay.fonts.main": {"color": "#FF0000"}, "overlay.opacity": 40}).ok
    lyr.apply_settings(["overlay.fonts.main", "overlay.opacity"])
    lyr.reg.action("lyrics.mode.window").trigger()
    assert lyr.overlay.view.color().alpha() == 102
    assert lyr.settings.save({"overlay.high_contrast": "on"}).ok
    lyr.apply_settings(["overlay.high_contrast"])
    pal = QGuiApplication.palette()
    host = lyr.overlay.host
    assert host._text == pal.color(QPalette.ColorRole.WindowText).name()
    assert host._sung == pal.color(QPalette.ColorRole.Highlight).name()
    assert host.styles["main"]["outline"] == pal.color(QPalette.ColorRole.Window).name()
    # 你設的角色顏色被蓋過；大小不變
    assert host.styles["main"].get("color") in (None, "", host._text)
    assert lyr.overlay.view.color().alpha() == 255
    # 關掉：回到你的設定
    assert lyr.settings.save({"overlay.high_contrast": "off"}).ok
    lyr.apply_settings(["overlay.high_contrast"])
    assert lyr.overlay.view.color().alpha() == 102


@pytest.mark.skipif(__import__("os").environ.get("QT_QPA_PLATFORM") == "offscreen", reason="offscreen 沒有真的繪製")
def test_switching_back_and_forth_20_times(qtbot, make):
    """來回切 20 次：不當掉、同一個原生視窗；切回透明 KTV 後穿透、不進工作列、
    不搶焦點、置頂、互動模式都回到切換前；切換前後的畫面逐像素一樣（透明 KTV 一組、視窗樣式一組；讀自己視窗的
    繪製結果，不截取螢幕）。視窗樣式與 Studio 預覽的視窗樣式：交給畫面端的輸入一樣（畫出來一樣由 test_pixel_match 保證）。"""
    from test_pixel_match import compare, scene
    from test_render import wait

    lyr = make()
    lyr.set_visible(True)
    v = lyr.overlay.view
    qtbot.waitUntil(v.isExposed, timeout=3000)
    lyr.overlay.host.show(scene(), 1000, False)
    wait(200)
    ktv_flags = flags(lyr)
    ktv0 = v.grabWindow()
    # 視窗的大小（邏輯像素；有縮放的螢幕上和畫出來的圖不一樣大）
    ktv_size = v.geometry().size()
    lyr.reg.action("lyrics.mode.window").trigger()
    qtbot.waitUntil(v.isExposed, timeout=3000)
    avail = v.screen().availableGeometry()
    v.setGeometry(avail.left() + 60, avail.top() + 60, 900, 360)
    qtbot.waitUntil(lambda: v.geometry().width() == 900, timeout=3000)
    lyr.overlay.host.show(scene(), 1000, False)
    wait(200)
    win0 = v.grabWindow()
    hwnd = int(v.winId())
    view = lyr.overlay.view
    for i in range(20):
        lyr.reg.action("lyrics.mode.ktv" if i % 2 == 0 else "lyrics.mode.window").trigger()
        wait(30)
    # 20 次之後回到視窗樣式（偶數次）：大小照你拉的
    # 同一個視窗物件與渲染樹；原生視窗每次換外框都重建（底下那層舊式底圖的殘影）
    assert lyr.overlay.mode == "window" and lyr.overlay.view is view and int(v.winId()) != hwnd
    qtbot.waitUntil(lambda: v.geometry().width() == 900, timeout=3000)
    lyr.overlay.host.show(scene(), 1000, False)
    wait(200)
    worst, ratio = compare(win0, v.grabWindow())
    assert worst <= 32 and ratio <= 0.005, ("視窗樣式", worst, ratio)
    lyr.reg.action("lyrics.mode.ktv").trigger()
    qtbot.waitUntil(v.isExposed, timeout=3000)
    lyr.overlay.host.show(scene(), 1000, False)
    wait(300)
    assert flags(lyr) == ktv_flags
    for f in (Qt.WindowType.WindowTransparentForInput, Qt.WindowType.WindowDoesNotAcceptFocus, Qt.WindowType.WindowStaysOnTopHint):
        assert flags(lyr) & f, f
    assert flags(lyr) & Qt.WindowType.WindowType_Mask == Qt.WindowType.Tool
    # 透明 KTV 的高度跟著內容走：切回來時程式自己先照目前的狀態重畫一次（這裡沒有播放器＝空白畫面，高度縮成最小），
    # 接著才是上面那一份；X11 上改大小又要和視窗管理員來回一趟（非同步）。比較慢的機器（Linux 測試環境的軟體繪製）
    # 這兩步加起來超過 3 秒；追查確認高度會回來、不是程式的錯：先等視窗的大小、再等畫出來的大小
    qtbot.waitUntil(lambda: v.geometry().size() == ktv_size, timeout=10_000)
    qtbot.waitUntil(lambda: v.grabWindow().size() == ktv0.size(), timeout=10_000)
    ktv1 = v.grabWindow()
    assert ktv1.size() == ktv0.size()
    worst, ratio = compare(ktv0, ktv1)
    assert worst <= 32 and ratio <= 0.005, ("透明 KTV", worst, ratio)
    # 互動模式照常：暫時不穿透、可以拿焦點，結束後回去
    lyr.reg.action("lyrics.interactive").trigger()
    assert lyr.overlay.interactive and not flags(lyr) & Qt.WindowType.WindowTransparentForInput
    lyr.reg.action("lyrics.interactive.end").trigger()
    assert not lyr.overlay.interactive and flags(lyr) & Qt.WindowType.WindowTransparentForInput


def test_window_style_matches_the_studio_preview_window_style(qtbot, make, language, tmp_path):
    """視窗樣式＋簡約視窗（跟著系統色）與 Studio 預覽的「視窗樣式」：底色、未唱、已唱、角色樣式一樣。"""
    from karastella_qt.settings import Settings
    from karastella_studio.app import build_main_window

    language("zh-Hant-TW")
    lyr = make()
    lyr.set_skin("builtin:minimal-window")
    lyr.reg.action("lyrics.mode.window").trigger()
    settings = Settings(tmp_path / "studio-config")
    assert settings.save({"overlay.skin": "builtin:minimal-window"}).ok
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    p = win.preview
    win.commands.action("view.preview.style.window").trigger()
    p.apply_fonts()
    p._apply_look()
    ph, lh = p.host, lyr.overlay.host
    assert ph.view.color().rgba() == lyr.overlay.view.color().rgba()
    assert ph.root.property("textColor") == lh.root.property("textColor")
    assert ph.root.property("sungColor") == lh.root.property("sungColor")
    assert ph.styles == lh.styles


def test_topmost_keeps_the_title_bar(qtbot, make):
    """視窗樣式時勾「置頂」：標題列、系統選單、最小化／最大化、關閉鈕都還在，外框大小不變
    （只給 Window＋置頂時 Qt 當作自訂外框、把標題列拿掉，只剩縮放的邊框、留下殘影）。僅讀取自己視窗的 Win32 樣式。"""
    import ctypes
    import sys

    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_visible(True)
    v = lyr.overlay.view
    qtbot.waitUntil(v.isVisible, timeout=3000)

    def style():
        if sys.platform != "win32":
            return None
        u32 = ctypes.windll.user32
        u32.GetWindowLongPtrW.restype = ctypes.c_ssize_t
        return u32.GetWindowLongPtrW(int(v.winId()), -16) & 0xFFFFFFFF

    before, size = style(), v.size()
    for on in (True, False, True):
        lyr.set_topmost(on)
        qtbot.wait(50)
        f = flags(lyr)
        for hint in (Qt.WindowType.WindowTitleHint, Qt.WindowType.WindowSystemMenuHint,
                     Qt.WindowType.WindowMinMaxButtonsHint, Qt.WindowType.WindowCloseButtonHint):
            assert f & hint, (on, hint)
        assert bool(f & Qt.WindowType.WindowStaysOnTopHint) == on
        if before is not None:
            # CAPTION（0x00C00000）、SYSMENU（0x00080000）、THICKFRAME（0x00040000）和沒勾置頂時一樣
            assert style() & 0x00CC0000 == before & 0x00CC0000 == 0x00CC0000, hex(style())
        # 重建原生視窗之後大小不變（切幾次都不會一點一點變大）
        qtbot.waitUntil(lambda: v.size() == size, timeout=2000)


def test_tray_and_body_menus_each_fill_their_own_screen_list(qtbot, make):
    """系統匣的 L1 與本體的 L2 各有自己的「顯示在螢幕 ▸」：打開哪一個就填哪一個、只有目前那一個打勾（互斥）
    （系統匣的是空的、本體的兩個都打勾）。"""
    from karastella_lyrics import menus
    from karastella_lyrics.app import DYNAMIC_MENUS
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate
    from PySide6.QtWidgets import QMenu

    lyr = make()
    tray_subs = {}
    tray = QMenu()
    fill_menu(tray, menus.l1(translate), lyr.reg, dynamic=DYNAMIC_MENUS, menus=tray_subs)
    lyr._fill_dynamic(tray_subs)
    lyr.l2.aboutToShow.emit()
    for subs in (tray_subs, lyr.l2_submenus):
        acts = subs["menu.lyrics.screen"].actions()
        assert len(acts) == len(QGuiApplication.screens())
        assert sum(a.isChecked() for a in acts) == 1
        assert acts[0].actionGroup() is not None and acts[0].actionGroup().isExclusive()
    assert tray_subs["menu.lyrics.screen"] is not lyr.l2_submenus["menu.lyrics.screen"]


def test_switching_modes_keeps_the_window_on_screen_and_its_own_place(qtbot, make):
    """來回切模式：視窗樣式（含標題列）整個在螢幕的可用範圍裡；透明 KTV 的位置與大小不會被記成視窗樣式的那一筆
    （交替切換後視窗跑到畫面外拉不回來）。"""
    lyr = make()
    lyr.set_visible(True)
    v = lyr.overlay.view
    lyr.reg.action("lyrics.mode.window").trigger()
    qtbot.waitUntil(v.isVisible, timeout=3000)
    avail = v.screen().availableGeometry()
    v.setGeometry(avail.left() + 100, avail.top() + 120, 700, 260)
    qtbot.waitUntil(lambda: v.geometry().width() == 700, timeout=3000)
    qtbot.wait(100)
    from karastella_lyrics.overlay import screen_id

    want = list(lyr.overlay.window_places[screen_id(v.screen())])
    for i in range(6):
        lyr.reg.action("lyrics.mode.ktv" if i % 2 == 0 else "lyrics.mode.window").trigger()
        qtbot.wait(60)
    assert lyr.overlay.window_places[screen_id(v.screen())] == want
    # 記住的位置貼著螢幕上緣（內容區的上緣＝可用範圍的上緣）：換回視窗樣式時標題列不能被推到螢幕外
    lyr.overlay.window_places[screen_id(v.screen())] = [100, 0, 700, 260]
    want = [100, 0, 700, 260]
    for i in range(6):
        lyr.reg.action("lyrics.mode.ktv" if i % 2 == 0 else "lyrics.mode.window").trigger()
        qtbot.wait(60)
    assert lyr.overlay.mode == "window"
    qtbot.wait(100)
    frame = v.frameGeometry()
    assert v.screen().availableGeometry().contains(frame), (frame, v.screen().availableGeometry())
    assert v.geometry().width() == 700



def test_the_native_window_has_no_redirection_surface(qtbot, make):
    """視窗樣式的原生視窗（換外框重建之後也是）不建舊式的那一層底圖，殘影與白底就不會從半透明的背景透出來；透明 KTV 照舊；
    之後建的一般視窗（設定畫面那種）照舊有。僅讀取自己視窗的 Win32 樣式。"""
    import ctypes
    import sys

    if sys.platform != "win32":
        pytest.skip("Windows 才有")
    from PySide6.QtWidgets import QDialog

    u32 = ctypes.windll.user32
    u32.GetWindowLongPtrW.restype = ctypes.c_ssize_t

    def noredir(h):
        return bool(u32.GetWindowLongPtrW(h, -20) & 0x00200000)

    lyr = make()
    lyr.set_visible(True)
    v = lyr.overlay.view
    # 透明 KTV 照舊有那一層（分層視窗靠它判斷滑鼠點到哪裡：互動模式才點得到）
    assert not noredir(int(v.winId()))
    for mode in ("window", "ktv", "window"):
        lyr.reg.action(f"lyrics.mode.{mode}").trigger()
        qtbot.wait(30)
        assert noredir(int(v.winId())) == (mode == "window"), mode
    lyr.set_topmost(True)
    assert noredir(int(v.winId()))
    d = QDialog()
    qtbot.addWidget(d)
    d.show()
    assert not noredir(int(d.winId()))


def test_interactive_mode_can_be_clicked_and_normal_ktv_lets_clicks_through(qtbot, make):
    """透明 KTV：平時滑鼠穿過去；互動模式時點得到桌面歌詞；視窗樣式一直點得到（互動模式也點穿）。
    用 Windows 自己的 WindowFromPoint 查「這個點會點到哪個視窗」，不送任何滑鼠操作。"""
    import ctypes
    import sys

    if sys.platform != "win32":
        pytest.skip("Windows 才有")
    from test_pixel_match import scene

    u32 = ctypes.windll.user32
    u32.WindowFromPoint.restype = ctypes.c_void_p
    u32.GetAncestor.restype = ctypes.c_void_p

    class P(ctypes.Structure):
        _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]

    lyr = make()
    lyr.set_visible(True)
    v = lyr.overlay.view
    lyr.overlay.host.show(scene(), 1000, False)
    qtbot.waitUntil(v.isExposed, timeout=3000)

    def hit():
        g = v.geometry()
        dpr = v.devicePixelRatio()
        c = v.mapToGlobal(v.geometry().center() - g.topLeft())
        # WindowFromPoint 要實體像素：用 Win32 的視窗位置換算
        class R(ctypes.Structure):
            _fields_ = [("l", ctypes.c_long), ("t", ctypes.c_long), ("r", ctypes.c_long), ("b", ctypes.c_long)]
        r = R()
        u32.GetWindowRect(int(v.winId()), ctypes.byref(r))
        h = u32.WindowFromPoint(P((r.l + r.r) // 2, (r.t + r.b) // 2))
        return (u32.GetAncestor(ctypes.c_void_p(h), 2) or h) == int(v.winId()), c, dpr

    qtbot.wait(100)
    assert not hit()[0]
    lyr.reg.action("lyrics.interactive").trigger()
    qtbot.wait(150)
    assert hit()[0]
    lyr.reg.action("lyrics.interactive.end").trigger()
    qtbot.wait(150)
    assert not hit()[0]
    # 視窗樣式：置頂時一定點得到（沒置頂時別的視窗可能疊在上面）
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_topmost(True)
    qtbot.waitUntil(v.isExposed, timeout=3000)
    qtbot.wait(150)
    assert hit()[0]


@pytest.mark.parametrize("how", ["style", "fonts", "layout"])
def test_settings_changes_keep_a_just_moved_window(qtbot, make, how):
    """視窗樣式：拖過、拉過之後馬上改設定（重套樣式、換字型、改位置與大小的設定），視窗留在記憶體裡的位置與大小，
    不放回設定檔裡記的（存檔照常延後 0.5 秒）。"""
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.set_visible(True)
    v = lyr.overlay.view
    qtbot.waitUntil(v.isVisible, timeout=3000)
    avail = v.screen().availableGeometry()
    want_w, want_h = 610, 260
    v.setGeometry(avail.left() + 60, avail.top() + 70, want_w, want_h)
    qtbot.waitUntil(lambda: v.geometry().width() == want_w and v.geometry().height() == want_h, timeout=3000)
    want = v.geometry()
    # 還沒存（存檔要停 0.5 秒）就改設定
    if how == "style":
        lyr.pending = {"overlay.sweep_colors": ["#ffffff", "#ff8000"]}
        lyr.apply_settings(["overlay.sweep_colors"])
    elif how == "fonts":
        lyr._fonts_changed()
    else:
        lyr.pending = {"overlay.layout.margin": 30}
        lyr.apply_settings(["overlay.layout.margin"])
    qtbot.wait(100)
    assert v.geometry() == want
    # 存檔照常延後：之後存進去的是拖過的那一個
    qtbot.waitUntil(lambda: "lyrics_window" in lyr.settings.ui_state()[0], timeout=5000)
    state, _kept, _diags = lyr.settings.ui_state()
    from karastella_lyrics.overlay import screen_id

    assert state["lyrics_window"]["screens"][screen_id(v.screen())][2:] == [want_w, want_h]


def test_quitting_in_window_mode_does_not_hide_the_lyrics_next_time(qtbot, make):
    """結束程式時 Qt 對視窗送的關閉事件不是使用者關的：不把「不顯示」存進設定；下次啟動照樣顯示。"""
    lyr = make()
    lyr.reg.action("lyrics.mode.window").trigger()
    lyr.start()
    if lyr.channel_busy:
        pytest.skip("管道的名稱已經有人用（桌面歌詞在執行？）")
    assert lyr.overlay.visible and lyr.conf("overlay.visible") is True
    # 選單的「結束」：Qt 先關視窗，再走 aboutToQuit → close()
    QGuiApplication.sendEvent(lyr.overlay.view, QCloseEvent())
    lyr.close()
    qtbot.wait(50)
    assert lyr.conf("overlay.visible") is True and lyr.reg.action("lyrics.visible").isChecked()
    again = make()
    again.start()
    assert again.overlay.mode == "window" and again.overlay.visible
