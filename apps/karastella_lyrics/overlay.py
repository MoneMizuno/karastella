"""桌面歌詞的視窗（lyrics-ui §5；SP5 驗過的旗標）。

- 透明 KTV：共用渲染模組的 `QQuickView`，無框、置頂、工具視窗、不搶焦點、滑鼠穿透、背景透明。
- 位置（lyrics-ui §3.1「位置與螢幕」；PV-88）：`[overlay.layout]` 的錨點（九宮格）＋邊距＋最大寬度，照螢幕的可用範圍放；
  互動模式拖移過的位置依螢幕記住（相對那個螢幕可用範圍的左上角），優先於錨點；「回到錨點位置」拿掉它。
  顯示在哪個螢幕依「名稱｜型號｜序號」記住（不用順序）；找不到就用主螢幕。
- 互動模式（L2）：暫時不穿透、出現外框與說明、主動要求焦點；左鍵拖移、右鍵 L2、Esc 結束；閒置 30 秒回到穿透
  （`interactive_timeout_s`，settings §8.14）。
- **視窗樣式**：一般的有框視窗（進工作列、可縮放），置頂照 `overlay.topmost`；背景＝視窗樣式的背景色
  （沒設時跟著系統的視窗色）×不透明度 `overlay.opacity`（只作用在背景，20～100%）；一直可以互動（右鍵＝L2）；
  大小是你拉的、內容照透明 KTV 的排法放不下就截掉（不照內容改大小）；依螢幕記住位置與大小（介面狀態
  `lyrics_window`，呼叫端存）；按關閉鈕＝隱藏。換旗標不重建原生視窗、切換時最多約 26 ms 沒有新的一幀。
"""

import time

from karastella_qt import brand
from karastella_qt.render.host import RenderHost
from karastella_qt.render.style import FONT_BASE, KTV, LAYOUT_RANGES, OPACITY_RANGE
from PySide6.QtCore import QEvent, QObject, QPoint, QRect, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QGuiApplication, QPalette

# 暫定，PV-78、PV-88
MARGIN_PX = 48
MAX_WIDTH_PX = 1600
LINE_SPACING_PX = 8
ANCHORS = ("top_left", "top", "top_right", "left", "center", "right", "bottom_left", "bottom", "bottom_right")
DEFAULT_ANCHOR = "bottom"
# 視窗高度跟著內容（前後兩頁裡比較高的那一頁）＋上下各留這麼多；沒有內容時至少是主歌詞字級的這麼多倍
# （視窗範圍跟著歌詞變、字級不變；暫定，PV-95。原本固定是主歌詞字級的 5 倍）
CONTENT_PAD_PX = 8
MIN_HEIGHT_LINES = 1.5
# 互動模式調整寬度（暫定，PV-109）：最窄、Ctrl＋←／→ 每次改多少
WIDTH_MIN_PX = 200
WIDTH_STEP_PX = 40

FLAGS = (
    Qt.WindowType.FramelessWindowHint
    | Qt.WindowType.WindowStaysOnTopHint
    | Qt.WindowType.Tool
    | Qt.WindowType.WindowDoesNotAcceptFocus
    | Qt.WindowType.WindowTransparentForInput
)
# 視窗樣式（暫定值：最小大小、不透明度的下限、第一次的大小）
WINDOW_MIN_W, WINDOW_MIN_H = 320, 120
OPACITY_MIN = OPACITY_RANGE[0]
WINDOW_FIRST_W, WINDOW_FIRST_H = 900, 220


def screen_id(screen):
    """螢幕的識別：「名稱｜型號｜序號」。"""
    return f"{screen.name()}|{screen.model()}|{screen.serialNumber()}"


def _int(v, lo, hi, default):
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not lo <= v <= hi:
        return default
    return int(v)


# 放開之後多久內到的位置還算你拖的（秒）；有些平台由視窗管理員拖移、收不到放開，這時多久沒動就算拖完（秒）
GRAB_TAIL_S = 0.5
GRAB_IDLE_S = 30.0
# 視窗樣式跑到別的螢幕之後這麼短的時間內螢幕就變了：那一次是系統搬的（秒）
HOP_S = 1.5


