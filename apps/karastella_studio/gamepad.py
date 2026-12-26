"""遊戲手把打點（docs/design/quick-tap.md §3；設定 `tap.gamepad`、`tap.gamepad_keys`、`tap.gamepad_calibration`）。

- 打點模式（含快速打點）開著時才讀手把。讀手把是另一條執行緒（`karastella.Gamepad`），按下的時刻在那裡記；
  這裡被事件喚醒後取走，蓋章照按下那一刻聽到的位置（`Tapping.stamp(at=…)`），畫面忙碌時也不影響時間。
- 哪顆做哪件事、長按與按住重複在核心；這裡只把動作接到現有的指令。打點停用（擱置、開著對話框或選單）時不作用。
- 延遲校正、手把按鍵這兩個對話框開著時由它們收（`grab`）；選項的「打點」頁看有沒有接上（`watch`）。
"""

import datetime

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt, QTimer, Signal
from PySide6.QtGui import QAction
from PySide6.QtWidgets import QApplication, QDialog, QHBoxLayout, QLabel, QMenu, QPushButton, QTreeWidget, QTreeWidgetItem, QVBoxLayout

# 存幾筆（settings §8.8）
MAX_ENTRIES = 32
# 錄按鍵時，最後一顆按下多久之後算錄完（毫秒）：要用好幾顆就依序按
RECORD_IDLE_MS = 2000
# 手把和鍵盤的延遲最多差多少（毫秒）：設定檔手改成離譜的值時當作最大的差
OFFSET_MAX = 5000.0

# 動作 → 現有的指令；打點游標的方向
COMMANDS = {
    "undo": "edit.undo",
    "play_pause": "play.toggle",
    "seek_back": "play.back",
    "seek_forward": "play.forward",
    "loop_line": "play.loop.line",
    "speed_down": "play.speed.slower",
    "speed_up": "play.speed.faster",
}
MOVES = {"prev_line": "up", "next_line": "down", "step_back": "left", "step_forward": "right"}
# 「換打點對象」輪替的順序
TARGETS = ("line", "word", "reading", "kana")


def action_text(a):
    return {
        "stamp": translate("Gamepad", "打點（左右交替按，適用於快歌）"),
        "undo": translate("Gamepad", "復原"),
        "play_pause": translate("Gamepad", "播放／暫停"),
        "prev_line": translate("Gamepad", "上一行"),
        "next_line": translate("Gamepad", "下一行"),
        "step_back": translate("Gamepad", "游標往前一站"),
        "step_forward": translate("Gamepad", "游標往後一站"),
        "seek_back": translate("Gamepad", "倒退"),
        "seek_forward": translate("Gamepad", "前進"),
        "loop_line": translate("Gamepad", "循環這一行"),
        "cycle_target": translate("Gamepad", "切換打點對象"),
        "speed_down": translate("Gamepad", "降低速度"),
        "speed_up": translate("Gamepad", "提高速度"),
        "exit": translate("Gamepad", "結束（按住 1 秒）"),
    }.get(a, a)


def key_text(kind, text):
    """一顆按鍵的名稱（`karastella.gamepad_map` 給的種類與字）。"""
    if kind == "dpad":
        return translate("Gamepad", "十字鍵 {0}").format(text)
    if kind == "left":
        return translate("Gamepad", "左搖桿 {0}").format(text)
    if kind == "right":
        return translate("Gamepad", "右搖桿 {0}").format(text)
    if kind == "left_click":
        return translate("Gamepad", "按下左搖桿")
    if kind == "right_click":
        return translate("Gamepad", "按下右搖桿")
    return text


def pad_name(name):
    """手把的名稱；問不到時寫「Xbox 相容手把」。"""
    return name or translate("Gamepad", "Xbox 相容手把")


def load_keys(settings):
    """設定檔裡和預設不同的按鍵：{動作: [按鍵]}。"""
    v = settings.load().get("tap.gamepad_keys") if settings is not None else None
    if not isinstance(v, dict):
        return {}
    return {str(a): [str(k) for k in keys] for a, keys in v.items() if isinstance(keys, (list, tuple))}


