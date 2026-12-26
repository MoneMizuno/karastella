"""即時預覽（studio-ui §1.3、§1.8、§3.2 S18；overlay-design §2、§7）。

- 共用渲染模組（`karastella_qt.render`）照核心的顯示視圖（`Session.display_scene`）畫；掃光在繪製執行緒上跑。
- 只在需要時重算顯示視圖：播放頭走出這份視圖的適用範圍、跳轉、播放或暫停、改速度、編輯之後、換文件或音檔。
- **打點中跟著打點跳**：打點中不照時間掃光，每蓋一下就把位置設到蓋下去的值；播放進到下一行而你
  沒按鍵時，照行的開始換行（不掃）。
- 預覽不套用全域時間偏移與本首微調；同時歌詞照「顯示同時歌詞軌」（overlay-design §7）。
- 預覽是不接受焦點的原生視窗：點過之後打點鍵仍送到歌詞表或時間軸。
- 「檢視 ▸ 即時預覽 ▸」（studio-ui 檢視選單）：預覽樣式（透明 KTV／視窗樣式）、顯示翻譯、字級（放大、縮小、重設）存在
  預覽自己的鍵 `[preview]`（不寫 `[overlay]`；PV-67）；「預覽設定…」經本機通道開桌面歌詞設定（兩邊共用同一份外觀）。
- 人體工學（studio-ergonomics §2）：
  - 位置（`[preview] position`）：右側（預設）／上方（橫跨歌詞表與右欄）／收起。選了就把預覽搬過去，其他面板不動；
    內建工作區排好之後照它放；自訂工作區照存下來的樣子。
  - 外觀（`[preview] look`）：跟隨桌面歌詞（預設）／獨立設定（`[preview.custom]`，和 `[overlay]` 同一套鍵；「從桌面歌詞複製」
    把桌面歌詞目前的整組抄進來當起點，之後兩邊各改各的）／精簡條（只有目前這一行與下一行，不顯示翻譯、羅馬字）。
  - 大小（`[preview] size`）：符合預覽框（預設：照框的寬高算字級，同一首、同一個框大小裡只縮不放，免得換頁時忽大忽小）／
    固定比例（`[preview] font_scale`，50～200）／和桌面歌詞同大（照 `[overlay] font_scale`，放不下就切掉；逐像素對照用）。
  - 預覽上 Ctrl＋滾輪：調比例（自動切成固定比例）；「字級 ▸ 重設」回到符合預覽框。預覽本身照舊不拿焦點。
  - 「編輯獨立外觀…」（studio-ergonomics §5.1）：在「外觀 ▸」與預覽的右鍵選單；外觀不是獨立設定時
    先切過去（第一次自動從桌面歌詞抄一份），再開編輯畫面（`preview_look.py`）。編輯中改的值先放在 `live_custom`（只在記憶體）。
"""

import json

from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QCursor, QPalette
from PySide6.QtWidgets import QDockWidget, QLabel, QMenu, QVBoxLayout, QWidget

from karastella_studio.tapping import LIVE

STYLES = ("ktv", "window")
FONT_BASE = 48
SCALE_MIN, SCALE_MAX, SCALE_STEP, SCALE_DEFAULT = 50, 200, 10, 100
POSITIONS = ("right", "top", "hidden")
LOOKS = ("follow", "custom", "compact")
SIZES = ("fit", "fixed", "overlay")
# 符合預覽框：留一點邊、比例的下上限（%）、差多少以上才重算（免得來回抖）
FIT_MARGIN, FIT_MIN, FIT_MAX, FIT_DEADBAND = 0.96, 15.0, 400.0, 0.02
# 換頁時要大到多少倍才放大（小於這個只縮不放，免得換頁時忽大忽小）
FIT_GROW = 1.15
# 從桌面歌詞複製時不抄的鍵（位置、行為、播放器那些和預覽的外觀無關）
NOT_LOOK = (
    "mode", "topmost", "position", "anchor", "margin", "screen", "source", "when_no_lyrics", "when_player_stopped",
    "when_player_closed", "player_offsets", "offset_ms", "hotkeys", "tray_left_click", "tray_double_click", "android_passthrough",
    "android_fps", "android_lyrics_tree", "android_all_files", "width", "click_through",
)


