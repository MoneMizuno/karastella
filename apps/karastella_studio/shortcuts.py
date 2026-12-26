"""工具 ▸ 鍵盤快捷鍵…（design/dialogs §9、§11 D7；studio-ui §4；settings §8.9 `[shortcuts]`）。

- 依範圍分組：全域、指令面（歌詞表、時間軸）、文字面板、打點模式中（打點鍵）。全部指令都列（沒有快捷鍵的也列，可以指派）。
- 「錄製」：吃下所有按鍵（包括 Esc、Enter、Tab），錄到一組按鍵（修飾鍵＋一個鍵）就自動結束；錄製時關閉輸入法。
  打點鍵以「按下實體鍵」錄製（存掃描碼與按鍵；比對時兩個有一個對上就算）。錄錯了按「還原這一項」回到錄製前。
- 衝突當場顯示：同範圍重複、全域和其他範圍重複（全域在哪裡都有效）、平台保留的組合（studio-ui §4.6：Ctrl+Space、
  Alt＋字母、F10、Ctrl+Alt＋方向鍵；macOS 另有 ⌘⌫、⌘M、⌘H）；打點鍵不能是打點模式中照常可用的鍵、也不能兩個一樣。
  有衝突時「確定」停用，並指出衝突的項目。
- 清除（不指派）、重設為預設（這一項）、全部重設為預設。
- 存法：只存和預設不同的指派（`[shortcuts] "<指令 ID>"` 是可攜寫法的陣列，空陣列＝不指派；`tap_keys` 是兩個實體鍵）。
  啟動時套用；讀到互相衝突的設定時，那幾項回到預設並在狀態列寫明。
- 對話框怎麼顯示可以換掉（測試用 `Shortcuts.run`）。
"""

import sys

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt, Signal
from PySide6.QtGui import QAction, QKeySequence
from PySide6.QtWidgets import (
    QDialog,
    QHBoxLayout,
    QLabel,
    QMenu,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
    QWidget,
)

from karastella_studio import tapping
from karastella_studio.helpmenu import key_text, plain_name

GLOBAL, SURFACE, TEXT, TAP = "global", "surface", "text", "tap"
# 文字面板自己的快捷鍵（studio-ui §4.5）
TEXT_PANEL = {"lyric.applyText"}
# 打點鍵的預設：F、J（Windows set 1 掃描碼）
DEFAULT_TAP = [{"scancode": 0x21, "key": int(Qt.Key.Key_F), "name": "F"}, {"scancode": 0x24, "key": int(Qt.Key.Key_J), "name": "J"}]
# 打點模式中照常可用、不能拿來當打點鍵的鍵（studio-ui §4.4）
TAP_RESERVED = {
    Qt.Key.Key_Space, Qt.Key.Key_Escape, Qt.Key.Key_Left, Qt.Key.Key_Right, Qt.Key.Key_Up, Qt.Key.Key_Down,
    Qt.Key.Key_L, Qt.Key.Key_BracketLeft, Qt.Key.Key_BracketRight, Qt.Key.Key_1, Qt.Key.Key_2, Qt.Key.Key_3, Qt.Key.Key_4,
    Qt.Key.Key_Home, Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Tab,
}
MODIFIER_KEYS = {Qt.Key.Key_Shift, Qt.Key.Key_Control, Qt.Key.Key_Alt, Qt.Key.Key_Meta, Qt.Key.Key_AltGr, Qt.Key.Key_CapsLock}


def scope_of(registry, cid):
    if cid in TEXT_PANEL:
        return TEXT
    return SURFACE if registry.action(cid).shortcutContext() == Qt.ShortcutContext.WidgetShortcut else GLOBAL


def scope_text(scope):
    return {
        GLOBAL: translate("Shortcuts", "全域"),
        SURFACE: translate("Shortcuts", "指令面（歌詞表、時間軸）"),
        TEXT: translate("Shortcuts", "文字面板"),
        TAP: translate("Shortcuts", "打點模式中"),
    }[scope]


