"""檢視選單的顯示偏好（studio-ui §2.2「檢視」；gui-style §2；settings §8.1、§8.7）。

- 外觀 ▸ 跟隨系統／淺色／深色（`[general] appearance`）：用 Qt 的色彩配置（`QStyleHints.setColorScheme`），
  不自繪主題、不寫死顏色；選了就記在 `karastella.toml`（gui-style §2：不用 QSettings）。
- 文字大小 ▸ 放大／縮小／重設：歌詞表、文字面板、翻譯面板**各自一份**縮放（studio-ergonomics §3），
  作用在有焦點的那一區（沒有焦點在這三區時是歌詞表）。範圍 50～200、一次 10（PV-56 改）。三區上 Ctrl＋滾輪也縮放
  （一格 120＝10%，高解析度滾輪累積；歌詞表以游標下那一列為錨點）。縮放記在介面狀態（`state/ui.json` 的 `zoom`，
  每個工作區一份）；不進復原歷史、不改文件。舊的 `[general] text_scale` 只當還沒記過時的起始值。
- 狀態列右邊常駐有焦點那一區的比例（「表 100%」），不是 100% 時加粗，點一下回 100%（可在狀態列欄位收起）。
- 歌詞表的密度（`[editor] table_density`：精簡／標準／寬鬆，只改間距）與基準字型（`table_font`、`table_font_size`）在選項「編輯」頁。
- 時間格式 ▸ mm:ss.mmm／秒數（`[editor] time_format`）：傳輸控制列的時間顯示。
- 歌詞表欄位 ▸ 行頭時間／演唱者：歌詞表的欄要不要顯示；記在介面狀態（`state/ui.json` 的 `sheet_columns`，PV-56）。
- 全螢幕（F11；macOS ⌃⌘F）。
- 沒有設定模組時（測試）照預設、不記。
"""

from karastella_qt import appearance
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt
from PySide6.QtGui import QActionGroup
from PySide6.QtWidgets import QApplication, QLabel

from karastella_studio.lyrics_table import COL_HEAD, COL_SINGER, pinch_units

# 縮放的範圍與一格（PV-56；studio-ergonomics §3 定稿 50～200）
SCALE_MIN, SCALE_MAX, SCALE_STEP = 50, 200, 10
# 各自一份縮放的三區；工作區還沒定時用「打點」（workspaces.DEFAULT）
AREAS = ("table", "text", "translation")
DEFAULT_WORKSPACE = "tap"
DENSITY_NAMES = ("compact", "standard", "loose")
APPEARANCES = ("system", "light", "dark")
FORMATS = {"mmss": "view.timeFormat.mmss", "seconds": "view.timeFormat.seconds"}


