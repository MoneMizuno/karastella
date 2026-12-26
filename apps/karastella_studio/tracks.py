"""軌的指令（studio-ui §1.9、§2.2「歌詞 ▸ 軌 ▸」「配對到行…」；design/dialogs §6）。

- 新增翻譯軌／羅馬字軌／同時歌詞軌…、軌設定…：同一個對話框（名稱、語言、種類、拼寫系統、預設聲部、排序）。軌設定作用在
  目前軌（選取所在的軌；沒有選取時是主軌）；主軌的種類固定。種類改成翻譯或羅馬字會拿掉讀音、羅馬字改成別的種類會拿掉
  拼寫系統：先開影響預覽（dialogs §2）。
- 刪除目前軌…：確認對話框寫明軌名、行數、有自己時間的行數（主軌不能刪）；預設按鈕是「取消」。
- 配對到行…：選了一行非主軌的行時可用（多選時停用）；主歌詞的行從清單選，或「不配對」；同一條軌上原本配對到那一行
  主歌詞的行會改成不配對，對話框先寫明。
- 移到軌 ▸：子選單是其他的軌（依軌的排序）＋「新的軌…」（新增軌的對話框，種類預設同時歌詞，按鈕是「新增並移過去」）。
  沒有丟失、也不用你選的直接套用；否則先開影響預覽：搬進翻譯、羅馬字軌會拿掉的讀音，以及搬出主軌的行的配對行改不過去時
  選取消配對（預設）或刪除。影響預覽按取消時，新的軌也不建立。選取裡的原樣行略過，狀態列說明。
- 重新對齊到行…：作用在目前軌（主軌上停用）。同時歌詞軌只重新配對有時間的行、不改時間；影響預覽每一列是
  原配對 → 新配對，逐列勾選，取消勾選的列保留原配對、算佔用，其餘當場重算。翻譯、羅馬字軌的做法還沒定（狀態列說明）。
- 檢視 ▸ 顯示翻譯軌 ▸（翻譯與羅馬字軌）／顯示同時歌詞軌 ▸：各軌 ☑，決定歌詞表、時間軸與預覽顯示哪幾條（studio-ui §1.9）；
  存在專案的工作狀態，不進復原歷史。隱藏選取所在的軌時選取改成它所屬的主歌詞行；跳至隱藏的軌上的行時先勾回來（Editing）。
- 都一步就能復原；打點模式中停用。對話框怎麼顯示可以換掉（測試用 `Tracks.run`）。
"""

import re

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction
from PySide6.QtWidgets import (
    QApplication,
    QComboBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QSpinBox,
    QVBoxLayout,
)

from karastella_studio.impact import CHOOSE, LOSES, MODIFIED, SKIPPED, ImpactPreview
from karastella_studio.lyrics_table import track_name

ROLES = ("translation", "romanization", "simultaneous")
PARTS = ("", "lead", "backing", "adlib", "chorus")
SCHEMES = ("hepburn", "kunrei", "pinyin", "jyutping")
IDS = (
    "lyric.track.addTranslation",
    "lyric.track.addRomanization",
    "lyric.track.addSimultaneous",
    "lyric.track.settings",
    "lyric.track.delete",
    "lyric.pairTo",
    "lyric.moveToTrack.new",
    "lyric.track.realign",
    "lyric.track.followMain",
)
MOVE_MENU = "menu.lyric.moveToTrack"
# 檢視 ▸ 顯示…軌 ▸：選單 ID → (列哪幾種軌, 項目 ID 的前綴)
VIEW_MENUS = {
    "menu.view.translation": (("translation", "romanization"), "view.translation"),
    "menu.view.simultaneous": (("simultaneous",), "view.simultaneous"),
}


def role_text(role):
    return {
        "main": translate("Tracks", "主歌詞"),
        "translation": translate("Tracks", "翻譯"),
        "romanization": translate("Tracks", "羅馬字"),
        "simultaneous": translate("Tracks", "同時歌詞"),
    }[role]


