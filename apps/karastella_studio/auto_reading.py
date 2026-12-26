"""讀音自動推測（design/auto-reading §2.1～§2.3、§2.5「學什麼」「復原」；藍圖 `bp-auto-reading`）。

- 「歌詞 ▸ 讀音 ▸ 自動推測讀音…」（`lyric.reading.auto`）：作用在選取的行（有範圍時是範圍裡的行，沒有時是目前那一行）；
  提示列的「自動推測讀音…」是整首（`start(selection=False)`）。打點中不能用。不是日文時先問（預設取消）。
- 辭典第一次用到時在背景載入（`karastella_qt.dictionary`），狀態列有進度與取消；載入失敗說明「辭典檔損壞或不完整」。
- 預覽（`PreviewDialog`）：分區＝把握高／中／低／跳過；每列：勾選與行號｜漢字塊｜怎麼來的｜讀音（可以直接改；有候選時是下拉）。
  預設只勾把握高的；讀音不合規則時不能勾、在「怎麼來的」寫原因；改成合規則的讀音自動勾上。跳過區的行勾了＝加進來
  （重新推那一行，只補沒被蓋到的漢字；已經改過的列照舊）。預設按鈕是取消；清單裡 Enter＝跳到那一行，讀音框自己吃 Enter、Esc。
- 套用一個復原步驟；改過、或從候選挑了第一個以外的讀音記進我的讀音表，在別首歌學到的照用時更新它的紀錄。
  復原那一步時學到的條目放回套用前的值，重做時再學一次。
- 和藍圖刻意不同（簡化）：漢字塊那一欄只寫漢字塊（藍圖的括號裡是整個詞，預覽沒有詞的範圍），整行文字放在提示；
  拆到每個字的結果（例：やく｜そく）寫在讀音框的提示；Qt 版 Studio 沒有「漢字當作」的設定，日文的判斷用 `auto`。
- 對話框怎麼顯示、詢問、警告可以換掉（測試用 `AutoReading.run`、`confirm`、`warn`）。
"""

import json