class ViewPrefs(QObject):
    def __init__(self, win, document, registry, transport, settings=None, text_widgets=()):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.transport = transport
        self.settings = settings
        # 跟著文字大小變的元件（歌詞表另外處理：列高要重算）：文字面板、翻譯面板
        self.text_widgets = list(text_widgets)
        self.areas = {"table": document.table}
        for name, w in zip(("text", "translation"), self.text_widgets):
            self.areas[name] = w
        self._base = {}
        self._wheel_acc = {}
        loaded = settings.load() if settings is not None else None
        get = (lambda k: loaded.get(k)) if loaded is not None else (lambda k: None)

        # 外觀
        self.appearance = get("general.appearance") if get("general.appearance") in APPEARANCES else "system"
        group = QActionGroup(self)
        group.setExclusive(True)
        for value in APPEARANCES:
            a = registry.action(f"view.appearance.{value}")
            group.addAction(a)
            a.setChecked(value == self.appearance)
            a.triggered.connect(lambda _c=False, v=value: self.set_appearance(v))
        self._apply_appearance()

        # 文字大小（三區各自一份，照工作區記；舊的 text_scale 只當起始值）
        legacy = get("general.text_scale")
        self.legacy_scale = legacy if isinstance(legacy, int) and not isinstance(legacy, bool) and SCALE_MIN <= legacy <= SCALE_MAX else 100
        self.workspace = DEFAULT_WORKSPACE
        self.scales = self._stored_scales(self.workspace)
        registry.action("view.textSize.in").triggered.connect(lambda: self.step(self.focus_area(), 1))
        registry.action("view.textSize.out").triggered.connect(lambda: self.step(self.focus_area(), -1))
        registry.action("view.textSize.reset").triggered.connect(lambda: self.set_scale(100, self.focus_area()))
        # 歌詞表的基準字型與密度（選項「編輯」頁）
        self.apply_table_prefs(loaded)
        self._apply_scale()
        # 三區上的 Ctrl＋滾輪
        document.table.zoomSteps.connect(self._table_wheel)
        for name in ("text", "translation"):
            w = self.areas.get(name)
            if w is not None:
                target = w.viewport() if hasattr(w, "viewport") else w
                target.installEventFilter(self)
        # 狀態列的比例欄（有焦點那一區；點一下回 100%）
        self.zoom_label = QLabel()
        self.zoom_label.setObjectName("status.zoom")
        self.zoom_label.setTextFormat(Qt.TextFormat.PlainText)
        self.zoom_label.setCursor(Qt.CursorShape.PointingHandCursor)
        self.zoom_label.setToolTip(translate("ViewPrefs", "目前區域的縮放比例。按一下可恢復為 100%（可用 Ctrl＋滾輪、Ctrl+=／Ctrl+- 調整）。"))
        self.zoom_label.installEventFilter(self)
        win.statusBar().addPermanentWidget(self.zoom_label)
        self._shown_area = "table"
        QApplication.instance().focusChanged.connect(self._focus_changed)
        self._update_label()

        # 時間格式
        fmt = get("editor.time_format")
        self.time_format = fmt if fmt in FORMATS else "mmss"
        tg = QActionGroup(self)
        tg.setExclusive(True)
        for value, cid in FORMATS.items():
            a = registry.action(cid)
            tg.addAction(a)
            a.setChecked(value == self.time_format)
            a.triggered.connect(lambda _c=False, v=value: self.set_time_format(v))
        transport.set_time_format(self.time_format)

        # 歌詞表欄位
        cols = self._ui_state().get("sheet_columns")
        cols = cols if isinstance(cols, dict) else {}
        self.columns = {"lineTime": cols.get("lineTime", True) is not False, "singer": cols.get("singer", True) is not False}
        for key in ("lineTime", "singer"):
            a = registry.action(f"view.sheetColumns.{key}")
            a.setChecked(self.columns[key])
            a.toggled.connect(lambda on, k=key: self.set_column(k, on))
        self._apply_columns()

        # 全螢幕
        registry.action("view.fullScreen").triggered.connect(self.toggle_full_screen)

    # ------------------------------------------------------------------ 外觀

    def set_appearance(self, value):
        if value not in APPEARANCES:
            return
        self.appearance = value
        for v in APPEARANCES:
            self.reg.action(f"view.appearance.{v}").setChecked(v == value)
        self._apply_appearance()
        self._save({"general.appearance": value})

    def _apply_appearance(self):
        appearance.apply(self.appearance)

    # ------------------------------------------------------------------ 文字大小（三區各自一份）

    @property
    def scale(self):
        """歌詞表的縮放（舊的介面：只有一份時就是它）。"""
        return self.scales["table"]

    def area_of(self, widget):
        """元件屬於哪一區（table／text／translation），都不是時 None。"""
        w = widget
        while w is not None:
            for name, root in self.areas.items():
                if w is root:
                    return name
            w = w.parentWidget()
        return None

    def focus_area(self):
        """有焦點的那一區；焦點不在三區時是歌詞表。"""
        return self.area_of(QApplication.focusWidget()) or "table"

    def step(self, area, steps):
        self.set_scale(self.scales[area] + steps * SCALE_STEP, area)

    def set_scale(self, percent, area="table"):
        percent = max(SCALE_MIN, min(SCALE_MAX, int(percent)))
        name = self.area_title(area)
        if percent == self.scales[area]:
            self._say(translate("ViewPrefs", "{0}已經是 {1}%。").format(name, percent))
            return
        self.scales[area] = percent
        anchor = self._table_anchor() if area == "table" else None
        self._apply_scale(area)
        if anchor is not None:
            self.doc.table.keep_row_at(*anchor)
        self._store_scales()
        self._shown_area = area
        self._update_label()
        self._say(translate("ViewPrefs", "{0} {1}%").format(name, percent))

    @staticmethod
    def area_title(area):
        return {
            "table": translate("ViewPrefs", "歌詞表"),
            "text": translate("ViewPrefs", "文字面板"),
            "translation": translate("ViewPrefs", "翻譯面板"),
        }[area]

    def _apply_scale(self, area=None):
        for name in [area] if area else AREAS:
            w = self.areas.get(name)
            if w is None:
                continue
            if name == "table":
                w.set_text_scale(self.scales[name])
                continue
            base = self._base.setdefault(id(w), w.font().pointSizeF())
            f = w.font()
            f.setPointSizeF(max(1.0, base * self.scales[name] / 100))
            w.setFont(f)

    def _stored_scales(self, workspace):
        zoom = self._ui_state().get("zoom")
        got = zoom.get(workspace) if isinstance(zoom, dict) else None
        got = got if isinstance(got, dict) else {}
        out = {}
        for name in AREAS:
            v = got.get(name)
            ok = isinstance(v, int) and not isinstance(v, bool) and SCALE_MIN <= v <= SCALE_MAX
            out[name] = v if ok else self.legacy_scale
        return out

    def _store_scales(self):
        if self.settings is None:
            return
        state = self._ui_state()
        zoom = state.get("zoom") if isinstance(state.get("zoom"), dict) else {}
        zoom[self.workspace] = dict(self.scales)
        state["zoom"] = zoom
        saved = self.settings.save_ui_state(state)
        if not saved.ok:
            self._say(translate("ViewPrefs", "設定未能儲存（{0}）。").format(saved.code))

    def use_workspace(self, key):
        """切換工作區時換成那個工作區記的縮放（workspaces.switch 呼叫）。"""
        self.workspace = key
        scales = self._stored_scales(key)
        if scales != self.scales:
            self.scales = scales
            self._apply_scale()
        self._update_label()

    def apply_table_prefs(self, loaded=None):
        """歌詞表的基準字型、字級與密度（選項「編輯」頁）。"""
        if loaded is None and self.settings is not None:
            loaded = self.settings.load()
        get = (lambda k: loaded.get(k)) if loaded is not None else (lambda k: None)
        family = get("editor.table_font")
        size = get("editor.table_font_size")
        size = size if isinstance(size, int) and not isinstance(size, bool) and 6 <= size <= 72 else None
        density = get("editor.table_density")
        table = self.doc.table
        table.set_density(density if density in DENSITY_NAMES else "standard")
        table.set_base_font(family if isinstance(family, str) else "", size)

    def _table_anchor(self):
        """縮放的中心：選到的那一列（studio-ergonomics §0 第 3 條「鍵盤縮放以選取為中心」）；看不到它時不管。"""
        t, s = self.doc.table, self.doc.session
        sel = s.selection if s is not None else None
        row = s.row_of(sel[0], sel[1]) if sel is not None else None
        if row is None:
            return None
        r = t.visualRect(t.model_.index(row, 0))
        if r.isEmpty() or not t.viewport().rect().intersects(r):
            return None
        return row, 0.5, r.center().y()

    def _table_wheel(self, steps, pos):
        """歌詞表上的 Ctrl＋滾輪：以游標下那一列為錨點。"""
        t = self.doc.table
        row = t.rowAt(pos.y())
        frac = 0.0
        if row >= 0:
            r = t.visualRect(t.model_.index(row, 0))
            frac = (pos.y() - r.top()) / max(1, r.height())
        self.step("table", steps)
        t.keep_row_at(row, frac, pos.y())

    def eventFilter(self, obj, e):
        if obj is self.zoom_label:
            if e.type() == QEvent.Type.MouseButtonRelease and e.button() == Qt.MouseButton.LeftButton:
                self.set_scale(100, self._shown_area)
                return True
            return False
        d = pinch_units(e)
        if d is None and e.type() == QEvent.Type.Wheel and e.modifiers() & Qt.KeyboardModifier.ControlModifier:
            d = e.angleDelta().y() or e.angleDelta().x() or e.pixelDelta().y()
        if d is not None:
            area = self.area_of(obj)
            if area is not None:
                acc = self._wheel_acc.get(area, 0) + d
                steps = int(acc / 120)
                self._wheel_acc[area] = acc - steps * 120
                if steps:
                    self.step(area, steps)
                e.accept()
                return True
        return False

    def _focus_changed(self, _old, new):
        area = self.area_of(new)
        if area is not None and area != self._shown_area:
            self._shown_area = area
            self._update_label()

    def _update_label(self):
        area = self._shown_area
        pct = self.scales[area]
        short = {
            "table": translate("ViewPrefs", "表 {0}%"),
            "text": translate("ViewPrefs", "文字 {0}%"),
            "translation": translate("ViewPrefs", "翻譯 {0}%"),
        }[area]
        self.zoom_label.setText(short.format(pct))
        f = self.zoom_label.font()
        f.setBold(pct != 100)
        self.zoom_label.setFont(f)

    # ------------------------------------------------------------------ 時間格式

    def set_time_format(self, value):
        if value not in FORMATS:
            return
        self.time_format = value
        for v, cid in FORMATS.items():
            self.reg.action(cid).setChecked(v == value)
        self.transport.set_time_format(value)
        self._save({"editor.time_format": value})

    # ------------------------------------------------------------------ 歌詞表欄位

    def set_column(self, key, on):
        self.columns[key] = bool(on)
        self._apply_columns()
        if self.settings is not None:
            state = self._ui_state()
            state["sheet_columns"] = dict(self.columns)
            saved = self.settings.save_ui_state(state)
            if not saved.ok:
                self._say(translate("ViewPrefs", "設定未能儲存（{0}）。").format(saved.code))

    def _ui_state(self):
        """介面狀態（看不懂時是空的；settings §9.2）。"""
        if self.settings is None:
            return {}
        state, _kept, _diags = self.settings.ui_state()
        return dict(state) if isinstance(state, dict) else {}

    def _apply_columns(self):
        t = self.doc.table
        t.setColumnHidden(COL_HEAD, not self.columns["lineTime"])
        t.setColumnHidden(COL_SINGER, not self.columns["singer"])

    # ------------------------------------------------------------------ 全螢幕

    def toggle_full_screen(self):
        if self.win.isFullScreen():
            self.win.showNormal()
        else:
            self.win.showFullScreen()

    # ------------------------------------------------------------------

    def _save(self, changes):
        if self.settings is None:
            return
        saved = self.settings.save(changes)
        if not saved.ok:
            self._say(translate("ViewPrefs", "設定未能儲存（{0}）。").format(saved.code))

    def _say(self, text):
        self.win.statusBar().showMessage(text, 4000)
