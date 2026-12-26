"""編輯曲目資訊（design/dialogs §6；studio-ui §2.2「歌詞 ▸ 曲目資訊 ▸」；ir-reference §4.2）。

- 欄位：標題、顯示標題、演唱者（一行一位）、專輯、credits（角色＋標籤＋值）；全曲偏移只顯示（改用「時間標籤 ▸ 全曲偏移…」）。
- 旁邊對照資訊區塊的顯示行：它們有時間，預設不動；勾「一併更新顯示行」時，對應的那幾行只換值（標籤照原樣、時間跟著字），
  先開影響預覽。一行寫了好幾項而改後的值不同、或那一項刪掉了：那一行不動、在預覽列出來。
- 套用時同步改對應的標籤（兩族的第一個改成新值；同一個鍵其餘的重複刪掉——有刪的先開影響預覽）。一步就能復原。
- 同步 [ti] 與顯示標題…：把 [ti]（標題）改成資訊區塊顯示標題的寫法（同步規則同上）；要改顯示標題那一行，直接在歌詞表改字
  （那一行有時間；PV-49）。由資訊區塊補齊 ar／al…：演唱者從資訊區塊的「歌手」製作資訊拆開補上；專輯資訊區塊裡沒有，寫明。
  清除舊檔標記…：拿掉設定的臨時記號（`[legacy]`；工具永不寫入任何記號），時間跟著字。三個都先開影響預覽。
- 驗證面板的 `meta.title_mismatch`、`meta.missing_artist_album`、`text.legacy_marker` 的快速修正就是這三個。
- 對話框怎麼顯示可以換掉（測試用 `MetaInfo.run`）。
"""

import karastella
from karastella_qt import ime
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt, QTimer
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QPlainTextEdit,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
)

from karastella_studio.impact import LOSES, MODIFIED, SKIPPED, ImpactPreview
from karastella_studio.projext import is_project_path

ROLES = ("lyrics", "music", "arrange", "vocal", "source", "other")


def role_text(role):
    return {
        "lyrics": translate("MetaInfo", "作詞"),
        "music": translate("MetaInfo", "作曲"),
        "arrange": translate("MetaInfo", "編曲"),
        "vocal": translate("MetaInfo", "歌手"),
        "source": translate("MetaInfo", "出處"),
        "other": translate("MetaInfo", "其他"),
    }[role]


def field_text(field):
    return {
        "title": translate("MetaInfo", "標題"),
        "title_display": translate("MetaInfo", "顯示標題"),
        "artists": translate("MetaInfo", "演唱者"),
        "album": translate("MetaInfo", "專輯"),
        "credits": translate("MetaInfo", "製作資訊"),
    }.get(field, field)


def legacy_markers(settings):
    """設定的舊檔臨時記號（`[legacy] space_markers`＋`boundary_marker`；settings §8.5 的預設是 ◆、■、➡）。"""
    loaded = settings.load() if settings is not None else None
    spaces = loaded.get("legacy.space_markers") if loaded is not None else None
    boundary = loaded.get("legacy.boundary_marker") if loaded is not None else None
    out = [m for m in (spaces if isinstance(spaces, list) else ["◆", "■"]) if isinstance(m, str) and m]
    b = boundary if isinstance(boundary, str) and boundary else "➡"
    if b not in out:
        out.append(b)
    return out


def boundary_marker(settings):
    """切分記號（`[legacy] boundary_marker`，預設 ➡）。"""
    loaded = settings.load() if settings is not None else None
    v = loaded.get("legacy.boundary_marker") if loaded is not None else None
    return v[0] if isinstance(v, str) and v else "➡"