def entries(settings):
    v = settings.load().get("tap.gamepad_calibration") if settings is not None else None
    return [e for e in v if isinstance(e, dict)] if isinstance(v, (list, tuple)) else []


def offset_ms(settings, pad):
    """這一種手把的校正量比鍵盤多多少（毫秒；通常為負）；沒有校正過時 None。"""
    for e in entries(settings):
        if e.get("pad") == pad and isinstance(e.get("offset_ms"), (int, float)):
            return max(-OFFSET_MAX, min(OFFSET_MAX, float(e["offset_ms"])))
    return None


def save_offset(settings, pad, name, offset, jitter):
    """記下這一種手把的差；回存檔的結果。"""
    kept = [e for e in entries(settings) if e.get("pad") != pad]
    kept.append(
        {
            "pad": pad,
            "name": name,
            "offset_ms": round(offset, 1),
            "jitter_ms": round(jitter, 1),
            "date": datetime.date.today().isoformat(),
        }
    )
    return settings.save({"tap.gamepad_calibration": kept[-MAX_ENTRIES:]})


class Gamepad(QObject):
    # 最後一次用的是手把（True）還是鍵盤（False）：快速打點的按鈕照它寫按鍵
    usedChanged = Signal(bool)
    # 接上、拔掉
    connectionChanged = Signal()
    # 按鍵的對應改了
    mapChanged = Signal()

    def __init__(self, win, registry, tapping, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.tapping = tapping
        self.settings = settings
        self.pad = None
        self._notifier = None
        self._kick = QTimer(self)
        self._kick.setSingleShot(True)
        self._kick.setInterval(0)
        self._kick.timeout.connect(self.drain)
        self._reading = False
        self.with_pad = False
        self._grab = None
        self._watchers = 0
        self._offsets = {}
        self.changes = {}
        self.map = {}
        self.enabled = True
        self.reload()
        tapping.stateChanged.connect(lambda _s: self._sync())
        QApplication.instance().aboutToQuit.connect(self.close)

    def reload(self):
        """設定改了（選項、手把按鍵、延遲校正）。"""
        loaded = self.settings.load() if self.settings is not None else None
        self.enabled = bool(loaded.get("tap.gamepad", True)) if loaded is not None else True
        self._offsets = {}
        self.use_keys(load_keys(self.settings))

    def use_keys(self, changes):
        """換按鍵的對應（馬上生效，不存）；`changes`：和預設不同的。"""
        self.changes = changes
        self.map = karastella.gamepad_map(changes)
        if self.pad is not None:
            self.pad.set_map(self.changes)
        self._sync()
        self.mapChanged.emit()

    def use(self, pad):
        """換成這一支（測試用假的）。"""
        self.close()
        self.pad = pad
        pad.set_map(self.changes)
        self._listen()
        self._sync()

    def close(self):
        if self._notifier is not None:
            self._notifier.setEnabled(False)
            self._notifier = None
        if self.pad is not None:
            self.pad.close()
            self.pad = None
        self._reading = False

    def _sync(self):
        """需要時才讀：打點模式開著、有對話框在收、選項頁在看有沒有接上。"""
        want = self._grab is not None or self._watchers > 0 or (self.enabled and self.tapping.active)
        if want and self.pad is None:
            self.pad = karastella.Gamepad(self.changes)
            self._listen()
        if self.pad is None or want == self._reading:
            return
        self._reading = want
        self.pad.set_active(want)
        if want:
            self.connectionChanged.emit()

    def _listen(self):
        handle = self.pad.event_handle
        if handle is None:
            return
        import shiboken6
        from PySide6.QtCore import QWinEventNotifier

        self._notifier = QWinEventNotifier(shiboken6.VoidPtr(handle), self)
        # activated(HANDLE) 的參數 PySide6 轉不成 Python 物件：接到計時器（同 karastella_qt.instance）
        self._notifier.activated.connect(self._kick.start)
        self._notifier.setEnabled(True)

    # ------------------------------------------------------------------ 誰在收

    def grab(self, handler):
        """對話框開著時由它收：`handler(按鍵, 時刻, 手把的編號)`，只回報按了哪一顆、不做動作。None＝放掉。"""
        self._grab = handler
        self._sync()
        if self.pad is not None:
            self.pad.set_capture(handler is not None)

    def watch(self, on):
        """選項頁看有沒有接上（不做動作）。"""
        self._watchers += 1 if on else -1
        self._sync()

    def pads(self):
        """接著的每一支：[(編號, 名稱)]（同型號的兩支編號相同）。"""
        return self.pad.pads() if self.pad is not None else []

    def first(self):
        """接著的第一支：（編號, 名稱）；沒有時 None。"""
        return next(iter(self.pads()), None)

    # ------------------------------------------------------------------ 動作

    def drain(self):
        if self.pad is None:
            return
        for kind, value, at, pad in self.pad.take():
            if kind in ("connected", "gone"):
                self.connectionChanged.emit()
            elif kind == "button":
                if self._grab is not None:
                    self._grab(value, at, pad)
            else:
                self._do(value, at, pad)

    def _do(self, action, at, pad):
        t = self.tapping
        if not t.keys_on or QApplication.activeModalWidget() is not None or QApplication.activePopupWidget() is not None:
            return
        if action == "stamp":
            # 第一個動作：蓋章（時刻在讀手把的執行緒上已經記好）
            t.stamp(at=at, extra_ms=self.offset(pad))
        self._used(True)
        if action in COMMANDS:
            self.reg.action(COMMANDS[action]).trigger()
        elif action in MOVES:
            t.move(MOVES[action])
        elif action == "cycle_target":
            self._cycle()
        elif action == "exit":
            quick = getattr(self.win, "quick_tap", None)
            if quick is not None and quick.active:
                quick.exit()
            else:
                t.exit_mode()

    def _cycle(self):
        """換下一個打點對象；這一行不能用的（假名行時間不獨立時的讀音行）跳過。"""
        t = self.tapping
        i = TARGETS.index(t.target) if t.target in TARGETS else 0
        before = t.target
        for k in range(1, len(TARGETS)):
            t.set_target(TARGETS[(i + k) % len(TARGETS)])
            if t.target != before:
                return

    def offset(self, pad):
        """這一種手把的校正量比鍵盤多多少（快取；蓋章前不讀設定檔）。"""
        if pad not in self._offsets:
            self._offsets[pad] = offset_ms(self.settings, pad) or 0.0
        return self._offsets[pad]

    def _used(self, on):
        if self.with_pad != on:
            self.with_pad = on
            self.usedChanged.emit(on)

    def keyboard_used(self):
        """打點面收到鍵盤的按鍵。"""
        self._used(False)

    def hint(self, action, i=0):
        """按鈕上寫的按鍵（短的寫法：十字鍵只寫方向）；沒有指派時空字串。"""
        keys = self.map.get(action, [])
        if not keys:
            return ""
        _id, kind, text = keys[i] if i < len(keys) else keys[0]
        return text if kind == "dpad" else key_text(kind, text)

    def speed_hint(self):
        """速度的兩顆寫在一起；同一支搖桿的左右只寫搖桿的名稱。"""
        a, b = (self.map.get(x, []) for x in ("speed_down", "speed_up"))
        if a and b and a[0][1] == b[0][1] and a[0][1] in ("left", "right"):
            return key_text(a[0][1], "").strip()
        return " ".join(x for x in (self.hint("speed_down"), self.hint("speed_up")) if x)


class GamepadKeysDialog(Dialog):
    """手把按鍵（選項 ▸ 打點 ▸ 遊戲手把）：和鍵盤快捷鍵同一種對話框。"""

    def __init__(self, win, gamepad):
        super().__init__(win)
        self.gamepad = gamepad
        self.setObjectName("dialog.gamepadKeys")
        self.setWindowTitle(translate("Gamepad", "手把按鍵"))
        # 按鍵的種類與字：每一顆都要寫得出來（預設沒用到的也可能被錄到）
        self.assign = {a: [k[0] for k in keys] for a, keys in gamepad.map.items()}
        self.shown = {i: (kind, text) for i, kind, text in karastella.gamepad_buttons()}
        self._before = None
        self._recording = None
        self._got = []
        col = QVBoxLayout(self)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("gamepad.list")
        self.tree.setHeaderLabels([translate("Shortcuts", "動作"), translate("Gamepad", "手把的按鍵"), translate("Shortcuts", "衝突")])
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        self.tree.currentItemChanged.connect(self._picked)
        col.addWidget(self.tree, 1)
        self.status = QLabel()
        self.status.setObjectName("gamepad.status")
        self.status.setWordWrap(True)
        self.status.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.status)
        row = QHBoxLayout()
        self.record_button = QPushButton(translate("Gamepad", "錄製(&E)"))
        self.undo_button = QPushButton(translate("Shortcuts", "還原這一項(&U)"))
        self.clear_button = QPushButton(translate("Shortcuts", "清除(&L)"))
        self.reset_button = QPushButton(translate("Shortcuts", "重設為預設(&R)"))
        self.reset_all_button = QPushButton(translate("Shortcuts", "全部重設(&A)"))
        for b, name, do in (
            (self.record_button, "record", self.record_current),
            (self.undo_button, "undo", self.undo_current),
            (self.clear_button, "clear", self.clear_current),
            (self.reset_button, "reset", self.reset_current),
            (self.reset_all_button, "resetAll", self.reset_all),
        ):
            b.setObjectName(f"gamepad.{name}")
            b.setAutoDefault(False)
            b.clicked.connect(do)
            row.addWidget(b)
        row.addStretch(1)
        col.addLayout(row)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("Shortcuts", "取消"))
        cancel.setObjectName("gamepad.cancel")
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Shortcuts", "確定"))
        self.ok.setObjectName("gamepad.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setAutoDefault(False)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self._idle = QTimer(self)
        self._idle.setSingleShot(True)
        self._idle.setInterval(RECORD_IDLE_MS)
        self._idle.timeout.connect(self._finish)
        self._fill()
        gamepad.grab(self._button)
        gamepad.connectionChanged.connect(self._sync)
        self.resize(760, 560)

    # ------------------------------------------------------------------ 內容

    def _fill(self):
        group = QTreeWidgetItem([translate("Gamepad", "打點模式與快速打點"), "", ""])
        self.tree.addTopLevelItem(group)
        self.items = {}
        for a in self.assign:
            it = QTreeWidgetItem([action_text(a), "", ""])
            it.setData(0, Qt.ItemDataRole.UserRole, a)
            group.addChild(it)
            self.items[a] = it
        group.setExpanded(True)
        self.refresh()
        self.tree.setCurrentItem(self.items["stamp"])
        for c in (0, 1):
            self.tree.resizeColumnToContents(c)
        # 留得下好幾顆（例：十字鍵 ↑、左搖桿 →）
        self.tree.setColumnWidth(1, max(self.tree.columnWidth(1), 190))

    def keys_text(self, keys):
        return translate("Shortcuts", "、").join(key_text(*self.shown[k]) for k in keys)

    def refresh(self):
        self.changes, self.conflicts = karastella.gamepad_changes(self.assign)
        for a, it in self.items.items():
            it.setText(1, self.keys_text(self.assign[a]))
            clash = [
                translate("Gamepad", "{0} 與「{1}」相同").format(key_text(*self.shown[k]), action_text(o))
                for k, who in self.conflicts.items()
                if a in who
                for o in who
                if o != a
            ]
            it.setText(2, translate("Shortcuts", "；").join(clash))
        self.ok.setEnabled(not self.conflicts)
        self._sync()

    def current(self):
        it = self.tree.currentItem()
        return it.data(0, Qt.ItemDataRole.UserRole) if it is not None else None

    def _picked(self, *_):
        self._finish()
        self._sync()

    def _sync(self):
        a = self.current()
        pad = self.gamepad.first()
        self.record_button.setEnabled(a is not None and pad is not None)
        self.undo_button.setEnabled(a is not None and self._before is not None and self._before[0] == a)
        self.clear_button.setEnabled(a is not None and bool(self.assign[a]))
        self.reset_button.setEnabled(a is not None and a in self.changes)
        if self._recording is not None:
            return
        if self.conflicts:
            names = [action_text(a) for a in self.assign if any(a in who for who in self.conflicts.values())]
            self.status.setText(translate("Shortcuts", "按鍵有衝突，請先修正，才能按「確定」：{0}").format(translate("Shortcuts", "、").join(names)))
        elif pad is None:
            self.status.setText(translate("Gamepad", "未連接手把。連接後才能錄製按鍵。"))
        else:
            self.status.setText(translate("Gamepad", "已連線：{0}。請選取一個項目，按「錄製」，再按手把上的按鍵。").format(pad_name(pad[1])))

    # ------------------------------------------------------------------ 錄製

    def record_current(self):
        if self._recording is not None:
            # 再按一次＝不等了
            self._finish()
            return
        a = self.current()
        if a is None:
            return
        self._before = (a, list(self.assign[a]))
        self._recording = a
        self._got = []
        self.status.setText(translate("Gamepad", "請按手把上要使用的按鍵。使用多個按鍵時，請依序各按一次；停止 2 秒後結束錄製。"))
        self._sync()

    def _button(self, key, _at, _pad):
        a = self._recording
        if a is None:
            return
        if key not in self._got:
            self._got.append(key)
        self.assign[a] = list(self._got)
        self.refresh()
        self.status.setText(translate("Gamepad", "已錄製 {0}。若要再加入按鍵，請繼續按。").format(self.keys_text(self._got)))
        self._idle.start()

    def _finish(self):
        self._idle.stop()
        if self._recording is None:
            return
        self._recording = None
        self._sync()

    def undo_current(self):
        if self._before is None:
            return
        self._finish()
        a, keys = self._before
        self.assign[a] = keys
        self._before = None
        self.refresh()

    def clear_current(self):
        a = self.current()
        if a is not None:
            self._finish()
            self._before = (a, list(self.assign[a]))
            self.assign[a] = []
            self.refresh()

    def reset_current(self):
        a = self.current()
        if a is not None:
            self._finish()
            self._before = (a, list(self.assign[a]))
            self.assign[a] = [k[0] for k in karastella.gamepad_map()[a]]
            self.refresh()

    def reset_all(self):
        self._finish()
        self._before = None
        self.assign = {a: [k[0] for k in keys] for a, keys in karastella.gamepad_map().items()}
        self.refresh()

    def build_context_menu(self):
        """和鍵盤快捷鍵相同：錄製 ― 清除 ― 重設為預設。"""
        menu = QMenu(self)
        for b in (self.record_button, self.clear_button, self.reset_button):
            if not menu.isEmpty():
                menu.addSeparator()
            act = QAction(b.text(), menu)
            act.setObjectName(b.objectName().replace("gamepad.", "gamepad.menu."))
            act.setEnabled(b.isEnabled())
            act.triggered.connect(b.click)
            menu.addAction(act)
        return menu

    def accept(self):
        self._finish()
        if not self.conflicts:
            super().accept()

    def done(self, code):
        self._idle.stop()
        self.gamepad.connectionChanged.disconnect(self._sync)
        self.gamepad.grab(None)
        super().done(code)


def run(dlg):
    """顯示對話框（測試換掉）。"""
    return dlg.exec()


def edit_keys(win, gamepad):
    """開「手把按鍵」；按確定就存、馬上生效。"""
    dlg = GamepadKeysDialog(win, gamepad)
    if run(dlg) != QDialog.DialogCode.Accepted:
        return False
    if gamepad.settings is None:
        gamepad.use_keys(dlg.changes)
        win.statusBar().showMessage(translate("Shortcuts", "找不到程式設定資料夾：快捷鍵僅在本次執行期間有效。"), 5000)
        return True
    saved = gamepad.settings.save_paths([(["tap", "gamepad_keys"], dlg.changes or None)])
    if not saved.ok:
        win.statusBar().showMessage(translate("Shortcuts", "快捷鍵未能儲存（{0}）。").format(saved.code), 6000)
        return False
    gamepad.reload()
    win.statusBar().showMessage(translate("Gamepad", "手把按鍵已更新。"), 4000)
    return True