def part_text(part):
    return {
        "": translate("Tracks", "無"),
        "lead": translate("Tracks", "主唱"),
        "backing": translate("Tracks", "伴唱"),
        "adlib": translate("Tracks", "即興"),
        "chorus": translate("Tracks", "合唱"),
    }[part]


def refusal_text(why):
    return {
        "main_track": translate("Tracks", "主歌詞軌無法刪除，亦無法變更種類。"),
        "not_one_line": translate("Tracks", "先選一行翻譯、羅馬字或同時歌詞的行（只選一行）。"),
        "bad_target": translate("Tracks", "找不到指定的主歌詞行。"),
        "bad_lang": translate("Tracks", "語言請以語言標籤表示，例如 ja、zh-Hant、en。"),
        "unchanged": translate("Tracks", "設定沒有變。"),
        "no_selection": translate("Tracks", "先選一行。"),
        "stale_plan": translate("Tracks", "文件已變更，請重新執行。"),
        "read_only": translate("Tracks", "此文件僅供檢視，無法修改。"),
        "bad_target_track": translate("Tracks", "選取的行已在這條軌上。"),
        "nothing_to_move": translate("Tracks", "原樣行無法移至其他軌。"),
        "main_track_realign": translate("Tracks", "「重新對齊到行」僅適用於翻譯、羅馬字或同時歌詞軌，不適用於主歌詞軌。"),
        "realign_unchanged": translate("Tracks", "配對均已對齊，無需變更。"),
        "not_translation_track": translate("Tracks", "「翻譯行的時間依主行」僅適用於翻譯或羅馬字軌。"),
        "follow_unchanged": translate("Tracks", "這條軌的行均已依照主行，無需變更。"),
    }.get(why, why)


