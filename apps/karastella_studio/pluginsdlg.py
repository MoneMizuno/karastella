"""工具 ▸ 擴充外掛…（design/dialogs §9、§11 D5、D6；extension-and-abi §1、§2.6；settings §8.12）。

- 外掛清單：名稱、格式、版本、狀態、所在位置。資訊來自外掛旁的描述檔（核心掃描時已驗證）；狀態是這次執行的
  （還沒用到／已載入／這次暫停／版本不符而拒載／模組不合而拒載／描述檔不合而拒載／重複而略過／已停用）。
- 啟用或停用：寫進 `[plugins] disabled`，重新啟動後生效（畫面寫明）。這次暫停的外掛可以「重試」（解除暫停）。
- 搜尋路徑：`[plugins] search_paths`（最多 16 個）；新增時先說明「外掛在沒有權限的環境裡執行，但歌詞內容由它轉換，只加你信任的」；
  不能和工作目錄互相包含（sandbox-paths §3.5）；重新啟動後生效。
- 右鍵：清單（D5）啟用／停用 ― 開啟所在資料夾 ― 複製資訊；搜尋路徑（D6）新增…／移除 ― 上移／下移。
- 對話框怎麼顯示可以換掉（測試用 `PluginsUI.run`、`PluginsUI.confirm`、`PluginsUI.pick_folder`）。
"""

from pathlib import Path