def refusal_text(why):
    return {
        "no_legacy_markers": translate("MetaInfo", "沒有舊檔標記。"),
        "meta_unchanged": translate("MetaInfo", "曲目資訊沒有變。"),
        "stale_plan": translate("MetaInfo", "文件已變更，請重新執行。"),
        "read_only": translate("MetaInfo", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


class MetaDialog(Dialog):
    def __init__(self, win, spec):
        super().__init__(win)
        self.setObjectName("dialog.meta")
        self.setWindowTitle(translate("MetaInfo", "編輯曲目資訊"))
        top = QHBoxLayout(self)
        left = QVBoxLayout()
        form = QFormLayout()

        def line(name, value, text):
            w = QLineEdit(value or "")
            w.setObjectName(name)
            lab = QLabel(text)
            lab.setBuddy(w)
            form.addRow(lab, w)
            return w

        self.title = line("meta.title", spec["title"], translate("MetaInfo", "標題(&T)："))
        self.title_display = line("meta.titleDisplay", spec["title_display"], translate("MetaInfo", "顯示標題(&D)："))
        self.artists = QPlainTextEdit("\n".join(spec["artists"]))
        self.artists.setObjectName("meta.artists")
        self.artists.setTabChangesFocus(True)
        self.artists.setFixedHeight(self.artists.fontMetrics().lineSpacing() * 4 + 12)
        la = QLabel(translate("MetaInfo", "演唱者（一行一位）(&S)："))
        la.setBuddy(self.artists)
        form.addRow(la, self.artists)
        self.album = line("meta.album", spec["album"], translate("MetaInfo", "專輯(&L)："))
        offset = spec["offset_ms"]
        off = QLabel(translate("MetaInfo", "{0} ms（改用「時間標籤 ▸ 全曲偏移…」）").format(offset) if offset is not None else translate("MetaInfo", "沒有"))
        off.setObjectName("meta.offset")
        form.addRow(QLabel(translate("MetaInfo", "全曲偏移：")), off)
        left.addLayout(form)
        lc = QLabel(translate("MetaInfo", "製作資訊(&C)："))
        left.addWidget(lc)
        self.credits = hinted(QTableWidget(0, 3))
        self.credits.setItemDelegate(ime.CellDelegate(self.credits))
        self.credits.setObjectName("meta.credits")
        lc.setBuddy(self.credits)
        self.credits.setHorizontalHeaderLabels([translate("MetaInfo", "角色"), translate("MetaInfo", "標籤"), translate("MetaInfo", "值")])
        self.credits.verticalHeader().setVisible(False)
        self.credits.horizontalHeader().setStretchLastSection(True)
        self.credits.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        for role, label, value in spec["credits"]:
            self.add_credit(role, label, value)
        # D3：新增 ― 刪除 ― 上移／下移
        self.credits.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.credits.customContextMenuRequested.connect(lambda pos: self.build_credits_menu().exec(self.credits.viewport().mapToGlobal(pos)))
        left.addWidget(self.credits, 1)
        row = QHBoxLayout()
        self.add_button = QPushButton(translate("MetaInfo", "新增一列(&N)"))
        self.add_button.setObjectName("meta.addCredit")
        self.add_button.clicked.connect(lambda: self.add_credit("other", None, ""))
        self.remove_button = QPushButton(translate("MetaInfo", "刪除這一列(&R)"))
        self.remove_button.setObjectName("meta.removeCredit")
        self.remove_button.clicked.connect(self.remove_credit)
        for b in (self.add_button, self.remove_button):
            b.setAutoDefault(False)
            row.addWidget(b)
        row.addStretch(1)
        left.addLayout(row)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("MetaInfo", "取消"))
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("MetaInfo", "套用(&A)"))
        self.ok.setObjectName("meta.ok")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        left.addLayout(buttons)
        top.addLayout(left, 3)
        # 資訊區塊的顯示行（對照用，唯讀）；預設不動它們
        right = QVBoxLayout()
        right.addWidget(QLabel(translate("MetaInfo", "資訊區塊的顯示行：")))
        self.info = hinted(QListWidget())
        self.info.setObjectName("meta.infoLines")
        self.info.addItems(spec["info_lines"] or [translate("MetaInfo", "（沒有標成資訊行的行）")])
        right.addWidget(self.info, 1)
        self.update_lines = QCheckBox(translate("MetaInfo", "一併更新顯示行(&I)"))
        self.update_lines.setObjectName("meta.updateLines")
        self.update_lines.setToolTip(translate("MetaInfo", "製作資訊或顯示標題有變更時，一併修改對應的顯示行。時間隨文字移動，套用前將先顯示預覽。"))
        self.update_lines.setEnabled(bool(spec["info_lines"]))
        right.addWidget(self.update_lines)
        top.addLayout(right, 2)

    def add_credit(self, role, label, value):
        r = self.credits.rowCount()
        self.credits.insertRow(r)
        box = QComboBox()
        for x in ROLES:
            box.addItem(role_text(x), x)
        box.setCurrentIndex(max(0, box.findData(role)))
        self.credits.setCellWidget(r, 0, box)
        self.credits.setItem(r, 1, QTableWidgetItem(label or ""))
        self.credits.setItem(r, 2, QTableWidgetItem(value or ""))

    def build_credits_menu(self):
        from PySide6.QtGui import QAction
        from PySide6.QtWidgets import QMenu

        menu = QMenu(self)
        r, n = self.credits.currentRow(), self.credits.rowCount()
        for group in (
            (("meta.menu.add", translate("MetaInfo", "新增(&N)"), lambda: self.add_credit("other", None, ""), True),),
            (("meta.menu.remove", translate("MetaInfo", "刪除(&D)"), self.remove_credit, r >= 0),),
            (
                ("meta.menu.up", translate("MetaInfo", "上移(&U)"), lambda: self.move_credit(-1), r > 0),
                ("meta.menu.down", translate("MetaInfo", "下移(&W)"), lambda: self.move_credit(1), 0 <= r < n - 1),
            ),
        ):
            if menu.actions():
                menu.addSeparator()
            for name, text, slot, enabled in group:
                a = QAction(text, menu)
                a.setObjectName(name)
                a.setEnabled(enabled)
                a.triggered.connect(slot)
                menu.addAction(a)
        return menu

    def _rows(self):
        return [
            (self.credits.cellWidget(r, 0).currentData(), self.credits.item(r, 1).text(), self.credits.item(r, 2).text())
            for r in range(self.credits.rowCount())
        ]

    def move_credit(self, delta):
        r = self.credits.currentRow()
        rows = self._rows()
        t = r + delta
        if not (0 <= r < len(rows) and 0 <= t < len(rows)):
            return
        rows[r], rows[t] = rows[t], rows[r]
        self.credits.setRowCount(0)
        for role, label, value in rows:
            self.add_credit(role, label, value)
        self.credits.setCurrentCell(t, 2)

    def remove_credit(self):
        r = self.credits.currentRow()
        if r >= 0:
            self.credits.removeRow(r)

    def values(self):
        credits = []
        for r in range(self.credits.rowCount()):
            role = self.credits.cellWidget(r, 0).currentData()
            label = self.credits.item(r, 1).text().strip() or None
            value = self.credits.item(r, 2).text().strip()
            if value:
                credits.append((role, label, value))
        return {
            "title": self.title.text(),
            "title_display": self.title_display.text(),
            "artists": [a for a in self.artists.toPlainText().splitlines() if a.strip()],
            "album": self.album.text(),
            "credits": credits,
            "update_lines": self.update_lines.isChecked(),
        }


