"""檢視 ▸ 工作區（studio-ui §1.4；gui-style §4；design/dialogs §6「管理工作區」、§11 D10；settings §8.1、§9.2）。

- 內建三種：文字整備、打點（預設）、校對。照 studio-ui §1.4 的配置用程式排。
- 另存目前配置…：取名字，把 `QMainWindow.saveState` 以 Base64 存在介面狀態（`state/ui.json` 的 `workspaces`，附版本號）；
  自訂的工作區出現在選單的內建三種後面。
- 管理…：清單列內建（不能刪、不能改名）與自訂的；重新命名、刪除、設為啟動時的工作區（`[general] startup_workspace`）。
- 重設目前工作區：內建的照原本的配置重排；自訂的照存下來的樣子還原。
- 還原失敗（版本不符、資料壞了）：改用內建的「打點」並在狀態列寫明。浮動面板落在已經不存在的螢幕上時移回主螢幕。
- 啟動時用啟動時的工作區（預設「打點」）。
- 對話框怎麼顯示可以換掉（測試用 `Workspaces.run`、`Workspaces.ask_name`）。
"""

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QByteArray, QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QDockWidget,
    QHBoxLayout,
    QInputDialog,
    QLineEdit,
    QListWidget,
    QListWidgetItem,
    QMenu,
    QPushButton,
    QVBoxLayout,
)

# saveState 的版本：面板的組成改了就加一（舊的存檔還原失敗，改用內建的並告知）
LAYOUT_VERSION = 1
BUILTIN = ("text", "tap", "proof")
DEFAULT = "tap"
NAME_MAX = 64


def builtin_name(key):
    return {
        "text": translate("Workspaces", "文字整備"),
        "tap": translate("Workspaces", "打點"),
        "proof": translate("Workspaces", "校對"),
    }[key]


class ManageDialog(Dialog):
    """管理工作區：內建的不能刪、不能改名。改動直接交給 `owner`（Workspaces）做。"""

    def __init__(self, win, owner):
        super().__init__(win)
        self.owner = owner
        self.setObjectName("dialog.workspaces")
        self.setWindowTitle(translate("Workspaces", "管理工作區"))
        col = QVBoxLayout(self)
        self.list = hinted(QListWidget())
        self.list.setObjectName("workspaces.list")
        self.list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.list.customContextMenuRequested.connect(self._menu)
        self.list.currentItemChanged.connect(lambda *_: self._sync_buttons())
        col.addWidget(self.list, 1)
        row = QHBoxLayout()
        self.rename_button = QPushButton(translate("Workspaces", "重新命名…(&R)"))
        self.rename_button.setObjectName("workspaces.rename")
        self.rename_button.clicked.connect(self.rename_current)
        self.delete_button = QPushButton(translate("Workspaces", "刪除(&D)"))
        self.delete_button.setObjectName("workspaces.delete")
        self.delete_button.clicked.connect(self.delete_current)
        self.startup_button = QPushButton(translate("Workspaces", "設為啟動時的工作區(&S)"))
        self.startup_button.setObjectName("workspaces.startup")
        self.startup_button.clicked.connect(self.startup_current)
        close = QPushButton(translate("Workspaces", "關閉"))
        close.setObjectName("workspaces.close")
        close.clicked.connect(self.accept)
        for b in (self.rename_button, self.delete_button, self.startup_button):
            b.setAutoDefault(False)
            row.addWidget(b)
        row.addStretch(1)
        row.addWidget(close)
        col.addLayout(row)
        self.fill()
        self.resize(460, 340)

    def fill(self):
        cur = self.current_key()
        self.list.clear()
        startup = self.owner.startup()
        for key, text, custom in self.owner.entries():
            label = text
            if not custom:
                label = translate("Workspaces", "{0}（內建）").format(label)
            if key == startup:
                label = translate("Workspaces", "{0}　★ 啟動時").format(label)
            it = QListWidgetItem(label)
            it.setData(Qt.ItemDataRole.UserRole, (key, custom))
            self.list.addItem(it)
            if key == cur:
                self.list.setCurrentItem(it)
        if self.list.currentItem() is None and self.list.count():
            self.list.setCurrentRow(0)
        self._sync_buttons()

    def current_key(self):
        it = self.list.currentItem() if hasattr(self, "list") else None
        return it.data(Qt.ItemDataRole.UserRole)[0] if it is not None else None

    def _custom(self):
        it = self.list.currentItem()
        return it is not None and it.data(Qt.ItemDataRole.UserRole)[1]

    def _sync_buttons(self):
        custom = self._custom()
        self.rename_button.setEnabled(custom)
        self.delete_button.setEnabled(custom)
        self.startup_button.setEnabled(self.list.currentItem() is not None)

    def rename_current(self):
        key = self.current_key()
        if key is None or not self._custom():
            return
        name = self.owner.ask_name(self, translate("Workspaces", "重新命名工作區"), key)
        if name and self.owner.rename_entry(key, name):
            self.fill()
            self._select(name)

    def delete_current(self):
        key = self.current_key()
        if key is not None and self._custom() and self.owner.delete_entry(key):
            self.fill()

    def startup_current(self):
        key = self.current_key()
        if key is not None:
            self.owner.set_startup(key)
            self.fill()
            self._select(key)

    def _select(self, key):
        for i in range(self.list.count()):
            if self.list.item(i).data(Qt.ItemDataRole.UserRole)[0] == key:
                self.list.setCurrentRow(i)

    def build_context_menu(self):
        """D10：重新命名 ― 刪除 ― 設為啟動時的工作區。"""
        menu = QMenu(self)
        for name, text, slot, ok in (
            ("workspaces.menu.rename", translate("Workspaces", "重新命名…(&R)"), self.rename_current, self._custom()),
            ("workspaces.menu.delete", translate("Workspaces", "刪除(&D)"), self.delete_current, self._custom()),
            (None, None, None, None),
            ("workspaces.menu.startup", translate("Workspaces", "設為啟動時的工作區(&S)"), self.startup_current, self.list.currentItem() is not None),
        ):
            if name is None:
                menu.addSeparator()
                continue
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(bool(ok))
            a.triggered.connect(slot)
            menu.addAction(a)
        return menu

    def _menu(self, pos):
        self.build_context_menu().exec(self.list.viewport().mapToGlobal(pos))


