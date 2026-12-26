"""檔案 ▸ 以指定方式重新開啟 ▸ 指定編碼…／指定格式…（design/dialogs §3；encoding-detection §7.1～§7.3；右鍵 D16）。

- 指定編碼：清單分三段——自動偵測（結果與級距；選它＝不指定）、常用（§3.8 的候選接著常用的編碼，照整份換掉幾處由少到多）、
  其他編碼（收合）；每一項寫出換掉幾處。下面是前 20 行的預覽（BOM 和選的不一致時照內容顯示）。
  ☑ 記住這個檔用這個編碼(M)（預設勾）：記在設定資料夾的 `records/encoding.json`（鍵是檔案內容的 SHA-256）；
  選「自動偵測」並勾著＝忘記這個檔記住的編碼。
- 指定格式：格式清單照偵測的分數排、寫出分數，下面是預覽；勾「記住」時記住這個檔用這個格式（同一份紀錄）。
  開檔時認不出格式而開到這裡時，上方寫明原因；看起來需要擴充外掛時另外寫明並附「擴充外掛…」。
- 換掉幾處整份算，在背景執行緒（先顯示「計算中」）；關掉對話框就不用它的結果。
- 「重新開啟」：有未存變更先詢問（Document.open_path 裡）。開的是專案檔時兩項都停用。
- 對話框怎麼顯示可以換掉（測試用 `Reopen.run`）。
"""

import karastella
from karastella_qt import jobs
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import language, translate
from karastella_qt.texts import encoding_name
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QCheckBox,
    QDialog,
    QDialogButtonBox,
    QGroupBox,
    QLabel,
    QMenu,
    QPlainTextEdit,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

from karastella_studio.plugin_options import PluginOptions
from karastella_studio.projext import is_project_path

AUTO = "__auto__"


def level_name(level):
    return {
        "certain": translate("Encoding", "確定"),
        "likely": translate("Encoding", "很可能"),
        "probable": translate("Encoding", "可能"),
        "guess": translate("Encoding", "推測"),
    }.get(level, "")


