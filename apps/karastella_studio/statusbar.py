"""狀態列右側的固定欄位（studio-ui §1.6；右鍵 S22）。

- 欄位：專案與未存變更、工作目錄、輸出格式、輸出裝置與校正、診斷計數、打點狀態。各欄位由各自的模組建立與更新，
  這裡只管顯示或收起（「檢視 ▸ 狀態列欄位 ▸」或狀態列的右鍵；記在介面狀態 `status_fields`，PV-67）與「點一下」：
  工作目錄→開啟資料夾、輸出格式→開匯出、輸出裝置→延遲校正、診斷計數→驗證面板（它自己是按鈕）。
- 狀態列的右鍵（S22）：狀態列欄位 ▸；在工作目錄欄上另有工作目錄 ▸，在輸出裝置欄上另有延遲校正…／輸出裝置 ▸，
  在診斷欄上另有驗證面板的開關。
"""

from karastella_qt.i18n import translate
from karastella_qt.texts import file_label
from PySide6.QtCore import QEvent, QObject, Qt
from PySide6.QtGui import QAction
from PySide6.QtWidgets import QLabel, QMenu, QToolButton

KEYS = ("project", "workdir", "format", "device", "diagnostics", "tapping", "zoom")


def field_title(key):
    return {
        "project": translate("StatusBar", "專案與未存變更"),
        "workdir": translate("StatusBar", "工作目錄"),
        "format": translate("StatusBar", "輸出格式"),
        "device": translate("StatusBar", "輸出裝置與校正"),
        "diagnostics": translate("StatusBar", "診斷計數"),
        "tapping": translate("StatusBar", "打點狀態"),
        "zoom": translate("StatusBar", "縮放比例"),
    }[key]


class StatusLink(QObject):
    """狀態列的訊息旁附一顆按鈕（例：「尚未校正…」旁的「延遲校正…」；§1.6）：訊息換掉或過了時間就收起來。"""

    def __init__(self, win):
        super().__init__(win)
        self.win = win
        self.text = None
        self.slot = None
        self.button = QToolButton()
        self.button.setObjectName("status.link")
        self.button.setAutoRaise(True)
        # 按了不搶焦點（打點中焦點要留在歌詞表）；用 Tab 走得到
        self.button.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.button.clicked.connect(self._clicked)
        self.button.hide()
        win.statusBar().insertPermanentWidget(0, self.button)
        win.statusBar().messageChanged.connect(self._changed)

    def show(self, text, label, slot, ms):
        self.text, self.slot = text, slot
        self.button.setText(label)
        self.win.statusBar().showMessage(text, ms)
        self.button.show()

    def _changed(self, text):
        if text != self.text:
            self.text = self.slot = None
            self.button.hide()

    def _clicked(self):
        slot = self.slot
        self.win.statusBar().clearMessage()
        if slot is not None:
            slot()


def show_link(win, text, label, slot, ms=6000):
    """在狀態列寫 `text`，旁邊附按鈕 `label`；按了做 `slot`。"""
    link = getattr(win, "status_link", None)
    if link is None:
        link = win.status_link = StatusLink(win)
    link.show(text, label, slot, ms)


