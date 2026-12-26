"""「翻譯」面板（studio-ui §1.9；翻譯、羅馬字、同時歌詞軌共用；§3.2 S17）。

- 上方選一條軌（非主軌，照軌的排序）；下面逐行列出每一行主歌詞與這條軌上配對到它的行，沒有配對的行接在它所屬那一組的
  後面（屬於「第一行之前」的排在最上面），標「未配對」。
- 在某一行主歌詞旁輸入就是新增配對到那一行的行（同時歌詞照切分規則切；翻譯、羅馬字整行一個單位）；改已有的行走原地改字
  （tap-flow §6.1：會丟時間先列出並詢問）；把整行文字清空＝刪除這一行（有自己的時間時先確認，走刪除行）。
  按 Enter 或離開那一格時提交；存檔、匯出、關閉、進打點模式之前也先提交。都一步就能復原。
- 「目前軌」：焦點在這個面板時，軌設定、刪除目前軌、重新對齊到行作用在這裡選的軌（studio-ui §2.2）。
- 面板預設收起（PV-41），從「檢視 ▸ 面板 ▸ 翻譯」打開。打點模式中不能編輯。
"""

import karastella
from karastella_qt import ime
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt
from PySide6.QtWidgets import (
    QAbstractItemDelegate,
    QAbstractItemView,
    QApplication,
    QComboBox,
    QDockWidget,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMenu,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)
from shiboken6 import isValid

from karastella_studio.lyrics_table import track_name

# 預設收起（PV-41）
VISIBLE_BY_DEFAULT = False
COL_NUMBER, COL_MAIN, COL_TEXT = 0, 1, 2
ROW_ROLE = Qt.ItemDataRole.UserRole


