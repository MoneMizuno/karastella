"""工具 ▸ 慣例 Profile ▸（studio-ui 工具選單；design/dialogs §9「另存慣例 Profile」「慣例 Profile 管理」；settings §8.3；右鍵 D14）。

- 一個 Profile＝`[conventions]` 裡除了 `profile` 以外的鍵的一組值，存在 `[conventions.profiles."名稱"]`（名稱最長 64 字、
  最多 32 個）；`default` 是內建的、不存檔也不能刪、不能改名。
- 子選單最上面是清單（勾選目前的；點一個＝套用：把那組值寫回 `[conventions]`、`profile` 記它的名稱）。
- 另存目前設定…：名稱（同名時詢問是否取代）；存好後目前的 Profile 就是它。
- 管理…：清單；套用、重新命名、刪除；匯出（寫到工作目錄，只含那一個表的 TOML）、匯入（先驗證格式與大小上限，同名時詢問）。
- 辨識選項和桌面歌詞共用，只有全域值；改了之後下次開檔或「依慣例辨識」時照新的值。
- 對話框怎麼問可以換掉（測試用 `Profiles.ask_name`、`confirm`、`run`、`pick_import`、`pick_export`）。
"""

import json
from pathlib import Path

import karastella
from karastella_qt import filedlg, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QActionGroup
from PySide6.QtWidgets import QHBoxLayout, QInputDialog, QListWidget, QListWidgetItem, QMenu, QPushButton, QVBoxLayout

DEFAULT = "default"
NAME_MAX = 64
COUNT_MAX = 32
MENU = "menu.tools.conventions"
EXPORT_GUID = 0x6B6F746F_6E6F_6861_0008_000000000001


def profile_keys(defaults):
    return sorted(k.split(".", 1)[1] for k in defaults if k.startswith("conventions.") and k != "conventions.profile")


def toml_value(v):
    """Profile 的值寫成 TOML（字串用 JSON 的寫法——TOML 的基本字串相容；布林、字串陣列）。"""
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, list):
        return "[" + ", ".join(toml_value(x) for x in v) + "]"
    if isinstance(v, (int, float)):
        return str(v)
    return json.dumps(str(v), ensure_ascii=False)


def profile_toml(name, values):
    lines = [f"[conventions.profiles.{json.dumps(name, ensure_ascii=False)}]"]
    lines += [f"{k} = {toml_value(values[k])}" for k in sorted(values)]
    return "\n".join(lines) + "\n"