class Workspaces(QObject):
    run = staticmethod(lambda d: d.exec())

    @staticmethod
    def ask_name(parent, title, current=""):
        name, ok = QInputDialog.getText(parent, title, translate("Workspaces", "名稱："), QLineEdit.EchoMode.Normal, current)
        return name.strip() if ok else None

    @staticmethod
    def confirm(*args):
        """問要不要取代（測試換掉這一個）。"""
        from karastella_qt import plain

        return plain.confirm(*args)

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        self._memory = {}
        self.current = DEFAULT
        for key in BUILTIN:
            a = registry.action(f"view.workspace.{key}")
            a.setCheckable(True)
            a.triggered.connect(lambda _c=False, k=key: self.switch(k))
        registry.action("view.workspace.save").triggered.connect(self.save_current)
        registry.action("view.workspace.manage").triggered.connect(self.manage)
        registry.action("view.workspace.reset").triggered.connect(self.reset)
        menu = getattr(win, "menus", {}).get("menu.view.workspace")
        self.menu = menu
        self._custom_actions = []
        if menu is not None:
            menu.aboutToShow.connect(self.fill_menu)

    # ------------------------------------------------------------------ 存放

    def _docks(self):
        return {d.objectName(): d for d in self.win.findChildren(QDockWidget) if d.objectName().startswith("dock.")}

    def _state(self):
        if self.settings is None:
            return dict(self._memory)
        state, _kept, _diags = self.settings.ui_state()
        return dict(state) if isinstance(state, dict) else {}

    def _write(self, state):
        if self.settings is None:
            self._memory = state
            return True
        saved = self.settings.save_ui_state(state)
        if not saved.ok:
            self._say(translate("Workspaces", "工作區未能儲存（{0}）。").format(saved.code))
        return saved.ok

    def customs(self):
        ws = self._state().get("workspaces")
        if not isinstance(ws, dict):
            return {}
        return {k: v for k, v in ws.items() if isinstance(k, str) and isinstance(v, dict) and isinstance(v.get("state"), str)}

    def entries(self):
        """[(鍵, 顯示名稱, 自訂的？)]：內建三種在前，自訂的照名稱排。"""
        out = [(k, builtin_name(k), False) for k in BUILTIN]
        out += [(k, k, True) for k in sorted(self.customs())]
        return out

    def startup(self):
        loaded = self.settings.load() if self.settings is not None else None
        v = loaded.get("general.startup_workspace") if loaded is not None else None
        if v in BUILTIN or v in self.customs():
            return v
        return DEFAULT

    def set_startup(self, key):
        if self.settings is None:
            return
        saved = self.settings.save({"general.startup_workspace": key})
        if not saved.ok:
            self._say(translate("Workspaces", "工作區未能儲存（{0}）。").format(saved.code))

    # ------------------------------------------------------------------ 切換

    def apply_startup(self):
        self.switch(self.startup(), quiet=True)

    def switch(self, key, quiet=False):
        pv = getattr(self.win, "preview", None)
        if pv is not None:
            pv.arranging = True
        try:
            ok = self._switch_layout(key)
        finally:
            if pv is not None:
                pv.arranging = False
        if not ok:
            self._sync_checks()
            return
        self.current = key
        self._sync_checks()
        # 縮放照工作區各記一份（studio-ergonomics §0 第 5 點）
        vp = getattr(self.win, "viewprefs", None)
        if vp is not None:
            vp.use_workspace(key)
        if not quiet:
            name = builtin_name(key) if key in BUILTIN else key
            self._say(translate("Workspaces", "工作區：{0}").format(name))

    def reset(self):
        self.switch(self.current)

    def _switch_layout(self, key):
        if key in BUILTIN:
            self._arrange(key)
            return True
        entry = self.customs().get(key)
        if entry is None or not self._restore(entry):
            self._arrange(DEFAULT)
            self.current = DEFAULT
            self._say(translate("Workspaces", "無法還原工作區「{0}」（版本不同或資料已毀損），已改用內建的「打點」。").format(key))
            return False
        return True

    def _restore(self, entry):
        if entry.get("version") != LAYOUT_VERSION:
            return False
        data = QByteArray.fromBase64(entry["state"].encode("ascii", "replace"))
        if not self.win.restoreState(data, LAYOUT_VERSION):
            return False
        self._bring_back_floating()
        return True

    def _bring_back_floating(self):
        """浮動面板落在已經不存在的螢幕上：移回主螢幕。"""
        screens = QGuiApplication.screens()
        primary = QGuiApplication.primaryScreen()
        for d in self._docks().values():
            if not d.isFloating():
                continue
            center = d.frameGeometry().center()
            if not any(s.geometry().contains(center) for s in screens) and primary is not None:
                g = primary.availableGeometry()
                d.move(g.center() - d.rect().center())

    def _arrange(self, key):
        """內建的配置（studio-ui §1.4）。"""
        w = self.win
        docks = self._docks()
        get = docks.get
        right = Qt.DockWidgetArea.RightDockWidgetArea
        bottom = Qt.DockWidgetArea.BottomDockWidgetArea
        for d in docks.values():
            d.setFloating(False)
        timeline, preview, text, translation, validation = (
            get("dock.timeline"),
            get("dock.preview"),
            get("dock.text"),
            get("dock.translation"),
            get("dock.validation"),
        )
        properties, reading = get("dock.properties"), get("dock.reading")
        if timeline is not None:
            w.addDockWidget(bottom, timeline)
            timeline.show()
        height = w.height() or 600
        width = w.width() or 960
        if key == "text":
            # 右側大「文字」面板，下接讀音／翻譯分頁（studio-ui §1.4）
            shown = [x for x in (text, reading, translation) if x is not None]
            hidden = [x for x in (preview, validation, properties) if x is not None]
            for d in shown:
                w.addDockWidget(right, d)
                d.show()
            if text is not None and translation is not None:
                w.splitDockWidget(text, translation, Qt.Orientation.Vertical)
                if reading is not None:
                    w.tabifyDockWidget(translation, reading)
                    reading.raise_()
                w.resizeDocks([text, translation], [int(height * 0.45), int(height * 0.25)], Qt.Orientation.Vertical)
            if shown:
                w.resizeDocks([shown[0]], [int(width * 0.38)], Qt.Orientation.Horizontal)
            if timeline is not None:
                w.resizeDocks([timeline], [int(height * 0.18)], Qt.Orientation.Vertical)
        elif key == "proof":
            hidden = [x for x in (text, translation, properties, reading) if x is not None]
            if preview is not None:
                w.addDockWidget(right, preview)
                preview.show()
                w.resizeDocks([preview], [int(width * 0.42)], Qt.Orientation.Horizontal)
            if validation is not None:
                w.addDockWidget(bottom, validation)
                validation.show()
                if timeline is not None:
                    w.splitDockWidget(timeline, validation, Qt.Orientation.Vertical)
                    w.resizeDocks([timeline, validation], [int(height * 0.25), int(height * 0.18)], Qt.Orientation.Vertical)
        else:  # tap
            hidden = [x for x in (text,) if x is not None]
            if preview is not None:
                w.addDockWidget(right, preview)
                preview.show()
            # 右下屬性／讀音／翻譯／驗證分頁（studio-ui §1.4）
            lower = [x for x in (properties, reading, translation, validation) if x is not None]
            for d in lower:
                w.addDockWidget(right, d)
            if preview is not None and lower:
                w.splitDockWidget(preview, lower[0], Qt.Orientation.Vertical)
                for d in lower[1:]:
                    w.tabifyDockWidget(lower[0], d)
                # 右上預覽、右下分頁各占一半（屬性面板內容多，不給它把預覽擠扁）
                w.resizeDocks([preview, lower[0]], [int(height * 0.4), int(height * 0.4)], Qt.Orientation.Vertical)
            for d in lower:
                d.show()
            if validation is not None:
                validation.raise_()
            if preview is not None:
                w.resizeDocks([preview], [int(width * 0.32)], Qt.Orientation.Horizontal)
            if timeline is not None:
                w.resizeDocks([timeline], [int(height * 0.32)], Qt.Orientation.Vertical)
        for d in hidden:
            d.hide()
        # 預覽放上方或收起（studio-ergonomics §2）：內建工作區排好之後照設定放（文字整備本來就不放預覽）
        pv = getattr(w, "preview", None)
        if pv is not None and preview is not None and preview not in hidden and pv.position != "right":
            pv.apply_position()

    # ------------------------------------------------------------------ 另存、管理

    def save_current(self):
        name = self.ask_name(self.win, translate("Workspaces", "另存目前配置"))
        if not name:
            return
        if len(name) > NAME_MAX:
            self._say(translate("Workspaces", "名稱過長（最多 {0} 個字）。").format(NAME_MAX))
            return
        if name in (builtin_name(k) for k in BUILTIN) or name in BUILTIN:
            self._say(translate("Workspaces", "「{0}」是內建工作區的名稱，請使用其他名稱。").format(name))
            return
        if name in self.customs() and not self.confirm(
            self.win,
            translate("Workspaces", "取代工作區"),
            translate("Workspaces", "工作區「{0}」已經存在，要取代嗎？").format(name),
            translate("Workspaces", "取代(&R)"),
            translate("Document", "取消"),
        ):
            return
        state = self._state()
        ws = dict(self.customs())
        ws[name] = {"version": LAYOUT_VERSION, "state": bytes(self.win.saveState(LAYOUT_VERSION).toBase64()).decode("ascii")}
        state["workspaces"] = ws
        if self._write(state):
            self.current = name
            self._say(translate("Workspaces", "已另存工作區「{0}」。").format(name))

    def rename_entry(self, old, new):
        new = new.strip()
        ws = dict(self.customs())
        if old not in ws or not new or len(new) > NAME_MAX or new in ws or new in BUILTIN or new in (builtin_name(k) for k in BUILTIN):
            self._say(translate("Workspaces", "無法改為「{0}」（名稱空白、過長、與其他工作區同名，或為內建名稱）。").format(new))
            return False
        ws[new] = ws.pop(old)
        state = self._state()
        state["workspaces"] = ws
        if not self._write(state):
            return False
        if self.current == old:
            self.current = new
        # 啟動時的工作區是改名的那一個：跟著改
        if self.settings is not None and self.settings.load().get("general.startup_workspace") == old:
            self.set_startup(new)
        return True

    def delete_entry(self, key):
        ws = dict(self.customs())
        if key not in ws:
            return False
        ws.pop(key)
        state = self._state()
        state["workspaces"] = ws
        if not self._write(state):
            return False
        if self.settings is not None and self.settings.load().get("general.startup_workspace") == key:
            self.settings.save({"general.startup_workspace": None})
        if self.current == key:
            self.current = DEFAULT
        return True

    def manage(self):
        self.run(ManageDialog(self.win, self))

    def fill_menu(self):
        """選單打開時：自訂的工作區接在內建三種後面（名稱的 `&` 寫成 `&&`）；目前的打勾。"""
        m = self.menu
        for a in self._custom_actions:
            m.removeAction(a)
            a.deleteLater()
        self._custom_actions = []
        anchor = self.reg.action("view.workspace.proof")
        acts = m.actions()
        idx = acts.index(anchor) + 1 if anchor in acts else len(acts)
        before = acts[idx] if idx < len(acts) else None
        for name in sorted(self.customs()):
            a = QAction(name.replace("&", "&&"), m)
            a.setObjectName("view.workspace.custom")
            a.setCheckable(True)
            a.setChecked(name == self.current)
            a.triggered.connect(lambda _c=False, n=name: self.switch(n))
            m.insertAction(before, a)
            self._custom_actions.append(a)
        self._sync_checks()

    def _sync_checks(self):
        """內建三種的勾照目前的工作區（可勾選的指令按一下會自己切換，切完再照實際的放回去）。"""
        for k in BUILTIN:
            self.reg.action(f"view.workspace.{k}").setChecked(k == self.current)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)