def portable(seq):
    return seq.toString(QKeySequence.SequenceFormat.PortableText)


def default_keys(registry, cid):
    """預設的快捷鍵（照指令登錄時的寫法、這個平台展開後的），可攜寫法。"""
    sc = registry.command(cid).shortcut
    if isinstance(sc, QKeySequence.StandardKey):
        seqs = QKeySequence.keyBindings(sc)
    elif isinstance(sc, tuple):
        seqs = [QKeySequence(k) for k in sc]
    elif sc:
        seqs = [QKeySequence(sc)]
    else:
        seqs = []
    return [portable(s) for s in seqs if not s.isEmpty()]


def reserved_reason(text):
    """平台保留的組合（studio-ui §4.6）：回說明；不是保留的回空字串。"""
    seq = QKeySequence.fromString(text, QKeySequence.SequenceFormat.PortableText)
    if seq.isEmpty() or seq.count() != 1:
        return translate("Shortcuts", "只能指派一組按鍵")
    kc = seq[0]
    key, mods = kc.key(), kc.keyboardModifiers()
    ctrl = bool(mods & Qt.KeyboardModifier.ControlModifier)
    alt = bool(mods & Qt.KeyboardModifier.AltModifier)
    shift = bool(mods & Qt.KeyboardModifier.ShiftModifier)
    meta = bool(mods & Qt.KeyboardModifier.MetaModifier)
    if key == Qt.Key.Key_Space and ctrl and not (alt or shift or meta):
        return translate("Shortcuts", "Ctrl+Space 可能與輸入法的切換鍵衝突")
    if alt and not (ctrl or shift or meta) and Qt.Key.Key_A <= key <= Qt.Key.Key_Z:
        return translate("Shortcuts", "Alt＋字母保留給選單的助記符")
    if key == Qt.Key.Key_F10 and not (ctrl or alt or shift or meta):
        return translate("Shortcuts", "F10 用來啟動選單列")
    if ctrl and alt and key in (Qt.Key.Key_Left, Qt.Key.Key_Right, Qt.Key.Key_Up, Qt.Key.Key_Down):
        return translate("Shortcuts", "Ctrl+Alt＋方向鍵可能被顯示卡驅動程式用於旋轉螢幕")
    if sys.platform == "darwin" and ctrl and not (alt or shift or meta):
        # Qt 在 macOS 上 Control 修飾鍵對應 ⌘
        if key == Qt.Key.Key_Backspace:
            return translate("Shortcuts", "⌘⌫ 是確認對話框的保留組合")
        if key in (Qt.Key.Key_M, Qt.Key.Key_H):
            return translate("Shortcuts", "⌘M、⌘H 是 macOS 的縮到 Dock、隱藏程式")
    return ""


def conflicts(assign, scopes, tap_keys, names=None):
    """{指令 ID: [說明]}；打點鍵的衝突用鍵 `tap:<序號>`。`assign`：{ID: [可攜寫法]}；`scopes`：{ID: 範圍}；
    `names`：{ID: 顯示的名稱}（說明裡寫對方的名稱；沒給時寫 ID）。"""
    names = names or {}
    out = {}
    by_key = {}
    for cid, keys in assign.items():
        for k in keys:
            by_key.setdefault(k, []).append(cid)
            why = reserved_reason(k)
            if why:
                out.setdefault(cid, []).append(translate("Shortcuts", "{0}：{1}").format(k, why))
    for k, ids in by_key.items():
        for a in ids:
            for b in ids:
                if a >= b:
                    continue
                sa, sb = scopes[a], scopes[b]
                if sa == sb or GLOBAL in (sa, sb):
                    out.setdefault(a, []).append(translate("Shortcuts", "{0} 與「{1}」重複").format(k, names.get(b, b)))
                    out.setdefault(b, []).append(translate("Shortcuts", "{0} 與「{1}」重複").format(k, names.get(a, a)))
    seen = {}
    for i, t in enumerate(tap_keys):
        if Qt.Key(t.get("key", 0)) in TAP_RESERVED:
            out.setdefault(f"tap:{i}", []).append(translate("Shortcuts", "打點模式中仍使用此鍵"))
        ident = (t.get("scancode") or 0, t.get("key"))
        for j, other in seen.items():
            if (ident[0] and ident[0] == other[0]) or ident[1] == other[1]:
                out.setdefault(f"tap:{i}", []).append(translate("Shortcuts", "兩個打點鍵相同"))
                out.setdefault(f"tap:{j}", []).append(translate("Shortcuts", "兩個打點鍵相同"))
        seen[i] = ident
    return out