class ReopenDialog(Dialog):
    def __init__(self, owner, path, mode, reason="", plugin_required=False):
        super().__init__(owner.win)
        self.owner = owner
        self.path = path
        self.mode = mode
        self.report = None
        self._alive = True
        self.setObjectName(f"dialog.reopen.{mode}")
        self.setWindowTitle(translate("Reopen", "指定編碼") if mode == "encoding" else translate("Reopen", "指定格式"))
        col = QVBoxLayout(self)
        if reason:
            why = QLabel(reason)
            why.setObjectName("reopen.reason")
            why.setWordWrap(True)
            why.setTextFormat(Qt.TextFormat.PlainText)
            col.addWidget(why)
        if plugin_required:
            need = QLabel(translate("Reopen", "此檔案可能需要擴充外掛，但已安裝的外掛均無法辨識。"))
            need.setWordWrap(True)
            col.addWidget(need)
            b = QPushButton(translate("Reopen", "擴充外掛…(&X)"))
            b.setObjectName("reopen.plugins")
            b.setAutoDefault(False)
            b.clicked.connect(lambda: owner.reg.action("tools.plugins").trigger())
            col.addWidget(b)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("reopen.list")
        self.tree.setHeaderLabels([translate("Reopen", "編碼") if mode == "encoding" else translate("Reopen", "格式"), translate("Reopen", "說明")])
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        self.tree.currentItemChanged.connect(lambda *_: self.refresh_preview())
        col.addWidget(self.tree, 2)
        # 選到的外掛格式有讀選項時才出現（extension-and-abi §2.2）
        self.options_box = QGroupBox(translate("Reopen", "格式選項"))
        self.options_box.setObjectName("reopen.options")
        self.options = PluginOptions("reopen.option")
        QVBoxLayout(self.options_box).addWidget(self.options)
        self.options_box.hide()
        if mode == "format":
            self.tree.currentItemChanged.connect(lambda *_: self._sync_options())
        col.addWidget(self.options_box)
        self.preview = QPlainTextEdit()
        self.preview.setObjectName("reopen.preview")
        self.preview.setReadOnly(True)
        self.preview.setLineWrapMode(QPlainTextEdit.LineWrapMode.NoWrap)
        col.addWidget(QLabel(translate("Reopen", "預覽（前 20 行）：")))
        col.addWidget(self.preview, 2)
        self.remember = QCheckBox(translate("Reopen", "記住此檔案使用此編碼(&M)") if mode == "encoding" else translate("Reopen", "記住此檔案使用此格式(&M)"))
        self.remember.setObjectName("reopen.remember")
        self.remember.setChecked(True)
        self.remember.setEnabled(owner.settings is not None)
        col.addWidget(self.remember)
        self.status = QLabel(translate("Reopen", "計算中…"))
        self.status.setObjectName("reopen.status")
        col.addWidget(self.status)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Cancel)
        self.ok = buttons.addButton(translate("Reopen", "重新開啟(&R)"), QDialogButtonBox.ButtonRole.AcceptRole)
        self.ok.setObjectName("reopen.ok")
        self.ok.setEnabled(False)
        buttons.rejected.connect(self.reject)
        self.ok.clicked.connect(self.accept)
        col.addWidget(buttons)
        self.resize(640, 560)
        self._start()

    # ------------------------------------------------------------------ 資料

    def _start(self):
        path, plugins, config_dir = str(self.path), self.owner.plugins, self.owner.config_dir
        jobs.run(lambda: karastella.reopen_report(path, plugins=plugins, config_dir=config_dir), self._loaded, self._failed)

    def _failed(self, e):
        if self._alive:
            self.status.setText(translate("Reopen", "無法讀取這個檔案：{0}").format(e.args[0] if e.args else str(e)))

    def _loaded(self, report):
        if not self._alive:
            return
        self.report = report
        self.tree.clear()
        if self.mode == "encoding":
            self._fill_encodings(report)
        else:
            self._fill_formats(report)
        # 名稱放得下，說明也留得住
        self.tree.resizeColumnToContents(0)
        self.tree.setColumnWidth(0, min(self.tree.columnWidth(0), self.tree.viewport().width() * 2 // 3))
        self.status.setText("")
        self.ok.setEnabled(True)

    def _fill_encodings(self, r):
        detected = translate("Reopen", "自動偵測：{0}").format(encoding_name(r["detected"]))
        if r["level"]:
            detected = translate("Reopen", "{0}（{1}）").format(detected, level_name(r["level"]))
        note = ""
        if r["overridden"]:
            note = translate("Reopen", "偵測到 {0}，依 BOM 或格式的規定改用 {1}").format(encoding_name(r["overridden"]), encoding_name(r["detected"]))
        auto = QTreeWidgetItem([detected, note])
        auto.setData(0, Qt.ItemDataRole.UserRole, AUTO)
        self.tree.addTopLevelItem(auto)
        common = QTreeWidgetItem([translate("Reopen", "常用")])
        other = QTreeWidgetItem([translate("Reopen", "其他編碼")])
        for g in (common, other):
            g.setFlags(Qt.ItemFlag.ItemIsEnabled)
            self.tree.addTopLevelItem(g)
        for label, replaced, is_common in r["choices"]:
            text = translate("Reopen", "%n 處無法解碼", None, replaced) if replaced else translate("Reopen", "可完整解碼")
            item = QTreeWidgetItem([encoding_name(label), text])
            item.setData(0, Qt.ItemDataRole.UserRole, label)
            item.setToolTip(0, label)
            (common if is_common else other).addChild(item)
        common.setExpanded(True)
        other.setExpanded(False)
        remembered = (r.get("remembered") or {}).get("encoding")
        target = self.find(remembered) if remembered else auto
        self.tree.setCurrentItem(target or auto)

    def _fill_formats(self, r):
        names = {fid: name for fid, name, _e in self._format_names()}
        for fid, score in r["formats"]:
            item = QTreeWidgetItem([names.get(fid, fid), translate("Reopen", "分數 {0}").format(score // 10)])
            item.setData(0, Qt.ItemDataRole.UserRole, fid)
            self.tree.addTopLevelItem(item)
        remembered = (r.get("remembered") or {}).get("format")
        self.tree.setCurrentItem(self.find(remembered) if remembered and self.find(remembered) else self.tree.topLevelItem(0))

    def _format_names(self):
        from karastella_studio.export import format_names

        return format_names(self.owner.plugins)

    def find(self, value):
        it = self._items()
        return next((i for i in it if i.data(0, Qt.ItemDataRole.UserRole) == value), None)

    def _items(self):
        out = []
        for i in range(self.tree.topLevelItemCount()):
            top = self.tree.topLevelItem(i)
            out.append(top)
            out.extend(top.child(j) for j in range(top.childCount()))
        return out

    def chosen(self):
        item = self.tree.currentItem()
        return None if item is None else item.data(0, Qt.ItemDataRole.UserRole)

    def select(self, value):
        item = self.find(value)
        if item is not None:
            self.tree.setCurrentItem(item)

    def _sync_options(self):
        value, plugins = self.chosen(), self.owner.plugins
        rows = plugins.format_options(value, "read", language(), self.owner.config_dir) if value is not None and plugins is not None else []
        self.options.fill(rows)
        self.options_box.setVisible(bool(rows))

    def refresh_preview(self):
        if self.report is None:
            return
        value = self.chosen()
        if value is None:
            return
        encoding = None if self.mode == "format" or value == AUTO else value
        try:
            text = karastella.reopen_preview(str(self.path), encoding, 20, self.owner.config_dir)
        except (OSError, ValueError) as e:
            text = str(e)
        self.preview.setPlainText(text)

    # ------------------------------------------------------------------ 右鍵（D16）

    def build_context_menu(self):
        menu = QMenu(self)
        a = QAction(translate("Reopen", "用這個重新開啟(&R)"), menu)
        a.setObjectName("reopen.menu.reopen")
        a.setEnabled(self.ok.isEnabled() and self.chosen() is not None)
        a.triggered.connect(self.accept)
        menu.addAction(a)
        menu.addSeparator()
        c = QAction(translate("Reopen", "複製(&C)"), menu)
        c.setObjectName("reopen.menu.copy")
        c.setEnabled(self.tree.currentItem() is not None)
        c.triggered.connect(lambda: QGuiApplication.clipboard().setText("\t".join(self.tree.currentItem().text(k) for k in range(2))))
        menu.addAction(c)
        return menu

    def done(self, code):
        self._alive = False
        super().done(code)


class Reopen(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        registry.action("file.reopenAs.encoding").triggered.connect(lambda: self.open("encoding"))
        registry.action("file.reopenAs.format").triggered.connect(lambda: self.open("format"))
        win.document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    @property
    def plugins(self):
        return self.win.document.plugins

    @property
    def config_dir(self):
        return self.win.document.config_dir

    def _current_path(self):
        s = self.win.document.session
        if s is None or s.path is None or is_project_path(s.path) or s.format is None:
            return None
        return s.path

    def update_enabled(self):
        ok = self._current_path() is not None
        for cid in ("file.reopenAs.encoding", "file.reopenAs.format"):
            self.reg.action(cid).setEnabled(ok)

    def open(self, mode, path=None, reason="", plugin_required=False):
        path = path or self._current_path()
        if path is None:
            return None
        dlg = ReopenDialog(self, path, mode, reason, plugin_required)
        if self.run(dlg) != QDialog.DialogCode.Accepted or dlg.report is None:
            return dlg
        value = dlg.chosen()
        if value is None:
            return dlg
        if dlg.remember.isChecked() and dlg.remember.isEnabled():
            self._remember(dlg.report, mode, value)
        if mode == "encoding":
            self.win.document.open_path(path, encoding=None if value == AUTO else value)
        else:
            self.win.document.open_path(path, format=value, plugin_options=dlg.options.values() or None)
        return dlg

    def _remember(self, report, mode, value):
        """記住（或忘記）這個檔的編碼／格式（encoding-detection §7.3）：同一份紀錄。"""
        key = {"sha256": report["sha256"]}
        current = dict(self.settings.record("encoding", key) or {})
        field = "encoding" if mode == "encoding" else "format"
        if value == AUTO:
            current.pop(field, None)
        else:
            current[field] = value
        saved = self.settings.remember("encoding", key, current) if current else self.settings.forget("encoding", key)
        if not saved.ok:
            self.win.statusBar().showMessage(translate("Reopen", "無法記住（{0}）。").format(saved.code), 5000)