class PreviewPanel(QWidget):
    """預覽面板的外框（studio-ui §3.2 S18）：Tab 移得到（預覽本身是不接受焦點的原生視窗），有焦點時畫系統的焦點框；
    Menu 鍵、Shift+F10 叫出和右鍵同一份選單；播放鍵在這裡也有效（transport 的指令面）。"""

    def __init__(self, on_menu):
        super().__init__()
        self._on_menu = on_menu
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.setContextMenuPolicy(Qt.ContextMenuPolicy.DefaultContextMenu)

    def contextMenuEvent(self, e):
        # 鍵盤（Menu 鍵）或滑鼠在外框上：同一份選單；鍵盤叫出的放在面板中間
        from PySide6.QtGui import QContextMenuEvent

        e.accept()
        keyboard = e.reason() == QContextMenuEvent.Reason.Keyboard
        self._on_menu(self.mapToGlobal(self.rect().center()) if keyboard else e.globalPos())

    def keyPressEvent(self, e):
        if e.key() == Qt.Key.Key_F10 and e.modifiers() == Qt.KeyboardModifier.ShiftModifier:
            e.accept()
            self._on_menu(self.mapToGlobal(self.rect().center()))
            return
        super().keyPressEvent(e)

    def _mark(self, on):
        # 停靠面板的標題列也標示（預覽是原生視窗，焦點框只畫得到外圍一圈；studio-ui §1.8）
        dock = self.parentWidget()
        if isinstance(dock, QDockWidget):
            dock.setWindowTitle(translate("Preview", "即時預覽（使用中）") if on else translate("Preview", "即時預覽"))
        self.update()

    def focusInEvent(self, e):
        self._mark(True)
        super().focusInEvent(e)

    def focusOutEvent(self, e):
        self._mark(False)
        super().focusOutEvent(e)

    def paintEvent(self, e):
        super().paintEvent(e)
        if self.hasFocus():
            from PySide6.QtWidgets import QStyle, QStyleOptionFocusRect, QStylePainter

            p = QStylePainter(self)
            opt = QStyleOptionFocusRect()
            opt.initFrom(self)
            opt.rect = self.rect().adjusted(0, 0, -1, -1)
            p.drawPrimitive(QStyle.PrimitiveElement.PE_FrameFocusRect, opt)