import karastella
from karastella_qt import dictionary, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.settings import Settings
from PySide6.QtCore import QEvent, QObject, QPointF, QRectF, Qt, QTimer
from PySide6.QtGui import QAction, QIcon, QPainter, QPalette, QPen, QPixmap
from PySide6.QtWidgets import (
    QComboBox,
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
from shiboken6 import isValid

from karastella_studio.reading_table import refusal_text as reading_refusal
from karastella_studio.transport import LoadProgress

CHECK = 0
COL_SURFACE, COL_SOURCE, COL_READING = 1, 2, 3
SECTIONS = ("high", "mid", "low", "skipped")


def section_title(key, n):
    return {
        "high": translate("AutoReading", "把握高（{0}）"),
        "mid": translate("AutoReading", "把握中（{0}）——有多種讀法，或依我的讀音表；請確認後再勾選"),
        "low": translate("AutoReading", "把握低（{0}）——辭典中沒有，請先填入讀音"),
        "skipped": translate("AutoReading", "略過（{0}）——這些行已有讀音；如需補上，請逐行加入"),
    }[key].format(n)


def source_text(item):
    src = item["source"]
    if src == "dictionary":
        kinds = item.get("kinds") or 1
        if kinds <= 1:
            return translate("AutoReading", "辭典只有一種讀法")
        return translate("AutoReading", "有 {0} 種讀法").format(kinds)
    if src == "my_table":
        if item.get("same_song"):
            return translate("AutoReading", "依我的讀音表（取自本曲）")
        return translate("AutoReading", "依我的讀音表（取自其他歌曲）")
    return translate("AutoReading", "沒有建議")


def key_of(item):
    return (item["line"], item["from"], item["to"])


class _Row:
    """預覽的一列（一個漢字塊）。"""

    def __init__(self, item, checked=None, reading=None):
        self.item = item
        cands = item["candidates"]
        self.reading = reading if reading is not None else (cands[0] if cands else "")
        self.checked = item["checked"] if checked is None else checked
        # 讀音框這次開始輸入前的值（Esc 回到它；Enter、離開讀音框、從候選挑一個時更新）
        self.saved = (self.reading, self.checked)
        self.node = None
        self.combo = None
        self.split = None

    def keep(self):
        """讀音框的這次輸入定下來了（Esc 之後回到這裡）。"""
        self.saved = (self.reading, self.checked)

    @property
    def why(self):
        """讀音不合規則的原因代碼（合＝None）。"""
        return Settings.readings_check(self.item["surface"], self.reading)

    @property
    def usable(self):
        return self.why is None

    @property
    def parts(self):
        """拆到每個字的結果：讀音是第一個建議時照它，改過的整塊一份。"""
        cands = self.item["candidates"]
        return list(self.item["parts"]) if cands and self.reading == cands[0] else []

    def how(self):
        """要不要學進我的讀音表：`edited`、`picked` 或 None（§2.5「學什麼」）。"""
        cands = self.item["candidates"]
        if self.reading not in cands:
            return "edited"
        if self.reading != cands[0]:
            return "picked"
        if self.item["source"] == "my_table" and not self.item.get("same_song"):
            return "picked"
        return None


def confidence_icon(key, color):
    """把握的圖示：高＝實心圓、中＝半圓、低＝空心圓、略過＝橫線。用目前的文字色畫，深淺色都看得清（不靠顏色分辨）。"""
    px = QPixmap(32, 32)
    px.fill(Qt.GlobalColor.transparent)
    p = QPainter(px)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setPen(QPen(color, 3))
    r = QRectF(6, 6, 20, 20)
    if key == "skipped":
        p.drawLine(QPointF(7, 16), QPointF(25, 16))
    else:
        if key == "high":
            p.setBrush(color)
        p.drawEllipse(r)
        if key == "mid":
            p.setBrush(color)
            p.drawPie(r, 90 * 16, 180 * 16)
    p.end()
    icon = QIcon(px)
    # 分區列選到時照樣用這個（不讓平台把它染成選取色）
    icon.addPixmap(px, QIcon.Mode.Selected)
    return icon


class PreviewDialog(Dialog):
    """`preview`：`Session.auto_reading_preview` 回的；`number(line)`、`text(line)`：歌詞表上的行號與那一行的文字；
    `more(add)`：照加進來的行 id 重新預覽（回新的預覽）；`jump(track, line)`：跳到那一行。"""

    def __init__(self, parent, preview, number, text, more=None, jump=None):
        super().__init__(parent)
        self.setObjectName("dialog.autoReading")
        self.setWindowTitle(translate("AutoReading", "自動推測讀音（預覽）"))
        self._number = number
        self._text = text
        self._more = more
        self._jump = jump
        self._filling = False
        self.added = []
        self.preview = preview
        self.rows = [_Row(it) for it in preview["items"]]
        col = QVBoxLayout(self)
        self.summary = QLabel()
        self.summary.setObjectName("autoReading.summary")
        self.summary.setWordWrap(True)
        col.addWidget(self.summary)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("autoReading.list")
        self.tree.setHeaderLabels(
            [
                translate("AutoReading", "行"),
                translate("AutoReading", "漢字塊"),
                translate("AutoReading", "來源"),
                translate("AutoReading", "讀音"),
            ]
        )
        self.tree.itemDoubleClicked.connect(lambda *_: self.jump_current())
        self.tree.itemChanged.connect(self._changed)
        self.tree.installEventFilter(self)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(self._menu)
        col.addWidget(self.tree, 1)
        hint = QLabel(
            translate("AutoReading", "↑↓ 移動　Enter 跳至該行　Space 切換勾選　F2 修改讀音　Alt+↓ 候選\n套用後可用 Ctrl+Z 復原")
        )
        hint.setObjectName("autoReading.hint")
        col.addWidget(hint)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel_button = QPushButton(translate("AutoReading", "取消"))
        self.cancel_button.setObjectName("autoReading.cancel")
        self.cancel_button.clicked.connect(self.reject)
        self.apply_button = QPushButton()
        self.apply_button.setObjectName("autoReading.apply")
        self.apply_button.clicked.connect(self.accept)
        self.apply_button.setAutoDefault(False)
        # 影響預覽的預設按鈕是取消（dialogs §2）
        self.cancel_button.setDefault(True)
        buttons.addWidget(self.cancel_button)
        buttons.addWidget(self.apply_button)
        col.addLayout(buttons)
        self._build()
        self.resize(860, 520)

    # ------------------------------------------------------------------ 內容

    def _build(self):
        self._filling = True
        self.tree.clear()
        self.sections = {}
        groups = {key: [] for key in SECTIONS}
        for r in self.rows:
            groups[r.item["confidence"]].append(r)
        groups["skipped"] = list(self.preview["skipped"])
        for key in SECTIONS:
            members = groups[key]
            if not members:
                continue
            top = QTreeWidgetItem([section_title(key, len(members)), "", "", ""])
            top.setData(0, Qt.ItemDataRole.UserRole, {"section": key})
            top.setIcon(0, confidence_icon(key, self.palette().color(QPalette.ColorRole.Text)))
            self.tree.addTopLevelItem(top)
            top.setFirstColumnSpanned(True)
            self.sections[key] = top
            for m in members:
                if key == "skipped":
                    self._add_skipped(top, m)
                else:
                    self._add_row(top, m)
            top.setExpanded(True)
        self._filling = False
        self._sync()
        # 欄寬照藍圖 bp-auto-reading（行 220、漢字塊 140、怎麼來的 160；內容更寬時照內容）
        for i, least in enumerate((220, 140, 160)):
            self.tree.resizeColumnToContents(i)
            self.tree.setColumnWidth(i, max(self.tree.columnWidth(i), least))
        if self.tree.topLevelItemCount():
            first = self.tree.topLevelItem(0)
            self.tree.setCurrentItem(first.child(0) if first.childCount() else first)

    def _add_row(self, parent, row):
        it = row.item
        node = QTreeWidgetItem([self._number(it["line"]) or "—", it["surface"], "", ""])
        node.setData(0, Qt.ItemDataRole.UserRole, {"row": row})
        node.setToolTip(COL_SURFACE, plain.tip(self._text(it["line"])))
        parent.addChild(node)
        combo = QComboBox()
        combo.setObjectName("autoReading.reading")
        combo.setEditable(True)
        combo.setInsertPolicy(QComboBox.InsertPolicy.NoInsert)
        combo.addItems(it["candidates"])
        combo.setCurrentText(row.reading)
        combo.lineEdit().setPlaceholderText(translate("AutoReading", "填入讀音"))
        combo.lineEdit().installEventFilter(self)
        if it["parts"]:
            split = "｜".join(p[2] for p in it["parts"])
            combo.setToolTip(plain.tip(translate("AutoReading", "採用第一個建議時，拆分至每個字：{0}").format(split)))
        combo.currentTextChanged.connect(lambda t, r=row: self.set_reading(r, t))
        combo.activated.connect(lambda _i, r=row: r.keep())
        # 讀音拆到每個字（「で｜あ」；§2.2）：寫在讀音後面
        cell = QWidget()
        box = QHBoxLayout(cell)
        box.setContentsMargins(0, 0, 6, 0)
        box.addWidget(combo, 1)
        row.split = QLabel()
        row.split.setObjectName("autoReading.split")
        row.split.setForegroundRole(QPalette.ColorRole.PlaceholderText)
        box.addWidget(row.split)
        self.tree.setItemWidget(node, COL_READING, cell)
        row.node = node
        row.combo = combo

    def _add_skipped(self, parent, line):
        node = QTreeWidgetItem(
            [self._number(line) or "—", translate("AutoReading", "（此行已有讀音）"), translate("AutoReading", "加入…"), ""]
        )
        node.setData(0, Qt.ItemDataRole.UserRole, {"skipped": line})
        node.setToolTip(COL_SURFACE, plain.tip(self._text(line)))
        node.setFlags(node.flags() | Qt.ItemFlag.ItemIsUserCheckable)
        node.setCheckState(CHECK, Qt.CheckState.Unchecked)
        parent.addChild(node)

    def _sync(self):
        """勾選、怎麼來的、分區三態與套用按鈕照每列的狀態重畫。"""
        self._filling = True
        for r in self.rows:
            if r.node is None:
                continue
            why = r.why
            parts = r.parts
            r.split.setText("｜".join(p[2] for p in parts) if parts and len(parts) > 1 else "")
            flags = r.node.flags()
            if why is None:
                r.node.setFlags(flags | Qt.ItemFlag.ItemIsUserCheckable)
                r.node.setText(COL_SOURCE, source_text(r.item))
                r.node.setToolTip(COL_SOURCE, "")
            else:
                r.checked = False
                r.node.setFlags(flags & ~Qt.ItemFlag.ItemIsUserCheckable)
                text = source_text(r.item) if r.reading == "" and not r.item["candidates"] else reading_refusal(why)
                r.node.setText(COL_SOURCE, text)
                r.node.setToolTip(COL_SOURCE, plain.tip(text))
            r.node.setCheckState(CHECK, Qt.CheckState.Checked if r.checked else Qt.CheckState.Unchecked)
        for key, top in self.sections.items():
            if key == "skipped":
                top.setFlags(top.flags() | Qt.ItemFlag.ItemIsUserCheckable)
                top.setCheckState(CHECK, Qt.CheckState.Unchecked)
                continue
            states = [r.checked for r in self.rows if r.node is not None and r.node.parent() is top and r.usable]
            top.setFlags(top.flags() | Qt.ItemFlag.ItemIsUserCheckable if states else top.flags() & ~Qt.ItemFlag.ItemIsUserCheckable)
            if states:
                st = (
                    Qt.CheckState.Checked
                    if all(states)
                    else Qt.CheckState.Unchecked
                    if not any(states)
                    else Qt.CheckState.PartiallyChecked
                )
                top.setCheckState(CHECK, st)
        self._filling = False
        n = len(self.picks())
        self.apply_button.setText(translate("AutoReading", "套用（{0} 項）(&A)").format(n))
        self.apply_button.setEnabled(n > 0)
        skipped = len(self.preview["skipped"])
        if self.rows:
            text = translate(
                "AutoReading",
                "將補上 {0} 份讀音、略過 {1} 行。勾選的項目將填入讀音；修改過，或從候選中選取第一個以外的讀音，將記錄至「我的讀音表」。"
                "補上之後，匯出時 @Ruby 將重新產生，原檔的雙行寫法將不再保持原樣。",
            ).format(len(self.rows), skipped)
        else:
            text = translate("AutoReading", "這些行已有讀音；如需補上，請逐行加入。")
        if self.preview.get("failed"):
            text += translate("AutoReading", "有 {0} 行在推測時發生錯誤（辭典可能已毀損），未列出。").format(self.preview["failed"])
        self.summary.setText(text)

    # ------------------------------------------------------------------ 結果

    def picks(self):
        """`Session.auto_reading_commit` 的 picks（勾著、讀音合規則的列）。"""
        return [(r.item["at"], r.item["from"], r.item["to"], r.reading, r.parts) for r in self.chosen()]

    def chosen(self):
        return [r for r in self.rows if r.checked and r.usable]

    # ------------------------------------------------------------------ 動作

    def set_reading(self, row, text):
        if text == row.reading:
            return
        row.reading = text.strip()
        # 改成合規則的讀音＝要用它：自動勾上
        row.checked = row.usable
        self._sync()

    def set_checked(self, row, on):
        row.checked = bool(on) and row.usable
        row.saved = (row.saved[0], row.checked)
        self._sync()

    def set_section(self, key, on):
        top = self.sections.get(key)
        if key == "skipped":
            if on:
                self.add_lines(list(self.preview["skipped"]))
            return
        for r in self.rows:
            if r.node is not None and r.node.parent() is top and r.usable:
                r.checked = on
        self._sync()

    def check_all(self):
        for r in self.rows:
            r.checked = r.usable
        self._sync()

    def check_high_only(self):
        for r in self.rows:
            r.checked = r.usable and r.item["confidence"] == "high"
        self._sync()

    def add_lines(self, lines):
        """跳過區的行加進來：重新預覽，已經有的列保留你的勾選與讀音。"""
        if self._more is None or not lines:
            return
        self.added = sorted(set(self.added) | set(lines))
        old = {key_of(r.item): r for r in self.rows}
        self.preview = self._more(self.added)
        rows = []
        for it in self.preview["items"]:
            prev = old.get(key_of(it))
            rows.append(_Row(it, prev.checked, prev.reading) if prev is not None else _Row(it))
        self.rows = rows
        self._build()

    def _current(self):
        node = self.tree.currentItem()
        return node, (node.data(0, Qt.ItemDataRole.UserRole) or {}) if node is not None else {}

    def toggle_current(self):
        node, data = self._current()
        if "row" in data:
            self.set_checked(data["row"], not data["row"].checked)
        elif "skipped" in data:
            self.add_lines([data["skipped"]])
        elif "section" in data:
            self.set_section(data["section"], node.checkState(CHECK) != Qt.CheckState.Checked)

    def edit_current(self):
        _node, data = self._current()
        row = data.get("row")
        if row is not None and row.combo is not None:
            row.combo.setFocus()
            row.combo.lineEdit().selectAll()

    def candidates_current(self):
        _node, data = self._current()
        row = data.get("row")
        if row is not None and row.combo is not None and row.combo.count():
            row.combo.showPopup()

    def jump_current(self):
        _node, data = self._current()
        if self._jump is None:
            return
        if "row" in data:
            it = data["row"].item
            self._jump(it["track"], it["line"])
        elif "skipped" in data:
            self._jump(None, data["skipped"])

    def _changed(self, node, column):
        if self._filling or column != CHECK:
            return
        data = node.data(0, Qt.ItemDataRole.UserRole) or {}
        on = node.checkState(CHECK) != Qt.CheckState.Unchecked
        if "row" in data:
            self.set_checked(data["row"], on)
        elif "skipped" in data:
            if on:
                # 加進來會重建整份清單：等 Qt 處理完這一項的勾選再做（這時就清掉的話，它手上的項目已經不在，整個程式會當掉）
                QTimer.singleShot(0, self, lambda line=data["skipped"]: self.add_lines([line]))
        elif "section" in data:
            key, on = data["section"], node.checkState(CHECK) == Qt.CheckState.Checked
            if key == "skipped":
                QTimer.singleShot(0, self, lambda: self.set_section(key, on))
            else:
                self.set_section(key, on)

    def build_context_menu(self):
        """跳到那一行 ― 勾選 ☑／加進來 ― 整區勾選／整區取消 ― 全部勾選／只勾把握高的。"""
        menu = QMenu(self)
        node, data = self._current()

        def act(name, text, slot, enabled=True):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(enabled)
            a.triggered.connect(slot)
            menu.addAction(a)
            return a

        act("autoReading.jump", translate("AutoReading", "跳至該行(&J)"), self.jump_current, "row" in data or "skipped" in data)
        menu.addSeparator()
        if "row" in data:
            a = act("autoReading.toggle", translate("AutoReading", "套用此列(&P)"), self.toggle_current, data["row"].usable)
            a.setCheckable(True)
            a.setChecked(data["row"].checked)
            act("autoReading.edit", translate("AutoReading", "修改讀音(&E)"), self.edit_current)
            menu.addSeparator()
        elif "skipped" in data:
            act("autoReading.add", translate("AutoReading", "加入(&D)"), self.toggle_current, self._more is not None)
            menu.addSeparator()
        top = node
        while top is not None and top.parent() is not None:
            top = top.parent()
        key = (top.data(0, Qt.ItemDataRole.UserRole) or {}).get("section") if top is not None else None
        if key is not None and key != "skipped":
            act("autoReading.checkSection", translate("AutoReading", "整區勾選(&S)"), lambda: self.set_section(key, True))
            act("autoReading.uncheckSection", translate("AutoReading", "整區取消(&N)"), lambda: self.set_section(key, False))
            menu.addSeparator()
        act("autoReading.checkAll", translate("AutoReading", "全部勾選(&L)"), self.check_all, bool(self.rows))
        act("autoReading.highOnly", translate("AutoReading", "僅勾選把握高的(&H)"), self.check_high_only, bool(self.rows))
        return menu

    def _menu(self, pos):
        self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos))

    def eventFilter(self, obj, e):
        keys_enter = (Qt.Key.Key_Return, Qt.Key.Key_Enter)
        if obj is self.tree and e.type() == QEvent.Type.ShortcutOverride and e.key() in (*keys_enter, Qt.Key.Key_Space, Qt.Key.Key_F2):
            # 清單自己的鍵：不讓主視窗的快捷鍵（例：Space 播放／暫停）先拿走
            e.accept()
            return True
        if obj is self.tree and e.type() == QEvent.Type.KeyPress:
            if e.key() in keys_enter:
                # Enter 在清單上是「跳到那一行」，不按到預設按鈕（dialogs §2）
                self.jump_current()
                return True
            if e.key() == Qt.Key.Key_Space:
                self.toggle_current()
                return True
            if e.key() == Qt.Key.Key_F2:
                self.edit_current()
                return True
            if e.key() == Qt.Key.Key_Down and e.modifiers() & Qt.KeyboardModifier.AltModifier:
                self.candidates_current()
                return True
        if isinstance(obj, QObject) and obj.parent() is not None and isinstance(obj.parent(), QComboBox):
            combo = obj.parent()
            row = next((r for r in self.rows if r.combo is combo), None)
            if e.type() == QEvent.Type.FocusOut and row is not None:
                row.keep()
            # 讀音框自己吃 Enter（確定、回到清單）與 Esc（放棄這次輸入、回到清單）
            if e.type() == QEvent.Type.ShortcutOverride and e.key() in (*keys_enter, Qt.Key.Key_Escape):
                e.accept()
                return True
            if e.type() == QEvent.Type.KeyPress and e.key() in (*keys_enter, Qt.Key.Key_Escape):
                if row is not None:
                    if e.key() == Qt.Key.Key_Escape:
                        reading, checked = row.saved
                        combo.setCurrentText(reading)
                        self.set_reading(row, reading)
                        self.set_checked(row, checked)
                    else:
                        self.set_reading(row, combo.currentText())
                        row.keep()
                    self.tree.setCurrentItem(row.node)
                self.tree.setFocus()
                return True
        return super().eventFilter(obj, e)


