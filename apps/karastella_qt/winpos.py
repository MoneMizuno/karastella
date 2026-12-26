"""對話框與視窗的位置與大小（settings §9.2「依螢幕識別記」；dialogs §1、lyrics-ui §1）。

- `fit(win)`：把視窗整個放進它所在螢幕的可用範圍——比螢幕大就縮、跑出去就推回來。標題列一定在畫面裡，
  拖得動（桌面歌詞設定一開就「飛上去」，標題列在螢幕上緣外面，只能先 Win+← 才拖得動）。
- `restore(win, settings, key)`／`remember(win, settings, key)`：照螢幕的名稱記在介面狀態 `state/ui.json` 的
  `windows.<key>`；那個螢幕不在了（拔掉、換了）就不照記的位置，交給系統放，再 `fit`。
- 對話框跟著主視窗：上次關掉時和主視窗在同一個螢幕（`with_main`），主視窗現在換了螢幕，就開在主視窗中央——照舊的位置會開在
  另一個螢幕上，看不到、主視窗又被它擋著。使用者把對話框放在別的螢幕的，照放的。對話框開著時搬走的是主視窗、對話框沒有動，
  也算在一起（打開的那一刻主視窗在哪個螢幕：`_main_screen`）。
- `widen(win, areas)`：預設的寬跟著內容（各語言的字長不同），一打開就看得到每個欄位的右邊。
- 只經設定模組寫（`karastella_qt.settings`）；設定資料夾不能寫時照常運作，只是不記。
"""

from PySide6.QtCore import Qt
from PySide6.QtGui import QGuiApplication
from PySide6.QtWidgets import QStyle, QWidget

STATE_KEY = "windows"
# 跟著內容加寬最多到這裡：很長的資料夾路徑不把對話框撐滿整個螢幕
WIDEST = 1120


def _screen_of(win):
    """視窗所在的螢幕：照外框的中心找（還沒顯示、剛移到別的螢幕時 `win.screen` 可能還是舊的）。"""
    s = QGuiApplication.screenAt(win.frameGeometry().center())
    if s is None and hasattr(win, "screen"):
        s = win.screen()
    return s or QGuiApplication.primaryScreen()


def fit(win):
    """把視窗（含標題列與邊框）整個放進它所在螢幕的可用範圍（工作列以外）。"""
    screen = _screen_of(win)
    if screen is None:
        return
    avail = screen.availableGeometry()
    frame = win.frameGeometry()
    geo = win.geometry()
    # 還沒顯示時沒有邊框：標題列的高度照 Windows 預設估（只用來留空間，不影響位置的左上角）
    dw = max(0, frame.width() - geo.width())
    dh = max(0, frame.height() - geo.height())
    if dh == 0 and not win.isVisible():
        dh = 32
        dw = 16
    w = max(1, min(geo.width(), avail.width() - dw))
    h = max(1, min(geo.height(), avail.height() - dh))
    if (w, h) != (geo.width(), geo.height()):
        win.resize(w, h)
    x = min(max(frame.x(), avail.left()), avail.left() + avail.width() - (w + dw))
    y = min(max(frame.y(), avail.top()), avail.top() + avail.height() - (h + dh))
    if (x, y) != (frame.x(), frame.y()):
        # 移的是含標題列的外框：QWidget 用 move；桌面歌詞的 QQuickView（QWindow）沒有 move，用 setFramePosition
        # （桌面歌詞的視窗需要拉回螢幕時這裡出錯、什麼都沒做，視窗留在畫面外）
        from PySide6.QtCore import QPoint

        if hasattr(win, "setFramePosition"):
            win.setFramePosition(QPoint(x, y))
        else:
            win.move(x, y)