class MetaInfo(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, segmenting, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.segmenting = segmenting
        self.settings = settings
        registry.action("lyric.meta.edit").triggered.connect(self.edit)
        registry.action("lyric.meta.syncTitle").triggered.connect(self.sync_title)
        registry.action("lyric.meta.fillArtistAlbum").triggered.connect(self.fill_artist_album)
        registry.action("lyric.meta.clearLegacy").triggered.connect(self.clear_legacy)
        document.sessionChanged.connect(self.update_enabled)
        document.sessionChanged.connect(self._opened)
        self.update_enabled()

    def update_enabled(self):
        for cid in ("lyric.meta.edit", "lyric.meta.syncTitle", "lyric.meta.fillArtistAlbum", "lyric.meta.clearLegacy"):
            self.reg.action(cid).setEnabled(self.doc.session is not None)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _join(self):
        from karastella_studio.projsettings import effective

        v = effective(self.settings, self.doc.session).get("metadata.artist_join_separator")
        return v if isinstance(v, str) and v else "、"

    def _separators(self):
        loaded = self.settings.load() if self.settings is not None else None
        v = loaded.get("metadata.artist_separators") if loaded is not None else None
        return [x for x in v if isinstance(x, str) and x] if isinstance(v, list) else None

    @staticmethod
    def _keep(spec):
        """meta_plan 用的關鍵字參數：照目前的值（工具只改其中一項）。"""
        return {
            "title": spec["title"],
            "title_display": spec["title_display"],
            "artists": spec["artists"],
            "album": spec["album"],
            "credits": spec["credits"],
        }

    def sync_title(self):
        s = self.doc.session
        if s is None:
            return
        spec = s.meta_spec()
        title, display = spec["title"], spec["title_display"]
        if not title or not display:
            self._say(translate("MetaInfo", "標題與資訊區塊的顯示標題其中一項沒有值，無法同步。"))
            return
        kw = self._keep(spec)
        kw["title"] = display
        self._apply_meta(
            kw,
            translate("MetaInfo", "同步 [ti] 與顯示標題"),
            translate("MetaInfo", "將 [ti] 改為顯示標題的寫法。若要變更顯示標題的那一行，請直接在歌詞表修改文字（該行有時間）。"),
            always=True,
        )

    def fill_artist_album(self):
        s = self.doc.session
        if s is None:
            return
        spec = s.meta_spec()
        found = s.artists_from_info(separators=self._separators())
        if spec["artists"] or not found:
            self._say(translate("MetaInfo", "演唱者已有值，或資訊區塊中沒有「歌手」的製作資訊；資訊區塊中沒有專輯，請使用「編輯曲目資訊…」。"))
            return
        kw = self._keep(spec)
        kw["artists"] = found
        self._apply_meta(
            kw,
            translate("MetaInfo", "由資訊區塊補齊 ar／al"),
            translate("MetaInfo", "演唱者已依資訊區塊的「歌手」補上；資訊區塊中沒有專輯，未補上。"),
            always=True,
        )

    def _opened(self):
        """換了文件：選項開著時，開歌詞檔就清除舊檔的臨時記號（metadata-and-info-block §3）。等開檔的訊息寫完再做。"""
        s = self.doc.session
        loaded = self.settings.load() if self.settings is not None else None
        if s is None or loaded is None or loaded.get("legacy.strip_on_import") is not True:
            return
        QTimer.singleShot(0, self, lambda: self._strip_opened(s))

    def _strip_opened(self, s):
        if s is not self.doc.session or s.path is None or is_project_path(s.path) or s.dirty:
            return
        try:
            p = self._legacy_plan(s, True)
            cs = s.legacy_commit(p["revision"])
        except karastella.EditRefused:
            # 沒有記號、只能檢視：不用說
            return
        self.editing._apply(cs)
        self._say(translate("MetaInfo", "已清除舊檔的臨時記號：{0} 行（可用 Ctrl+Z 復原）。").format(len(p["items"])))

    def _legacy_plan(self, s, split):
        """試算清除舊檔標記；`split`：在切分記號的位置切開單位。"""
        rules, latin = self.segmenting.rules()
        return s.legacy_plan(
            legacy_markers(self.settings), rules=rules, latin_split=latin, boundary=boundary_marker(self.settings) if split else None
        )

    def clear_legacy(self):
        s = self.doc.session
        if s is None:
            return
        try:
            p = self._legacy_plan(s, False)
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        split = QCheckBox(translate("MetaInfo", "在切分記號「{0}」的位置切開單位(&B)").format(boundary_marker(self.settings)))
        split.setObjectName("legacy.split")
        dlg = ImpactPreview(self.win, translate("MetaInfo", "清除舊檔標記"), jump=self._jump, options=split)
        now = {}

        def fill(on):
            now["plan"] = plan = self._legacy_plan(s, on)
            dlg.set_rows(
                self._legacy_rows(plan),
                translate("MetaInfo", "移除舊檔的臨時記號（{0}）；本工具不會寫入任何記號。").format("、".join(legacy_markers(self.settings))),
                plan["lost"],
                count=len(plan["items"]),
            )

        # 沒有切分記號的不必問
        mark = boundary_marker(self.settings)
        split.setVisible(any(mark in x[2] for x in p["items"]))
        split.toggled.connect(fill)
        fill(False)
        if self.segmenting.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            cs = s.legacy_commit(now["plan"]["revision"])
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        self.editing._apply(cs)

    def _legacy_rows(self, p):
        s = self.doc.session
        rows = []
        for track, line, before, after, lost, reading_lost, raw_basis in p["items"]:
            r = s.row_of(track, line)
            number = str(s.rows(r, r + 1)[0][3]) if r is not None else "—"
            notes = []
            if lost:
                notes.append(translate("MetaInfo", "{0} 個時間").format(lost))
            if reading_lost:
                notes.append(translate("MetaInfo", "讀音的 {0} 個時間").format(reading_lost))
            rows.append(
                {
                    "line": number,
                    "where": translate("MetaInfo", "假名行不再依原樣寫出") if raw_basis else translate("MetaInfo", "文字"),
                    "before": before or "—",
                    "after": after or "—",
                    "result": LOSES if lost or reading_lost else MODIFIED,
                    "lost": "、".join(notes) or "—",
                    "choice": "—",
                    "jump": (track, line, "head") if r is not None else None,
                }
            )
        return rows

    def _jump(self, target):
        if target is not None:
            self.editing.on_click(*target)

    def edit(self):
        s = self.doc.session
        if s is None:
            return
        dlg = MetaDialog(self.win, s.meta_spec())
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        values = dlg.values()
        if values["update_lines"]:
            values["rules"], values["latin_split"] = self.segmenting.rules()
        self._apply_meta(values, translate("MetaInfo", "編輯曲目資訊"), self._edit_summary)

    @staticmethod
    def _edit_summary(p):
        out = []
        if p["removed"]:
            out.append(translate("MetaInfo", "同一個鍵的重複標籤僅保留第一個（改為新值），其餘刪除。"))
        if p["lines"]:
            out.append(translate("MetaInfo", "顯示行僅更換對應的值，標籤維持原樣，時間隨文字移動。"))
        if p["kept"]:
            out.append(translate("MetaInfo", "有 {0} 行顯示行不會更改：同一行寫了多項而變更後的值不同，或該項已刪除。請直接在歌詞表修改。").format(len(p["kept"])))
        return "\n".join(out)

    def _line_rows(self, p):
        """影響預覽裡的顯示行：跟著改的、沒有跟著改的。"""
        s = self.doc.session

        def row(track, line, where, before, after, result, lost="—"):
            r = s.row_of(track, line)
            number = str(s.rows(r, r + 1)[0][3]) if r is not None else "—"
            jump = (track, line, "head") if r is not None else None
            return {"line": number, "where": where, "before": before or "—", "after": after or "—", "result": result, "lost": lost, "choice": "—", "jump": jump}

        out = []
        for track, line, before, after, lost, readings in p["lines"]:
            notes = [translate("MetaInfo", "{0} 個時間").format(lost)] if lost else []
            if readings:
                notes.append(translate("MetaInfo", "{0} 份讀音").format(readings))
            out.append(row(track, line, translate("MetaInfo", "顯示行"), before, after, LOSES if notes else MODIFIED, "、".join(notes) or "—"))
        out += [row(track, line, translate("MetaInfo", "顯示行（未更改）"), text, None, SKIPPED) for track, line, text, _why in p["kept"]]
        return out

    def _apply_meta(self, values, title, summary, always=False):
        """試算 → 有刪重複標籤（或 `always`）時先開影響預覽 → 套用。"""
        s = self.doc.session
        try:
            p = s.meta_plan(join=self._join(), **values)
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        if p["needs_review"] or always:
            rows = [
                {
                    "line": "—",
                    "where": field_text(f),
                    "before": b or "—",
                    "after": a or "—",
                    "result": MODIFIED,
                    "lost": "—",
                    "choice": "—",
                }
                for f, b, a in p["changes"]
            ] + [
                {
                    "line": "—",
                    "where": translate("MetaInfo", "重複的標籤 [{0}]").format(k),
                    "before": v or "—",
                    "after": translate("MetaInfo", "（刪除）"),
                    "result": LOSES,
                    "lost": "—",
                    "choice": "—",
                }
                for k, v in p["removed"]
            ]
            rows += [
                {
                    "line": "—",
                    "where": translate("MetaInfo", "新增的標籤 [{0}]").format(k),
                    "before": "—",
                    "after": v or "—",
                    "result": MODIFIED,
                    "lost": "—",
                    "choice": "—",
                }
                for k, v in p["added"]
            ]
            rows += self._line_rows(p)
            dlg2 = ImpactPreview(self.win, title, jump=self._jump)
            dlg2.set_rows(rows, summary(p) if callable(summary) else summary, sum(x[4] for x in p["lines"]), count=len(rows))
            if self.segmenting.run(dlg2) != QDialog.DialogCode.Accepted:
                return
        try:
            cs = s.meta_commit(p["revision"])
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        self.editing._apply(cs)
        self._say(translate("MetaInfo", "曲目資訊改了 {0} 項。").format(len(p["changes"])))
