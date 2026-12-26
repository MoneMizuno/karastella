"""影響預覽（design/dialogs §2 的共用樣式）：會改到你已經做好的東西之前，先列出改哪幾行、改前改後、會丟什麼。

- 一列一項：行、位置、改前、改後、結果（留著／會丟／修改／要你選）、丟什麼、你的選擇。
- 「只看會丟的(L)」預設不勾。預設按鈕是「取消」；套用的按鈕寫明會丟幾個時間，沒有會丟的寫改了幾處。
- 鍵盤：↑↓ 移動、Enter 跳至位置（清單自己處理，不會按到套用）、Space 切換勾選；雙擊一列同樣跳至位置，
  對話框不關閉；Menu 鍵、右鍵叫出 D1：跳至位置 ― 這一列的勾選或選值 ▸（只在該列有時）― 全部勾選／全部取消勾選
  （清單有能勾的列時；清單不分區，所以沒有收合／展開）― 只看會丟的 ☑ ― 複製／複製清單。
- 「你的選擇」欄可以是勾選（例：改字時的「保留這個時間」，tap-flow §6.1）：列的 `check` 是 (鍵, 勾著沒)，
  改了就呼叫 `on_check(鍵, 勾著沒)`，由指令重算、`set_rows` 換內容。也可以是幾個選項選一個（例：修復逆序的
  改這一個／改前一個／清除／不處理，dialogs §8）：列的 `options` 是 [(值, 文字, 能不能選)]、`option` 是目前的值，
  改了呼叫 `on_check(鍵, 值)`（鍵在 `check` 的位置放 `key`）；Space 換到下一個能選的。
- 對話框上方可以放指令自己的選項（例：依規則重切的「手動調整過的行也重切」）；改了選項由指令重算、`set_rows` 換內容。
"""

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, Qt, QTimer
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QHBoxLayout,
    QLabel,
    QMenu,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

COLUMNS = 7
LOSES, MODIFIED, CHOOSE, SKIPPED = "loses", "modified", "choose", "skipped"


def result_text(kind):
    return {
        LOSES: translate("Impact", "⚠ 將捨棄"),
        MODIFIED: translate("Impact", "修改"),
        CHOOSE: translate("Impact", "◆ 需要選擇"),
        SKIPPED: translate("Impact", "略過"),
    }.get(kind, kind)