class TrackDialog(Dialog):
    """新增軌與軌設定。`spec`：軌設定時的目前設定（dict）；新增時 None、`role` 是要新增的種類。"""

    def __init__(self, win, role, others, spec=None, moving=False):
        super().__init__(win)
        self.setObjectName("dialog.track")
        adding = spec is None
        self.setWindowTitle(translate("Tracks", "新增軌") if adding else translate("Tracks", "軌設定"))
        spec = spec or {"role": role, "name": None, "lang": None, "scheme": None, "part": None, "order": None}
        col = QVBoxLayout(self)
        form = QFormLayout()
        self.name = QLineEdit(spec["name"] or "")
        self.name.setObjectName("track.name")
        self.name.setPlaceholderText(translate("Tracks", "（空白＝依種類自動命名）"))
        label = QLabel(translate("Tracks", "名稱(&N)："))
        label.setBuddy(self.name)
        form.addRow(label, self.name)
        self.lang = QLineEdit(spec["lang"] or "")
        self.lang.setObjectName("track.lang")
        self.lang.setPlaceholderText(translate("Tracks", "例：ja、zh-Hant、en"))
        for w in (self.name, self.lang):
            # 提示字整句看得到
            w.setMinimumWidth(w.fontMetrics().horizontalAdvance(w.placeholderText()) + 24)
        label = QLabel(translate("Tracks", "語言(&L)："))
        label.setBuddy(self.lang)
        form.addRow(label, self.lang)
        self.role = QComboBox()
        self.role.setObjectName("track.role")
        if spec["role"] == "main":
            self.role.addItem(role_text("main"), "main")
            self.role.setEnabled(False)
        else:
            for r in ROLES:
                self.role.addItem(role_text(r), r)
            self.role.setCurrentIndex(max(0, self.role.findData(spec["role"])))
        label = QLabel(translate("Tracks", "種類(&K)："))
        label.setBuddy(self.role)
        form.addRow(label, self.role)
        self.scheme = QComboBox()
        self.scheme.setObjectName("track.scheme")
        self.scheme.setEditable(True)
        self.scheme.addItems(SCHEMES)
        self.scheme.setCurrentText(spec["scheme"] or "")
        self.scheme_label = QLabel(translate("Tracks", "拼寫系統(&S)："))
        self.scheme_label.setBuddy(self.scheme)
        form.addRow(self.scheme_label, self.scheme)
        self.part = QComboBox()
        self.part.setObjectName("track.part")
        for p in PARTS:
            self.part.addItem(part_text(p), p)
        self.part.setCurrentIndex(max(0, self.part.findData(spec["part"] or "")))
        label = QLabel(translate("Tracks", "預設聲部(&P)："))
        label.setBuddy(self.part)
        form.addRow(label, self.part)
        self.order = QSpinBox()
        self.order.setObjectName("track.order")
        # 排序：在非主軌裡第幾條（1 起）
        n = others + (1 if adding else 0)
        self.order.setRange(1, max(1, n))
        self.order.setValue((spec["order"] + 1) if spec["order"] is not None else max(1, n))
        self.order_label = QLabel(translate("Tracks", "排序（第幾條）(&O)："))
        self.order_label.setBuddy(self.order)
        form.addRow(self.order_label, self.order)
        col.addLayout(form)
        note = QLabel(translate("Tracks", "預設聲部：此軌上未標示聲部的單位，在 Studio 的聲部顯示、桌面歌詞與匯出 ASS 時視為此聲部。"))
        note.setWordWrap(True)
        col.addWidget(note)
        # 不能按確定的原因寫在這裡，對話框留著（打的字不會不見）
        self.message = QLabel()
        self.message.setObjectName("track.message")
        self.message.setTextFormat(Qt.TextFormat.PlainText)
        self.message.setWordWrap(True)
        self.message.hide()
        col.addWidget(self.message)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Tracks", "取消"))
        self.cancel.setObjectName("track.cancel")
        self.cancel.clicked.connect(self.reject)
        if moving:
            ok = translate("Tracks", "新增並移過去(&A)")
        else:
            ok = translate("Tracks", "新增(&A)") if adding else translate("Tracks", "套用(&A)")
        self.ok = QPushButton(ok)
        self.ok.setObjectName("track.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        main = spec["role"] == "main"
        for w in (self.order, self.order_label):
            w.setVisible(not main)
        self.role.currentIndexChanged.connect(lambda _i: self._scheme_visible())
        self._scheme_visible()

    def accept(self):
        # 語言標籤的寫法和核心同一條規則（validate.rs 的 is_lang_tag）
        lang = self.lang.text().strip()
        if lang and not re.fullmatch(r"[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*", lang):
            self.message.setText(refusal_text("bad_lang"))
            self.message.show()
            self.lang.setFocus()
            return
        super().accept()

    def _scheme_visible(self):
        on = self.role.currentData() == "romanization"
        self.scheme.setVisible(on)
        self.scheme_label.setVisible(on)

    def values(self):
        return {
            "role": self.role.currentData(),
            "name": self.name.text().strip() or None,
            "lang": self.lang.text().strip() or None,
            "scheme": (self.scheme.currentText().strip() or None) if self.role.currentData() == "romanization" else None,
            "part": self.part.currentData() or None,
            "order": None if self.role.currentData() == "main" else self.order.value() - 1,
        }


class DeleteDialog(Dialog):
    CONFIRM = True
    """刪除目前軌的確認（dialogs §6：不另開影響預覽）。"""

    def __init__(self, win, name, lines, timed, times):
        super().__init__(win)
        self.setObjectName("dialog.trackDelete")
        self.setWindowTitle(translate("Tracks", "刪除目前軌"))
        col = QVBoxLayout(self)
        text = QLabel(
            translate("Tracks", "刪除「{0}」：{1} 行，其中 {2} 行有獨立的時間。可用 Ctrl+Z 復原。").format(name, lines, timed)
        )
        text.setWordWrap(True)
        text.setObjectName("trackDelete.text")
        col.addWidget(text)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Tracks", "取消"))
        self.cancel.setObjectName("trackDelete.cancel")
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(
            translate("Tracks", "刪除（含 {0} 個時間）(&D)").format(times) if times else translate("Tracks", "刪除(&D)")
        )
        self.ok.setObjectName("trackDelete.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setAutoDefault(False)
        self.cancel.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)


class PairDialog(Dialog):
    """配對到行（dialogs §6）。`lines`：[(主歌詞行 id, 第幾行, 文字)]；`current`：目前配對的主歌詞行 id。"""

    def __init__(self, win, session, lines, current):
        super().__init__(win)
        self.s = session
        self.setObjectName("dialog.pair")
        self.setWindowTitle(translate("Tracks", "配對到行"))
        col = QVBoxLayout(self)
        form = QFormLayout()
        self.target = QComboBox()
        self.target.setObjectName("pair.target")
        self.target.addItem(translate("Tracks", "不配對"), None)
        for lid, number, text in lines:
            self.target.addItem(translate("Tracks", "第 {0} 行：{1}").format(number, text), lid)
        self.target.setCurrentIndex(max(0, self.target.findData(current)))
        label = QLabel(translate("Tracks", "配對到主歌詞(&T)："))
        label.setBuddy(self.target)
        form.addRow(label, self.target)
        col.addLayout(form)
        self.note = QLabel()
        self.note.setObjectName("pair.note")
        self.note.setWordWrap(True)
        col.addWidget(self.note)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Tracks", "取消"))
        self.cancel.setObjectName("pair.cancel")
        self.cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Tracks", "套用(&A)"))
        self.ok.setObjectName("pair.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.target.currentIndexChanged.connect(lambda _i: self.refresh())
        self.refresh()

    def refresh(self):
        try:
            other = self.s.pair_info(self.target.currentData())
        except karastella.EditRefused as e:
            self.note.setText(refusal_text(e.args[0] if e.args else ""))
            self.ok.setEnabled(False)
            return
        self.ok.setEnabled(True)
        if other is None:
            self.note.setText("")
            return
        r = self.s.row_of_line(other)
        number = self.s.rows(r, r + 1)[0][3] if r is not None else "?"
        self.note.setText(
            translate("Tracks", "此軌中原本配對到這一行主歌詞的 #{0} 將改為不配對。").format(number)
        )


class Tracks(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        for cid, role in (
            ("lyric.track.addTranslation", "translation"),
            ("lyric.track.addRomanization", "romanization"),
            ("lyric.track.addSimultaneous", "simultaneous"),
        ):
            registry.action(cid).triggered.connect(lambda _=False, r=role: self.add(r))
        registry.action("lyric.track.settings").triggered.connect(self.settings)
        registry.action("lyric.track.delete").triggered.connect(self.delete)
        registry.action("lyric.pairTo").triggered.connect(self.pair)
        registry.action("lyric.moveToTrack.new").triggered.connect(self.move_new)
        registry.action("lyric.track.realign").triggered.connect(self.realign)
        registry.action("lyric.track.followMain").triggered.connect(self.follow_main)
        menu = getattr(win, "menus", {}).get(MOVE_MENU)
        if menu is not None:
            menu.aboutToShow.connect(lambda: self.fill_move_menu(menu))
        for mid, (roles, prefix) in VIEW_MENUS.items():
            view = getattr(win, "menus", {}).get(mid)
            if view is not None:
                view.aboutToShow.connect(lambda m=view, r=roles, p=prefix: self.fill_view_menu(m, r, p))
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        # 目前軌：最後用的是翻譯面板還是歌詞表、時間軸（焦點移到別的面板時照最後那一個；studio-ui §2.2）
        self._from_panel = False
        QApplication.instance().focusChanged.connect(self._focus_moved)
        editing.applied.connect(lambda _cs: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    # ------------------------------------------------------------------ 狀態

    def _focus_moved(self, _old, now):
        panel = getattr(self.win, "translation_panel", None)
        if panel is None or now is None:
            return
        surfaces = (getattr(self.doc, "table", None), getattr(self.win, "timeline", None))
        if panel.has_focus():
            from_panel = True
        elif any(w is not None and (now is w or w.isAncestorOf(now)) for w in surfaces):
            from_panel = False
        else:
            return
        if from_panel != self._from_panel:
            self._from_panel = from_panel
            self.update_enabled()

    def _current(self):
        """目前軌的設定：最後用的是「翻譯」面板時是面板選的軌，否則是選取所在的軌（studio-ui §2.2）。"""
        s = self.doc.session
        if s is None:
            return None
        panel = getattr(self.win, "translation_panel", None)
        if panel is not None and (self._from_panel or panel.has_focus()) and panel.dock.isVisible() and panel.track() is not None:
            return s.track_spec(panel.track())
        return s.track_spec()

    def update_enabled(self):
        s = self.doc.session
        on = s is not None and not self.reg.action("tag.tapMode").isChecked()
        for cid in IDS:
            self.reg.action(cid).setEnabled(on)
        menu = getattr(self.win, "menus", {}).get(MOVE_MENU)
        if menu is not None:
            menu.menuAction().setEnabled(bool(on and s.selection is not None))
        if not on:
            return
        cur = self._current()
        self.reg.action("lyric.track.delete").setEnabled(cur is not None and cur["role"] != "main")
        self.reg.action("lyric.track.realign").setEnabled(cur is not None and cur["role"] != "main")
        self.reg.action("lyric.track.followMain").setEnabled(cur is not None and cur["role"] in ("translation", "romanization"))
        sel = s.selection
        single = sel is not None and s.selection_range() is None
        self.reg.action("lyric.pairTo").setEnabled(bool(single and cur is not None and cur["role"] != "main"))

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _refused(self, e):
        self._say(refusal_text(e.args[0] if e.args else ""))

    def _others(self):
        s = self.doc.session
        return sum(1 for _tid, role, _label in s.track_list() if role != "main")

    def _name(self, track):
        s = self.doc.session
        for tid, _role, label in s.track_list():
            if tid == track:
                return track_name(label)
        return "?"

    # ------------------------------------------------------------------ 指令

    def add(self, role):
        s = self.doc.session
        dlg = TrackDialog(self.win, role, self._others())
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        v = dlg.values()
        try:
            _id, cs = s.add_track(v["role"], name=v["name"], lang=v["lang"], scheme=v["scheme"], part=v["part"], order=v["order"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    def settings(self):
        s = self.doc.session
        cur = self._current()
        if cur is None:
            return
        dlg = TrackDialog(self.win, cur["role"], self._others(), spec=cur)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        v = dlg.values()
        try:
            plan = s.track_plan(cur["track"], v["role"], name=v["name"], lang=v["lang"], scheme=v["scheme"], part=v["part"], order=v["order"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        if plan["needs_review"] and not self._review(cur["track"], plan):
            return
        try:
            cs = s.track_commit(plan["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    def _review(self, track, plan):
        rows = []
        name = self._name(track)
        if plan["readings"] or plan["reading_lines"]:
            rows.append(
                {
                    "line": name,
                    "where": translate("Tracks", "讀音"),
                    "before": translate("Tracks", "{0} 行、{1} 份讀音").format(plan["reading_lines"], plan["readings"]),
                    "after": translate("Tracks", "（移除）"),
                    "result": LOSES if plan["reading_times"] else MODIFIED,
                    "lost": translate("Tracks", "{0} 個逐字時間").format(plan["reading_times"]) if plan["reading_times"] else "—",
                    "choice": "—",
                }
            )
        if plan["scheme_removed"]:
            rows.append(
                {
                    "line": name,
                    "where": translate("Tracks", "拼寫系統"),
                    "before": "—",
                    "after": translate("Tracks", "（移除）"),
                    "result": MODIFIED,
                    "lost": "—",
                    "choice": "—",
                }
            )
        dlg = ImpactPreview(self.win, translate("Tracks", "軌設定"))
        dlg.set_rows(
            rows,
            translate("Tracks", "翻譯、羅馬字軌不掛讀音；只有羅馬字軌有拼寫系統。"),
            plan["reading_times"],
            count=len(rows),
        )
        return self.segmenting.run(dlg) == QDialog.DialogCode.Accepted

    def delete(self):
        s = self.doc.session
        cur = self._current()
        if cur is None:
            return
        try:
            lines, timed, times = s.delete_info(cur["track"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        dlg = DeleteDialog(self.win, self._name(cur["track"]), lines, timed, times)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            cs = s.delete_track(cur["track"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    # ------------------------------------------------------------------ 顯示或隱藏軌

    def fill_view_menu(self, menu, roles, prefix):
        """「顯示翻譯軌 ▸」「顯示同時歌詞軌 ▸」：這幾種的軌照軌的排序，各一個勾選。"""
        menu.clear()
        s = self.doc.session
        if s is None:
            return
        hidden = set(s.hidden_tracks())
        items = [(tid, label) for tid, role, label in s.track_list() if role in roles]
        if not items:
            a = menu.addAction(translate("Tracks", "（沒有這種軌）"))
            a.setEnabled(False)
            return
        for tid, label in items:
            # 軌名是你取的：& 寫成 &&（studio-ui §3.3）
            a = menu.addAction(track_name(label).replace("&", "&&"))
            a.setObjectName(f"{prefix}.{tid}")
            a.setCheckable(True)
            a.setChecked(tid not in hidden)
            a.toggled.connect(lambda on, t=tid: self.set_visible(t, on))

    def set_visible(self, track, on):
        s = self.doc.session
        try:
            cs = s.set_track_hidden(track, not on)
        except karastella.EditRefused:
            return
        self.editing._apply(cs)

    # ------------------------------------------------------------------ 移到軌

    def fill_move_menu(self, menu):
        """「移到軌 ▸」：其他的軌（依軌的排序）、分隔線、「新的軌…」。"""
        new = self.reg.action("lyric.moveToTrack.new")
        for a in list(menu.actions()):
            if a is not new:
                menu.removeAction(a)
                if a.parent() is menu:
                    a.deleteLater()
        s = self.doc.session
        if s is None:
            return
        cur = self._current()
        here = cur["track"] if cur is not None else None
        items = []
        for tid, _role, label in s.track_list():
            if tid == here:
                continue
            # 軌名是你取的：& 寫成 &&（studio-ui §3.3）
            a = QAction(track_name(label).replace("&", "&&"), menu)
            a.setObjectName(f"lyric.moveToTrack.{tid}")
            a.triggered.connect(lambda _=False, t=tid: self.move(t))
            a.setEnabled(new.isEnabled())
            items.append(a)
        for a in items:
            menu.insertAction(new, a)
        if items:
            menu.insertSeparator(new)

    def move(self, track):
        self._move({"track": track})

    def move_new(self):
        dlg = TrackDialog(self.win, "simultaneous", self._others(), moving=True)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        v = dlg.values()
        self._move({"track": None, "role": v["role"], "name": v["name"], "lang": v["lang"], "scheme": v["scheme"], "part": v["part"], "order": v["order"]})

    def _move(self, target):
        s = self.doc.session
        delete = set()

        def plan():
            return s.move_plan(delete=sorted(delete), **target)

        try:
            p = plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        if p["needs_review"]:
            p = self._move_review(p, plan, delete)
            if p is None:
                return
        try:
            cs = s.move_commit(p["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)
        if p["skipped"]:
            self._say(translate("Tracks", "略過 {0} 行原樣行（原樣行無法移至其他軌）。").format(p["skipped"]))

    def _label(self, line):
        """一行在歌詞表上的叫法：主歌詞是行號，其他軌是「軌名 #K」。"""
        s = self.doc.session
        r = s.row_of_line(line)
        if r is None:
            return "?"
        row = s.rows(r, r + 1)[0]
        if row[0] == "main":
            return str(row[3])
        return translate("Tracks", "{0} #{1}").format(self._name(row[1]), row[3])

    def _move_rows(self, p):
        rows, losses = [], 0
        for line, text, _pair, readings, times, touched in p["moved"]:
            if not touched:
                continue
            losses += times
            rows.append(
                {
                    "line": self._label(line),
                    "where": translate("Tracks", "讀音"),
                    "before": translate("Tracks", "{0} 份讀音").format(readings) if readings else text,
                    "after": translate("Tracks", "（移除）"),
                    "result": LOSES if times else MODIFIED,
                    "lost": translate("Tracks", "{0} 個逐字時間").format(times) if times else "—",
                    "choice": "—",
                }
            )
        for track, line, text, owner, times, delete in p["orphans"]:
            if delete:
                losses += times
            rows.append(
                {
                    "line": self._label(line),
                    "where": translate("Tracks", "配對行：{0}").format(text),
                    "before": translate("Tracks", "配對到第 {0} 行").format(self._label(owner)),
                    "after": translate("Tracks", "（刪除）") if delete else translate("Tracks", "不配對"),
                    "result": LOSES if delete and times else CHOOSE,
                    "lost": translate("Tracks", "{0} 個時間").format(times) if delete and times else "—",
                    "choice": "",
                    "options": [
                        ("unpair", translate("Tracks", "解除配對（保留該行）"), True),
                        ("delete", translate("Tracks", "刪除這一行"), True),
                    ],
                    "option": "delete" if delete else "unpair",
                    "key": ("orphan", line),
                    "jump": (track, line, "head"),
                }
            )
        return rows, losses

    def _move_summary(self, p):
        name = self._name(p["target"]) if not p["created"] else translate("Tracks", "新的軌")
        parts = [translate("Tracks", "將 {0} 行移至「{1}」").format(len(p["moved"]), name)]
        if any(m[5] for m in p["moved"]):
            parts.append(translate("Tracks", "翻譯、羅馬字軌不含讀音，移入的讀音將被移除"))
        if p["orphans"]:
            parts.append(translate("Tracks", "移出主軌的行，其配對行無法重新配對：請選擇解除配對或刪除配對行"))
        return translate("Segmenting", "；").join(parts)

    def _move_review(self, p, plan, delete):
        """影響預覽；按取消時回傳 None（新的軌也不建立）。"""
        dlg = ImpactPreview(self.win, translate("Tracks", "移到軌"), jump=self._jump)
        dlg.setObjectName("dialog.moveToTrack")
        state = {"plan": p}

        def fill(p):
            state["plan"] = p
            rows, losses = self._move_rows(p)
            dlg.set_rows(rows, self._move_summary(p), losses, count=len(p["moved"]))

        def changed(key, value):
            _kind, line = key
            (delete.add if value == "delete" else delete.discard)(line)
            try:
                fill(plan())
            except karastella.EditRefused as e:
                self._refused(e)

        dlg._on_check = changed
        fill(p)
        if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted:
            return None
        return state["plan"]

    def _jump(self, target):
        s = self.doc.session
        if target is not None and s.row_of(target[0], target[1]) is not None:
            self.editing.on_click(*target)

    # ------------------------------------------------------------------ 重新對齊到行

    def realign(self):
        s = self.doc.session
        keep = set()
        cur = self._current()
        track = cur["track"] if cur is not None else None

        def plan():
            return s.realign_plan(keep=sorted(keep), track=track)

        try:
            p = plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        dlg = ImpactPreview(self.win, translate("Tracks", "重新對齊到行"), jump=self._jump)
        dlg.setObjectName("dialog.realign")
        role = next((r for t, r, _l in s.track_list() if t == p["track"]), None)
        state = {"plan": p}

        def pair_text(main):
            return translate("Tracks", "第 {0} 行").format(self._label(main)) if main is not None else translate("Tracks", "不配對")

        def fill(p):
            state["plan"] = p
            rows = []
            for line, text, old, new, kept, shift in p["items"]:
                before, after = pair_text(old), pair_text(old if kept else new)
                if shift is not None:
                    # 照抄主行時間的翻譯：開始跟著平移到新配對那一行
                    before = translate("Tracks", "{0}（開始 {1}）").format(before, time_text(shift[0]))
                    after = translate("Tracks", "{0}（開始 {1}）").format(after, time_text(shift[0] if kept else shift[1]))
                rows.append(
                    {
                        "line": self._label(line),
                        "where": text or "—",
                        "before": before,
                        "after": after,
                        "result": MODIFIED,
                        "lost": "—",
                        "choice": translate("Tracks", "重新配對並平移開始") if shift is not None else translate("Tracks", "重新配對"),
                        "check": (("keep", line), not kept),
                        "jump": (p["track"], line, "head"),
                    }
                )
            dlg.set_rows(
                rows,
                translate("Tracks", "同時歌詞軌僅重新配對有時間的行，時間不變；取消勾選的列保留原配對，其餘依時間重疊重新計算。")
                if role == "simultaneous"
                else translate(
                    "Tracks",
                    "先依時間（開始相同的主歌詞行）、再依行序重新配對；時間不變，僅沿用主行時間的行在配對變更時，開始時間隨之平移至新配對的行。"
                    "取消勾選的列保留原配對。",
                ),
                0,
                count=p["changed"],
            )

        def changed(key, on):
            _kind, line = key
            (keep.discard if on else keep.add)(line)
            try:
                fill(plan())
            except karastella.EditRefused as e:
                why = e.args[0] if e.args else ""
                if why != "realign_unchanged":
                    self._refused(e)
                    return
                # 全部取消勾選：清單照舊列著、沒有要改的
                p = dict(state["plan"])
                p["items"] = [(a, b, c, c, True, sh) for a, b, c, _d, _k, sh in p["items"]]
                p["changed"] = 0
                fill(p)
                state["plan"] = None

        dlg._on_check = changed
        fill(p)
        if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted or state["plan"] is None:
            return
        try:
            cs = s.realign_commit(state["plan"]["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    def follow_main(self):
        """翻譯行的時間照主行：每一行照抄它配對的主行的行頭與行尾；
        會改時間標籤，先開影響預覽、一步復原。有範圍選取時只作用在範圍裡的行。"""
        s = self.doc.session
        cur = self._current()
        try:
            p = s.follow_main_plan(track=cur["track"] if cur is not None else None)
        except karastella.EditRefused as e:
            self._refused(e)
            return

        def span(a, b):
            return translate("Tracks", "{0} ～ {1}").format(time_text(a) if a is not None else "—", time_text(b) if b is not None else "—")

        why = {
            "no_pair": translate("Tracks", "沒有配對：不改"),
            "no_main_head": translate("Tracks", "配對的主行沒有行頭：不改"),
        }
        rows = [
            {
                "line": self._label(line),
                "where": text or "—",
                "before": span(b0, b1),
                "after": span(a0, a1),
                "result": SKIPPED if skipped else MODIFIED,
                "lost": "—",
                "choice": why.get(skipped, skipped) if skipped else translate("Tracks", "依主行"),
                "jump": (p["track"], line, "head"),
            }
            for line, text, b0, b1, a0, a1, skipped in p["items"]
        ]
        dlg = ImpactPreview(self.win, translate("Tracks", "翻譯行的時間依主行"), jump=self._jump)
        dlg.setObjectName("dialog.followMain")
        dlg.set_rows(
            rows,
            translate("Tracks", "每一行的行頭與行尾將改為配對的主歌詞行的時間；行內的單位若有獨立的時間，將一併平移，間隔不變。沒有配對的行不變更。"),
            0,
            count=p["changed"],
        )
        if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            cs = s.follow_main_commit(p["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    def pair(self):
        s = self.doc.session
        sel = s.selection
        if sel is None:
            return
        rows = s.rows(0, s.row_count())
        main = [(r[2], r[3], "".join(u[1] for u in r[7])) for r in rows if r[0] == "main"]
        current = s.line_pair(sel[0], sel[1])
        dlg = PairDialog(self.win, s, main, current)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            cs = s.pair_to(dlg.target.currentData())
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)