def widen(win, areas):
    """還沒顯示時把預設的寬加到每個捲動區的內容都不必左右捲。`areas`：[(捲動區, 它佔的那一格)]（疊在一起的分頁，
    沒顯示的那幾頁還沒有自己的寬，看外面那一格的）。只加寬、不縮；螢幕放不下時照舊由 `fit` 縮回來。"""
    layout = win.layout()
    if layout is None:
        return
    # 欄位要套上樣式才有真正的字寬（還沒顯示的不會自己套）；一列裡好幾個元件的，那一列記的寬也要重算
    for a, _box in areas:
        for w in (*a.widget().findChildren(QWidget), a.widget()):
            w.ensurePolished()
            if w.layout() is not None:
                w.layout().invalidate()
            w.updateGeometry()
    layout.activate()
    bar = win.style().pixelMetric(QStyle.PixelMetric.PM_ScrollBarExtent, None, win)
    short = max((a.widget().minimumSizeHint().width() + 2 * a.frameWidth() + bar - box.width() for a, box in areas), default=0)
    if short > 0 and win.width() < WIDEST:
        win.resize(min(win.width() + short, WIDEST), win.height())


def _state(settings):
    if settings is None:
        return {}
    try:
        state, _kept, _diags = settings.ui_state()
    except Exception:  # noqa: BLE001 — 介面狀態讀不到時照常運作（只是不記）
        return {}
    return dict(state) if isinstance(state, dict) else {}


def _screens():
    return {s.name(): s for s in QGuiApplication.screens()}


def _main_of(win):
    """對話框掛在哪個視窗上；主視窗、桌面歌詞的視窗自己沒有。"""
    p = win.parentWidget() if hasattr(win, "parentWidget") else None
    return p.window() if p is not None else None


def _screen_name(win):
    s = _screen_of(win)
    return s.name() if s is not None else ""


def restore(win, settings, key, again=False):
    """照記的位置與大小放；那個螢幕不在了就不照記的。之後一律 `fit`。回傳有沒有照記的放。
    `again`＝同一個視窗再打開一次：留在原本的地方，只有主視窗換了螢幕時才跟過去。"""
    entry = _state(settings).get(STATE_KEY, {})
    entry = entry.get(key) if isinstance(entry, dict) else None
    main = _main_of(win)
    if main is not None:
        win._main_screen = _screen_name(main)
    used = left = False
    if isinstance(entry, dict):
        name = entry.get("screen")
        vals = [entry.get(k) for k in ("x", "y", "w", "h")]
        if name in _screens() and all(isinstance(v, int) and not isinstance(v, bool) for v in vals):
            x, y, w, h = vals
            # 沒有記的舊紀錄：當作和主視窗在一起
            left = main is not None and entry.get("with_main") is not False and _screen_name(main) != name
            if w > 0 and h > 0 and not again:
                # 記的是內容的範圍（不含標題列）：外框的厚度要等視窗建好才知道，記外框的話每次重開會差一兩個像素
                win.setGeometry(x, y, w, h)
                used = True
    if left:
        to = main.frameGeometry().center() - win.rect().center()
        win.move(to)
        used = False
    if again and not left:
        return False
    fit(win)
    if used and entry.get("max") is True and hasattr(win, "setWindowState"):
        win.setWindowState(win.windowState() | Qt.WindowState.WindowMaximized)
    return used


def remember(win, settings, key):
    """記下目前內容的範圍（不含標題列與邊框）、所在螢幕的名稱。"""
    if settings is None:
        return None
    # 最大化時記還原之後的範圍，另外記「最大化」
    maximized = hasattr(win, "normalGeometry") and win.isMaximized()
    geo = win.normalGeometry() if maximized else win.geometry()
    screen = _screen_name(win)
    state = _state(settings)
    windows = state.get(STATE_KEY)
    windows = dict(windows) if isinstance(windows, dict) else {}
    old = windows.get(key)
    main = _main_of(win)
    # 只換自己的欄位：看不懂的（較新的版本寫的）留著
    entry = {k: v for k, v in old.items() if k not in ("max", "with_main")} if isinstance(old, dict) else {}
    windows[key] = {
        **entry,
        "screen": screen,
        "x": geo.x(),
        "y": geo.y(),
        "w": geo.width(),
        "h": geo.height(),
        **({"max": True} if maximized else {}),
        **({"with_main": screen in (_screen_name(main), getattr(win, "_main_screen", None))} if main is not None else {}),
    }
    state[STATE_KEY] = windows
    return settings.save_ui_state(state)
