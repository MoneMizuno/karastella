"""歌詞 ▸ 讀音 ▸ 我的讀音表…（design/auto-reading §2.5；藍圖 bp-reading-table；PV-461～PV-464）。

- 讀音自動推測學到的讀音（你在預覽裡改過、或從候選挑了第一個以外的）與你自己加的，所有歌共用；存在設定資料夾的
  `dictionary/readings.json`，經設定模組讀寫（`karastella_qt.settings`）。
- 搜尋寫法或讀音、照「怎麼來的」篩；五欄：寫法、讀音、怎麼來的、用在幾首、最後一次。
- 新增、編輯（只改讀音，紀錄照舊）、刪除（先確認，預設按鈕是取消）、匯入（UTF-8 的 TSV，先預覽新增／已有／略過）、
  匯出（只能存在工作目錄）。**改了立即寫檔**，和選項的確定／取消無關（對話框上方寫明）。
- 壞檔：當作空的、不覆寫，上方說明並提供「清除…」（把壞檔改名保留、從空的開始）；較新版本存的：只能看。
- 對話框怎麼問可以換掉（測試用 `ReadingTable.run`、`confirm`、`ask_pair`、`pick_import`、`pick_export`）。
"""

from datetime import timezone
from pathlib import Path

import karastella
from karastella_qt import filedlg, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QKeySequence
from PySide6.QtWidgets import (
    QAbstractItemView,
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QFormLayout,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QMenu,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
)

MAX_ENTRIES = 20_000
EXPORT_GUID = 0x6B6F746F_6E6F_6861_0008_000000000002
HOWS = ("edited", "picked", "added", "imported")


def how_text(how):
    return {
        "edited": translate("ReadingTable", "您修改的"),
        "picked": translate("ReadingTable", "從候選中選取的"),
        "added": translate("ReadingTable", "您新增的"),
        "imported": translate("ReadingTable", "匯入的"),
    }.get(how, how)


def local_date(stamp):
    """`2000-01-01T12:00:00Z`（UTC）→ 本機的日期 `2000-01-01`；看不懂的回空字串。"""
    from datetime import datetime

    try:
        return datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).astimezone().strftime("%Y-%m-%d")
    except (TypeError, ValueError):
        return ""


def refusal_text(code):
    """`Settings.readings_check` 的原因代碼 → 說明。"""
    return {
        "bad_surface": translate("ReadingTable", "寫法須包含漢字，最多 32 個字，不得包含空白。"),
        "empty": translate("ReadingTable", "請輸入讀音。"),
        "not_kana": translate("ReadingTable", "讀音僅可使用假名（平假名、片假名、長音符號）。"),
        "same_as_surface": translate("ReadingTable", "讀音與寫法相同，不需記錄。"),
        "too_long": translate("ReadingTable", "讀音過長（每個漢字最多 6 個假名）。"),
    }.get(code, code)


class PairDialog(Dialog):
    """新增或編輯一筆：寫法（編輯時不能改）與讀音；不合規則時說明、「確定」不能按。"""

    def __init__(self, parent, title, surface="", reading="", surface_editable=True):
        super().__init__(parent)
        self.setObjectName("dialog.readingPair")
        self.setWindowTitle(title)
        form = QFormLayout(self)
        self.surface = QLineEdit(surface)
        self.surface.setObjectName("readingPair.surface")
        self.surface.setReadOnly(not surface_editable)
        self.reading = QLineEdit(reading)
        self.reading.setObjectName("readingPair.reading")
        s_label = QLabel(translate("ReadingTable", "寫法(&S)："))
        s_label.setBuddy(self.surface)
        r_label = QLabel(translate("ReadingTable", "讀音(&R)："))
        r_label.setBuddy(self.reading)
        form.addRow(s_label, self.surface)
        form.addRow(r_label, self.reading)
        self.why = QLabel()
        self.why.setObjectName("readingPair.why")
        self.why.setWordWrap(True)
        form.addRow(self.why)
        self.box = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        self.box.accepted.connect(self.accept)
        self.box.rejected.connect(self.reject)
        form.addRow(self.box)
        self.surface.textChanged.connect(self._check)
        self.reading.textChanged.connect(self._check)
        (self.reading if not surface_editable else self.surface).setFocus()
        self._check()

    def values(self):
        return self.surface.text().strip(), self.reading.text().strip()

    def _check(self):
        from karastella_qt.settings import Settings

        s, r = self.values()
        code = Settings.readings_check(s, r) if (s or r) else "empty"
        self.why.setText("" if code is None or not (s or r) else refusal_text(code))
        self.box.button(QDialogButtonBox.StandardButton.Ok).setEnabled(code is None)