def load_assignments(registry, settings):
    """設定裡的指派（和預設合起來）：（{ID: [可攜寫法]}, 打點鍵）。"""
    loaded = settings.load() if settings is not None else None
    assign = {}
    for cid in registry.ids():
        v = loaded.get(f"shortcuts.{cid}") if loaded is not None else None
        assign[cid] = [x for x in v if isinstance(x, str)] if isinstance(v, list) else default_keys(registry, cid)
    tk = loaded.get("shortcuts.tap_keys") if loaded is not None else None
    taps = DEFAULT_TAP
    if isinstance(tk, list) and len(tk) == 2 and all(isinstance(t, dict) and isinstance(t.get("key"), int) for t in tk):
        taps = [{"scancode": int(t.get("scancode") or 0), "key": int(t["key"]), "name": str(t.get("name") or "")} for t in tk]
    return assign, [dict(t) for t in taps]


def apply_assignments(registry, assign, taps):
    for cid, keys in assign.items():
        registry.action(cid).setShortcuts([QKeySequence.fromString(k, QKeySequence.SequenceFormat.PortableText) for k in keys])
    tapping.set_tap_keys([(t.get("scancode") or 0, t["key"]) for t in taps])


def refresh_tips(win):
    """傳輸列上寫著快捷鍵的提示照新的指派重寫（studio-ui §1.5）。"""
    for name in ("transport", "tapping", "quick_tap"):
        part = getattr(win, name, None)
        if part is not None:
            part.refresh_tips()


def apply_saved(win, registry, settings):
    """啟動時套用設定的快捷鍵；互相衝突的那幾項回到預設並在狀態列寫明（settings §8.9）。"""
    assign, taps = load_assignments(registry, settings)
    scopes = {cid: scope_of(registry, cid) for cid in registry.ids()}
    bad = conflicts(assign, scopes, taps)
    reverted = []
    for key in list(bad):
        if key.startswith("tap:"):
            taps = [dict(t) for t in DEFAULT_TAP]
            reverted.append(key)
        elif assign.get(key) != default_keys(registry, key):
            assign[key] = default_keys(registry, key)
            reverted.append(key)
    apply_assignments(registry, assign, taps)
    refresh_tips(win)
    return reverted


class KeyRecorder(QWidget):
    """錄製中吃下所有按鍵（包括 Tab、Esc、Enter）；錄到一組就送出 `recorded`（可攜寫法, 掃描碼, 按鍵）。"""

    recorded = Signal(str, int, int)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setObjectName("shortcuts.recorder")
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.setFixedSize(1, 1)
        self.active = False

    def start(self):
        self.active = True
        self.setFocus(Qt.FocusReason.OtherFocusReason)
        self.grabKeyboard()

    def stop(self):
        if self.active:
            self.active = False
            self.releaseKeyboard()

    def event(self, e):
        if self.active and e.type() in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress):
            e.accept()
            if e.type() == QEvent.Type.KeyPress and Qt.Key(e.key()) not in MODIFIER_KEYS:
                mods = e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier
                seq = QKeySequence(e.keyCombination().key().value | mods.value)
                self.stop()
                self.recorded.emit(portable(seq), int(e.nativeScanCode()), int(e.key()))
            return True
        return super().event(e)


