"""標註（studio-ui §2.2「歌詞 ▸ 標註 ▸」、§3.2 S1／S2／S3；design/dialogs §6「管理演唱者」；ir-reference §4.3、IR-10）。

- 全部手動標註，不從括號或引號推斷（authoring-conventions §2）；作用在選取的行所在的軌（翻譯、羅馬字列上不標，狀態列說明）。
- 演唱者 ▸：名單（可以複選 ☑；選取的行有的有、有的沒有時寫「（部分）」）／無／管理演唱者…；按名單上的一位：選取的行都有時
  拿掉，否則加上。聲部 ▸ 主唱／伴唱／即興／合唱／無（單位；有的不同時都不勾）。強調 ☑（單位）、結尾標記 ☑、資訊行 ☑（行）。
- 管理演唱者…：清單（名稱、讀音、顏色、種類），新增…、編輯…、刪除…（用到的先說明會影響幾行）；顏色用程式自己的選色器
  （dialogs §1.1）；改名時單位上 WebVTT 逐段的演唱者名跟著改。每次改動一步就能復原；按「關閉」離開。
- 不動時間：打點模式中照樣可以用。對話框怎麼顯示可以換掉（測試用 `Marks.run`、`Marks.pick_color`）。
"""

import re

import karastella
from karastella_qt.colorpicker import ColorPicker
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QActionGroup, QColor
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMenu,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
)

from karastella_studio import source_mode

PARTS = {
    "lyric.mark.part.lead": "lead",
    "lyric.mark.part.backing": "backing",
    "lyric.mark.part.adlib": "adlib",
    "lyric.mark.part.chorus": "chorus",
    "lyric.mark.part.none": None,
}
TOGGLES = ("lyric.mark.emphasis", "lyric.mark.ending", "lyric.mark.info")
IDS = ("lyric.mark.singer.none", "lyric.mark.singer.manage", *PARTS, *TOGGLES)
SINGER_MENU = "menu.lyric.mark.singer"
KINDS = ("person", "group", "all")