class ImpactPreview(Dialog):
    CONFIRM = True
    """`rows`：dict 的清單——line、where、before、after、result（LOSES／MODIFIED／CHOOSE）、lost、choice、jump。
    `jump(target)`：跳至位置（`jump` 欄的值）。"""

    def __init__(self, win, title, jump=None, options=None, on_check=None):
        super().__init__(win)
        self._on_check = on_check
        self._filling = False
        self.setObjectName("dialog.impact")
        self.setWindowTitle(translate("Impact", "{0}（預覽）").format(title))
        self._jump = jump
        self.rows = []
        col = QVBoxLayout(self)
        if options is not None:
            col.addWidget(options)
        top = QHBoxLayout()
        self.summary = QLabel()
        self.summary.setObjectName("impact.summary")
        self.summary.setWordWrap(True)
        top.addWidget(self.summary, 1)
        self.only_losses = QCheckBox(translate("Impact", "只看將捨棄的(&L)"))
        self.only_losses.setObjectName("impact.onlyLosses")
        self.only_losses.toggled.connect(self._filter)
        top.addWidget(self.only_losses)
        col.addLayout(top)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("impact.list")
        self.tree.setRootIsDecorated(False)
        self.tree.setUniformRowHeights(True)
        self.tree.setHeaderLabels(
            [
                translate("Impact", "行"),
                translate("Impact", "位置"),
                translate("Impact", "改前"),
                translate("Impact", "改後"),
                translate("Impact", "結果"),
                translate("Impact", "捨棄項目"),
                translate("Impact", "您的選擇"),
            ]
        )
        self.tree.itemDoubleClicked.connect(lambda *_: self.jump_current())
        self.tree.itemChanged.connect(self._changed)
        self.tree.installEventFilter(self)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(self._menu)
        col.addWidget(self.tree, 1)
        hint = QLabel(translate("Impact", "↑↓ 移動　Enter 跳至位置　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原"))
        hint.setObjectName("impact.hint")
        col.addWidget(hint)
        buttons = QHBoxLayout()
        self._buttons = buttons
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Impact", "取消"))
        self.cancel.setObjectName("impact.cancel")
        self.cancel.clicked.connect(self.reject)
        self.apply_button = QPushButton()
        self.apply_button.setObjectName("impact.apply")
        self.apply_button.clicked.connect(self.accept)
        # 預設按鈕是「取消」（dialogs §1）
        self.apply_button.setAutoDefault(False)
        self.cancel.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.apply_button)
        col.addLayout(buttons)
        self.resize(820, 420)

    def add_button(self, button):
        """多一個按鈕（排在「取消」前面；例：自動均分的「只補沒有時間的」）。"""
        self._buttons.insertWidget(1, button)
        button.setAutoDefault(False)

    def set_rows(self, rows, summary, losses, count=None):
        """換內容：`summary` 寫在上方，`losses`＝會丟的時間個數（套用的按鈕照它寫）；`count`＝會改幾處（沒給時是列數）。"""
        current = self.tree.indexOfTopLevelItem(self.tree.currentItem()) if self.tree.currentItem() else 0
        self.rows = rows
        self._filling = True
        self.tree.clear()
        for r in rows:
            item = QTreeWidgetItem([str(r["line"]), r["where"], r["before"], r["after"], result_text(r["result"]), r["lost"], r["choice"]])
            item.setData(0, Qt.ItemDataRole.UserRole, r)
            if r.get("check") is not None:
                item.setFlags(item.flags() | Qt.ItemFlag.ItemIsUserCheckable)
                item.setCheckState(6, Qt.CheckState.Checked if r["check"][1] else Qt.CheckState.Unchecked)
            else:
                # QTreeWidgetItem 預設就能勾：沒有選項的列拿掉
                item.setFlags(item.flags() & ~Qt.ItemFlag.ItemIsUserCheckable)
            self.tree.addTopLevelItem(item)
            if r.get("options"):
                self.tree.setItemWidget(item, 6, self._combo(r))
        self._filling = False
        for i in range(COLUMNS):
            self.tree.resizeColumnToContents(i)
        if self.tree.topLevelItemCount():
            self.tree.setCurrentItem(self.tree.topLevelItem(min(max(0, current), self.tree.topLevelItemCount() - 1)))
        self.summary.setText(summary)
        n = len(rows) if count is None else count
        # 會捨棄的分項寫（dialogs §2）：幾個時間、幾份讀音（列的 `readings`）
        readings = sum(r.get("readings", 0) for r in rows)
        gone = [translate("Impact", "{0} 個時間").format(losses)] if losses else []
        gone += [translate("Impact", "{0} 份讀音").format(readings)] if readings else []
        self.apply_button.setText(
            translate("Impact", "套用（將捨棄 {0}）(&A)").format(translate("Impact", "、").join(gone))
            if gone
            else translate("Impact", "套用（改 {0} 處）(&A)").format(n)
        )
        self.apply_button.setEnabled(bool(rows) and n > 0)
        self._filter()

    def _combo(self, r):
        box = QComboBox()
        box.setObjectName("impact.option")
        model = box.model()
        for k, (value, text, ok) in enumerate(r["options"]):
            box.addItem(text, value)
            if not ok:
                model.item(k).setEnabled(False)
        box.setCurrentIndex(max(0, box.findData(r["option"])))
        key = r["key"]

        def chosen(i):
            value = box.itemData(i)
            if self._on_check is not None and value != r["option"]:
                # 重算會清掉清單（連這個選單一起刪掉）：排到下一輪
                QTimer.singleShot(0, self, lambda: self._on_check(key, value))

        box.activated.connect(chosen)
        return box

    def _filter(self):
        only = self.only_losses.isChecked()
        for i in range(self.tree.topLevelItemCount()):
            item = self.tree.topLevelItem(i)
            r = item.data(0, Qt.ItemDataRole.UserRole)
            item.setHidden(only and r["result"] != LOSES)

    def _changed(self, item, column):
        if self._filling or column != 6 or self._on_check is None:
            return
        r = item.data(0, Qt.ItemDataRole.UserRole)
        if r.get("check") is not None:
            key, on = r["check"][0], item.checkState(6) == Qt.CheckState.Checked
            # 重算會清掉清單（連這一列一起刪掉）：不能在這一列自己的訊號裡做，排到下一輪
            QTimer.singleShot(0, self, lambda: self._on_check(key, on))

    def toggle_current(self):
        item = self.tree.currentItem()
        if item is None:
            return
        r = item.data(0, Qt.ItemDataRole.UserRole)
        if r.get("options"):
            # 換到下一個能選的選項
            values = [v for v, _t, ok in r["options"] if ok]
            if values and self._on_check is not None:
                at = values.index(r["option"]) if r["option"] in values else -1
                value = values[(at + 1) % len(values)]
                QTimer.singleShot(0, self, lambda: self._on_check(r["key"], value))
            return
        if not (item.flags() & Qt.ItemFlag.ItemIsUserCheckable):
            return
        on = item.checkState(6) == Qt.CheckState.Checked
        item.setCheckState(6, Qt.CheckState.Unchecked if on else Qt.CheckState.Checked)

    def jump_current(self):
        item = self.tree.currentItem()
        if item is None or self._jump is None:
            return
        target = item.data(0, Qt.ItemDataRole.UserRole).get("jump")
        if target is not None:
            self._jump(target)

    def copy_current(self):
        item = self.tree.currentItem()
        if item is not None:
            QGuiApplication.clipboard().setText("\t".join(item.text(i) for i in range(COLUMNS)))

    def copy_list(self):
        """看得到的列（照「只看會丟的」），第一行是欄名。"""
        header = self.tree.headerItem()
        lines = ["\t".join(header.text(i) for i in range(COLUMNS))]
        for i in range(self.tree.topLevelItemCount()):
            item = self.tree.topLevelItem(i)
            if not item.isHidden():
                lines.append("\t".join(item.text(c) for c in range(COLUMNS)))
        QGuiApplication.clipboard().setText("\n".join(lines))

    def set_all_checks(self, on):
        """全部勾選／全部取消勾選：只改狀態不同的列，一次排到下一輪逐列重算。"""
        keys = [r["check"][0] for r in self.rows if r.get("check") is not None and bool(r["check"][1]) != on]
        if not keys or self._on_check is None:
            return

        def run():
            for key in keys:
                self._on_check(key, on)

        QTimer.singleShot(0, self, run)

    def build_context_menu(self):
        """D1：跳至位置 ― 這一列的勾選或選值 ▸ ― 全部勾選／全部取消勾選 ― 只看會丟的 ☑ ― 複製／複製清單。"""
        menu = QMenu(self)
        item = self.tree.currentItem()
        r = item.data(0, Qt.ItemDataRole.UserRole) if item is not None else None

        def act(name, text, slot, enabled=True):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(enabled)
            a.triggered.connect(slot)
            menu.addAction(a)
            return a

        act("impact.jump", translate("Impact", "跳至位置(&J)"), self.jump_current, r is not None and r.get("jump") is not None)
        if r is not None and (r.get("check") is not None or r.get("options")):
            menu.addSeparator()
            if r.get("options"):
                sub = menu.addMenu(translate("Impact", "選值(&V)"))
                sub.setObjectName("impact.menu.option")
                for value, text, ok in r["options"]:
                    a = QAction(text.replace("&", "&&"), sub)
                    a.setCheckable(True)
                    a.setChecked(value == r["option"])
                    a.setEnabled(ok and self._on_check is not None)
                    a.triggered.connect(lambda _c=False, v=value, key=r["key"]: QTimer.singleShot(0, self, lambda: self._on_check(key, v)))
                    sub.addAction(a)
            else:
                a = act("impact.toggle", r["choice"].replace("&", "&&"), lambda _c=False: self.toggle_current())
                a.setCheckable(True)
                a.setChecked(item.checkState(6) == Qt.CheckState.Checked)
        if any(x.get("check") is not None for x in self.rows):
            menu.addSeparator()
            act("impact.checkAll", translate("Impact", "全部勾選(&A)"), lambda: self.set_all_checks(True))
            act("impact.uncheckAll", translate("Impact", "全部取消勾選(&N)"), lambda: self.set_all_checks(False))
        menu.addSeparator()
        only = act("impact.menu.onlyLosses", translate("Impact", "只看將捨棄的(&L)"), lambda on: self.only_losses.setChecked(on))
        only.setCheckable(True)
        only.setChecked(self.only_losses.isChecked())
        menu.addSeparator()
        act("impact.copy", translate("Impact", "複製(&C)"), self.copy_current, r is not None)
        act("impact.copyList", translate("Impact", "複製清單(&T)"), self.copy_list, bool(self.rows))
        return menu

    def _menu(self, pos):
        self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos))

    def eventFilter(self, obj, e):
        if obj is self.tree and e.type() == QEvent.Type.ShortcutOverride and e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Space):
            # 清單自己的鍵：不讓主視窗的快捷鍵（例：Space 播放／暫停）先拿走
            e.accept()
            return True
        if obj is self.tree and e.type() == QEvent.Type.KeyPress and e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            # Enter 在清單上是「跳至位置」，不按到套用（dialogs §2）
            self.jump_current()
            return True
        if obj is self.tree and e.type() == QEvent.Type.KeyPress and e.key() == Qt.Key.Key_Space:
            self.toggle_current()
            return True
        return super().eventFilter(obj, e)