class ShortcutsDialog(Dialog):
    def __init__(self, win, registry, assign, taps):
        super().__init__(win)
        self.reg = registry
        self.setObjectName("dialog.shortcuts.edit")
        self.setWindowTitle(translate("Shortcuts", "鍵盤快捷鍵"))
        self.assign = {k: list(v) for k, v in assign.items()}
        self.taps = [dict(t) for t in taps]
        self.scopes = {cid: scope_of(registry, cid) for cid in registry.ids()}
        self._before = None
        self._recording = None
        col = QVBoxLayout(self)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("shortcuts.list")
        self.tree.setHeaderLabels([translate("Shortcuts", "動作"), translate("Shortcuts", "按鍵"), translate("Shortcuts", "衝突")])
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        self.tree.currentItemChanged.connect(lambda *_: self._sync())
        col.addWidget(self.tree, 1)
        self.recorder = KeyRecorder(self)
        self.recorder.recorded.connect(self._recorded)
        self.status = QLabel()
        self.status.setObjectName("shortcuts.status")
        self.status.setWordWrap(True)
        col.addWidget(self.status)
        row = QHBoxLayout()
        self.record_button = QPushButton(translate("Shortcuts", "錄製(&E)"))
        self.record_button.setObjectName("shortcuts.record")
        self.record_button.clicked.connect(self.record_current)
        self.undo_button = QPushButton(translate("Shortcuts", "還原這一項(&U)"))
        self.undo_button.setObjectName("shortcuts.undo")
        self.undo_button.clicked.connect(self.undo_current)
        self.clear_button = QPushButton(translate("Shortcuts", "清除(&L)"))
        self.clear_button.setObjectName("shortcuts.clear")
        self.clear_button.clicked.connect(self.clear_current)
        self.reset_button = QPushButton(translate("Shortcuts", "重設為預設(&R)"))
        self.reset_button.setObjectName("shortcuts.reset")
        self.reset_button.clicked.connect(self.reset_current)
        self.reset_all_button = QPushButton(translate("Shortcuts", "全部重設(&A)"))
        self.reset_all_button.setObjectName("shortcuts.resetAll")
        self.reset_all_button.clicked.connect(self.reset_all)
        for b in (self.record_button, self.undo_button, self.clear_button, self.reset_button, self.reset_all_button):
            b.setAutoDefault(False)
            row.addWidget(b)
        row.addStretch(1)
        col.addLayout(row)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("Shortcuts", "取消"))
        cancel.setObjectName("shortcuts.cancel")
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Shortcuts", "確定"))
        self.ok.setObjectName("shortcuts.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setAutoDefault(False)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.fill()
        self.resize(760, 560)

    # ------------------------------------------------------------------ 內容

    def fill(self):
        self.tree.clear()
        self.items = {}
        groups = {}
        for scope in (GLOBAL, SURFACE, TEXT, TAP):
            g = QTreeWidgetItem([scope_text(scope), "", ""])
            g.setData(0, Qt.ItemDataRole.UserRole, None)
            self.tree.addTopLevelItem(g)
            groups[scope] = g
        for cid in sorted(self.reg.ids(), key=lambda c: plain_name(self.reg.base_text(c))):
            it = QTreeWidgetItem([plain_name(self.reg.base_text(cid)), "", ""])
            it.setData(0, Qt.ItemDataRole.UserRole, cid)
            groups[self.scopes[cid]].addChild(it)
            self.items[cid] = it
        for i in range(len(self.taps)):
            key = f"tap:{i}"
            it = QTreeWidgetItem([translate("Shortcuts", "打點鍵 {0}（實體鍵位）").format(i + 1), "", ""])
            it.setData(0, Qt.ItemDataRole.UserRole, key)
            groups[TAP].addChild(it)
            self.items[key] = it
        for g in groups.values():
            g.setExpanded(True)
        self.refresh()
        for c in (0, 1):
            self.tree.resizeColumnToContents(c)
        # 再長也留一點給「衝突」
        self.tree.setColumnWidth(1, min(self.tree.columnWidth(1), 280))

    def keys_text(self, key):
        if key.startswith("tap:"):
            t = self.taps[int(key[4:])]
            return t.get("name") or QKeySequence(t["key"]).toString()
        keys = self.assign.get(key, [])
        return translate("Shortcuts", "、").join(key_text(QKeySequence.fromString(k, QKeySequence.SequenceFormat.PortableText)) for k in keys)

    def refresh(self):
        names = {cid: plain_name(self.reg.base_text(cid)) for cid in self.reg.ids()}
        self.problems = conflicts(self.assign, self.scopes, self.taps, names)
        for key, it in self.items.items():
            it.setText(1, self.keys_text(key))
            msgs = self.problems.get(key, [])
            it.setText(2, translate("Shortcuts", "；").join(msgs))
        self.ok.setEnabled(not self.problems)
        if self.problems:
            names = [self.items[k].text(0) for k in self.problems if k in self.items]
            self.status.setText(translate("Shortcuts", "按鍵有衝突，請先修正，才能按「確定」：{0}").format(translate("Shortcuts", "、").join(names)))
        elif self._recording is None:
            self.status.setText("")
        self._sync()

    def current_key(self):
        it = self.tree.currentItem()
        return it.data(0, Qt.ItemDataRole.UserRole) if it is not None else None

    def _sync(self):
        key = self.current_key()
        is_cmd = key is not None and not key.startswith("tap:")
        self.record_button.setEnabled(key is not None)
        self.undo_button.setEnabled(key is not None and self._before is not None and self._before[0] == key)
        self.clear_button.setEnabled(is_cmd)
        self.reset_button.setEnabled(key is not None)

    def select(self, key):
        self.tree.setCurrentItem(self.items[key])

    # ------------------------------------------------------------------ 錄製

    def record_current(self):
        key = self.current_key()
        if key is None:
            return
        self._before = (key, list(self.assign.get(key, [])) if not key.startswith("tap:") else dict(self.taps[int(key[4:])]))
        self._recording = key
        self.status.setText(
            translate("Shortcuts", "請按下打點時要使用的實體鍵…")
            if key.startswith("tap:")
            else translate("Shortcuts", "請按下要指派的按鍵（Esc、Enter、Tab 也會錄製）…")
        )
        self.recorder.start()

    def _recorded(self, text, scancode, qtkey):
        key, self._recording = self._recording, None
        if key is None:
            return
        if key.startswith("tap:"):
            name = QKeySequence(qtkey).toString(QKeySequence.SequenceFormat.NativeText)
            self.taps[int(key[4:])] = {"scancode": scancode, "key": qtkey, "name": name}
        else:
            self.assign[key] = [text]
        self.status.setText(translate("Shortcuts", "已錄製 {0}。如有錯誤，請按「還原這一項」。").format(self.keys_text(key)))
        self.refresh()

    def undo_current(self):
        if self._before is None:
            return
        key, value = self._before
        if key.startswith("tap:"):
            self.taps[int(key[4:])] = value
        else:
            self.assign[key] = value
        self._before = None
        self.refresh()

    def clear_current(self):
        key = self.current_key()
        if key is None or key.startswith("tap:"):
            return
        self.assign[key] = []
        self.refresh()

    def reset_current(self):
        key = self.current_key()
        if key is None:
            return
        if key.startswith("tap:"):
            self.taps[int(key[4:])] = dict(DEFAULT_TAP[int(key[4:])])
        else:
            self.assign[key] = default_keys(self.reg, key)
        self.refresh()

    def reset_all(self):
        self.assign = {cid: default_keys(self.reg, cid) for cid in self.reg.ids()}
        self.taps = [dict(t) for t in DEFAULT_TAP]
        self.refresh()

    def build_context_menu(self):
        """D7：錄製 ― 清除 ― 重設為預設。"""
        menu = QMenu(self)
        key = self.current_key()
        entries = (
            ("shortcuts.menu.record", translate("Shortcuts", "錄製(&E)"), self.record_current, key is not None),
            None,
            ("shortcuts.menu.clear", translate("Shortcuts", "清除(&L)"), self.clear_current, key is not None and not key.startswith("tap:")),
            None,
            ("shortcuts.menu.reset", translate("Shortcuts", "重設為預設(&R)"), self.reset_current, key is not None),
        )
        for x in entries:
            if x is None:
                menu.addSeparator()
                continue
            a = QAction(x[1], menu)
            a.setObjectName(x[0])
            a.setEnabled(bool(x[3]))
            a.triggered.connect(x[2])
            menu.addAction(a)
        return menu

    def reject(self):
        self.recorder.stop()
        super().reject()

    def accept(self):
        self.recorder.stop()
        if self.problems:
            return
        super().accept()


# 打點對象：數字列的 1～5（照順序）
TARGETS = ("tag.target.line", "tag.target.word", "tag.target.reading", "tag.target.kana", "tag.target.stake")


class PhysicalDigits(QObject):
    """打點對象 1～5 照實體鍵位（studio-ui §1.5、§4.4）：有的鍵盤配置（例：法文）數字鍵不按 Shift 打出的是符號，快捷鍵
    「1」收不到。主視窗裡沒有元件要用這個鍵時看它是不是數字列的那個鍵。改派過的照你改的。"""

    def __init__(self, win, registry):
        super().__init__(win)
        self.reg = registry
        win.installEventFilter(self)

    def target_of(self, scancode, key, modifiers):
        """這次按鍵是哪一個打點對象（指令 ID）；不是時 None。"""
        i = scancode - 2
        if modifiers != Qt.KeyboardModifier.NoModifier or not 0 <= i < len(TARGETS) or Qt.Key.Key_0 <= key <= Qt.Key.Key_9:
            return None
        cid = TARGETS[i]
        now = [portable(k) for k in self.reg.action(cid).shortcuts()]
        return cid if str(i + 1) in now else None

    def eventFilter(self, watched, e):
        if e.type() == QEvent.Type.KeyPress and sys.platform == "win32" and not e.isAutoRepeat():
            cid = self.target_of(int(e.nativeScanCode()), e.key(), e.modifiers())
            if cid is not None and self.reg.action(cid).isEnabled():
                self.reg.action(cid).trigger()
                return True
        return False


class Shortcuts(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        registry.action("tools.shortcuts").triggered.connect(self.open)
        self.digits = PhysicalDigits(win, registry)
        self.reverted = apply_saved(win, registry, settings)

    def announce(self):
        """啟動時讀到互相衝突的設定：狀態列寫明（主視窗建好之後才寫，免得被蓋掉）。"""
        if self.reverted:
            self.win.statusBar().showMessage(
                translate("Shortcuts", "設定中有 {0} 個快捷鍵互相衝突，已還原為預設值。").format(len(self.reverted)), 8000
            )

    def open(self):
        assign, taps = load_assignments(self.reg, self.settings)
        dlg = ShortcutsDialog(self.win, self.reg, assign, taps)
        if self.run(dlg) != QDialog.DialogCode.Accepted or dlg.problems:
            return
        apply_assignments(self.reg, dlg.assign, dlg.taps)
        refresh_tips(self.win)
        if self.settings is None:
            self.win.statusBar().showMessage(translate("Shortcuts", "找不到程式設定資料夾：快捷鍵僅在本次執行期間有效。"), 5000)
            return
        changes = []
        for cid, keys in dlg.assign.items():
            changes.append((["shortcuts", cid], None if keys == default_keys(self.reg, cid) else keys))
        changes.append((["shortcuts", "tap_keys"], None if dlg.taps == DEFAULT_TAP else dlg.taps))
        saved = self.settings.save_paths(changes)
        if saved.ok:
            self.win.statusBar().showMessage(translate("Shortcuts", "快捷鍵已更新。"), 4000)
        else:
            self.win.statusBar().showMessage(translate("Shortcuts", "快捷鍵未能儲存（{0}）。").format(saved.code), 6000)