class StatusFields(QObject):
    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        bar = win.statusBar()
        # 專案與未存變更：放在最前面
        self.project = QLabel()
        self.project.setObjectName("status.project")
        self.project.setTextFormat(Qt.TextFormat.PlainText)
        bar.insertPermanentWidget(0, self.project)
        win.document.sessionChanged.connect(self.update_project)
        win.editing.applied.connect(lambda _cs: self.update_project())
        win.document.saved.connect(self.update_project)
        self.update_project()
        state = self._ui_state().get("status_fields")
        self.shown = {k: bool(state.get(k, True)) if isinstance(state, dict) else True for k in KEYS}
        self.fields = {}
        self.register("project", self.project)
        self.register("format", win.document.format_label)
        self.register("device", win.transport.device_label)
        self.register("diagnostics", win.validation.counts)
        self.register("tapping", win.tapping.label)
        vp = getattr(win, "viewprefs", None)
        if vp is not None:
            self.register("zoom", vp.zoom_label)
        menu = getattr(win, "menus", {}).get("menu.view.statusFields")
        if menu is not None:
            menu.aboutToShow.connect(lambda: self.fill_menu(menu))
        bar.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        bar.customContextMenuRequested.connect(lambda pos: self.build_context_menu(bar.childAt(pos)).exec(bar.mapToGlobal(pos)))

    # ------------------------------------------------------------------ 欄位

    def register(self, key, widget):
        """登錄一個欄位（工作目錄欄由 `setup_workdir` 建立後登錄）。"""
        self.fields[key] = widget
        cid = {"workdir": "file.workdir.open", "format": "file.export", "device": "play.calibrate"}.get(key)
        if cid is not None and cid in self.reg.ids():
            widget.setCursor(Qt.CursorShape.PointingHandCursor)
            widget.installEventFilter(self)
            widget.setProperty("statusCommand", cid)
        widget.setVisible(self.shown.get(key, True))

    def update_project(self):
        s = self.win.document.session
        if s is None or s.path is None:
            self.project.setText(translate("StatusBar", "未命名") + (" ●" if s is not None and s.dirty else ""))
            return
        self.project.setText(file_label(s.path) + (" ●" if s.dirty else ""))

    def eventFilter(self, obj, e):
        if e.type() == QEvent.Type.MouseButtonRelease and e.button() == Qt.MouseButton.LeftButton:
            cid = obj.property("statusCommand")
            if cid:
                self.reg.action(cid).trigger()
                return True
        return False

    def _apply(self):
        for key, w in self.fields.items():
            if w is not None:
                w.setVisible(self.shown.get(key, True))

    def set_shown(self, key, on):
        self.shown[key] = bool(on)
        self._apply()
        if self.settings is not None:
            state = self._ui_state()
            state["status_fields"] = dict(self.shown)
            saved = self.settings.save_ui_state(state)
            if not saved.ok:
                self.win.statusBar().showMessage(translate("StatusBar", "設定未能儲存（{0}）。").format(saved.code), 5000)

    def _ui_state(self):
        if self.settings is None:
            return {}
        state, _kept, _diags = self.settings.ui_state()
        return dict(state) if isinstance(state, dict) else {}

    # ------------------------------------------------------------------ 選單

    def fill_menu(self, menu):
        """狀態列欄位 ▸：各欄一個勾選（動態的子選單，不設助記符；i18n-terms §2）。"""
        for a in list(menu.actions()):
            menu.removeAction(a)
            if a.parent() is menu:
                a.deleteLater()
        for key in KEYS:
            a = QAction(field_title(key), menu)
            a.setObjectName(f"view.statusFields.{key}")
            a.setCheckable(True)
            a.setChecked(self.shown.get(key, True))
            a.toggled.connect(lambda on, k=key: self.set_shown(k, on))
            menu.addAction(a)

    def _field_of(self, widget):
        while widget is not None:
            for key, w in self.fields.items():
                if w is widget:
                    return key
            widget = widget.parentWidget()
        return None

    def build_context_menu(self, widget=None):
        """S22。"""
        menu = QMenu(self.win)
        menus = getattr(self.win, "menus", {})
        fields = menus.get("menu.view.statusFields")
        if fields is not None:
            menu.addMenu(fields)
        key = self._field_of(widget)
        extra = []
        if key == "workdir" and menus.get("menu.file.workdir") is not None:
            extra.append(menus["menu.file.workdir"])
        elif key == "device":
            extra.append(self.reg.action("play.calibrate"))
            if menus.get("menu.play.device") is not None:
                extra.append(menus["menu.play.device"])
        elif key == "diagnostics":
            extra.append(self.reg.action("view.panel.validation"))
        if extra:
            menu.addSeparator()
            for x in extra:
                if isinstance(x, QMenu):
                    menu.addMenu(x)
                else:
                    menu.addAction(x)
        return menu