class AutoReading(QObject):
    run = staticmethod(lambda d: d.exec())
    confirm = staticmethod(
        lambda parent, title, text: plain.confirm(parent, title, text, translate("AutoReading", "仍要推測(&G)"), translate("AutoReading", "取消"))
    )
    warn = staticmethod(lambda parent, title, text: plain.warning(parent, title, text))

    def __init__(self, win, document, registry, editing, settings=None, dictionary_=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.editing = editing
        self.settings = settings
        self.dict = dictionary_ or dictionary.shared()
        self.progress = None
        self.dialog = None
        # 學到的條目：每個（還在復原堆疊裡的）自動推測步驟一份 [(寫法, 讀音, 怎麼來的, 套用前)]
        self._done = []
        self._undone = []
        self._labels = (None, None)
        self._waiting = False
        self.reg = registry
        self._told_furigana = False
        registry.action("lyric.reading.auto").triggered.connect(lambda: self.start(selection=True))
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        editing.applied.connect(self._applied)
        document.sessionChanged.connect(self._reset)
        # 提示列（§2.4）：開檔、辨識與照紀錄還原都做完之後才算；開檔時的辨識結果那一則先出（PV-460）
        self._offer = None
        document.sessionChanged.connect(self._session_changed)
        document.prompt.installEventFilter(self)
        document.prompt_auto.clicked.connect(self.from_prompt)
        document.prompt_auto_skip.clicked.connect(self.skip_this_song)

    def say(self, text, ms=6000):
        self.win.statusBar().showMessage(text, ms)

    def update_enabled(self):
        """打點模式中停用（§1；滑過時狀態列說明）。"""
        a = self.reg.action("lyric.reading.auto")
        tapping = self.reg.action("tag.tapMode").isChecked()
        a.setEnabled(not tapping)
        a.setStatusTip(translate("AutoReading", "打點模式中無法使用自動推測讀音。") if tapping else "")

    def _reset(self, *_):
        self._done.clear()
        self._undone.clear()
        self._labels = (None, None)

    # ------------------------------------------------------------------ 提示列（§2.4）

    def _session_changed(self):
        self._offer = self.doc.session
        # 文件換上之後，開檔的提示列那一則才寫上去：等這一輪做完再看
        QTimer.singleShot(0, self, self._maybe_offer)

    def eventFilter(self, obj, e):
        if obj is self.doc.prompt and e.type() == QEvent.Type.Hide and self._offer is not None:
            QTimer.singleShot(0, self, self._maybe_offer)
        return super().eventFilter(obj, e)

    def prompt_count(self, s):
        """提示列的 N：要推的日文行數；這首選過「這首不用」、提醒頁設成「不再顯示」、新文件＝0。"""
        if s is None or s.path is None or not s.auto_reading_ask():
            return 0
        loaded = self.settings.load() if self.settings is not None else None
        if loaded is not None and loaded.get("reminders.auto_reading") == "never":
            return 0
        return s.auto_reading_count("auto")

    def _maybe_offer(self):
        s = self._offer
        if s is None or s is not self.doc.session or self.doc.prompt.isVisible():
            # 別的提示還在：關掉或處理完再出（一次一則）
            return
        self._offer = None
        n = self.prompt_count(s)
        if n:
            self.doc.show_prompt(
                translate("AutoReading", "這首歌有 {0} 行日文尚未標注讀音。要自動推測嗎？（推測結果經您確認後才會套用）").format(n),
                auto_reading=True,
            )

    def from_prompt(self):
        """提示列的「自動推測讀音…」：整首。"""
        self.doc.prompt.hide()
        self.start(selection=False)

    def skip_this_song(self):
        """提示列的「這首不用」：記進這首記住的設定，同一首下次不再問。"""
        s = self.doc.session
        self.doc.prompt.hide()
        if s is None:
            return
        s.set_auto_reading_ask(False)
        rec = getattr(self.win, "recognition", None)
        if rec is not None and rec._record_key() is not None:
            rec.remember()
            self.say(translate("AutoReading", "此曲將不再詢問是否自動推測讀音（仍可從「歌詞 ▸ 讀音」使用）。"))
        else:
            self.say(translate("AutoReading", "本次不推測讀音（新文件無法記住此選擇，下次開啟時仍會詢問）。"))

    # ------------------------------------------------------------------ 開始

    def start(self, selection=True):
        s = self.doc.session
        if s is None:
            return
        tapping = getattr(self.editing, "tapping", None)
        if tapping is not None and tapping.active:
            self.say(translate("AutoReading", "打點模式中無法使用自動推測讀音。"))
            return
        if self._waiting:
            self.say(translate("AutoReading", "正在載入辭典，請稍候。"))
            return
        if not s.auto_reading_is_japanese("auto") and not self.confirm(
            self.win,
            translate("AutoReading", "自動推測讀音"),
            translate("AutoReading", "這首歌似乎不是日文，漢字將以日文推測讀音。仍要推測嗎？"),
        ):
            return
        only = self._selected_lines(s) if selection else None
        if self.dict.engine is None:
            self._show_progress()
        self._waiting = True
        # 辭典整個程式共用一份、在背景載入：載好時這個視窗可能已經關掉了
        self.dict.request(
            lambda engine: self._loaded(s, only, engine) if isValid(self.win) else None,
            lambda code, detail: self._load_failed(code, detail) if isValid(self.win) else None,
        )

    def _selected_lines(self, s):
        rng = s.selection_range()
        if rng is not None:
            return [line for line, _units in rng[1]]
        sel = s.selection
        return [sel[1]] if sel is not None else None

    def _show_progress(self):
        if self.progress is None:
            self.progress = LoadProgress(self.win)
            self.progress.setObjectName("status.dictionaryLoad")
            self.win.statusBar().addPermanentWidget(self.progress)
        self.progress.start(translate("AutoReading", "正在載入辭典…"), self.dict)

    def _stop_progress(self):
        if self.progress is not None:
            self.progress.stop()

    def _load_failed(self, code, detail):
        self._waiting = False
        self._stop_progress()
        if code == "cancelled":
            self.say(translate("AutoReading", "已取消載入辭典。"))
            return
        logger = getattr(self.win, "logger", None)
        if logger is not None:
            logger.event("warning", "dictionary." + code, detail)
        self.warn(
            self.win,
            translate("AutoReading", "自動推測讀音"),
            translate("AutoReading", "辭典檔已毀損或不完整，請重新安裝 {app}。"),
        )

    def _loaded(self, session, only, engine):
        self._waiting = False
        self._stop_progress()
        why = getattr(engine, "furigana_problem", None)
        if why and not self._told_furigana:
            # 逐字讀音資料壞了：整塊一份、說明一次（§2.6）
            self._told_furigana = True
            logger = getattr(self.win, "logger", None)
            if logger is not None:
                logger.event("warning", "dictionary.furigana", why)
            self.say(translate("AutoReading", "逐字讀音資料已毀損或不完整：讀音將以整個漢字塊標注，不拆分至每個字。"), 10_000)
        s = self.doc.session
        if s is not session or s is None:
            # 載入辭典的時候換了文件：不接著做（再按一次就好，辭典已經載好）
            return
        p = self._preview(s, engine, only, [])
        if not p["items"] and not p["skipped"]:
            self.say(
                translate("AutoReading", "選取的行中沒有需要標注讀音的漢字。")
                if only is not None
                else translate("AutoReading", "此曲沒有需要標注讀音的漢字。")
            )
            return
        dlg = PreviewDialog(
            self.win,
            p,
            self._number,
            self._text,
            more=lambda add: self._preview(s, engine, only, add),
            jump=self._jump,
        )
        self.dialog = dlg
        accepted = self.run(dlg) == QDialog.DialogCode.Accepted
        self.dialog = None
        if accepted:
            self._commit(s, dlg)

    def _preview(self, s, engine, only, add):
        store = self.settings.store if self.settings is not None else None
        return s.auto_reading_preview(engine, only=only, add=list(add), table=store, song=self._song())

    def _song(self):
        """我的讀音表認「同一首」的鑰匙：這首記住的設定的鍵（雜湊）；新文件沒有。"""
        s = self.doc.session
        key = s.song_record_key() if s is not None else None
        if key is None:
            return None
        return json.loads(key).get("sha256")

    # ------------------------------------------------------------------ 套用

    def _commit(self, s, dlg):
        rows = dlg.chosen()
        if not rows:
            return
        try:
            cs = s.auto_reading_commit(dlg.preview["revision"], dlg.picks())
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            self.say(
                translate("AutoReading", "打點模式中無法使用自動推測讀音。")
                if why == "tapping"
                else translate("AutoReading", "預覽開啟期間歌詞已變更，未套用；請重新推測。")
                if why == "stale"
                else why
            )
            return
        self.editing._apply(cs)
        results = cs["results"]
        ok = [r for r, res in zip(rows, results, strict=False) if res is None]
        if ok:
            self._done.append(self._learn([(r.item["surface"], r.reading, r.how()) for r in ok if r.how() is not None]))
            self._undone.clear()
        text = translate("AutoReading", "已補上 {0} 份讀音。").format(len(ok))
        missed = len(rows) - len(ok)
        if missed:
            text += translate("AutoReading", "{0} 份未套用（該段文字已有讀音，或跨越單位的中間）。").format(missed)
        self.say(text, 8000)

    def _learn(self, wanted):
        """學進我的讀音表；回 [(寫法, 讀音, 怎麼來的, 套用前)]（復原用）。寫不進去時在狀態列說一次。"""
        learned = []
        if self.settings is None:
            return learned
        song = self._song()
        failed = None
        for surface, reading, how in wanted:
            saved, before = self.settings.readings_learn(surface, reading, how, song)
            if saved.ok:
                learned.append((surface, reading, how, before))
            elif failed is None:
                failed = saved
        if failed is not None:
            self.say(translate("AutoReading", "讀音已補上，但我的讀音表未能儲存（{0}）。").format(failed.code), 8000)
        return learned

    def _applied(self, cs):
        """復原、重做自動推測那一步時，學到的條目跟著放回、再學一次（§2.5「復原」）。"""
        new = (cs.get("undo"), cs.get("redo"))
        old = self._labels
        self._labels = new
        if new == old or self.settings is None:
            return
        if old[0] is not None and old[0][0] == "auto_reading" and new[1] == old[0]:
            if self._done:
                learned = self._done.pop()
                for surface, reading, _how, before in reversed(learned):
                    self.settings.readings_restore(surface, reading, before)
                self._undone.append(learned)
        elif old[1] is not None and old[1][0] == "auto_reading" and new[0] == old[1] and self._undone:
            learned = self._undone.pop()
            self._done.append(self._learn([(surface, reading, how) for surface, reading, how, _b in learned]))

    # ------------------------------------------------------------------ 歌詞表

    def _row(self, line):
        s = self.doc.session
        r = s.row_of_line(line) if s is not None else None
        return s.rows(r, r + 1)[0] if r is not None else None

    def _number(self, line):
        row = self._row(line)
        return str(row[3]) if row is not None else None

    def _text(self, line):
        row = self._row(line)
        return "".join(u[1] for u in row[7]) if row is not None else None

    def _jump(self, track, line):
        row = self._row(line)
        if row is not None:
            self.editing.on_click(row[1] if track is None else track, line, "head")
