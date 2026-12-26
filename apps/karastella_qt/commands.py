"""指令註冊表（design/studio-ui §1.8）。

每個指令依 ID 只建一個 QAction；選單、右鍵選單、工具列、快捷鍵編輯器都引用同一個，文字也相同。
文字來自選單目錄（例：`karastella_studio.menus`，已經翻好）；還沒做的指令不登錄，也就不出現在選單。
"""

from dataclasses import dataclass

from PySide6.QtCore import QObject
from PySide6.QtGui import QAction, QKeySequence


@dataclass(frozen=True)
class Command:
    id: str
    # QKeySequence.StandardKey、文字（Qt 的按鍵序列格式）或幾個文字的 tuple；None＝沒有快捷鍵
    shortcut: object = None
    role: QAction.MenuRole = QAction.MenuRole.NoRole
    # 狀態列的說明（已翻好的字串）
    tip: str = ""
    checkable: bool = False


class Action(QAction):
    """一個指令。各模組照文件的狀態叫 `setEnabled`；`hold(True)` 期間（原始碼模式）一律不能按，但照樣記下各模組要的狀態，
    `hold(False)` 之後就是最後要的那一個。"""

    def __init__(self, text, parent=None):
        super().__init__(text, parent)
        self._wanted, self._held = True, False

    def setEnabled(self, on):
        self._wanted = bool(on)
        if not self._held:
            super().setEnabled(self._wanted)

    def wanted(self):
        """各模組最後要的狀態（`hold` 期間也看得到）。"""
        return self._wanted

    def hold(self, on):
        self._held = bool(on)
        super().setEnabled(self._wanted and not self._held)


class Registry(QObject):
    """ID → QAction。`action(id)` 每次都回同一個物件。`texts`：指令 ID → 選單文字（照目錄、已翻好）。"""

    def __init__(self, texts, parent=None):
        super().__init__(parent)
        self._texts = texts
        self._commands = {}
        self._actions = {}

    def register(self, command):
        if command.id in self._commands:
            raise ValueError(f"指令 ID 重複：{command.id}")
        if command.id not in self._texts:
            raise ValueError(f"指令 {command.id} 不在選單目錄裡（先加進目錄、定三語的文字與助記符）")
        self._commands[command.id] = command
        a = Action(self._texts[command.id], self)
        a.setObjectName(command.id)
        # macOS 依 menuRole 移動項目；一律明確設定（studio-ui §2.3）
        a.setMenuRole(command.role)
        if isinstance(command.shortcut, QKeySequence.StandardKey):
            a.setShortcuts(command.shortcut)
        elif isinstance(command.shortcut, tuple):
            a.setShortcuts([QKeySequence(k) for k in command.shortcut])
        elif command.shortcut:
            a.setShortcut(QKeySequence(command.shortcut))
        if command.tip:
            a.setStatusTip(command.tip)
        a.setCheckable(command.checkable)
        self._actions[command.id] = a
        return a

    def action(self, id):
        return self._actions[id]

    def surface(self, id, *widgets):
        """指令面的指令（studio-ui §4.1）：快捷鍵只在 `widgets` 本身有焦點時作用（`Qt.WidgetShortcut`）。

        不用 `WidgetWithChildrenShortcut`：那會連原地編輯框一起算，改字時動到時間。選單照常顯示、照常能點。
        """
        from PySide6.QtCore import Qt

        a = self._actions[id]
        a.setShortcutContext(Qt.ShortcutContext.WidgetShortcut)
        for w in widgets:
            w.addAction(a)
        return a

    def base_text(self, id):
        """目錄裡的文字（動態改過 QAction 的文字之後，用它組回來，例：復原「…」）。"""
        return self._texts[id]

    def ids(self):
        return list(self._commands)

    def command(self, id):
        return self._commands[id]


def texts(nodes):
    """選單目錄 → {ID: 文字}（子選單與指令都有）。"""
    out = {}
    for n in nodes:
        if n is None:
            continue
        out[n.id] = n.text
        children = getattr(n, "children", None)
        if children is not None:
            out.update(texts(children))
    return out


def fill_menu(qmenu, children, registry, dynamic=(), menus=None):
    """把目錄的一層填進 `qmenu`：只放已登錄的指令；沒有東西的子選單不放；`dynamic` 是程式會自己填內容的子選單 ID。
    分隔線只留在兩段都有項目的地方（不出現在開頭、結尾，也不連續）。子選單記進 `menus`（{ID: QMenu}）並回傳它。"""
    from PySide6.QtWidgets import QMenu

    menus = {} if menus is None else menus
    pending = False
    for n in children:
        if n is None:
            pending = not qmenu.isEmpty()
            continue
        if hasattr(n, "children"):
            sub = QMenu(n.text, qmenu)
            sub.setObjectName(n.id)
            fill_menu(sub, n.children, registry, dynamic, menus)
            if sub.isEmpty() and n.id not in dynamic:
                sub.deleteLater()
                continue
            if pending:
                qmenu.addSeparator()
                pending = False
            qmenu.addMenu(sub)
            menus[n.id] = sub
        elif n.id in registry.ids():
            if pending:
                qmenu.addSeparator()
                pending = False
            qmenu.addAction(registry.action(n.id))
    return menus


def build_menus(menu_bar, nodes, registry, dynamic=()):
    """照目錄建選單列（每個最上層的選單照 `fill_menu` 填）。回傳 {子選單 ID: QMenu}。"""
    from PySide6.QtWidgets import QMenu

    menus = {}
    for top in nodes:
        m = QMenu(top.text, menu_bar)
        m.setObjectName(top.id)
        fill_menu(m, top.children, registry, dynamic, menus)
        if m.isEmpty():
            m.deleteLater()
            continue
        menu_bar.addMenu(m)
        menus[top.id] = m
    return menus