class TableDialog(Dialog):
    def __init__(self, owner):
        super().__init__(owner.win)
        self.owner = owner
        self.entries = []
        self.readonly = False
        self.setObjectName("dialog.readingTable")
        self.setWindowTitle(translate("ReadingTable", "我的讀音表"))
        col = QVBoxLayout(self)
        self.banner = QLabel()
        self.banner.setObjectName("readingTable.banner")
        self.banner.setWordWrap(True)
        self.banner.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.banner)
        self.clear_button = QPushButton(translate("ReadingTable", "清除…(&C)"))
        self.clear_button.setObjectName("readingTable.clear")
        self.clear_button.setAutoDefault(False)
        self.clear_button.clicked.connect(self.clear_all)
        col.addWidget(self.clear_button, 0, Qt.AlignmentFlag.AlignLeft)
        top = QHBoxLayout()
        self.search = QLineEdit()
        self.search.setObjectName("readingTable.search")
        self.search.setPlaceholderText(translate("ReadingTable", "搜尋寫法或讀音…"))
        self.search.setClearButtonEnabled(True)
        self.search.textChanged.connect(lambda _t: self.refill())
        top.addWidget(self.search, 1)
        how_label = QLabel(translate("ReadingTable", "來源(&H)："))
        self.how = QComboBox()
        self.how.setObjectName("readingTable.how")
        self.how.addItem(translate("ReadingTable", "全部"), "")
        for h in HOWS:
            self.how.addItem(how_text(h), h)
        how_label.setBuddy(self.how)
        self.how.currentIndexChanged.connect(lambda _i: self.refill())
        top.addWidget(how_label)
        top.addWidget(self.how)
        top.addStretch(1)
        self.count = QLabel()
        self.count.setObjectName("readingTable.count")
        top.addWidget(self.count)
        col.addLayout(top)
        self.table = hinted(QTableWidget(0, 5))
        self.table.setObjectName("readingTable.table")
        self.table.setHorizontalHeaderLabels(
            [
                translate("ReadingTable", "寫法"),
                translate("ReadingTable", "讀音"),
                translate("ReadingTable", "來源"),
                translate("ReadingTable", "使用於"),
                translate("ReadingTable", "上次使用"),
            ]
        )
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.verticalHeader().setVisible(False)
        header = self.table.horizontalHeader()
        # 欄寬照藍圖 bp-reading-table（寫法、讀音、怎麼來的各約 170、用在約 110，最後一次填滿）；可以拉
        for c, w in enumerate((170, 170, 170, 110)):
            header.resizeSection(c, w)
        header.setSectionResizeMode(4, QHeaderView.ResizeMode.Stretch)
        self.table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.table.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.table.viewport().mapToGlobal(pos)))
        self.table.itemSelectionChanged.connect(self._update)
        self.table.itemActivated.connect(lambda _i: self.edit_current())
        col.addWidget(self.table, 1)
        note = QLabel(
            translate(
                "ReadingTable",
                "此處的變更會立即儲存，與選項的確定／取消無關。您在讀音自動推測的預覽中修改過的讀音，或從候選中選取第一個以外的讀音，會記錄於此，"
                "所有歌曲共用；在其他歌曲中會排在候選第一位，預設不勾選，同一首則直接套用。",
            )
        )
        note.setWordWrap(True)
        note.setObjectName("readingTable.note")
        col.addWidget(note)
        row = QHBoxLayout()
        self.buttons = {}
        for key, text in (
            ("add", translate("ReadingTable", "新增…(&N)")),
            ("edit", translate("ReadingTable", "編輯…(&E)")),
            ("delete", translate("ReadingTable", "刪除(&D)")),
            ("import", translate("ReadingTable", "匯入…(&I)")),
            ("export", translate("ReadingTable", "匯出…(&X)")),
        ):
            b = QPushButton(text)
            b.setObjectName(f"readingTable.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(getattr(self, key + "_current"))
            row.addWidget(b)
            self.buttons[key] = b
        row.addStretch(1)
        close = QPushButton(translate("ReadingTable", "關閉"))
        close.setObjectName("readingTable.close")
        close.setDefault(True)
        close.clicked.connect(self.accept)
        row.addWidget(close)
        col.addLayout(row)
        # 鍵盤：Delete＝刪除（清單有焦點時；F2、Enter＝編輯走 itemActivated 與快捷鍵）
        for keys, slot in ((QKeySequence.StandardKey.Delete, self.delete_current), (QKeySequence(Qt.Key.Key_F2), self.edit_current)):
            a = QAction(self.table)
            a.setShortcut(keys if isinstance(keys, QKeySequence) else QKeySequence(keys))
            a.setShortcutContext(Qt.ShortcutContext.WidgetShortcut)
            a.triggered.connect(slot)
            self.table.addAction(a)
        self.reload()
        self.resize(760, 520)

    # ── 資料

    def reload(self, select=None):
        entries, corrupt, newer, _diags = self.owner.settings.readings()
        self.entries = entries
        self.readonly = corrupt or newer
        if corrupt:
            self.banner.setText(
                translate("ReadingTable", "讀音表檔案已毀損：已視為空白，不會覆寫。按「清除…」會將毀損的檔案重新命名並保留，再從空白重新開始。")
            )
        elif newer:
            self.banner.setText(translate("ReadingTable", "此讀音表由較新版本的 {app} 儲存：僅供檢視，無法修改。"))
        else:
            self.banner.setText("")
        self.banner.setVisible(corrupt or newer)
        self.clear_button.setVisible(corrupt)
        self.refill(select)

    def visible_entries(self):
        q = self.search.text().strip()
        how = self.how.currentData()
        out = [e for e in self.entries if (not how or e["how"] == how) and (not q or q in e["surface"] or q in e["reading"])]
        # 最後一次用到的在前（同時間照寫法）
        out.sort(key=lambda e: (e["surface"], e["reading"]))
        return sorted(out, key=lambda e: e.get("last") or "", reverse=True)

    def refill(self, select=None):
        rows = self.visible_entries()
        self.table.setSortingEnabled(False)
        self.table.setRowCount(len(rows))
        chosen_row = None
        for i, e in enumerate(rows):
            songs = e.get("songs", 0)
            cells = (
                e["surface"],
                e["reading"],
                how_text(e["how"]),
                translate("ReadingTable", "{0} 首").format(songs) if songs else "—",
                local_date(e.get("last")) or "—",
            )
            for c, text in enumerate(cells):
                item = QTableWidgetItem(text)
                if c == 0:
                    item.setData(Qt.ItemDataRole.UserRole, (e["surface"], e["reading"]))
                self.table.setItem(i, c, item)
            if select == (e["surface"], e["reading"]):
                chosen_row = i
        if chosen_row is not None:
            self.table.selectRow(chosen_row)
        self.count.setText(translate("ReadingTable", "{0} 筆（上限 {1}）").format(f"{len(self.entries):,}", f"{MAX_ENTRIES:,}"))
        self._update()

    def chosen(self):
        rows = self.table.selectionModel().selectedRows() if self.table.selectionModel() else []
        if not rows:
            return None
        item = self.table.item(rows[0].row(), 0)
        return None if item is None else item.data(Qt.ItemDataRole.UserRole)

    def _update(self):
        has = self.chosen() is not None
        self.buttons["add"].setEnabled(not self.readonly)
        self.buttons["import"].setEnabled(not self.readonly)
        self.buttons["edit"].setEnabled(has and not self.readonly)
        self.buttons["delete"].setEnabled(has and not self.readonly)
        self.buttons["export"].setEnabled(bool(self.entries))

    def build_context_menu(self):
        """右鍵：編輯…／刪除 ― 新增… ― 匯入…／匯出…。"""
        menu = QMenu(self)
        for group in (("edit", "delete"), ("add",), ("import", "export")):
            if menu.actions():
                menu.addSeparator()
            for key in group:
                b = self.buttons[key]
                a = QAction(b.text(), menu)
                a.setObjectName(f"readingTable.menu.{key}")
                a.setEnabled(b.isEnabled())
                a.triggered.connect(getattr(self, key + "_current"))
                menu.addAction(a)
        return menu

    # ── 動作（改了立即寫檔）

    def _failed(self, saved):
        if saved.ok:
            return False
        if saved.code == "settings.invalid_value":
            self.owner.say(translate("ReadingTable", "我的讀音表滿了（上限 {0} 筆，每個寫法 8 個讀音）。").format(f"{MAX_ENTRIES:,}"))
        else:
            from karastella_qt.texts import code_text

            self.owner.say(code_text(saved.code, {}))
        return True

    def add_current(self):
        if self.readonly:
            return
        got = self.owner.ask_pair(self, translate("ReadingTable", "新增讀音"), "", "", True)
        if not got:
            return
        saved, added = self.owner.settings.readings_add(*got)
        if self._failed(saved):
            return
        if not added:
            self.owner.say(translate("ReadingTable", "「{0}」讀作「{1}」已在表中。").format(*got))
        self.reload(select=got)

    def edit_current(self):
        key = self.chosen()
        if key is None or self.readonly:
            return
        surface, old = key
        got = self.owner.ask_pair(self, translate("ReadingTable", "編輯讀音"), surface, old, False)
        if not got or got[1] == old:
            return
        saved, done = self.owner.settings.readings_replace(surface, old, got[1])
        if self._failed(saved):
            return
        if not done:
            self.owner.say(translate("ReadingTable", "這一筆已不在表中（可能已在其他視窗刪除）。"))
        self.reload(select=(surface, got[1]))

    def delete_current(self):
        key = self.chosen()
        if key is None or self.readonly:
            return
        if not self.owner.confirm(
            self, translate("ReadingTable", "刪除讀音"), translate("ReadingTable", "要從我的讀音表刪除「{0}」讀「{1}」嗎？").format(*key)
        ):
            return
        if self._failed(self.owner.settings.readings_remove(*key)):
            return
        self.reload()

    def clear_all(self):
        if not self.owner.confirm(
            self, translate("ReadingTable", "清除讀音表"), translate("ReadingTable", "要清除整份讀音表嗎？毀損的檔案將重新命名並保留。")
        ):
            return
        saved, kept = self.owner.settings.readings_clear()
        if self._failed(saved):
            return
        if kept:
            self.owner.say(translate("ReadingTable", "已將毀損的讀音表重新命名並保留為 {0}。").format(Path(kept).name))
        self.reload()

    def import_current(self):
        if self.readonly:
            return
        path = self.owner.pick_import(self)
        if path is None:
            return
        try:
            rows, bad = self.owner.settings.readings_read_tsv(path)
        except OSError as e:
            from karastella_qt.texts import code_text

            self.owner.say(code_text(e.args[0] if e.args else "io.read_failed", {"path": str(path)}))
            return
        if not rows:
            self.owner.say(translate("ReadingTable", "此檔案中沒有可用的讀音（格式為每行「寫法<Tab>讀音」）。"))
            return
        added, existing, full = self.owner.settings.readings_preview_import(rows)
        text = translate("ReadingTable", "新增 {0} 筆、已經有 {1} 筆、表滿了略過 {2} 筆。").format(added, existing, full)
        if bad:
            shown = "、".join(str(n) for n in bad[:10]) + ("…" if len(bad) > 10 else "")
            text += "\n" + translate("ReadingTable", "不合規則、略過的行：{0}").format(shown)
        if added == 0:
            self.owner.say(text.replace("\n", " "))
            return
        if not self.owner.confirm(self, translate("ReadingTable", "匯入讀音"), text + "\n\n" + translate("ReadingTable", "要匯入嗎？")):
            return
        saved, (added, _existing, full) = self.owner.settings.readings_import(rows)
        if self._failed(saved):
            return
        self.owner.say(translate("ReadingTable", "已匯入 {0} 筆。").format(added))
        self.reload()

    def export_current(self):
        self.owner.export_table(self)


class ReadingTable(QObject):
    run = staticmethod(lambda d: d.exec())
    confirm = staticmethod(
        lambda parent, title, text: plain.confirm(
            parent,
            title,
            text,
            {
                translate("ReadingTable", "刪除讀音"): translate("ReadingTable", "刪除(&D)"),
                translate("ReadingTable", "清除讀音表"): translate("ReadingTable", "清除(&C)"),
            }.get(title, translate("ReadingTable", "匯入(&I)")),
            translate("ReadingTable", "取消"),
        )
    )

    @staticmethod
    def ask_pair(parent, title, surface, reading, surface_editable):
        d = PairDialog(parent, title, surface, reading, surface_editable)
        return d.values() if d.exec() == QDialog.DialogCode.Accepted else None

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.settings = settings
        self.dialog = None
        a = registry.action("lyric.reading.table")
        a.triggered.connect(self.open)
        a.setEnabled(settings is not None)

    def say(self, text, ms=6000):
        self.win.statusBar().showMessage(text, ms)

    def open(self):
        if self.settings is None:
            return
        self.dialog = TableDialog(self)
        self.run(self.dialog)

    def pick_import(self, parent):
        chosen = filedlg.file_open(
            parent,
            title=translate("ReadingTable", "匯入讀音"),
            client_guid=EXPORT_GUID,
            filters=[(translate("ReadingTable", "讀音表（TSV）"), ["*.tsv", "*.txt"])],
        )
        return Path(chosen[0]) if chosen else None

    def pick_export(self, parent):
        wd = getattr(self.win, "workdir", None)
        chosen = filedlg.file_save(
            parent,
            title=translate("ReadingTable", "匯出讀音"),
            folder=str(wd.path) if wd is not None and wd.path is not None else None,
            client_guid=EXPORT_GUID,
            filters=[(translate("ReadingTable", "讀音表（TSV）"), ["*.tsv"])],
            file_name=translate("ReadingTable", "我的讀音表") + ".tsv",
            default_extension="tsv",
        )
        return Path(chosen[0]) if chosen else None

    def export_table(self, parent=None):
        """匯出：UTF-8 的 TSV，寫到工作目錄（經沙箱）。"""
        wd = getattr(self.win, "workdir", None)
        if wd is None or not wd.usable:
            self.say(translate("ReadingTable", "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。"))
            return False
        path = self.pick_export(parent or self.win)
        if path is None:
            return False
        text = self.settings.readings_export_tsv()
        try:
            karastella.write_files(str(wd.path), [(str(path), text.encode("utf-8"))], self.win.document.config_dir)
        except karastella.SaveFailed as e:
            from karastella_qt.texts import code_text

            self.say(code_text(e.args[0] if e.args else "io.write_failed", {"path": str(path)}))
            return False
        self.say(translate("ReadingTable", "已匯出到 {0}").format(path.name))
        return True