class Overlay(QObject):
    # 互動模式開關改了（系統匣的勾跟著）、要叫出 L2
    interactive_changed = Signal(bool)
    context_menu = Signal(QPoint)
    # 拖移過的位置（螢幕識別, 相對可用範圍左上角的 x, y）：呼叫端存起來
    position_changed = Signal(str, int, int)
    # 拖到另一個螢幕（螢幕識別）：呼叫端記成要顯示的螢幕
    screen_changed = Signal(str)
    # 視窗照內容重排過（測試與記錄用）
    fitted = Signal()
    # 視窗樣式：位置或大小改了（螢幕識別, x, y, w, h；相對那個螢幕可用範圍的左上角）
    window_geometry_changed = Signal(str, int, int, int, int)
    # 視窗樣式按了關閉鈕（呼叫端當成「顯示桌面歌詞」關掉）
    closed_by_user = Signal()
    # 互動模式拉過的寬度（螢幕識別, 像素；None＝重設回「最大寬度」）：呼叫端存起來
    width_changed = Signal(str, object)

    def __init__(self, timeout_s=30, parent=None, conf=None):
        super().__init__(parent)
        # 桌面歌詞正在收掉（close 之後）
        self._ending = False
        # 讀設定（桌面歌詞的 conf；沒給時全部照預設）
        self.conf = conf or (lambda _k: None)
        self.host = RenderHost(background=QColor(0, 0, 0, 0))
        v = self.view = self.host.view
        v.setFlags(FLAGS)
        v.setColor(QColor(0, 0, 0, 0))
        v.setTitle(brand.english("lyrics"))
        root = self.host.root
        root.setProperty("alignBottom", True)
        self.host.set_style(QColor(0, 0, 0, 0), QColor(KTV["text"]), QColor(KTV["sung"]))
        self.scale = 100
        # place() 排過位置之後，內容的高度變了才跟著重排（別人自己設的大小不動）
        self._placed = False
        self.screen = None
        self.moved_to = None
        self.interactive = False
        # 滑鼠穿透（`[overlay] click_through`）：關掉時不在互動模式也可以拖移、按右鍵
        self.click_through = True
        self.hint = self.hint_click = ""
        v.activeChanged.connect(self._focus_hint)
        self._idle = QTimer(self)
        self._idle.setSingleShot(True)
        # 0＝不自動結束（預設；閒置 30 秒就自動結束容易讓人誤會，PV-94）
        self._timeout_s = 0
        self.set_timeout(timeout_s)
        self._idle.timeout.connect(lambda: self.set_interactive(False))
        # 你正在拖移或拉寬度：這個時刻之前的搬動才算你的（None＝沒有）；`_holding`＝還沒放開
        self._grab_until = None
        self._holding = False
        # 程式上一次要求的位置與大小：通知晚一輪才到，用它認出是自己擺的
        self._asked = None
        # 視窗樣式上一次跑到別的螢幕：（時刻, 那個螢幕的識別, 它原本記的位置, 原本要顯示的螢幕）
        self._hop = None
        root.dragRequested.connect(self._drag)
        root.dragEnded.connect(self.end_grab)
        root.escapePressed.connect(lambda: self.set_interactive(False))
        root.contextMenuRequested.connect(self._context)
        root.keyMenuRequested.connect(self._key_context)
        root.resizeRequested.connect(self._resize)
        root.widthStepRequested.connect(lambda step: self.step_width(step))
        # 這次執行中拉過的寬度（螢幕識別 → 像素；蓋過設定裡記的）
        self.widths = {}
        self._placed_w = None
        v.xChanged.connect(self._moved)
        v.yChanged.connect(self._moved)
        # 內容的高度變了（換頁、換字級、多了翻譯）：照錨點重排視窗（下一輪事件迴圈才做，同一輪的變化併成一次）
        self._relayout = QTimer(self)
        self._relayout.setSingleShot(True)
        self._relayout.setInterval(0)
        self._relayout.timeout.connect(self._fit)
        root.contentHeightChanged.connect(self._relayout.start)
        # 模式（"ktv"／"window"）與視窗樣式的外觀
        self.mode = "ktv"
        self.opacity = 100
        self.topmost = False
        self.window_background = None  # None＝跟著系統的視窗色
        # 視窗樣式依螢幕記住的位置與大小：呼叫端給（螢幕識別 → [x, y, w, h]）
        self.window_places = {}
        v.widthChanged.connect(self._moved)
        v.heightChanged.connect(self._moved)
        v.installEventFilter(self)
        self._create_native()

    def set_timeout(self, seconds):
        """互動模式閒置多久回到穿透（秒）；0＝不自動結束（按 Esc 或從選單結束）。"""
        try:
            s = int(seconds)
        except (TypeError, ValueError):
            return
        self._timeout_s = max(0, min(600, s))
        if self._timeout_s:
            self._idle.setInterval(self._timeout_s * 1000)
            if self.interactive:
                self._idle.start()
        else:
            self._idle.stop()

    # ── 外觀

    def font_px(self):
        return FONT_BASE * self.scale / 100

    def set_scale(self, percent):
        self.scale = int(percent)
        self.host.set_font_size(self.font_px())
        self.place()

    def target_screen(self):
        """顯示在哪個螢幕：這次選的，或設定記住的（照識別找），都沒有就主螢幕。"""
        s = self.screen
        screens = QGuiApplication.screens()
        if s is not None and s in screens:
            return s
        want = self.conf("overlay.layout.monitor")
        if isinstance(want, str) and want:
            for x in screens:
                if screen_id(x) == want:
                    return x
        return QGuiApplication.primaryScreen()

    def screen_missing(self):
        """設定記住的螢幕現在不在（拔掉了、關著）：用主螢幕顯示，接回來時照記住的位置（lyrics-ui §5）。"""
        want = self.conf("overlay.layout.monitor")
        return isinstance(want, str) and bool(want) and all(screen_id(x) != want for x in QGuiApplication.screens())

    def layout(self):
        """目前的版面設定（不合的值照預設）。"""
        anchor = self.conf("overlay.layout.anchor")
        return {
            "anchor": anchor if anchor in ANCHORS else DEFAULT_ANCHOR,
            "margin": _int(self.conf("overlay.layout.margin"), *LAYOUT_RANGES["margin"], MARGIN_PX),
            "max_width": _int(self.conf("overlay.layout.max_width"), *LAYOUT_RANGES["max_width"], MAX_WIDTH_PX),
            "line_spacing": _int(self.conf("overlay.layout.line_spacing"), *LAYOUT_RANGES["line_spacing"], LINE_SPACING_PX),
        }

    def remembered_width(self, screen):
        """這個螢幕上拉過的寬度（像素）；沒有＝None。"""
        sid = screen_id(screen)
        if sid in self.widths:
            return self.widths[sid]
        v = self.conf("overlay.layout.widths")
        v = v.get(sid) if isinstance(v, dict) else None
        return v if isinstance(v, int) and not isinstance(v, bool) and v > 0 else None

    def _width_for(self, screen):
        """KTV 的寬度：這個螢幕拉過的（夾在最窄與螢幕可用寬度之間），沒有就照「最大寬度」與邊距。"""
        geo = screen.availableGeometry()
        mine = self.remembered_width(screen)
        if mine is not None:
            return max(min(WIDTH_MIN_PX, geo.width()), min(int(mine), geo.width()))
        lay = self.layout()
        return max(100, min(lay["max_width"], geo.width() - 2 * lay["margin"]))

    def _set_width(self, screen, w):
        sid = screen_id(screen)
        self.widths[sid] = w
        self.width_changed.emit(sid, w)

    def step_width(self, step):
        """Ctrl＋←／→：窄／寬一格（中心不動；只在互動模式）。"""
        if not self.interactive or self.mode == "window":
            return
        self.keep_alive()
        screen = self.target_screen()
        geo = screen.availableGeometry()
        g = self.view.geometry()
        w = max(min(WIDTH_MIN_PX, geo.width()), min(g.width() + int(step) * WIDTH_STEP_PX, geo.width()))
        if w == g.width():
            return
        self._set_width(screen, w)
        cx = g.x() + g.width() // 2
        self.moved_to = QPoint(cx - w // 2, g.y())
        self.position_changed.emit(screen_id(screen), self.moved_to.x() - geo.x(), self.moved_to.y() - geo.y())
        self.place()

    def reset_width(self):
        """右鍵選單「重設寬度」：拿掉這個螢幕記的寬度，回到「最大寬度」。"""
        screen = self.target_screen()
        sid = screen_id(screen)
        self.widths[sid] = None
        self.width_changed.emit(sid, None)
        self.place()

    def _resize(self, edge):
        """互動模式左右兩側的把手：交給視窗系統拉（高度照舊跟著內容）。"""
        if not self.interactive or self.mode == "window":
            return
        self.keep_alive()
        self.begin_grab()
        self.view.startSystemResize(Qt.Edge.LeftEdge if edge == "left" else Qt.Edge.RightEdge)

    def remembered(self, screen):
        """這個螢幕上拖移過的位置（相對可用範圍的左上角）；沒有＝None。"""
        pos = self.conf("overlay.layout.positions")
        v = pos.get(screen_id(screen)) if isinstance(pos, dict) else None
        if isinstance(v, list) and len(v) == 2 and all(isinstance(n, int) and not isinstance(n, bool) for n in v):
            return v
        return None

    # ── 模式

    def set_mode(self, mode):
        """換模式（"ktv"／"window"）：只換視窗旗標與背景，同一個渲染樹（不重啟；呼叫端換完照目前的時間重新對時）。"""
        mode = "window" if mode == "window" else "ktv"
        if mode == self.mode:
            return
        if mode == "window" and self.interactive:
            self.set_interactive(False)
        self.mode = mode
        was = self.view.isVisible()
        # 換外框時原生視窗整個重建（_rebuild_native）；放位置時外框還沒加上的話標題列會被推到螢幕外
        # ——藏著、重建的時候視窗動了也不記
        self._placing = True
        try:
            self._rebuild_native()
            self._placed = False
        finally:
            self._placing = False
        if was:
            self.show()
            if mode == "window":
                # 新的原生視窗顯示之前 Windows 不知道外框多大，那時放的大小會歪：顯示之後照記住的那一筆再放一次
                QTimer.singleShot(0, self, self._refit_window)

    def set_window_style(self, opacity=None, topmost=None, background=False):
        """視窗樣式的背景不透明度（%）、置頂、背景色（QColor；None＝跟著系統；不給＝不變）。透明 KTV 時只記住。
        不透明度與背景色只換底色；只有置頂真的變了才重設旗標（設定裡拉不透明度時不一直重設外框）。"""
        if opacity is not None:
            self.opacity = max(OPACITY_MIN, min(100, int(opacity)))
        flags_changed = topmost is not None and bool(topmost) != self.topmost
        if topmost is not None:
            self.topmost = bool(topmost)
        if background is not False:
            self.window_background = background
        if self.mode != "window":
            return
        if flags_changed:
            was = self.view.isVisible()
            geo = self.view.geometry()
            self._placing = True
            try:
                self._rebuild_native()
                if was:
                    self.view.setGeometry(geo)
                    self.view.show()
                    # 顯示之前外框的大小不準，放的大小會歪（例：906×239 變 913×258）：顯示之後再放一次
                    self.view.setGeometry(geo)
            finally:
                self._placing = False
            if was:
                QTimer.singleShot(0, self, lambda g=geo: self._restore_geometry(g))
        else:
            self.view.setColor(self._background())

    def _rebuild_native(self):
        """藏起來、丟掉原生視窗、照目前的模式設旗標（下一次 show 時建新的原生視窗）。改外框時 Windows 會在視窗底下
        那一層舊式的底圖上畫一次標題列或外框；視窗樣式的背景是半透明的，那層殘留會透出來、重畫也清不掉
        （避免殘影）。新的原生視窗有乾淨的底圖；畫面（同一棵渲染樹）不重建，掃光由呼叫端重新對時。"""
        self.view.hide()
        self.view.destroy()
        self._apply_flags()
        self._create_native()

    def _create_native(self):
        """視窗樣式：建原生視窗時不建 Windows 舊式的那一層底圖（WS_EX_NOREDIRECTIONBITMAP；Qt 改用 DirectComposition 顯示）：
        有那一層的話，改外框時 Windows 用舊式畫法畫的標題列（像沒開 Aero 的 Windows 7）或填的白底會從半透明的背景透出來
        （避免殘影與白色色塊）。Qt 在每次建視窗時讀這個環境變數，所以只在建這一個視窗的當下設，
        建完就拿掉——Studio、設定畫面那些一般的視窗照舊（它們靠那一層底圖畫）。"""
        import os
        import sys

        # 只有視窗樣式這樣建：透明 KTV 是分層視窗，Windows 照那一層底圖的每個點判斷滑鼠點到哪裡，沒有它的話整個
        # 視窗都當成透明、互動模式也點穿。透明 KTV 沒有外框、不會有那種殘影，而且每次換模式都
        # 重建一個新的原生視窗
        if sys.platform != "win32" or self.mode != "window":
            self.view.create()
            return
        key = "QT_QPA_DISABLE_REDIRECTION_SURFACE"
        had = os.environ.get(key)
        os.environ[key] = "1"
        try:
            self.view.create()
        finally:
            if had is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = had

    def _refit_window(self):
        """換到視窗樣式之後（外框已經出來）：照記住的那一筆再放一次、整個夾進螢幕。"""
        if self.mode != "window" or not self.view.isVisible():
            return
        self._place_window()

    def _restore_geometry(self, geo):
        if self.mode != "window" or not self.view.isVisible():
            return
        from karastella_qt import winpos

        self._placing = True
        try:
            if self.view.geometry() != geo:
                self.view.setGeometry(geo)
            winpos.fit(self.view)
        finally:
            self._placing = False

    def refresh_background(self):
        """照模式重設底色（視窗樣式：背景色×不透明度；透明 KTV：全透明）。"""
        self.view.setColor(self._background() if self.mode == "window" else QColor(0, 0, 0, 0))

    def _background(self):
        c = QColor(self.window_background) if self.window_background is not None else QGuiApplication.palette().color(QPalette.ColorRole.Window)
        c.setAlpha(round(255 * self.opacity / 100))
        return c

    def _apply_flags(self):
        v = self.view
        if self.mode == "window":
            # 標題列、系統選單、最小化／最大化、關閉鈕要明確寫上：只給 Window 時 Qt 自己補，但一加上置頂，
            # Qt 就當作「自訂外框」把它們全拿掉（標題列不見、只剩縮放的邊框、外框突然變大小而留下殘影）
            flags = (Qt.WindowType.Window | Qt.WindowType.WindowTitleHint | Qt.WindowType.WindowSystemMenuHint
                     | Qt.WindowType.WindowMinMaxButtonsHint | Qt.WindowType.WindowCloseButtonHint)
            if self.topmost:
                flags |= Qt.WindowType.WindowStaysOnTopHint
            v.setFlags(flags)
            v.setMinimumSize(QSize(WINDOW_MIN_W, WINDOW_MIN_H))
            v.setColor(self._background())
            self.host.root.setProperty("interactive", False)
            self.host.root.setProperty("hint", "")
        else:
            v.setFlags(FLAGS)
            v.setMinimumSize(QSize(0, 0))
            v.setColor(QColor(0, 0, 0, 0))
        self._apply_click_through()

    def eventFilter(self, obj, event):
        # 視窗樣式的關閉鈕、Alt+F4：隱藏（＝「顯示桌面歌詞」關掉），不結束程式
        if obj is self.view and event.type() == QEvent.Type.Close and self.mode == "window":
            event.ignore()
            self.view.hide()
            # 結束程式（選單、登出）時 Qt 也會對視窗送關閉事件，分不出是誰關的：回到事件迴圈才算使用者關的——
            # 程式正在結束就回不去，不會把「不顯示」存進設定（不然下次啟動時不會顯示）
            QTimer.singleShot(0, self, self._closed_by_hand)
            return True
        # 鍵盤叫出的右鍵選單：Windows 上的 Qt 把 Shift+F10（與 Menu 鍵）轉成這個事件送給視窗，Shift+F10 不會變成
        # 一般的按鍵送到 QML（否則 Shift+F10 叫不出來）。滑鼠右鍵照 QML 的 MouseArea
        if obj is self.view and event.type() == QEvent.Type.ContextMenu:
            from PySide6.QtGui import QContextMenuEvent

            if event.reason() == QContextMenuEvent.Reason.Keyboard and (self.interactive or self.mode == "window"):
                self._key_context()
                return True
        return False

    def _keep_window_place(self):
        """視窗樣式已經放好、看得見、還在要顯示的螢幕上：目前的位置與大小就是記憶體裡的那一份（設定改動重放時以它為準）。
        拖動、拉大小的通知是非同步送來的，剛動過、通知還沒到時就重放，會用舊的記憶把視窗放回去；
        存檔照常延後（呼叫端停 0.5 秒才存）。換模式、換螢幕時不走這裡，照記住的放。"""
        if self._placing or not self.view.isVisible():
            return
        screen = self.screen_under_window()
        if screen is not self.target_screen():
            return
        geo = screen.availableGeometry()
        g = self.view.geometry()
        sid = screen_id(screen)
        place = [g.x() - geo.x(), g.y() - geo.y(), g.width(), g.height()]
        if self.window_places.get(sid) != place:
            self.window_places[sid] = place
            self.window_geometry_changed.emit(sid, *place)

    def _place_window(self):
        """視窗樣式：照螢幕記住的位置與大小放；沒有就在那個螢幕置中；整個在可用範圍裡。"""
        from karastella_qt import winpos

        screen = self.target_screen()
        geo = screen.availableGeometry()
        lay = self.layout()
        self.host.root.setProperty("alignBottom", not lay["anchor"].startswith("top"))
        self.host.root.setProperty("lineSpacing", float(lay["line_spacing"]))
        got = self.window_places.get(screen_id(screen))
        if isinstance(got, list) and len(got) == 4 and all(isinstance(n, int) and not isinstance(n, bool) for n in got):
            x, y, w, h = got
            r = QRect(geo.x() + x, geo.y() + y, max(WINDOW_MIN_W, w), max(WINDOW_MIN_H, h))
        else:
            w, h = min(WINDOW_FIRST_W, geo.width() - 40), min(WINDOW_FIRST_H, geo.height() - 40)
            r = QRect(geo.x() + (geo.width() - w) // 2, geo.y() + (geo.height() - h) // 2, w, h)
        self._placing = True
        try:
            self.view.setGeometry(r)
            winpos.fit(self.view)
        finally:
            self._placing = False

    def place(self):
        """照錨點、邊距、最大寬度放在螢幕的可用範圍裡；拖移過的位置優先（還是夾在螢幕裡）。"""
        was_placed = self._placed
        self._placed = True
        if self.mode == "window":
            if was_placed:
                self._keep_window_place()
            self._place_window()
            return
        screen = self.target_screen()
        geo = screen.availableGeometry()
        lay = self.layout()
        m = lay["margin"]
        w = self._width_for(screen)
        content = float(self.host.root.property("contentHeight") or 0)
        h = int(max(self.host.main_px() * MIN_HEIGHT_LINES, content + 2 * CONTENT_PAD_PX) + 0.999)
        # 不超出螢幕的可用範圍（超出的部分截掉）
        h = min(h, geo.height() - 2 * m) if geo.height() > 2 * m else h
        a = lay["anchor"]
        if a.endswith("left"):
            x = geo.x() + m
        elif a.endswith("right"):
            x = geo.x() + geo.width() - m - w
        else:
            x = geo.x() + (geo.width() - w) // 2
        if a.startswith("top"):
            y = geo.y() + m
        elif a.startswith("bottom"):
            y = geo.y() + geo.height() - m - h
        else:
            y = geo.y() + (geo.height() - h) // 2
        # 上緣的錨點：歌詞從上往下排；其他貼著下緣（KTV 的習慣，換行時主歌詞不跳）
        self.host.root.setProperty("alignBottom", not a.startswith("top"))
        self.host.root.setProperty("lineSpacing", float(lay["line_spacing"]))
        mine = self.moved_to if self.moved_to is not None else self.remembered(screen)
        if mine is not None:
            mx, my = (mine.x() - geo.x(), mine.y() - geo.y()) if isinstance(mine, QPoint) else mine
            x = geo.x() + max(0, min(int(mx), geo.width() - w))
            y = geo.y() + max(0, min(int(my), geo.height() - h))
        self._placing = True
        self._asked = QRect(x, y, w, h)
        try:
            self.view.setGeometry(x, y, w, h)
        finally:
            self._placing = False
        self._placed_w = self.view.width()

    def _fit(self):
        """高度跟著內容；只有高度不一樣時才重排（不在拖移中、不在互動模式拖到一半時動它）。視窗樣式不照內容改大小。"""
        if not self.view.isVisible() or not self._placed or self.mode == "window":
            return
        before = self.view.geometry()
        self.place()
        if self.view.geometry() != before:
            self.fitted.emit()

    def set_screen(self, screen):
        self.screen = screen
        self.moved_to = None
        self.place()

    def display_changed(self):
        """螢幕接上、拔掉，或可用範圍變了：重新擺（記住的螢幕不在時用主螢幕，接回來時照記住的位置）。"""
        hop, self._hop = self._hop, None
        if hop is not None and time.monotonic() - hop[0] < HOP_S:
            # 剛才那一次是系統搬的：那個螢幕記的位置、要顯示的螢幕都照原本的
            _at, sid, old, was = hop
            if old is None:
                self.window_places.pop(sid, None)
            else:
                self.window_places[sid] = old
            self.screen = was
        if self.screen not in QGuiApplication.screens():
            self.screen = None
        if self.moved_to is not None and QGuiApplication.screenAt(self.moved_to) is not self.target_screen():
            # 拖移過的位置在原本那個螢幕上：接下來的螢幕照它自己記的擺
            self.moved_to = None
        # 視窗樣式：照接下來那個螢幕記的放，不拿系統剛搬到的地方當記憶
        self._placed = False
        self.place()

    def show(self):
        self.place()
        self.view.show()

    def hide(self):
        self.view.hide()

    @property
    def visible(self):
        return self.view.isVisible()

    # ── 互動模式

    def set_interactive(self, on, hint=None):
        on = bool(on)
        if self.mode == "window" and on:
            # 視窗樣式本來就能互動
            return
        if hint is not None:
            # （有焦點時, 拿不到焦點時）；只給一句時兩種都用它
            self.hint, self.hint_click = hint if isinstance(hint, tuple) else (hint, hint)
        if on == self.interactive:
            return
        self.interactive = on
        v = self.view
        v.setFlag(Qt.WindowType.WindowTransparentForInput, not on and self.click_through)
        v.setFlag(Qt.WindowType.WindowDoesNotAcceptFocus, not on)
        root = self.host.root
        root.setProperty("hint", self.hint if on else "")
        root.setProperty("interactive", on)
        if on:
            if not v.isVisible():
                self.show()
            v.requestActivate()
            # 要焦點是非同步的：稍等再看拿到了沒
            QTimer.singleShot(400, self, self._focus_hint)
            if self._timeout_s:
                self._idle.start()
        else:
            self._idle.stop()
        self.interactive_changed.emit(on)

    @property
    def grabbable(self):
        """滑鼠拖得動：互動模式中，或滑鼠穿透關著（透明 KTV）。"""
        return self.interactive or (self.mode != "window" and not self.click_through)

    def set_click_through(self, on):
        """滑鼠穿透的開關（lyrics-ui §3.1「行為」）；視窗樣式沒有作用。"""
        on = bool(on)
        if on == self.click_through:
            return
        self.click_through = on
        self._apply_click_through()

    def _apply_click_through(self):
        ktv = self.mode != "window"
        self.host.root.setProperty("grabbable", ktv and not self.click_through)
        if ktv and not self.interactive:
            self.view.setFlag(Qt.WindowType.WindowTransparentForInput, self.click_through)

    def _focus_hint(self):
        """互動模式的說明照有沒有焦點：沒有焦點就收不到 Esc（從系統匣切進來，焦點回到原本的程式），改成先點一下。"""
        if self.interactive:
            self.host.root.setProperty("hint", self.hint if self.view.isActive() else self.hint_click)

    def keep_alive(self):
        """互動模式中有操作：閒置計時重來。"""
        if self.interactive and self._timeout_s:
            self._idle.start()

    def _drag(self):
        self.keep_alive()
        self.begin_grab()
        self.view.startSystemMove()

    def begin_grab(self):
        """你開始拖移或拉寬度。"""
        self._holding = True
        self._grab_until = time.monotonic() + GRAB_IDLE_S

    def end_grab(self):
        """放開了：最後幾筆位置可能晚一點才到。"""
        if self._holding:
            self._holding = False
            self._grab_until = time.monotonic() + GRAB_TAIL_S

    def _mine(self):
        """視窗動了，是不是你拖的、拉的。位置的通知晚一輪才到（那時 `_placing` 已經放掉），系統在螢幕接上、拔掉時也會搬視窗；
        只看「拖得動」會把那些記成你拖的：沒拖過也寫進設定，之後換錨點沒有作用。"""
        now = time.monotonic()
        if self._grab_until is None or now > self._grab_until:
            return False
        if self._holding:
            self._grab_until = now + GRAB_IDLE_S
            return True
        return not self._as_asked()

    def _as_asked(self):
        """就在程式剛才擺的地方（縮放的捨入會差 1 px）。"""
        a, g = self._asked, self.view.geometry()
        return a is not None and all(abs(p - q) <= 1 for p, q in zip(a.getRect(), g.getRect(), strict=True))

    def _moved(self, *_args):
        if self.mode == "window":
            # 視窗樣式：你拖過、拉過的位置與大小（依螢幕），交給呼叫端存
            if getattr(self, "_placing", False) or not self.view.isVisible():
                return
            screen = self.screen_under_window()
            geo = screen.availableGeometry()
            g = self.view.geometry()
            sid = screen_id(screen)
            if screen is not self.target_screen():
                # 你拖過去的，或螢幕拔掉時系統搬的：先留著原本的，之後真的是螢幕變了就放回去（`display_changed`）
                self._hop = (time.monotonic(), sid, self.window_places.get(sid), self.screen)
                self.screen = screen
                self.screen_changed.emit(sid)
            place = [g.x() - geo.x(), g.y() - geo.y(), g.width(), g.height()]
            self.window_places[sid] = place
            self.window_geometry_changed.emit(sid, *place)
            return
        # 互動模式中被拖移：記住位置（下一次 place 照它），也交給呼叫端存起來（依螢幕）。
        # 拖到另一個螢幕時，那個螢幕就是之後要顯示的螢幕，位置照它換算；照設定的螢幕（沒設是主螢幕）換算的話，
        # 換歌時重排位置會被夾回主螢幕
        if self.grabbable and not getattr(self, "_placing", False) and self._mine():
            self.moved_to = self.view.position()
            screen = self.screen_under_window()
            if screen is not self.target_screen():
                self.screen = screen
                self.screen_changed.emit(screen_id(screen))
            geo = screen.availableGeometry()
            # 拉了左右兩側的把手（寬度和上次排的不一樣；單純拖移寬度不變）：記住這個螢幕的寬度（高度照舊跟著內容，不記）
            if self.view.width() != self._placed_w:
                self._placed_w = self.view.width()
                self._set_width(screen, self.view.width())
            self.position_changed.emit(screen_id(screen), self.moved_to.x() - geo.x(), self.moved_to.y() - geo.y())

    def screen_under_window(self):
        """視窗中心所在的螢幕（不在任何螢幕上時用視窗自己記的螢幕）。"""
        g = self.view.geometry()
        return QGuiApplication.screenAt(g.center()) or self.view.screen() or self.target_screen()

    def _context(self):
        self.keep_alive()
        from PySide6.QtGui import QCursor

        self.context_menu.emit(QCursor.pos())

    def _key_context(self):
        """Menu 鍵、Shift+F10：選單出在視窗裡（左上角往內一點），不跟著滑鼠游標。Menu 鍵同時會有按鍵與選單事件，
        300 ms 內只叫一次。"""
        import time

        now = time.monotonic()
        if now - getattr(self, "_key_menu_at", -1.0) < 0.3:
            return
        self._key_menu_at = now
        self.keep_alive()
        v = self.view
        self.context_menu.emit(v.mapToGlobal(QPoint(min(24, v.width() // 2), min(24, v.height() // 2))))

    def _closed_by_hand(self):
        if not self._ending:
            self.closed_by_user.emit()

    def close(self):
        self._ending = True
        self._idle.stop()
        self.view.close()