from karastella_qt import filedlg, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt, QUrl
from PySide6.QtGui import QAction, QDesktopServices, QGuiApplication
from PySide6.QtWidgets import (
    QHBoxLayout,
    QLabel,
    QListWidget,
    QMenu,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

MAX_PATHS = 16
PICK_GUID = 0x6B6F746F_6E6F_6861_0002_000000000003


def state_text(d):
    st = d.get("state")
    if st == "load_failed":
        return (
            translate("Plugins", "版本不符，拒絕載入")
            if d.get("reason") == "api_mismatch"
            else translate("Plugins", "模組不符，拒絕載入")
        )
    if st == "rejected":
        return translate("Plugins", "描述檔不符，拒絕載入（{0}）").format(d.get("reason", ""))
    if st == "duplicate":
        return translate("Plugins", "重複而略過（使用的是 {0}）").format(d.get("kept", ""))
    return {
        "not_loaded": translate("Plugins", "可用（尚未使用）"),
        "loaded": translate("Plugins", "已載入"),
        "suspended": translate("Plugins", "本次暫停（可重試）"),
        "disabled": translate("Plugins", "已停用"),
    }.get(st, st or "")


def formats_text(d):
    parts = []
    for _fid, name, read, write in d.get("formats", []):
        how = (
            translate("Plugins", "讀寫")
            if read and write
            else translate("Plugins", "唯讀")
            if read
            else translate("Plugins", "僅寫入")
        )
        parts.append(translate("Plugins", "{0}（{1}）").format(name, how))
    return translate("Plugins", "、").join(parts)


def contains(a, b):
    """a 包含 b（或相同）。"""
    try:
        Path(b).resolve().relative_to(Path(a).resolve())
        return True
    except ValueError:
        return False


class PluginsDialog(Dialog):
    def __init__(self, ui):
        super().__init__(ui.win)
        self.ui = ui
        self.setObjectName("dialog.plugins")
        self.setWindowTitle(translate("Plugins", "擴充外掛"))
        col = QVBoxLayout(self)
        list_label = QLabel(translate("Plugins", "外掛(&G)："))
        col.addWidget(list_label)
        self.list = hinted(QTreeWidget())
        self.list.setObjectName("plugins.list")
        list_label.setBuddy(self.list)
        self.list.setRootIsDecorated(False)
        self.list.setHeaderLabels(
            [
                translate("Plugins", "名稱"),
                translate("Plugins", "格式"),
                translate("Plugins", "版本"),
                translate("Plugins", "狀態"),
                translate("Plugins", "所在位置"),
            ]
        )
        self.list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.list.customContextMenuRequested.connect(lambda pos: self.plugin_menu().exec(self.list.viewport().mapToGlobal(pos)))
        self.list.currentItemChanged.connect(lambda *_: self._sync())
        col.addWidget(self.list, 2)
        row = QHBoxLayout()
        self.toggle_button = QPushButton()
        self.toggle_button.setObjectName("plugins.toggle")
        self.toggle_button.clicked.connect(self.toggle_current)
        self.retry_button = QPushButton(translate("Plugins", "重試(&T)"))
        self.retry_button.setObjectName("plugins.retry")
        self.retry_button.clicked.connect(self.retry_current)
        self.open_button = QPushButton(translate("Plugins", "開啟所在資料夾(&O)"))
        self.open_button.setObjectName("plugins.open")
        self.open_button.clicked.connect(self.open_current)
        for b in (self.toggle_button, self.retry_button, self.open_button):
            b.setAutoDefault(False)
            row.addWidget(b)
        row.addStretch(1)
        col.addLayout(row)
        paths_label = QLabel(translate("Plugins", "搜尋路徑(&P)（排在前面的優先；相對路徑以程式資料夾為基準）："))
        col.addWidget(paths_label)
        self.paths = hinted(QListWidget())
        self.paths.setObjectName("plugins.paths")
        paths_label.setBuddy(self.paths)
        self.paths.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.paths.customContextMenuRequested.connect(lambda pos: self.path_menu().exec(self.paths.viewport().mapToGlobal(pos)))
        self.paths.currentRowChanged.connect(lambda *_: self._sync())
        col.addWidget(self.paths, 1)
        prow = QHBoxLayout()
        self.add_button = QPushButton(translate("Plugins", "新增…(&A)"))
        self.add_button.setObjectName("plugins.addPath")
        self.add_button.clicked.connect(self.add_path)
        self.remove_button = QPushButton(translate("Plugins", "移除(&R)"))
        self.remove_button.setObjectName("plugins.removePath")
        self.remove_button.clicked.connect(self.remove_path)
        self.up_button = QPushButton(translate("Plugins", "上移(&U)"))
        self.up_button.setObjectName("plugins.up")
        self.up_button.clicked.connect(lambda: self.move_path(-1))
        self.down_button = QPushButton(translate("Plugins", "下移(&D)"))
        self.down_button.setObjectName("plugins.down")
        self.down_button.clicked.connect(lambda: self.move_path(1))
        for b in (self.add_button, self.remove_button, self.up_button, self.down_button):
            b.setAutoDefault(False)
            prow.addWidget(b)
        prow.addStretch(1)
        col.addLayout(prow)
        self.note = QLabel()
        self.note.setObjectName("plugins.note")
        self.note.setWordWrap(True)
        self.note.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        close = QPushButton(translate("Plugins", "關閉"))
        close.setObjectName("plugins.close")
        close.clicked.connect(self.accept)
        close.setDefault(True)
        buttons.addWidget(close)
        col.addLayout(buttons)
        self.fill()
        self.resize(820, 520)

    # ------------------------------------------------------------------ 內容

    def fill(self):
        self.list.clear()
        disabled = set(self.ui.disabled())
        for d in self.ui.details():
            it = QTreeWidgetItem([d.get("name") or d.get("id", ""), formats_text(d), d.get("version", "") or "", self._state(d, disabled), str(d.get("folder", ""))])
            it.setData(0, Qt.ItemDataRole.UserRole, d)
            self.list.addTopLevelItem(it)
        for c in range(5):
            self.list.resizeColumnToContents(c)
        if self.list.topLevelItemCount():
            self.list.setCurrentItem(self.list.topLevelItem(0))
        self.paths.clear()
        for p in self.ui.search_paths():
            self.paths.addItem(p)
        self._sync()

    def _state(self, d, disabled):
        text = state_text(d)
        pid = d.get("id")
        if d.get("state") in ("not_loaded", "loaded", "suspended") and pid in disabled:
            text = translate("Plugins", "{0}；重新啟動後停用").format(text)
        if d.get("state") == "disabled" and pid not in disabled:
            text = translate("Plugins", "{0}；重新啟動後啟用").format(text)
        return text

    def current(self):
        it = self.list.currentItem()
        return it.data(0, Qt.ItemDataRole.UserRole) if it is not None else None

    def _sync(self):
        d = self.current()
        togglable = d is not None and d.get("state") in ("not_loaded", "loaded", "suspended", "disabled")
        will_disable = togglable and d.get("id") not in set(self.ui.disabled())
        self.toggle_button.setText(translate("Plugins", "停用(&S)") if will_disable else translate("Plugins", "啟用(&S)"))
        self.toggle_button.setEnabled(togglable)
        self.retry_button.setEnabled(d is not None and d.get("state") == "suspended")
        self.open_button.setEnabled(d is not None)
        row = self.paths.currentRow()
        n = self.paths.count()
        self.remove_button.setEnabled(row >= 0)
        self.up_button.setEnabled(row > 0)
        self.down_button.setEnabled(0 <= row < n - 1)
        self.add_button.setEnabled(n < MAX_PATHS)

    def say(self, text):
        self.note.setText(text)

    # ------------------------------------------------------------------ 外掛

    def toggle_current(self):
        d = self.current()
        if d is None or d.get("state") not in ("not_loaded", "loaded", "suspended", "disabled"):
            return
        pid = d["id"]
        disabled = list(self.ui.disabled())
        if pid in disabled:
            disabled.remove(pid)
        else:
            disabled.append(pid)
        if self.ui.write_settings({"plugins.disabled": disabled}):
            self.say(translate("Plugins", "已變更停用清單，重新啟動 Studio 後生效。"))
        row = self.list.indexOfTopLevelItem(self.list.currentItem())
        self.fill()
        self.list.setCurrentItem(self.list.topLevelItem(row))

    def retry_current(self):
        d = self.current()
        if d is None or d.get("state") != "suspended":
            return
        if self.ui.resume(d["id"]):
            self.say(translate("Plugins", "已解除「{0}」的暫停，下次使用時會再試一次。").format(d.get("name") or d["id"]))
        row = self.list.indexOfTopLevelItem(self.list.currentItem())
        self.fill()
        self.list.setCurrentItem(self.list.topLevelItem(row))

    def open_current(self):
        d = self.current()
        if d is not None and d.get("folder"):
            self.ui.open_folder(d["folder"])

    def copy_current(self):
        it = self.list.currentItem()
        if it is not None:
            QGuiApplication.clipboard().setText("\t".join(it.text(c) for c in range(5)))

    def plugin_menu(self):
        """D5：啟用／停用 ― 開啟所在資料夾 ― 複製資訊。"""
        menu = QMenu(self)
        d = self.current()
        items = (
            ("plugins.menu.toggle", self.toggle_button.text(), self.toggle_current, self.toggle_button.isEnabled()),
            None,
            ("plugins.menu.open", translate("Plugins", "開啟所在資料夾(&O)"), self.open_current, d is not None),
            None,
            ("plugins.menu.copy", translate("Plugins", "複製資訊(&C)"), self.copy_current, d is not None),
        )
        for x in items:
            if x is None:
                menu.addSeparator()
                continue
            a = QAction(x[1], menu)
            a.setObjectName(x[0])
            a.setEnabled(bool(x[3]))
            a.triggered.connect(x[2])
            menu.addAction(a)
        return menu

    # ------------------------------------------------------------------ 搜尋路徑

    def _paths(self):
        return [self.paths.item(i).text() for i in range(self.paths.count())]

    def _save_paths(self, paths, select=None):
        if self.ui.write_settings({"plugins.search_paths": paths}):
            self.say(translate("Plugins", "已變更搜尋路徑，重新啟動 Studio 後生效。"))
            self.fill()
            if select is not None:
                self.paths.setCurrentRow(select)

    def add_path(self):
        if self.paths.count() >= MAX_PATHS:
            self.say(translate("Plugins", "搜尋路徑最多 {0} 個。").format(MAX_PATHS))
            return
        if not self.ui.confirm(
            self,
            translate("Plugins", "新增外掛的搜尋路徑"),
            translate("Plugins", "外掛在沒有任何權限的環境中執行，但歌詞內容由外掛轉換，請僅加入您信任的外掛。要繼續嗎？"),
        ):
            return
        folder = self.ui.pick_folder(self)
        if not folder:
            return
        problem = self.ui.check_path(folder, self._paths())
        if problem:
            self.say(problem)
            return
        paths = self._paths() + [str(folder)]
        self._save_paths(paths, len(paths) - 1)

    def remove_path(self):
        row = self.paths.currentRow()
        if row < 0:
            return
        paths = self._paths()
        paths.pop(row)
        self._save_paths(paths, min(row, len(paths) - 1))

    def move_path(self, step):
        row = self.paths.currentRow()
        paths = self._paths()
        to = row + step
        if row < 0 or not 0 <= to < len(paths):
            return
        paths[row], paths[to] = paths[to], paths[row]
        self._save_paths(paths, to)

    def path_menu(self):
        """D6：新增…／移除 ― 上移／下移。"""
        menu = QMenu(self)
        items = (
            ("plugins.menu.add", translate("Plugins", "新增…(&A)"), self.add_path, self.add_button.isEnabled()),
            ("plugins.menu.remove", translate("Plugins", "移除(&R)"), self.remove_path, self.remove_button.isEnabled()),
            None,
            ("plugins.menu.up", translate("Plugins", "上移(&U)"), lambda: self.move_path(-1), self.up_button.isEnabled()),
            ("plugins.menu.down", translate("Plugins", "下移(&D)"), lambda: self.move_path(1), self.down_button.isEnabled()),
        )
        for x in items:
            if x is None:
                menu.addSeparator()
                continue
            a = QAction(x[1], menu)
            a.setObjectName(x[0])
            a.setEnabled(bool(x[3]))
            a.triggered.connect(x[2])
            menu.addAction(a)
        return menu


class PluginsUI(QObject):
    """「工具 ▸ 擴充外掛…」的指令；設定照設定模組讀寫。"""

    run = staticmethod(lambda d: d.exec())

    @staticmethod
    def confirm(parent, title, text):
        return plain.confirm(parent, title, text, translate("Plugins", "選擇資料夾…(&F)"), translate("Plugins", "取消"))

    @staticmethod
    def pick_folder(parent):
        return filedlg.folder_pick(
            parent,
            title=translate("Plugins", "選擇外掛的搜尋路徑"),
            ok_label=translate("Plugins", "選擇這個資料夾"),
            folder=None,
            client_guid=PICK_GUID,
        )

    def __init__(self, win, registry, plugins=None, settings=None):
        super().__init__(win)
        self.win = win
        self.plugins = plugins
        self.settings = settings
        registry.action("tools.plugins").triggered.connect(self.open)

    def open(self):
        self.run(PluginsDialog(self))

    def details(self):
        return self.plugins.details() if self.plugins is not None else []

    def resume(self, pid):
        return self.plugins is not None and self.plugins.resume(pid)

    def _get(self, key, default):
        loaded = self.settings.load() if self.settings is not None else None
        v = loaded.get(key) if loaded is not None else None
        return v if isinstance(v, list) else default

    def disabled(self):
        return [x for x in self._get("plugins.disabled", []) if isinstance(x, str)]

    def search_paths(self):
        return [x for x in self._get("plugins.search_paths", ["extensions"]) if isinstance(x, str)]

    def write_settings(self, changes):
        if self.settings is None:
            self.win.statusBar().showMessage(translate("Plugins", "找不到程式設定資料夾：變更的設定不會保留。"), 5000)
            return False
        saved = self.settings.save(changes)
        if not saved.ok:
            self.win.statusBar().showMessage(translate("Plugins", "設定未能儲存（{0}）。").format(saved.code), 6000)
        return saved.ok

    def check_path(self, folder, existing):
        """新增的搜尋路徑能不能用；不行時回說明（sandbox-paths §3.5：不能和工作目錄互相包含）。"""
        p = Path(folder)
        if not p.is_absolute():
            return translate("Plugins", "請選擇完整的資料夾路徑。")
        if any(Path(x) == p for x in existing):
            return translate("Plugins", "這個資料夾已在清單中。")
        wd = getattr(self.win, "workdir", None)
        if wd is not None and getattr(wd, "usable", False) and (contains(wd.path, p) or contains(p, wd.path)):
            return translate("Plugins", "外掛的搜尋路徑不得與工作目錄互相包含，請選擇其他資料夾。")
        return ""

    def open_folder(self, folder):
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(folder)))