class TranslationPanel(QObject):
    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        self._filling = False
        # 正在提交這裡打的那一格；正在替存檔、進打點模式先收尾
        self._committing = self._settling = False
        self._session = None
        box = QWidget()
        col = QVBoxLayout(box)
        col.setContentsMargins(4, 4, 4, 4)
        top = QHBoxLayout()
        label = QLabel(translate("TranslationPanel", "軌(&K)："))
        self.track_box = QComboBox()
        self.track_box.setObjectName("translation.track")
        self.track_box.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.track_box.customContextMenuRequested.connect(self._track_menu)
        # 軌清單上按 Del＝刪除那一條軌（先確認；studio-ui §3.3）
        self.track_box.installEventFilter(self)
        label.setBuddy(self.track_box)
        top.addWidget(label)
        top.addWidget(self.track_box, 1)
        col.addLayout(top)
        self.note = QLabel()
        self.note.setObjectName("translation.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        self.table = hinted(QTableWidget(0, 3))
        self.table.setObjectName("translation.table")
        self.table.setItemDelegate(ime.CellDelegate(self.table))
        self.table.setHorizontalHeaderLabels(
            [translate("TranslationPanel", "行"), translate("TranslationPanel", "主歌詞"), translate("TranslationPanel", "這條軌")]
        )
        self.table.verticalHeader().setVisible(False)
        self.table.horizontalHeader().setStretchLastSection(True)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectItems)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        col.addWidget(self.table, 1)
        self.dock = QDockWidget(translate("TranslationPanel", "翻譯"), win)
        self.dock.setObjectName("dock.translation")
        self.dock.setWidget(box)
        win.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, self.dock)
        panel = registry.action("view.panel.translation")
        panel.setChecked(VISIBLE_BY_DEFAULT)
        self.dock.setVisible(VISIBLE_BY_DEFAULT)
        panel.toggled.connect(self.dock.setVisible)
        self.dock.toggleViewAction().toggled.connect(panel.setChecked)
        self.track_box.currentIndexChanged.connect(lambda _i: self.refresh())
        self.table.itemChanged.connect(self._changed)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self._editable())
        editing.applied.connect(lambda _cs: self.refresh(tracks=True))
        document.sessionChanged.connect(lambda: self.refresh(tracks=True))
        document.settlers.append(self.settle)
        self.refresh(tracks=True)

    # ------------------------------------------------------------------ 狀態

    def track(self):
        """面板選的軌 id（沒有非主軌時 None）。"""
        return self.track_box.currentData()

    def eventFilter(self, watched, e):
        keys = watched is self.track_box and e.type() in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress)
        if keys and e.key() == Qt.Key.Key_Delete and e.modifiers() == Qt.KeyboardModifier.NoModifier:
            e.accept()
            if e.type() == QEvent.Type.KeyPress:
                self.reg.action("lyric.track.delete").trigger()
            return True
        return super().eventFilter(watched, e)

    def has_focus(self):
        w = self.win.focusWidget() if hasattr(self.win, "focusWidget") else None
        return w is not None and (w is self.table or w is self.track_box or self.table.isAncestorOf(w))

    def _editable(self):
        tapping = self.reg.action("tag.tapMode").isChecked()
        self.table.setEditTriggers(
            QAbstractItemView.EditTrigger.NoEditTriggers
            if tapping
            else QAbstractItemView.EditTrigger.DoubleClicked
            | QAbstractItemView.EditTrigger.EditKeyPressed
            | QAbstractItemView.EditTrigger.AnyKeyPressed
            | QAbstractItemView.EditTrigger.SelectedClicked
        )

    def _typing(self):
        """正在打字的那一格：（編輯框, 那一格）；沒有回 None。"""
        item = self.table.currentItem()
        box = next((w for w in self.table.viewport().findChildren(QLineEdit) if not w.isHidden()), None)
        return None if box is None or item is None or item.column() != COL_TEXT else (box, item)

    def settle(self):
        """打到一半的那一格先提交（`Document.settle`）。使用者在影響預覽按了取消、或核心不收時回 False。"""
        if self._typing() is None:
            return True
        ime.finish()
        at = self._typing()
        if at is None:
            return True
        box, item = at
        s, before = self.doc.session, self.doc.session.revision
        selected = s.selection
        same = box.text() == item.data(ROW_ROLE)[2]
        delegate = self.table.itemDelegate()
        self._settling = True
        try:
            delegate.commitData.emit(box)
            if isValid(box) and not box.isHidden():
                delegate.closeEditor.emit(box, QAbstractItemDelegate.EndEditHint.NoHint)
        finally:
            self._settling = False
        # 改字會選到翻譯那一行；接著要做的事（打點、刪除）照原來選的那一行
        if selected is not None and s.selection != selected and s.row_of(selected[0], selected[1]) is not None:
            self.editing.on_click(*selected[:3])
        return same or s.revision != before

    def refresh(self, tracks=False):
        """照文件重畫。別處改了文件（例：選單的「復原」）而這裡正在打字時，重畫之後接著打，不蓋掉。"""
        at = None if self._committing or self._settling else self._typing()
        session = self.doc.session
        keep = None
        if at is not None and session is self._session:
            box, item = at
            main, line, old = item.data(ROW_ROLE)
            if box.text() != old:
                keep = (self.track(), main, line, box.text())
        self._fill(tracks)
        self._session = session
        if keep is None:
            return
        _track, main, line, text = keep
        rows = [self.table.item(r, COL_TEXT) for r in range(self.table.rowCount())] if keep[0] == self.track() else []
        # 原來的那一行；它不在了（例：復原掉剛新增的那一行）就放在同一行主歌詞旁空著的那一格
        at = next((i for i in rows if i.data(ROW_ROLE)[:2] == (main, line)), None)
        if at is None and main is not None:
            at = next((i for i in rows if i.data(ROW_ROLE)[:2] == (main, None)), None)
        if at is not None and not self.reg.action("tag.tapMode").isChecked():
            self.table.setCurrentItem(at)
            self.table.editItem(at)
            again = self._typing()
            if again is not None:
                again[0].setText(text)
                return
        self._say(translate("TextEditing", "此行在輸入期間已變更，輸入的文字未套用。"))

    def _fill(self, tracks):
        s = self.doc.session
        if tracks:
            keep = self.track()
            self.track_box.blockSignals(True)
            self.track_box.clear()
            if s is not None:
                for tid, role, label in s.track_list():
                    if role != "main":
                        # 軌名是你取的：選單以外不用把 & 改寫
                        self.track_box.addItem(track_name(label), tid)
            at = self.track_box.findData(keep)
            self.track_box.setCurrentIndex(at if at >= 0 else (0 if self.track_box.count() else -1))
            self.track_box.blockSignals(False)
        track = self.track()
        self._filling = True
        cur = (self.table.currentRow(), self.table.currentColumn())
        # 剛打完一格：編輯框跟著舊的列一起消失，焦點要還給清單，方向鍵才能接著到下一行
        at = QApplication.focusWidget()
        typing = at is not None and at is not self.table and self.table.isAncestorOf(at)
        self.table.setRowCount(0)
        if s is None or track is None:
            self.note.setText(
                translate("TranslationPanel", "尚無翻譯、羅馬字或同時歌詞軌：請從「歌詞 ▸ 軌」選單新增。") if s is not None else ""
            )
            self.note.setVisible(s is not None)
            self.table.setEnabled(False)
            self._filling = False
            return
        self.note.setVisible(False)
        self.table.setEnabled(True)
        self.table.horizontalHeaderItem(COL_TEXT).setText(self.track_box.currentText())
        try:
            rows = s.pair_rows(track)
        except karastella.EditRefused:
            rows = []
        self.table.setRowCount(len(rows))
        for r, (main, number, main_text, line, text) in enumerate(rows):
            num = QTableWidgetItem(str(number) if number is not None else translate("TranslationPanel", "未配對"))
            num.setFlags(num.flags() & ~Qt.ItemFlag.ItemIsEditable)
            mt = QTableWidgetItem(main_text)
            mt.setFlags(mt.flags() & ~Qt.ItemFlag.ItemIsEditable)
            tx = QTableWidgetItem(text)
            tx.setData(ROW_ROLE, (main, line, text))
            for c, item in ((COL_NUMBER, num), (COL_MAIN, mt), (COL_TEXT, tx)):
                self.table.setItem(r, c, item)
        self.table.resizeColumnToContents(COL_NUMBER)
        if 0 <= cur[0] < len(rows):
            self.table.setCurrentCell(cur[0], max(0, cur[1]))
        if typing:
            self.table.setFocus(Qt.FocusReason.OtherFocusReason)
        self._editable()
        self._filling = False

    # ------------------------------------------------------------------ 提交

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _changed(self, item):
        if self._filling or item.column() != COL_TEXT:
            return
        self._committing = True
        try:
            self._commit(item)
        finally:
            self._committing = False

    def _commit(self, item):
        main, line, old = item.data(ROW_ROLE)
        text = item.text().replace("\r", "").replace("\n", " ")
        track = self.track()
        if text == old:
            return
        s = self.doc.session
        if self.reg.action("tag.tapMode").isChecked() and not self._settling:
            self._say(translate("TranslationPanel", "打點模式中無法編輯翻譯面板。"))
            self.refresh()
            return
        if line is None:
            if not text:
                return
            rules, latin = self.segmenting.rules()
            try:
                _id, cs = s.add_pair_line(track, main, text, rules=rules, latin_split=latin)
            except karastella.EditRefused as e:
                from karastella_studio.tracks import refusal_text

                self._say(refusal_text(e.args[0] if e.args else ""))
                self.refresh()
                return
            self.editing._apply(cs)
            return
        if not text:
            # 清空＝刪除這一行（有自己的時間時，刪除行會先列出並詢問）
            with self.editing.keep_selection():
                s.select(track, line, "head")
                self.win.lineops.run("delete")
        else:
            self.win.textedit.commit(track, line, text)
        # 取消、拒絕時照文件重畫
        self.refresh()

    # ------------------------------------------------------------------ 右鍵（S17）

    def build_track_menu(self):
        """S17：軌 ▸（軌設定…／刪除目前軌…） ― 顯示翻譯軌 ▸ 或 顯示同時歌詞軌 ▸（依軌的種類）。"""
        menu = QMenu(self.win)
        menus = getattr(self.win, "menus", {})
        s = self.doc.session
        role = None
        if s is not None and self.track() is not None:
            role = next((r for tid, r, _l in s.track_list() if tid == self.track()), None)
        track_menu = menus.get("menu.lyric.track")
        if track_menu is not None:
            menu.addMenu(track_menu)
        view = {"simultaneous": "menu.view.simultaneous", "translation": "menu.view.translation", "romanization": "menu.view.translation"}.get(role)
        if view and menus.get(view) is not None:
            menu.addSeparator()
            menu.addMenu(menus[view])
        return menu

    def _track_menu(self, pos):
        # 右鍵時焦點在面板：軌 ▸ 的指令作用在這裡選的軌
        self.track_box.setFocus(Qt.FocusReason.PopupFocusReason)
        self.win.tracks.update_enabled()
        self.build_track_menu().exec(self.track_box.mapToGlobal(pos))