class Preview(QObject):
    # 對話框怎麼顯示（測試換掉這一個）
    run_look = staticmethod(lambda d: d.exec())
    def __init__(self, win, document, registry, editing, transport, tapping, settings=None):
        super().__init__(win)
        self.settings = settings
        # 編輯獨立外觀時畫面上改了、還沒存的那一份 `[preview.custom]`（None＝照設定檔）
        self.live_custom = None
        stored = self._stored()
        self.style = stored.get("style") if stored.get("style") in STYLES else "ktv"
        self.position = stored.get("position") if stored.get("position") in POSITIONS else "right"
        self.look = stored.get("look") if stored.get("look") in LOOKS else "follow"
        self.size_mode = stored.get("size") if stored.get("size") in SIZES else "fit"
        # 符合預覽框：下一次算的時候可以放大（框變了、換文件、換外觀）；排好版的重算排著了沒
        self._fit_free = True
        self._fit_pending = False
        self._wheel_acc = 0
        # 工作區正在排版（程式搬動停靠面板，不是你拖的）
        self.arranging = False
        self.show_translation = stored.get("translation") is not False
        scale = stored.get("font_scale")
        self.scale = scale if isinstance(scale, int) and not isinstance(scale, bool) and SCALE_MIN <= scale <= SCALE_MAX else SCALE_DEFAULT
        self.win = win
        self.doc = document
        self.reg = registry
        self.transport = transport
        self.tapping = tapping
        self.host = None
        self.failed = None
        self._range = None
        self._last = None
        self.panel = PreviewPanel(lambda pos: self.context_menu(pos))
        self.panel.setObjectName("preview.panel")
        col = QVBoxLayout(self.panel)
        # 留一圈畫焦點框（預覽本身是原生視窗，蓋住的地方畫不到）
        col.setContentsMargins(2, 2, 2, 2)
        # 打點中的標示（暫定，PV-4）：打點中預覽不照時間掃、每打一下才前進一格，標出來免得看起來像壞掉
        self.tap_badge = QLabel(translate("Preview", "打點中：預覽隨打點移動，每打一次前進一格"))
        self.tap_badge.setObjectName("preview.tapBadge")
        self.tap_badge.setTextFormat(Qt.TextFormat.PlainText)
        self.tap_badge.setWordWrap(True)
        self.tap_badge.setForegroundRole(QPalette.ColorRole.PlaceholderText)
        self.tap_badge.hide()
        col.addWidget(self.tap_badge)
        try:
            from karastella_qt.render.host import RenderHost

            self.host = RenderHost()
            self.apply_fonts()
            col.addWidget(self.host.widget(self.panel))
            # 報讀軟體念的名稱：預覽是另一個原生視窗，念的是它自己的標題（畫面上看不到）
            self.host.view.setTitle(translate("Preview", "即時預覽"))
            self.host.root.contextMenuRequested.connect(self.context_menu)
            # 預覽是原生視窗：滾輪送到 QQuickView、不經過外框，在那裡接 Ctrl＋滾輪；框大小變了重算「符合預覽框」
            self.host.view.installEventFilter(self)
            self.host.view.widthChanged.connect(self._resized)
            self.host.view.heightChanged.connect(self._resized)
            # 停靠面板搬家時原生子視窗的大小訊號不一定跟得上：外框（容器）的 Resize 也接
            self.host.widget(self.panel).installEventFilter(self)
            self.host.root.implicitWidthChanged.connect(self._content_resized)
            self.host.root.implicitHeightChanged.connect(self._content_resized)
        except Exception as e:  # noqa: BLE001 — 載不起來時寫明原因，Studio 照常可以用（失敗就顯示失敗，gui-style §5）
            self.failed = str(e)
            label = QLabel(translate("Preview", "即時預覽無法啟動：{0}").format(self.failed))
            label.setTextFormat(Qt.TextFormat.PlainText)
            label.setWordWrap(True)
            col.addWidget(label)
        self.dock = QDockWidget(translate("Preview", "即時預覽"), win)
        self.dock.setObjectName("dock.preview")
        self.dock.setWidget(self.panel)
        win.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, self.dock)
        panel = registry.action("view.panel.preview")
        panel.setChecked(True)
        panel.toggled.connect(self.dock.setVisible)
        self.dock.toggleViewAction().toggled.connect(panel.setChecked)
        self.dock.toggleViewAction().toggled.connect(self._dock_toggled)
        self.dock.dockLocationChanged.connect(self._dock_moved)

        transport.positionChanged.connect(self.on_position)
        transport.playingChanged.connect(lambda _p: self.refresh())
        transport.jumped.connect(lambda _ms, _c: self.refresh())
        transport.audioChanged.connect(self._invalidate)
        # 指令面：焦點在預覽面板的外框時，播放鍵照樣有效（studio-ui §4.1）
        transport.add_surface(self.panel)
        editing.applied.connect(lambda _cs: self.refresh())
        document.sessionChanged.connect(self.refresh)
        tapping.stamped.connect(self.on_stamp)
        tapping.stateChanged.connect(lambda state: self.tap_badge.setVisible(state in ("standby", "live")))
        self._connect_menu()
        self._apply_look()
        self.refresh()
        from PySide6.QtWidgets import QApplication

        QApplication.instance().applicationStateChanged.connect(
            lambda st: self.check_skin() if st == Qt.ApplicationState.ApplicationActive else None
        )

    # ------------------------------------------------------------------ 檢視 ▸ 即時預覽 ▸

    def apply_fonts(self):
        """和桌面歌詞用同一張「文字系統 → 字型」表（`[overlay.script_font_map]`）與同一個樣式包
        （內建預設 ← 樣式包 ← 你的覆寫）；沒裝、缺字、樣式包壞掉的提示由桌面歌詞做。
        外觀選「獨立設定」時改讀 `[preview.custom]`（同一套鍵）。"""
        from karastella_qt import skinpack

        loaded = self.settings.load() if self.settings is not None else None
        custom = loaded.get("preview.custom") if loaded is not None and self.look == "custom" else None
        if self.look == "custom" and self.live_custom is not None:
            custom = self.live_custom
        custom = custom if isinstance(custom, dict) else None

        def mine(key):
            if custom is not None and key.startswith("overlay."):
                v = custom
                for part in key[len("overlay."):].split("."):
                    if not isinstance(v, dict) or part not in v:
                        return None
                    v = v[part]
                return v
            return loaded.get(key) if loaded is not None else None

        self._overlay_scale = mine("overlay.font_scale")

        if getattr(self, "skin_fonts", None) is None:
            self.skin_fonts = skinpack.SkinFonts()
        wd = getattr(self.win, "workdir", None)
        wd_path = getattr(wd, "path", None) if wd is not None and getattr(wd, "usable", True) else None
        sid = mine("overlay.skin") or skinpack.DEFAULT_ID
        skin = skinpack.load(sid, wd_path, self.skin_fonts.installed())
        if skin.view is None:
            skin = skinpack.load(skinpack.DEFAULT_ID, None, self.skin_fonts.installed())
        self.skin = skin if skin.view is not None else None
        from PySide6.QtGui import QFontDatabase
        from PySide6.QtWidgets import QApplication

        ui = [QApplication.font().family(), QFontDatabase.systemFont(QFontDatabase.SystemFont.GeneralFont).family()]
        self.skin_fonts.apply(self.skin, ui)

        def conf(key):
            v = mine(key)
            return skinpack.layer(self.skin.overlay, key[len("overlay."):], v) if self.skin is not None else v

        from karastella_qt import fontlib
        from karastella_qt.render.fonts import build_table

        lib = getattr(self, "_lib", None)
        if lib is None:
            # 第一次取到的那一個就一直用（和桌面歌詞一樣：舊物件不會把管理庫換回它的設定）。
            # 字型管理庫掃完、改了停用或改用：照新的字型重畫（font-library §2、§3）
            lib = self._lib = fontlib.library(self.settings)
            lib.changed.connect(self._fonts_changed)
        self.fonts = build_table(conf, mine, self.skin.overlay if self.skin is not None else None, lib)
        self.host.set_fonts(self.fonts)
        # 角色樣式也和桌面歌詞同一份（像素比對的前提）
        self.host.set_role_styles(conf("overlay.fonts"))
        self.host.set_layout_style(conf("overlay.align"), conf("overlay.sweep_easing"))
        # 標成伴唱、強調的字：也跟著桌面歌詞（PV-570）
        from karastella_qt.render.style import unit_styles

        self.host.set_unit_styles(**unit_styles(conf))
        self._sweep = conf("overlay.sweep_colors")
        self._window_bg = conf("overlay.window_background")
        # 換句方式與顯示行數：跟著桌面歌詞的設定
        from karastella_qt.render.style import line_flow

        self._flow = line_flow(conf)
        # 前奏、間奏、尾奏的門檻與提示：也跟著桌面歌詞；這一首另外設的門檻在 `_timing` 疊上
        from karastella_qt.render import hints

        self._interlude = hints.options(mine)
        # 演唱者的標示：也跟著桌面歌詞（singer-display §4）
        from karastella_qt.render import singers

        self._singers = singers.options(conf)
        # 製作資訊名牌：也跟著桌面歌詞
        from karastella_qt.render import credits

        self._singers.update(credits.options(conf))
        self._credit_caption = credits.style(conf) == "caption"
        self._timing_cache = None

    def _fonts_changed(self):
        if self.host is not None:
            self.apply_fonts()
            self._apply_look()
            self.refresh()

    def check_skin(self):
        """桌面歌詞沒開時（沒有人通知）：換回 Studio 視窗時比一次目前套用的樣式包的修改時間。"""
        from karastella_qt import skinpack

        skin = getattr(self, "skin", None)
        if self.host is None or skin is None or skin.builtin:
            return
        if skinpack.folder_mtime(skin.folder) != skin.mtime:
            self.apply_fonts()
            self._apply_look()
            self.refresh()

    def _stored(self):
        loaded = self.settings.load() if self.settings is not None else None
        v = loaded.get("preview") if loaded is not None else None
        return v if isinstance(v, dict) else {}

    def _save(self, key, value):
        if self.settings is not None:
            saved = self.settings.save({f"preview.{key}": value})
            if not saved.ok:
                self.win.statusBar().showMessage(translate("Preview", "預覽的設定未能儲存（{0}）。").format(saved.code), 5000)

    def _connect_menu(self):
        reg = self.reg
        for style in STYLES:
            a = reg.action(f"view.preview.style.{style}")
            a.setChecked(style == self.style)
            a.triggered.connect(lambda _c=False, v=style: self.set_style(v))
        tr = reg.action("view.preview.translation")
        tr.setChecked(self.show_translation)
        tr.toggled.connect(self.set_translation)
        reg.action("view.preview.fontSize.in").triggered.connect(lambda: self._step(1))
        reg.action("view.preview.fontSize.out").triggered.connect(lambda: self._step(-1))
        # 重設＝回到預設的「符合預覽框」
        reg.action("view.preview.fontSize.reset").triggered.connect(lambda: self.set_size_mode("fit"))
        reg.action("view.preview.settings").triggered.connect(self.open_settings)
        for p in POSITIONS:
            a = reg.action(f"view.preview.position.{p}")
            a.setChecked(p == self.position)
            a.triggered.connect(lambda _c=False, v=p: self.set_position(v))
        for v in LOOKS:
            a = reg.action(f"view.preview.look.{v}")
            a.setChecked(v == self.look)
            a.triggered.connect(lambda _c=False, x=v: self.set_look(x))
        reg.action("view.preview.look.copy").triggered.connect(lambda: self.copy_from_lyrics())
        reg.action("view.preview.look.edit").triggered.connect(self.edit_look)
        for m in SIZES:
            a = reg.action(f"view.preview.size.{m}")
            a.setChecked(m == self.size_mode)
            a.triggered.connect(lambda _c=False, x=m: self.set_size_mode(x))

    def _step(self, steps):
        base = self.scale if self.size_mode == "fixed" else self.current_percent()
        self.set_scale(round(base / SCALE_STEP) * SCALE_STEP + steps * SCALE_STEP)

    def _apply_look(self):
        if self.host is None:
            return
        self.host.set_credit_style(getattr(self, "_credit_caption", False))
        from PySide6.QtGui import QColor

        if self.style == "window":
            # 視窗樣式：背景照樣式包的 window_background（沒寫＝系統的視窗色），文字跟著系統
            pal = self.win.palette()
            bg = QColor(getattr(self, "_window_bg", None) or "")
            if not bg.isValid():
                bg = pal.color(QPalette.ColorRole.Window)
            self.host.set_style(bg, pal.color(QPalette.ColorRole.WindowText), pal.color(QPalette.ColorRole.Highlight))
        else:
            # 內建預設樣式（和桌面歌詞同一份；PV-67），掃光配色照你在桌面歌詞設定改的
            from karastella_qt.render.style import KTV, sweep_colors

            unsung, sung = sweep_colors(getattr(self, "_sweep", None))
            self.host.set_style(QColor(*KTV["background"]), QColor(unsung), QColor(sung))
        self._apply_size()

    def set_style(self, style):
        if style not in STYLES:
            return
        self.style = style
        for v in STYLES:
            self.reg.action(f"view.preview.style.{v}").setChecked(v == style)
        self._apply_look()
        self._save("style", style)

    def set_translation(self, on):
        self.show_translation = bool(on)
        self._save("translation", self.show_translation)
        self.refresh()

    def set_scale(self, percent):
        """固定比例（50～200）：從「符合預覽框」或「和桌面歌詞同大」改過來時，從目前實際的比例起算。"""
        percent = max(SCALE_MIN, min(SCALE_MAX, int(percent)))
        if percent == self.scale and self.size_mode == "fixed":
            return
        self.scale = percent
        self._save("font_scale", percent)
        if self.size_mode != "fixed":
            self.set_size_mode("fixed")
        else:
            self._apply_size()
        from karastella_studio.statusbar import show_link

        text = translate("Preview", "預覽字級 {0}%（「即時預覽 ▸ 字級 ▸ 重設」回到符合預覽框）").format(percent)
        show_link(self.win, text, translate("Options", "符合預覽框"), lambda: self.set_size_mode("fit"), 6000)

    def current_percent(self):
        """預覽目前實際的比例（%）。"""
        return round(self.host._scale) if self.host is not None else self.scale

    # ------------------------------------------------------------------ 大小（studio-ergonomics §2）

    def set_size_mode(self, mode):
        if mode not in SIZES:
            return
        self.size_mode = mode
        for m in SIZES:
            self.reg.action(f"view.preview.size.{m}").setChecked(m == mode)
        self._save("size", mode)
        self._fit_free = True
        self._apply_size()

    def _apply_size(self):
        if self.host is None:
            return
        if self.size_mode == "fixed":
            self.host.set_font_size(FONT_BASE * self.scale / 100)
        elif self.size_mode == "overlay":
            v = getattr(self, "_overlay_scale", None)
            self.host.set_scale(v if isinstance(v, (int, float)) and not isinstance(v, bool) and 10 <= v <= 400 else 100)
        else:
            self._fit()
        self.reg.action("view.preview.fontSize.in").setEnabled(self.size_mode != "fixed" or self.scale < SCALE_MAX)
        self.reg.action("view.preview.fontSize.out").setEnabled(self.size_mode != "fixed" or self.scale > SCALE_MIN)

    def _fit(self):
        """符合預覽框：照框的寬高與目前這一頁排好的內容算比例。

        Qt Quick 的版面在下一次排版（polish）才照新的字級、寬度重排：量之前先要它排好（`RenderHost.full_size`），內容的
        大小變了（`implicitWidthChanged`／`implicitHeightChanged`）再算一次。換頁時不忽大忽小：縮小隨時照做，
        放大要差到 FIT_GROW 以上才放（框變大、換一首時就會放大）。"""
        h = self.host
        if h is None or self.size_mode != "fit":
            return
        w_avail, h_avail = h.view.width(), h.view.height()
        # 只量前面那一頁（contentHeight 取前後兩頁的大者，是給桌面歌詞的視窗換頁時不先裁掉用的；PV-95）。
        # 照整行排開的大小算：比框寬的列在畫面上是裁掉的，照畫面上的寬只會一次縮一點、慢慢變小
        cw, front = h.full_size()
        ch = front + float(h.root.property("fontSize") or 0) * 0.6 + float(h.root.property("bottomBleed") or 0) if front > 0 else 0.0
        if w_avail <= 1 or h_avail <= 1 or cw <= 0 or ch <= 0:
            return
        cur = float(h._scale)
        want = max(FIT_MIN, min(FIT_MAX, cur * min(w_avail / cw, h_avail / ch) * FIT_MARGIN))
        if want < cur * (1 - FIT_DEADBAND) or want > cur * FIT_GROW or self._fit_free:
            self._fit_free = False
            if abs(want - cur) / max(1.0, cur) > FIT_DEADBAND:
                h.set_scale(want)

    def _resized(self, *_a):
        if self.size_mode == "fit":
            # 框大小變了：這一次放大不受「差夠多才放」的限制；排完版（內容大小變了）會再算
            self._fit_free = True
            from PySide6.QtCore import QTimer

            QTimer.singleShot(0, self, self._fit)

    def _content_resized(self):
        # 內容排好了（字級或文字換了之後的下一次排版）：照排好的大小再算一次
        if self.size_mode == "fit" and not self._fit_pending:
            from PySide6.QtCore import QTimer

            self._fit_pending = True
            QTimer.singleShot(0, self, self._content_fit)

    def _content_fit(self):
        self._fit_pending = False
        self._fit()

    def eventFilter(self, obj, e):
        from PySide6.QtCore import QEvent

        if self.host is not None and e.type() == QEvent.Type.Resize and obj is self.host.widget():
            self._resized()
            return False
        from karastella_studio.lyrics_table import pinch_units

        d = pinch_units(e)
        if d is None and e.type() == QEvent.Type.Wheel and e.modifiers() & Qt.KeyboardModifier.ControlModifier:
            d = e.angleDelta().y() or e.angleDelta().x() or e.pixelDelta().y()
        if self.host is not None and obj is self.host.view and d is not None:
            self._wheel_acc += d
            steps = int(self._wheel_acc / 120)
            if steps:
                self._wheel_acc -= steps * 120
                base = self.scale if self.size_mode == "fixed" else self.current_percent()
                self.set_scale(round(base / SCALE_STEP) * SCALE_STEP + steps * SCALE_STEP)
            return True
        return False

    # ------------------------------------------------------------------ 位置與外觀（studio-ergonomics §2）

    def set_position(self, pos):
        if pos not in POSITIONS:
            return
        self.position = pos
        self._sync_position_actions()
        self._save("position", pos)
        self.apply_position(moved=True)

    def _sync_position_actions(self):
        for p in POSITIONS:
            self.reg.action(f"view.preview.position.{p}").setChecked(p == self.position)

    def apply_position(self, moved=False):
        """把預覽放到設定的位置（內建工作區排好之後也呼叫）；其他面板不動。"""
        win, d = self.win, self.dock
        if self.position == "hidden":
            d.hide()
            return
        area = Qt.DockWidgetArea.TopDockWidgetArea if self.position == "top" else Qt.DockWidgetArea.RightDockWidgetArea
        if moved or win.dockWidgetArea(d) != area:
            d.setFloating(False)
            win.addDockWidget(area, d)
        d.show()
        if self.position == "top":
            h = win.height() or 600
            # 完整預覽約四分之一高、精簡條約七分之一
            win.resizeDocks([d], [int(h * (0.14 if self.look == "compact" else 0.26))], Qt.Orientation.Vertical)

    def _dock_toggled(self, visible):
        # 收起之後又從「面板」打開：位置改回它現在停的地方
        if visible and self.position == "hidden":
            self.position = "top" if self.win.dockWidgetArea(self.dock) == Qt.DockWidgetArea.TopDockWidgetArea else "right"
            self._sync_position_actions()
            self._save("position", self.position)

    def _dock_moved(self, area):
        # 你把預覽拖到上方或右側：跟著記（拖到別的地方不改設定；工作區排版時不算）
        if self.arranging:
            return
        pos = {Qt.DockWidgetArea.TopDockWidgetArea: "top", Qt.DockWidgetArea.RightDockWidgetArea: "right"}.get(area)
        if pos is not None and pos != self.position and self.position != "hidden":
            self.position = pos
            self._sync_position_actions()
            self._save("position", pos)

    def set_look(self, look):
        if look not in LOOKS:
            return
        if look == "custom" and not isinstance(self._stored().get("custom"), dict):
            # 第一次選獨立設定：先把桌面歌詞目前的外觀抄過來當起點
            self.copy_from_lyrics(quiet=True)
        self.look = look
        for v in LOOKS:
            self.reg.action(f"view.preview.look.{v}").setChecked(v == look)
        self._save("look", look)
        if self.host is not None:
            self.apply_fonts()
            self._apply_look()
            self._fit_free = True
            self.refresh()
        if self.position == "top":
            self.apply_position()

    def copy_from_lyrics(self, quiet=False):
        """把桌面歌詞目前的外觀（`[overlay]` 裡和外觀有關的鍵）整組抄進 `[preview.custom]`。"""
        loaded = self.settings.load() if self.settings is not None else None
        overlay = loaded.get("overlay") if loaded is not None else None
        overlay = overlay if isinstance(overlay, dict) else {}
        # 手機專用的（`android_…`）也不是外觀（settings §8.14）
        look = {k: v for k, v in overlay.items() if k not in NOT_LOOK and not k.startswith("android_")}
        self._save("custom", look)
        if not quiet:
            self.win.statusBar().showMessage(translate("Preview", "已將桌面歌詞目前的外觀複製到預覽的獨立設定。"), 4000)
            if self.look == "custom" and self.host is not None:
                self.apply_fonts()
                self._apply_look()
                self.refresh()

    def edit_look(self):
        """編輯獨立外觀（PL-2）：外觀不是獨立設定時先切過去；預覽收起來時先打開，改了才看得到。"""
        if self.look != "custom":
            self.set_look("custom")
        if not self.dock.isVisible():
            self.reg.action("view.panel.preview").setChecked(True)
        from karastella_studio.preview_look import LookDialog

        dlg = LookDialog(self)
        try:
            return self.run_look(dlg)
        finally:
            self.live_custom = None
            dlg.deleteLater()

    def reload(self):
        """選項改了預覽的設定之後。"""
        stored = self._stored()
        pos = stored.get("position") if stored.get("position") in POSITIONS else "right"
        look = stored.get("look") if stored.get("look") in LOOKS else "follow"
        size = stored.get("size") if stored.get("size") in SIZES else "fit"
        scale = stored.get("font_scale")
        if isinstance(scale, int) and not isinstance(scale, bool) and SCALE_MIN <= scale <= SCALE_MAX:
            self.scale = scale
        if look != self.look:
            self.set_look(look)
        if size != self.size_mode:
            self.set_size_mode(size)
        else:
            self._apply_size()
        if pos != self.position:
            self.set_position(pos)

    def open_settings(self):
        """預覽設定…：預覽和桌面歌詞共用同一份外觀設定，在桌面歌詞設定改（dialogs §5）；桌面歌詞沒在執行就先啟動。"""
        from karastella_studio.app import report_delivery
        from karastella_studio.messages import open_lyrics_settings

        report_delivery(self.win, open_lyrics_settings("fonts"))

    # ------------------------------------------------------------------ 更新

    def _invalidate(self):
        self._range = None
        self._fit_free = True

    def _following_taps(self):
        return self.tapping.state == LIVE

    def _timing(self):
        """`[timing]` 裡預覽用到的（最後一個字的上限、停留字元的渲染期安全呈現；全域疊上這份專案的覆寫）。
        預覽每次重算都要用（打點時每蓋一下一次），所以照（設定世代、這份文件、修訂號）快取，不每次讀設定檔。"""
        from karastella_studio.projsettings import effective

        session = self.doc.session
        song_gap = session.interlude_gap()
        key = (getattr(self.settings, "generation", None), id(session), session.revision, song_gap)
        cached = getattr(self, "_timing_cache", None)
        if cached is not None and cached[0] == key:
            return cached[1]
        get = effective(self.settings, session).get
        value = {
            "cap_ms": int(get("timing.last_word_cap_ms", 5000)),
            "safe_render": bool(get("timing.stall_untagged_safe_render", True)),
            "stall_offset_ms": int(get("timing.stall_autofill_offset_ms", 75)),
            "stall_sokuon": bool(get("timing.stall_include_sokuon", False)),
            **(getattr(self, "_flow", None) or {"flow": "scroll", "lines": 2}),
            **(getattr(self, "_interlude", None) or {}),
            **(getattr(self, "_singers", None) or {}),
        }
        if song_gap is not None:
            # 這一首另外設的門檻（歌詞 ▸ 標註 ▸ 間奏 ▸ 這首的間奏門檻）
            value["interlude_gap_ms"] = int(song_gap)
        self._timing_cache = (key, value)
        return value

    def refresh(self, at=None):
        """重算顯示視圖並對時。`at`：要顯示的時刻（預設播放頭）。"""
        if self.host is None:
            return
        t = self.transport
        ms = float(at if at is not None else t.position_ms())
        data = t.data
        timing = self._timing()
        if self.look == "compact":
            # 精簡條：目前這一行與下一行（捲動兩行）
            timing = {**timing, "flow": "scroll", "lines": 2}
        scene_json, lo, hi = self.doc.session.display_scene(round(ms), data.duration_ms if data is not None else None, **timing)
        scene = json.loads(scene_json)
        if not self.show_translation or self.look == "compact":
            # 不顯示翻譯：翻譯與羅馬字的列拿掉（只影響預覽，studio-ui 檢視選單）
            scene["rows"] = [r for r in scene.get("rows", []) if r.get("role") not in ("translation", "romanization")]
        if not scene.get("rows") and self.doc.session.row_count() == 0:
            # 沒有內容也明寫（studio-ui §1.7），不是一塊空的
            scene = {**scene, "state": "message", "message": translate("Preview", "（沒有歌詞）")}
        self._range = (lo, hi)
        playing = t.playing and not self._following_taps()
        if self._following_taps() and at is None and lo is not None and ms >= lo:
            # 打點中：換到新的一行時停在行的開始，不照時間掃（每蓋一下才前進）
            ms = max(float(lo), float(self._last) if self._last is not None and self._last >= lo else float(lo))
        self.host.show(scene, ms, playing, t.rate)
        self._fit()

    def on_position(self, ms):
        r = self._range
        if r is None:
            self.refresh()
            return
        lo, hi = r
        if (lo is not None and ms < lo) or (hi is not None and ms >= hi):
            self.refresh()

    def on_stamp(self, value):
        """打點中每蓋一下：位置設到蓋下去的值。"""
        self._last = value
        self.refresh(at=value)

    # ------------------------------------------------------------------ 右鍵（S18）

    def build_context_menu(self):
        """S18：即時預覽 ▸ ― 讀音顯示 ▸ ― 播放／暫停。"""
        menu = QMenu(self.win)
        menus = getattr(self.win, "menus", {})
        for mid in ("menu.view.preview", "menu.view.reading"):
            m = menus.get(mid)
            if m is not None:
                menu.addMenu(m)
        if menu.actions():
            menu.addSeparator()
        # 編輯獨立外觀（PL-2：右鍵選單也放一個，不用鑽進「外觀 ▸」）
        for cid in ("view.preview.look.edit", "play.toggle"):
            if cid in self.reg.ids():
                menu.addAction(self.reg.action(cid))
        return menu

    def context_menu(self, pos=None):
        menu = self.build_context_menu()
        if not menu.isEmpty():
            menu.exec(pos if pos is not None else QCursor.pos())