def refusal_text(why):
    return {
        "not_mark_track": translate("Marks", "翻譯、羅馬字軌的行不標演唱者、聲部與行標記。"),
        "no_selection": translate("Marks", "先選一行或一個單位。"),
        "no_singer": translate("Marks", "找不到這位演唱者。"),
        "singer_empty_name": translate("Marks", "演唱者的名稱不得為空白。"),
        "singer_duplicate_name": translate("Marks", "已經有同名的演唱者。"),
        "singer_bad_color": translate("Marks", "顏色要寫成 #RRGGBB。"),
        "mark_unchanged": translate("Marks", "無需變更。"),
        "read_only": translate("Marks", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


def kind_text(kind):
    return {
        "person": translate("Marks", "個人"),
        "group": translate("Marks", "團體"),
        "all": translate("Marks", "全員"),
    }[kind]


def color_source_text(source, n, color):
    """管理演唱者的顏色欄寫什麼：自己設的寫色碼，其餘寫顏色從哪來。"""
    if source == "own":
        return color or ""
    return {
        "table": translate("Marks", "桌面歌詞設定"),
        "first": translate("Marks", "自動・已唱色"),
        "palette": translate("Marks", "自動（第 {0} 色）").format(n),
        "chorus": translate("Marks", "自動・合唱色"),
    }.get(source, translate("Marks", "自動（未演唱）"))


def swatch(color):
    """顏色欄前面的色塊（字不壓在顏色上，深淺色主題都看得清楚）。"""
    from PySide6.QtGui import QIcon, QPainter, QPixmap

    pm = QPixmap(14, 14)
    pm.fill(Qt.GlobalColor.transparent)
    p = QPainter(pm)
    p.setPen(QColor(0, 0, 0, 110))
    p.setBrush(QColor(color))
    p.drawRect(0, 0, 13, 13)
    p.end()
    return QIcon(pm)


def pick_color(parent, current):
    """程式自己的選色器（dialogs §1.1：不用 QColorDialog，它會把自訂顏色寫進 Qt 的共用設定）；取消時 None。"""
    dlg = ColorPicker(parent, current)
    if dlg.exec() != QDialog.DialogCode.Accepted:
        return None
    return dlg.value()


class SingerDialog(Dialog):
    """新增或編輯一位演唱者。"""

    def __init__(self, parent, marks, singer=None):
        super().__init__(parent)
        self.setObjectName("dialog.singer")
        self.setWindowTitle(translate("Marks", "編輯演唱者") if singer else translate("Marks", "新增演唱者"))
        _id, name, reading, color, kind = singer or (None, "", None, None, "person")
        col = QVBoxLayout(self)
        form = QFormLayout()
        self.name = QLineEdit(name)
        self.name.setObjectName("singer.name")
        ln = QLabel(translate("Marks", "名稱(&N)："))
        ln.setBuddy(self.name)
        form.addRow(ln, self.name)
        self.reading = QLineEdit(reading or "")
        self.reading.setObjectName("singer.reading")
        lr = QLabel(translate("Marks", "讀音(&R)："))
        lr.setBuddy(self.reading)
        form.addRow(lr, self.reading)
        row = QHBoxLayout()
        self.color = QLineEdit(color or "")
        self.color.setObjectName("singer.color")
        self.color.setPlaceholderText("#RRGGBB")
        self.pick = QPushButton(translate("Marks", "選色…(&P)"))
        self.pick.setObjectName("singer.pick")
        self.pick.setAutoDefault(False)
        self.pick.clicked.connect(lambda: self._pick(marks))
        row.addWidget(self.color, 1)
        row.addWidget(self.pick)
        lc = QLabel(translate("Marks", "顏色(&C)："))
        lc.setBuddy(self.color)
        form.addRow(lc, row)
        self.kind = QComboBox()
        self.kind.setObjectName("singer.kind")
        for k in KINDS:
            self.kind.addItem(kind_text(k), k)
        self.kind.setCurrentIndex(max(0, self.kind.findData(kind)))
        lk = QLabel(translate("Marks", "種類(&K)："))
        lk.setBuddy(self.kind)
        form.addRow(lk, self.kind)
        col.addLayout(form)
        # 不能按確定的原因寫在這裡，對話框留著（打的字不會不見）
        self._taken = {s[1].strip() for s in marks.doc.session.singers() if s[0] != _id}
        self.message = QLabel()
        self.message.setObjectName("singer.message")
        self.message.setTextFormat(Qt.TextFormat.PlainText)
        self.message.setWordWrap(True)
        self.message.hide()
        col.addWidget(self.message)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("Marks", "取消"))
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Marks", "確定(&O)"))
        self.ok.setObjectName("singer.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)

    def problem(self):
        """不能用的原因（核心會拒絕的那幾種）與該改的欄位；沒有時 None。"""
        name, color = self.name.text().strip(), self.color.text().strip()
        if not name:
            return "singer_empty_name", self.name
        if name in self._taken:
            return "singer_duplicate_name", self.name
        if color and not re.fullmatch(r"#[0-9A-Fa-f]{6}", color):
            return "singer_bad_color", self.color
        return None

    def accept(self):
        bad = self.problem()
        if bad is None:
            super().accept()
            return
        self.message.setText(refusal_text(bad[0]))
        self.message.show()
        bad[1].setFocus()

    def _pick(self, marks):
        c = marks.pick_color(self, self.color.text().strip() or None)
        if c is not None:
            self.color.setText(c)

    def values(self):
        return {
            "name": self.name.text(),
            "reading": self.reading.text() or None,
            "color": self.color.text().strip() or None,
            "kind": self.kind.currentData(),
        }


class ConfirmDialog(Dialog):
    CONFIRM = True
    """刪除演唱者的確認（預設按鈕是取消）。"""

    def __init__(self, parent, text):
        super().__init__(parent)
        self.setObjectName("dialog.singerDelete")
        self.setWindowTitle(translate("Marks", "刪除演唱者"))
        col = QVBoxLayout(self)
        label = QLabel(text)
        label.setWordWrap(True)
        label.setObjectName("singerDelete.text")
        col.addWidget(label)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Marks", "取消"))
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Marks", "刪除(&D)"))
        self.ok.setObjectName("singerDelete.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setAutoDefault(False)
        self.cancel.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)


class SingersDialog(Dialog):
    """管理演唱者：清單、新增、編輯、刪除；每次改動馬上套用、一步就能復原。"""

    def __init__(self, win, marks):
        super().__init__(win)
        self.marks = marks
        self.setObjectName("dialog.singers")
        self.setWindowTitle(translate("Marks", "管理演唱者"))
        col = QVBoxLayout(self)
        self.table = hinted(QTableWidget(0, 4))
        self.table.setObjectName("singers.table")
        self.table.setHorizontalHeaderLabels([translate("Marks", "名稱"), translate("Marks", "讀音"), translate("Marks", "顏色"), translate("Marks", "種類")])
        self.table.verticalHeader().setVisible(False)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.table.horizontalHeader().setStretchLastSection(True)
        self.table.doubleClicked.connect(lambda _i: self.edit())
        col.addWidget(self.table, 1)
        # 第一位（用已唱色）與自動的顏色：平常照唱的句數；勾了照這張表的順序（singer-display V-3）
        self.by_list = QCheckBox(translate("Marks", "依此順序決定第一位與自動的顏色（不依演唱的句數）(&O)"))
        self.by_list.setObjectName("singers.byList")
        self.by_list.clicked.connect(self.set_by_list)
        col.addWidget(self.by_list)
        self.note = QLabel()
        self.note.setObjectName("singers.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        self.add_button = QPushButton(translate("Marks", "新增…(&A)"))
        self.add_button.setObjectName("singers.add")
        self.edit_button = QPushButton(translate("Marks", "編輯…(&E)"))
        self.edit_button.setObjectName("singers.edit")
        self.delete_button = QPushButton(translate("Marks", "刪除…(&D)"))
        self.delete_button.setObjectName("singers.delete")
        self.up_button = QPushButton(translate("Marks", "上移(&U)"))
        self.up_button.setObjectName("singers.up")
        self.down_button = QPushButton(translate("Marks", "下移(&W)"))
        self.down_button.setObjectName("singers.down")
        close = QPushButton(translate("Marks", "關閉"))
        close.setObjectName("singers.close")
        close.clicked.connect(self.accept)
        for b in (self.add_button, self.edit_button, self.delete_button, self.up_button, self.down_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        buttons.addStretch(1)
        buttons.addWidget(close)
        col.addLayout(buttons)
        self.add_button.clicked.connect(self.add)
        self.edit_button.clicked.connect(self.edit)
        self.delete_button.clicked.connect(self.delete)
        self.up_button.clicked.connect(lambda: self.move_row(True))
        self.down_button.clicked.connect(lambda: self.move_row(False))
        self.table.itemSelectionChanged.connect(self._enable)
        # D4：新增 ― 刪除 ― 變更顏色 ― 上移／下移
        self.table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.table.customContextMenuRequested.connect(lambda pos: self.build_menu().exec(self.table.viewport().mapToGlobal(pos)))
        self.refresh()

    def build_menu(self):
        menu = QMenu(self)
        menu.setObjectName("singers.menu")
        menu.addAction(translate("Marks", "新增…(&A)"), self.add).setObjectName("singers.menu.add")
        menu.addSeparator()
        d = menu.addAction(translate("Marks", "刪除…(&D)"), self.delete)
        d.setObjectName("singers.menu.delete")
        menu.addSeparator()
        c = menu.addAction(translate("Marks", "變更顏色…(&C)"), self.change_color)
        c.setObjectName("singers.menu.color")
        menu.addSeparator()
        u = menu.addAction(translate("Marks", "上移(&U)"), lambda: self.move_row(True))
        u.setObjectName("singers.menu.up")
        w = menu.addAction(translate("Marks", "下移(&W)"), lambda: self.move_row(False))
        w.setObjectName("singers.menu.down")
        on = self.current() is not None
        d.setEnabled(on)
        c.setEnabled(on)
        u.setEnabled(self.up_button.isEnabled())
        w.setEnabled(self.down_button.isEnabled())
        return menu

    def set_by_list(self, on):
        self.marks.apply(lambda s: s.set_singers_by_list(on))
        self._refresh_kept()

    def move_row(self, up):
        cur = self.current()
        if cur is None:
            return
        self.marks.apply(lambda s: s.move_singer(cur[0], up))
        self.refresh(select=cur[0])

    def _refresh_kept(self):
        cur = self.current()
        self.refresh(select=cur[0] if cur is not None else None)

    def change_color(self):
        cur = self.current()
        if cur is None:
            return
        color = self.marks.pick_color(self, cur[3])
        if color is None:
            return
        sid, name, reading, _color, kind = cur
        self.marks.apply(lambda s: s.edit_singer(sid, name, reading=reading, color=color, kind=kind))
        self.refresh(select=sid)

    def rows(self):
        return self.marks.doc.session.singers()

    def refresh(self, select=None):
        rows = self.rows()
        auto = self.marks.singer_colors()
        self.table.setRowCount(len(rows))
        for r, (sid, name, reading, color, kind) in enumerate(rows):
            # 沒設顏色的也寫出桌面歌詞與預覽實際用的顏色與來源
            shown, source, n = auto.get(sid, (color, "own" if color else "unused", 0))
            if color:
                shown, source = color, "own"
            cells = [name, reading or "", color_source_text(source, n, shown), kind_text(kind)]
            for c, text in enumerate(cells):
                item = QTableWidgetItem(text)
                item.setData(Qt.ItemDataRole.UserRole, sid)
                if c == 2:
                    item.setData(Qt.ItemDataRole.UserRole + 1, source)
                    if shown:
                        item.setIcon(swatch(shown))
                        item.setToolTip(shown)
                self.table.setItem(r, c, item)
            if sid == select:
                self.table.selectRow(r)
        self.table.resizeColumnsToContents()
        self.note.setText("" if rows else translate("Marks", "尚無演唱者：請按「新增…」。"))
        self.by_list.setChecked(self.marks.doc.session.singers_by_list)
        self.by_list.setEnabled(len(rows) > 1)
        self._enable()

    def current(self):
        r = self.table.currentRow()
        rows = self.rows()
        return rows[r] if 0 <= r < len(rows) and self.table.selectedItems() else None

    def _enable(self):
        on = self.current() is not None
        self.edit_button.setEnabled(on)
        self.delete_button.setEnabled(on)
        r, n = self.table.currentRow(), self.table.rowCount()
        # 還照句數時表的順序不是名次：移一位會先排成現在的名次，所以頭尾也讓按
        free = on and n > 1 and not self.marks.doc.session.singers_by_list
        self.up_button.setEnabled(free or on and r > 0)
        self.down_button.setEnabled(free or on and r < n - 1)

    def add(self):
        dlg = SingerDialog(self, self.marks)
        if self.marks.run(dlg) != QDialog.DialogCode.Accepted:
            return
        sid = self.marks.apply(lambda s: s.add_singer(**dlg.values()), returns_id=True)
        self.refresh(select=sid)

    def edit(self):
        cur = self.current()
        if cur is None:
            return
        dlg = SingerDialog(self, self.marks, cur)
        if self.marks.run(dlg) != QDialog.DialogCode.Accepted:
            return
        self.marks.apply(lambda s: s.edit_singer(cur[0], **dlg.values()))
        self.refresh(select=cur[0])

    def delete(self):
        cur = self.current()
        if cur is None:
            return
        n = self.marks.doc.session.singer_usage(cur[0])
        text = (
            translate("Marks", "「{0}」使用於 {1} 行；刪除後，這些行將不再標示此演唱者。可用 Ctrl+Z 復原。").format(cur[1], n)
            if n
            else translate("Marks", "刪除「{0}」（未使用於任何行）。可用 Ctrl+Z 復原。").format(cur[1])
        )
        if self.marks.run(ConfirmDialog(self, text)) != QDialog.DialogCode.Accepted:
            return
        self.marks.apply(lambda s: s.delete_singer(cur[0]))
        self.refresh()


class Marks(QObject):
    run = staticmethod(lambda d: d.exec())
    pick_color = staticmethod(pick_color)

    def singer_colors(self):
        """每位演唱者 id → (顏色, 來源, 第 n 色)：和預覽、桌面歌詞同一套設定（已唱色、合唱色、名字 → 顏色）。"""
        preview = getattr(self.win, "preview", None)
        o = getattr(preview, "_singers", None) or {}
        try:
            got = self.doc.session.singer_colors(
                singer_first=o.get("singer_first", "#40b0ff"),
                singer_chorus=o.get("singer_chorus", "#ffc20e"),
                singer_colors=o.get("singer_colors", {}),
                singer_palette=o.get("singer_palette", []),
            )
        except (AttributeError, ValueError):
            return {}
        return {sid: (color, source, n) for sid, color, source, n in got}

    def __init__(self, win, document, registry, editing):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.parts = QActionGroup(self)
        self.parts.setExclusive(False)
        for cid, part in PARTS.items():
            a = registry.action(cid)
            a.setCheckable(True)
            self.parts.addAction(a)
            a.triggered.connect(lambda _=False, p=part: self.apply(lambda s: s.set_part(p)))
        for cid in TOGGLES:
            registry.action(cid).setCheckable(True)
        registry.action("lyric.mark.emphasis").triggered.connect(lambda _=False: self.apply(lambda s: s.toggle_emphasis()))
        registry.action("lyric.mark.ending").triggered.connect(lambda _=False: self.apply(lambda s: s.toggle_mark("end")))
        registry.action("lyric.mark.info").triggered.connect(lambda _=False: self.apply(lambda s: s.toggle_mark("info")))
        registry.action("lyric.mark.singer.none").triggered.connect(lambda _=False: self.apply(lambda s: s.clear_singers()))
        registry.action("lyric.mark.singer.manage").triggered.connect(self.manage)
        menus = getattr(win, "menus", {})
        for mid in ("menu.lyric.mark", "menu.lyric.mark.part"):
            m = menus.get(mid)
            if m is not None:
                m.aboutToShow.connect(self.update_checks)
        sm = menus.get(SINGER_MENU)
        if sm is not None:
            sm.aboutToShow.connect(lambda: self.fill_singers(sm))
        document.sessionChanged.connect(self.update_enabled)
        editing.applied.connect(lambda _cs: self.update_checks())
        self.update_enabled()

    # ------------------------------------------------------------------ 狀態

    def update_enabled(self):
        on = self.doc.session is not None
        for cid in IDS:
            self.reg.action(cid).setEnabled(on)
        self.update_checks()

    def update_checks(self):
        s = self.doc.session
        st = s.mark_state() if s is not None else None
        for cid, part in PARTS.items():
            self.reg.action(cid).setChecked(bool(st) and not st["part_mixed"] and st["part"] == part)
        for cid, key in (("lyric.mark.emphasis", "emphasis"), ("lyric.mark.ending", "end"), ("lyric.mark.info", "info")):
            self.reg.action(cid).setChecked(bool(st) and st[key] is True)

    def fill_singers(self, menu):
        """演唱者 ▸：名單（勾選）、分隔線、無、管理演唱者…。"""
        keep = [self.reg.action("lyric.mark.singer.none"), self.reg.action("lyric.mark.singer.manage")]
        for a in list(menu.actions()):
            if a not in keep:
                menu.removeAction(a)
                if a.parent() is menu:
                    a.deleteLater()
        s = self.doc.session
        if s is None:
            return
        st = s.mark_state()
        state = dict(st["singers"]) if st else {}
        first = keep[0]
        items = []
        for sid, name, _reading, _color, _kind in s.singers():
            v = state.get(sid, False)
            text = name.replace("&", "&&")
            if v is None:
                text = translate("Marks", "{0}（部分）").format(text)
            a = QAction(text, menu)
            a.setObjectName(f"lyric.mark.singer.{sid}")
            a.setCheckable(True)
            a.setChecked(v is True)
            a.setEnabled(st is not None and not source_mode.locked(self.win))
            a.triggered.connect(lambda _=False, i=sid: self.apply(lambda x: x.toggle_singer(i)))
            items.append(a)
        for a in items:
            menu.insertAction(first, a)
        if items:
            menu.insertSeparator(first)

    # ------------------------------------------------------------------ 指令

    def apply(self, fn, returns_id=False):
        s = self.doc.session
        if s is None:
            return None
        try:
            got = fn(s)
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(refusal_text(e.args[0] if e.args else ""), 5000)
            self.update_checks()
            return None
        if returns_id:
            sid, cs = got
            self.editing._apply(cs)
            return sid
        self.editing._apply(got)
        return None

    def manage(self):
        if self.doc.session is None:
            return
        self.run(SingersDialog(self.win, self))