class ManageDialog(Dialog):
    def __init__(self, owner):
        super().__init__(owner.win)
        self.owner = owner
        self.setObjectName("dialog.conventionProfiles")
        self.setWindowTitle(translate("Profiles", "慣例 Profile 管理"))
        col = QVBoxLayout(self)
        self.list = hinted(QListWidget())
        self.list.setObjectName("profiles.list")
        self.list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.list.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.list.viewport().mapToGlobal(pos)))
        self.list.currentItemChanged.connect(lambda *_: self._update())
        col.addWidget(self.list, 1)
        row = QHBoxLayout()
        self.buttons = {}
        for key, text in (
            ("apply", translate("Profiles", "套用(&A)")),
            ("rename", translate("Profiles", "重新命名…(&N)")),
            ("delete", translate("Profiles", "刪除(&D)")),
            ("export", translate("Profiles", "匯出…(&E)")),
            ("import", translate("Profiles", "匯入…(&I)")),
        ):
            b = QPushButton(text)
            b.setObjectName(f"profiles.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(getattr(self, key + "_current"))
            row.addWidget(b)
            self.buttons[key] = b
        row.addStretch(1)
        close = QPushButton(translate("Profiles", "關閉"))
        close.setObjectName("profiles.close")
        close.clicked.connect(self.accept)
        row.addWidget(close)
        col.addLayout(row)
        self.fill()
        self.resize(520, 360)

    def fill(self, select=None):
        current = self.owner.current_name()
        self.list.clear()
        for name in self.owner.names():
            label = translate("Profiles", "預設（內建）") if name == DEFAULT else name
            if name == current:
                label = translate("Profiles", "{0}（目前）").format(label)
            item = QListWidgetItem(label)
            item.setData(Qt.ItemDataRole.UserRole, name)
            self.list.addItem(item)
            if name == (select or current):
                self.list.setCurrentItem(item)
        self._update()

    def chosen(self):
        item = self.list.currentItem()
        return None if item is None else item.data(Qt.ItemDataRole.UserRole)

    def _update(self):
        name = self.chosen()
        builtin = name == DEFAULT
        self.buttons["apply"].setEnabled(name is not None)
        for key in ("rename", "delete", "export"):
            self.buttons[key].setEnabled(name is not None and not builtin)

    def build_context_menu(self):
        """D14：套用 ― 重新命名／刪除 ― 匯出…。"""
        menu = QMenu(self)
        for group in (("apply",), ("rename", "delete"), ("export",)):
            if menu.actions():
                menu.addSeparator()
            for key in group:
                b = self.buttons[key]
                a = QAction(b.text(), menu)
                a.setObjectName(f"profiles.menu.{key}")
                a.setEnabled(b.isEnabled())
                a.triggered.connect(getattr(self, key + "_current"))
                menu.addAction(a)
        return menu

    def apply_current(self):
        name = self.chosen()
        if name is not None and self.owner.apply(name):
            self.fill(name)

    def rename_current(self):
        name = self.chosen()
        if name is None or name == DEFAULT:
            return
        new = self.owner.ask_name(self, translate("Profiles", "重新命名"), name)
        if new and self.owner.rename_profile(name, new):
            self.fill(new)

    def delete_current(self):
        name = self.chosen()
        if name is None or name == DEFAULT:
            return
        if not self.owner.confirm(self, translate("Profiles", "刪除 Profile"), translate("Profiles", "要刪除「{0}」嗎？").format(name)):
            return
        if self.owner.delete_profile(name):
            self.fill()

    def export_current(self):
        name = self.chosen()
        if name is not None and name != DEFAULT:
            self.owner.export_profile(name, self)

    def import_current(self):
        got = self.owner.import_profiles(self)
        if got:
            self.fill(got[0])


class Profiles(QObject):
    run = staticmethod(lambda d: d.exec())
    confirm = staticmethod(
        lambda parent, title, text: plain.confirm(
            parent,
            title,
            text,
            translate("Profiles", "刪除(&D)") if title == translate("Profiles", "刪除 Profile") else translate("Profiles", "取代(&R)"),
            translate("Profiles", "取消"),
        )
    )

    @staticmethod
    def ask_name(parent, title, text=""):
        name, ok = QInputDialog.getText(parent, title, translate("Profiles", "名稱："), text=text)
        return name.strip() if ok else None

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        from karastella_qt.settings import Settings

        self.keys = profile_keys(Settings.defaults())
        registry.action("tools.conventions.save").triggered.connect(self.save_current)
        registry.action("tools.conventions.manage").triggered.connect(self.manage)
        self.group = QActionGroup(self)
        self.group.setExclusive(True)
        menu = getattr(win, "menus", {}).get(MENU)
        if menu is not None:
            menu.aboutToShow.connect(lambda: self.fill_menu(menu))
        for cid in ("tools.conventions.save", "tools.conventions.manage"):
            registry.action(cid).setEnabled(settings is not None)

    # ------------------------------------------------------------------ 資料

    def _say(self, text, ms=5000):
        self.win.statusBar().showMessage(text, ms)

    def profiles(self):
        return self.settings.profiles() if self.settings is not None else {}

    def names(self):
        return [DEFAULT] + sorted(self.profiles())

    def current_name(self):
        loaded = self.settings.load() if self.settings is not None else None
        name = loaded.get("conventions.profile") if loaded is not None else None
        return name if isinstance(name, str) and (name == DEFAULT or name in self.profiles()) else DEFAULT

    def current_values(self):
        from karastella_qt.settings import Settings

        defaults = Settings.defaults()
        loaded = self.settings.load() if self.settings is not None else None
        values = loaded.values if loaded is not None else {}
        return {k: values.get(f"conventions.{k}", defaults.get(f"conventions.{k}")) for k in self.keys}

    def _write(self, changes, ok_text):
        saved = self.settings.save_paths(changes)
        if not saved.ok:
            self._say(translate("Profiles", "設定未能儲存（{0}）。").format(saved.code))
            return False
        if ok_text:
            self._say(ok_text)
        return True

    def _check_name(self, name, exists_ok=False):
        if not name:
            return False
        if name == DEFAULT:
            self._say(translate("Profiles", "「default」是內建的 Profile，請使用其他名稱。"))
            return False
        if len(name) > NAME_MAX:
            self._say(translate("Profiles", "名稱過長（最多 {0} 個字）。").format(NAME_MAX))
            return False
        if not exists_ok and name not in self.profiles() and len(self.profiles()) >= COUNT_MAX:
            self._say(translate("Profiles", "Profile 最多 {0} 個，請先刪除不使用的 Profile。").format(COUNT_MAX))
            return False
        return True

    # ------------------------------------------------------------------ 指令

    def save_current(self):
        """另存目前設定…（dialogs §9）：同名時詢問是否取代；存好後目前的 Profile 就是它。"""
        if self.settings is None:
            return
        name = self.ask_name(self.win, translate("Profiles", "另存慣例 Profile"))
        if not self._check_name(name):
            return
        if name in self.profiles() and not self.confirm(
            self.win, translate("Profiles", "取代 Profile"), translate("Profiles", "「{0}」已經存在。要取代嗎？").format(name)
        ):
            return
        values = self.current_values()
        changes = [(["conventions", "profiles", name], None)]
        changes += [(["conventions", "profiles", name, k], v) for k, v in values.items()]
        changes.append((["conventions", "profile"], name))
        self._write(changes, translate("Profiles", "已另存慣例 Profile「{0}」。").format(name))

    def apply(self, name):
        """套用：把那組值寫回 `[conventions]`；`default`＝拿掉這些鍵（回到內建預設）。"""
        if self.settings is None:
            return False
        if name == DEFAULT:
            changes = [(["conventions", k], None) for k in self.keys] + [(["conventions", "profile"], None)]
        else:
            values = self.profiles().get(name)
            if values is None:
                return False
            changes = [(["conventions", k], values.get(k)) for k in self.keys] + [(["conventions", "profile"], name)]
        return self._write(changes, translate("Profiles", "已套用慣例 Profile「{0}」：下次開檔或依慣例辨識時將依此設定。").format(name))

    def rename_profile(self, old, new):
        if old == new or not self._check_name(new, exists_ok=True):
            return False
        if new in self.profiles() and not self.confirm(
            self.win, translate("Profiles", "取代 Profile"), translate("Profiles", "「{0}」已經存在。要取代嗎？").format(new)
        ):
            return False
        values = self.profiles().get(old, {})
        changes = [(["conventions", "profiles", new], None)]
        changes += [(["conventions", "profiles", new, k], v) for k, v in values.items()]
        changes.append((["conventions", "profiles", old], None))
        if self.current_name() == old:
            changes.append((["conventions", "profile"], new))
        return self._write(changes, translate("Profiles", "已改名為「{0}」。").format(new))

    def delete_profile(self, name):
        changes = [(["conventions", "profiles", name], None)]
        if self.current_name() == name:
            changes.append((["conventions", "profile"], None))
        return self._write(changes, translate("Profiles", "已刪除「{0}」。").format(name))

    def pick_export(self, parent, name):
        wd = getattr(self.win, "workdir", None)
        chosen = filedlg.file_save(
            parent,
            title=translate("Profiles", "匯出 Profile"),
            folder=str(wd.path) if wd is not None and wd.path is not None else None,
            client_guid=EXPORT_GUID,
            filters=[(translate("Profiles", "慣例 Profile"), ["*.toml"])],
            file_name=f"{name}.toml",
            default_extension="toml",
        )
        return Path(chosen[0]) if chosen else None

    def pick_import(self, parent):
        chosen = filedlg.file_open(
            parent,
            title=translate("Profiles", "匯入 Profile"),
            client_guid=EXPORT_GUID,
            filters=[(translate("Profiles", "慣例 Profile"), ["*.toml"])],
        )
        return Path(chosen[0]) if chosen else None

    def export_profile(self, name, parent=None):
        """匯出：只含那一個表的 TOML，寫到工作目錄（經沙箱）。"""
        wd = getattr(self.win, "workdir", None)
        if wd is None or not wd.usable:
            self._say(translate("Profiles", "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。"))
            return False
        path = self.pick_export(parent or self.win, name)
        if path is None:
            return False
        text = profile_toml(name, self.profiles().get(name, {}))
        try:
            karastella.write_files(str(wd.path), [(str(path), text.encode("utf-8"))], self.win.document.config_dir)
        except karastella.SaveFailed as e:
            from karastella_qt.texts import code_text

            self._say(code_text(e.args[0] if e.args else "io.write_failed", {"path": str(path)}))
            return False
        self._say(translate("Profiles", "已匯出到 {0}").format(path.name))
        return True

    def import_profiles(self, parent=None):
        """匯入：先驗證格式與大小上限；同名時詢問。回傳匯入的名稱。"""
        path = self.pick_import(parent or self.win)
        if path is None:
            return []
        try:
            got = self.settings.read_profile_file(path)
        except OSError as e:
            from karastella_qt.texts import code_text

            self._say(code_text(e.args[0] if e.args else "io.read_failed", {"path": str(path)}))
            return []
        if not got:
            self._say(translate("Profiles", "此檔案中沒有可用的慣例 Profile。"))
            return []
        done = []
        for name, values in got.items():
            if not self._check_name(name):
                continue
            if name in self.profiles() and not self.confirm(
                parent or self.win, translate("Profiles", "取代 Profile"), translate("Profiles", "「{0}」已經存在。要取代嗎？").format(name)
            ):
                continue
            changes = [(["conventions", "profiles", name], None)] + [(["conventions", "profiles", name, k], v) for k, v in values.items()]
            if self._write(changes, ""):
                done.append(name)
        if done:
            self._say(translate("Profiles", "匯入了 {0} 個 Profile。").format(len(done)))
        return done

    def manage(self):
        if self.settings is not None:
            self.run(ManageDialog(self))

    def fill_menu(self, menu):
        """子選單最上面的清單（動態，不設助記符；名稱的 & 寫成 &&）。"""
        for a in list(self.group.actions()):
            self.group.removeAction(a)
            menu.removeAction(a)
            a.deleteLater()
        for a in list(menu.actions()):
            if a.objectName() == "conventions.profiles.separator":
                menu.removeAction(a)
        if self.settings is None:
            return
        first = menu.actions()[0] if menu.actions() else None
        current = self.current_name()
        added = []
        for name in self.names():
            a = QAction(translate("Profiles", "預設（內建）") if name == DEFAULT else name.replace("&", "&&"), menu)
            a.setObjectName(f"conventions.profile.{name}")
            a.setCheckable(True)
            a.setChecked(name == current)
            a.triggered.connect(lambda _c=False, n=name: self.apply(n))
            self.group.addAction(a)
            added.append(a)
        for a in added:
            menu.insertAction(first, a)
        sep = menu.insertSeparator(first)
        sep.setObjectName("conventions.profiles.separator")
