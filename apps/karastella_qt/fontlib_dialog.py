"""字型管理庫（docs/design/font-library.md §3；樣稿 bp-font-library）。

- 上方：搜尋字型家族、來源、文字系統、只看使用中。左邊清單（一列一份字型家族：名稱、來源、字重、文字系統、狀態），右邊預覽
  （照目前的掃光配色畫樣本句，可以切字重）。下方：加入字型…、開啟資料夾、停用／啟用、改用這一份、重新掃描、關閉。
- 「額外資料夾」分頁（FL-2）：加入、移除、上移下移（決定同名字型家族的優先）；找不到的資料夾標出來。
- 清單與額外資料夾都有右鍵選單（和按鈕同一組動作；gui-style「右鍵選單必做」）。
- 改停用、改用、額外資料夾都馬上存（設定模組）並重新整理；「加入字型…」複製進使用者字型資料夾之後重新掃描。
"""

from pathlib import Path

from PySide6.QtCore import QPointF, QRectF, Qt, QTimer
from PySide6.QtGui import QAction, QColor, QFont, QFontDatabase, QIcon, QKeySequence, QPainter, QPixmap, QShortcut
from PySide6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QCheckBox,
    QComboBox,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QListWidget,
    QMenu,
    QPushButton,
    QStyle,
    QTabWidget,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
    QWidget,
)

from karastella_qt import filedlg, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.fontlib import MAX_EXTRA_DIRS, MAX_FILE_MB, extra_dirs, library, user_fonts_dir
from karastella_qt.i18n import translate

WINDOW_KEY = "fonts.library"
# 選檔對話框各自記住上次的位置
ADD_GUID = 0x6B6F746F_6E6F_6861_0010_000000000003
EXTRA_GUID = 0x6B6F746F_6E6F_6861_0010_000000000004


def source_names():
    return {
        "skin": translate("FontLibrary", "樣式包"),
        "user": translate("FontLibrary", "您的資料夾"),
        "extra": translate("FontLibrary", "額外資料夾"),
        "program": translate("FontLibrary", "程式附的"),
        "system": translate("FontLibrary", "系統"),
    }


def script_short():
    """文字系統欄（短）：中文繁簡合成一個。"""
    return (
        ("ja", translate("FontLibrary", "日")),
        ("zh", translate("FontLibrary", "中")),
        ("ko", translate("FontLibrary", "韓")),
        ("latin", translate("FontLibrary", "拉丁")),
    )


def script_long():
    return {
        "ja": translate("FontLibrary", "日文"),
        "zh-Hant": translate("FontLibrary", "繁體中文"),
        "zh-Hans": translate("FontLibrary", "簡體中文"),
        "ko": translate("FontLibrary", "韓文"),
        "latin": translate("FontLibrary", "拉丁字母"),
    }


def _scripts_text(scripts):
    s = {"zh" if c.startswith("zh") else c for c in scripts}
    parts = [name for code, name in script_short() if code in s]
    return "・".join(parts) if parts else "—"


def weights_text(row):
    """可變字型（核心回範圍）寫成 400–900；固定字重的一個一個列出來。"""
    w = row.weights
    if not w:
        return "–"
    if row.variable and len(w) == 2:
        return f"{w[0]}–{w[1]}"
    return "・".join(str(x) for x in w)


def state_text(row):
    if row.state == "active":
        names = script_long()
        return translate("FontLibrary", "使用中（{0}）").format("、".join(names.get(c, c) for c in row.used_for))
    if row.state == "shadowed":
        return translate("FontLibrary", "已被「{0}」覆蓋").format(source_names().get(row.detail, row.detail))
    if row.state == "disabled":
        return translate("FontLibrary", "已停用")
    if row.state == "unreadable":
        return translate("FontLibrary", "無法讀取（略過）")
    if row.state == "unsupported":
        return translate("FontLibrary", "不支援的格式")
    if row.state == "missing":
        return translate("FontLibrary", "找不到")
    if row.state == "skipped":
        if row.detail == "too_large":
            return translate("FontLibrary", "略過：超過 {0} MB").format(MAX_FILE_MB)
        return translate("FontLibrary", "略過：超過上限")
    return ""


def add_failure(code):
    """「加入字型…」沒加進去的原因（`Settings.add_font` 給的代號；Rust 版 `add_failure` 同一套字）。"""
    if code in ("too_large", "limit.file_size"):
        return translate("FontLibrary", "略過：超過 {0} MB").format(MAX_FILE_MB)
    if code == "too_many":
        return translate("FontLibrary", "略過：超過上限")
    if code == "unsupported":
        return translate("FontLibrary", "不支援的格式")
    return translate("FontLibrary", "無法讀取（略過）")


def _dot(color):
    pm = QPixmap(12, 12)
    pm.fill(Qt.GlobalColor.transparent)
    p = QPainter(pm)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(color)
    p.drawEllipse(QRectF(2, 2, 8, 8))
    p.end()
    return QIcon(pm)


class Sample(QWidget):
    """右邊的預覽：照目前的掃光配色畫樣本句（不是歌詞）；選了字重就照那個字重畫。"""

    def __init__(self, colors):
        super().__init__()
        self.setObjectName("fontLibrary.sample")
        self.unsung, self.sung = colors
        self.family = None
        self.weight = 400
        self.scripts = frozenset()
        self.setMinimumSize(220, 200)

    def set_font_family(self, family, scripts, weight=None):
        self.family = family
        self.scripts = scripts
        if weight is not None:
            self.weight = weight
        self.update()

    def lines(self):
        """照字型涵蓋的文字選樣本句：(讀音, 主行, 第二行)。"""
        s = self.scripts
        if "ja" in s or not s:
            return ("ほしぞら　うた　とも", "星空に歌が灯る", "小さな声で")
        if "zh-Hant" in s or "zh-Hans" in s:
            return ("", "星空亮起歌聲", "小小的聲音裡")
        if "ko" in s:
            return ("", "별이 뜬 밤에 노래가", "작은 목소리로")
        return ("", "Starlit song", "In a tiny voice")

    def paintEvent(self, _e):
        from karastella_qt.render.style import KTV

        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.fillRect(self.rect(), QColor(*KTV["background"]))
        f = QFont(self.font())
        f.setPointSizeF(max(8.0, f.pointSizeF() * 0.9))
        p.setFont(f)
        p.setPen(QColor(200, 200, 200))
        p.drawText(QPointF(14, 24), translate("FontLibrary", "預覽（目前的掃光配色）"))
        if self.family is None:
            p.end()
            return
        ruby, main, second = self.lines()

        def font(size):
            q = QFont()
            q.setFamilies([self.family])
            q.setPixelSize(size)
            q.setWeight(QFont.Weight(self.weight))
            return q

        y = 56
        if ruby:
            p.setFont(font(13))
            p.setPen(QColor(self.unsung))
            p.drawText(QPointF(16, y), ruby)
        y += 34
        p.setFont(font(28))
        p.setPen(QColor(self.unsung))
        p.drawText(QPointF(16, y), main)
        y += 40
        p.setPen(QColor(self.sung))
        p.drawText(QPointF(16, y), second)
        y += 36
        p.setFont(font(19))
        p.setPen(QColor(self.unsung))
        p.drawText(QPointF(16, y), "Starlit song 2026")
        p.end()


class FontLibraryDialog(Dialog):
    def __init__(self, parent, settings, usage=None, colors=("#ffffff", "#40b0ff"), skin_families=()):
        super().__init__(parent)
        self.setObjectName("dialog.fontLibrary")
        self.setWindowTitle(translate("FontLibrary", "字型管理庫"))
        self.settings = settings
        self.lib = library(settings)
        self.usage = usage or {}
        self.skin_families = tuple(skin_families)
        self.rows = []
        col = QVBoxLayout(self)
        # 篩選
        top = QHBoxLayout()
        self.search = QLineEdit()
        self.search.setObjectName("fontLibrary.search")
        self.search.setPlaceholderText(translate("FontLibrary", "搜尋字型家族…"))
        self.search.setAccessibleName(translate("FontLibrary", "搜尋字型家族"))
        self.search.setClearButtonEnabled(True)
        QShortcut(QKeySequence(QKeySequence.StandardKey.Find), self, activated=self.search.setFocus)
        top.addWidget(self.search, 2)
        self.source_box = QComboBox()
        self.source_box.setObjectName("fontLibrary.source")
        self.source_box.addItem(translate("FontLibrary", "全部"), None)
        for k, v in source_names().items():
            self.source_box.addItem(v, k)
        lab = QLabel(translate("FontLibrary", "來源(&C)"))
        lab.setBuddy(self.source_box)
        top.addWidget(lab)
        top.addWidget(self.source_box, 1)
        self.script_box = QComboBox()
        self.script_box.setObjectName("fontLibrary.script")
        self.script_box.addItem(translate("FontLibrary", "全部"), None)
        for k, v in script_long().items():
            self.script_box.addItem(v, k)
        lab = QLabel(translate("FontLibrary", "文字系統(&W)"))
        lab.setBuddy(self.script_box)
        top.addWidget(lab)
        top.addWidget(self.script_box, 1)
        self.active_only = QCheckBox(translate("FontLibrary", "只看使用中(&V)"))
        self.active_only.setObjectName("fontLibrary.activeOnly")
        top.addWidget(self.active_only)
        col.addLayout(top)
        # 清單＋預覽
        body = QHBoxLayout()
        self.tabs = QTabWidget()
        self.tabs.setObjectName("fontLibrary.tabs")
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("fontLibrary.list")
        self.tree.setRootIsDecorated(False)
        self.tree.setUniformRowHeights(False)
        self.tree.setHeaderLabels([translate("FontLibrary", "字型家族"), translate("FontLibrary", "來源"), translate("FontLibrary", "字重"),
                                   translate("FontLibrary", "文字系統"), translate("FontLibrary", "狀態")])
        self.tree.header().setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(self._menu)
        self.tabs.addTab(self.tree, translate("FontLibrary", "字型(&F)"))
        self.tabs.addTab(self._extra_page(), translate("FontLibrary", "額外資料夾(&X)"))
        body.addWidget(self.tabs, 3)
        right = QVBoxLayout()
        self.sample = Sample(colors)
        right.addWidget(self.sample, 1)
        self.weight_row = QHBoxLayout()
        self.weight_group = QButtonGroup(self)
        self.weight_group.setExclusive(True)
        self.weight_group.idClicked.connect(self._weight_picked)
        wrap = QWidget()
        wrap.setLayout(self.weight_row)
        right.addWidget(wrap)
        # 清單約佔四分之三、預覽四分之一（樣稿 bp-font-library）
        self.sample.setMinimumWidth(220)
        body.addLayout(right, 1)
        col.addLayout(body, 1)
        self.note = QLabel()
        self.note.setObjectName("fontLibrary.note")
        self.note.setWordWrap(True)
        self.note.setTextFormat(Qt.TextFormat.PlainText)
        self.note.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        col.addWidget(self.note)
        # 動作
        self.actions = {}
        buttons = QHBoxLayout()
        for key, text, slot in (
            ("add", translate("FontLibrary", "加入字型…(&A)"), self.add_fonts),
            ("folder", translate("FontLibrary", "開啟資料夾(&O)"), self.open_user_folder),
            ("disable", translate("FontLibrary", "停用(&D)"), self.toggle_disabled),
            ("prefer", translate("FontLibrary", "改用這一份(&U)"), self.prefer_this),
            ("rescan", translate("FontLibrary", "重新掃描(&R)"), self.rescan),
        ):
            a = QAction(text, self)
            a.setObjectName(f"fontLibrary.{key}")
            a.triggered.connect(slot)
            self.actions[key] = a
            b = QPushButton(text)
            b.setObjectName(f"fontLibrary.button.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: (b.setEnabled(a.isEnabled()), b.setText(a.text())))
            buttons.addWidget(b)
        copy = QAction(translate("FontLibrary", "複製字型家族名稱(&C)"), self)
        copy.setObjectName("fontLibrary.copy")
        copy.triggered.connect(self.copy_name)
        self.actions["copy"] = copy
        reveal = QAction(translate("FontLibrary", "開啟所在資料夾(&L)"), self)
        reveal.setObjectName("fontLibrary.reveal")
        reveal.triggered.connect(self.reveal)
        self.actions["reveal"] = reveal
        buttons.addStretch(1)
        close = QPushButton(translate("FontLibrary", "關閉"))
        close.setObjectName("fontLibrary.close")
        close.setAutoDefault(False)
        close.clicked.connect(self.accept)
        buttons.addWidget(close)
        col.addLayout(buttons)
        for w in (self.search,):
            w.textChanged.connect(lambda _t: self.fill())
        self.source_box.currentIndexChanged.connect(lambda _i: self.fill())
        self.script_box.currentIndexChanged.connect(lambda _i: self.fill())
        self.active_only.toggled.connect(lambda _on: self.fill())
        self.tree.currentItemChanged.connect(lambda *_a: self._selected_changed())
        self.lib.changed.connect(self.refresh)
        self.resize(1000, 640)
        self.refresh()

    # ── 清單

    def refresh(self):
        self.rows = self.lib.rows(self.usage, self.skin_families)
        self.fill()
        self._fill_extra()
        u = user_fonts_dir(self.settings)
        text = translate("FontLibrary", "使用者字型資料夾：{0}。「加入字型…」會將您選取的檔案複製至此；程式不會修改或刪除資料夾中的檔案。").format(
            str(u) if u is not None else "—")
        if self.lib.scanning:
            text = translate("FontLibrary", "掃描中…") + "　" + text
        self.note.setText(text)

    def visible_rows(self):
        t = self.search.text().strip().casefold()
        src = self.source_box.currentData()
        sc = self.script_box.currentData()
        out = []
        for r in self.rows:
            if t and not any(t in n.casefold() for n in (r.family, r.local, *r.names.values())):
                continue
            if src is not None and r.source != src:
                continue
            if sc is not None and sc not in r.scripts:
                continue
            if self.active_only.isChecked() and r.state != "active":
                continue
            out.append(r)
        return out

    def fill(self):
        cur = self.current()
        key = (cur.family, cur.source) if cur is not None else None
        self.tree.clear()
        installed = set(QFontDatabase.families())
        gray = self.palette().color(self.palette().ColorGroup.Disabled, self.palette().ColorRole.Text)
        warn = self.style().standardIcon(QStyle.StandardPixmap.SP_MessageBoxWarning)
        dot = _dot(self.palette().color(self.palette().ColorRole.Highlight))
        names = source_names()
        select = None
        self.shown = self.visible_rows()
        for r in self.shown:
            item = QTreeWidgetItem([r.display, names.get(r.source, r.source), weights_text(r), _scripts_text(r.scripts) if r.usable else "—",
                                    state_text(r)])
            if r.display != r.family:
                item.setToolTip(0, plain.tip(r.family))
            if r.family in installed and r.usable:
                # 字型家族名用它自己的字形寫（§3）
                f = QFont(self.tree.font())
                f.setFamilies([r.family])
                item.setFont(0, f)
            if r.state == "active":
                item.setIcon(4, dot)
            elif r.state == "unreadable":
                item.setIcon(4, warn)
            if r.state in ("shadowed", "skipped", "disabled", "missing", "unsupported"):
                for c in range(5):
                    item.setForeground(c, gray)
            self.tree.addTopLevelItem(item)
            if key == (r.family, r.source):
                select = item
        for c in range(1, 5):
            self.tree.resizeColumnToContents(c)
        if select is not None:
            self.tree.setCurrentItem(select)
        elif self.tree.topLevelItemCount():
            self.tree.setCurrentItem(self.tree.topLevelItem(0))
        self._selected_changed()

    def current(self):
        item = self.tree.currentItem() if hasattr(self, "tree") else None
        if item is None:
            return None
        i = self.tree.indexOfTopLevelItem(item)
        rows = getattr(self, "shown", [])
        return rows[i] if 0 <= i < len(rows) else None

    def _selected_changed(self):
        r = self.current()
        a = self.actions
        usable = r is not None and r.usable
        a["disable"].setEnabled(usable)
        a["disable"].setText(translate("FontLibrary", "啟用(&D)") if r is not None and r.state == "disabled" else translate("FontLibrary", "停用(&D)"))
        a["prefer"].setEnabled(r is not None and r.state == "shadowed")
        a["copy"].setEnabled(r is not None)
        a["reveal"].setEnabled(r is not None and bool(r.paths))
        # 預覽：檔案來源的先載入（只有選到的這一個）
        while self.weight_row.count():
            w = self.weight_row.takeAt(0).widget()
            if w is not None:
                self.weight_group.removeButton(w)
                w.deleteLater()
        if not usable:
            self.sample.set_font_family(None, frozenset())
            return
        if r.source != "system":
            self.lib.ensure_loaded([r.family])
        weights = list(r.weights)
        if r.variable and len(weights) == 2:
            # 可變字型：切常用的三個字重（G-2 的 R、M、H）
            weights = [w for w in (400, 500, 900) if weights[0] <= w <= weights[1]] or weights
        pick = 400 if 400 in weights else (weights[0] if weights else 400)
        for w in weights:
            b = QPushButton(str(w))
            b.setCheckable(True)
            b.setAutoDefault(False)
            b.setObjectName(f"fontLibrary.weight.{w}")
            self.weight_group.addButton(b, w)
            self.weight_row.addWidget(b)
            b.setChecked(w == pick)
        self.weight_row.addStretch(1)
        self.sample.set_font_family(r.family, r.scripts, pick)

    def _weight_picked(self, w):
        self.sample.weight = w
        self.sample.update()

    def _menu(self, pos):
        item = self.tree.itemAt(pos)
        if item is not None:
            self.tree.setCurrentItem(item)
        m = QMenu(self)
        for k in ("disable", "prefer"):
            m.addAction(self.actions[k])
        m.addSeparator()
        m.addAction(self.actions["reveal"])
        m.addAction(self.actions["copy"])
        m.addSeparator()
        m.addAction(self.actions["add"])
        m.addAction(self.actions["rescan"])
        m.popup(self.tree.viewport().mapToGlobal(pos))
        return m

    # ── 動作

    def pick_font_files(self):
        """選要加入的字型檔（作業系統的對話框；測試換掉這一個）。"""
        got = filedlg.file_open(self, title=translate("FontLibrary", "加入字型"), client_guid=ADD_GUID, multi=True,
                                filters=((translate("FontLibrary", "字型檔"), ("*.ttf", "*.otf", "*.ttc", "*.otc")),))
        return [str(p) for p in got] if got else []

    def add_fonts(self):
        paths = self.pick_font_files()
        if not paths:
            return
        added, failed = self.lib.add_files(paths)
        if failed:
            why = "、".join(f"{Path(p).name}（{add_failure(c)}）" for p, c in failed[:3])
            self.note.setText(translate("FontLibrary", "有 {0} 個檔案未加入：{1}").format(len(failed), why))
        if added:
            self.lib.rescan()
            self.refresh()

    def open_user_folder(self):
        u = user_fonts_dir(self.settings)
        if u is not None:
            filedlg.open_folder(u)

    def reveal(self):
        r = self.current()
        if r is not None and r.paths:
            filedlg.open_folder(Path(r.paths[0]))

    def toggle_disabled(self):
        r = self.current()
        if r is not None and r.usable:
            self.lib.set_disabled(r.family, r.state != "disabled")

    def prefer_this(self):
        r = self.current()
        if r is not None and r.state == "shadowed":
            self.lib.set_prefer(r.family, r.source)

    def copy_name(self):
        r = self.current()
        if r is not None:
            QApplication.clipboard().setText(r.family)

    def rescan(self):
        self.lib.rescan()
        self.refresh()

    # ── 額外資料夾（FL-2）

    def _extra_page(self):
        w = QWidget()
        col = QVBoxLayout(w)
        self.extra_list = hinted(QListWidget())
        self.extra_list.setObjectName("fontLibrary.extraDirs")
        self.extra_list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.extra_list.customContextMenuRequested.connect(self._extra_menu)
        col.addWidget(self.extra_list, 1)
        self.extra_actions = {}
        row = QHBoxLayout()
        for key, text, slot in (
            ("add", translate("FontLibrary", "加入資料夾…(&I)"), self.extra_add),
            ("remove", translate("FontLibrary", "移除(&M)"), self.extra_remove),
            ("up", translate("FontLibrary", "上移(&P)"), lambda: self.extra_move(-1)),
            ("down", translate("FontLibrary", "下移(&N)"), lambda: self.extra_move(1)),
        ):
            a = QAction(text, self)
            a.setObjectName(f"fontLibrary.extra.{key}")
            a.triggered.connect(slot)
            self.extra_actions[key] = a
            b = QPushButton(text)
            b.setObjectName(f"fontLibrary.extra.button.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: b.setEnabled(a.isEnabled()))
            row.addWidget(b)
        row.addStretch(1)
        col.addLayout(row)
        n = QLabel(translate("FontLibrary", "順序較前者優先：同名的字型家族採用順序較前的一份。最多 {0} 個資料夾，唯讀，不會修改。").format(MAX_EXTRA_DIRS))
        n.setWordWrap(True)
        n.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(n)
        self.extra_list.currentRowChanged.connect(lambda _r: self._extra_buttons())
        return w

    def _fill_extra(self, select=None):
        cur = self.extra_list.currentRow() if select is None else select
        self.extra_list.clear()
        missing = {r.family for r in self.rows if r.state == "missing"}
        for p in extra_dirs(self.settings):
            self.extra_list.addItem(p + (translate("FontLibrary", "（找不到）") if any(m.endswith(p) or p.endswith(m) or m == p for m in missing) else ""))
        if self.extra_list.count():
            self.extra_list.setCurrentRow(max(0, min(cur, self.extra_list.count() - 1)))
        self._extra_buttons()

    def _extra_buttons(self):
        i, n = self.extra_list.currentRow(), self.extra_list.count()
        a = self.extra_actions
        a["add"].setEnabled(n < MAX_EXTRA_DIRS)
        a["remove"].setEnabled(0 <= i < n)
        a["up"].setEnabled(0 < i < n)
        a["down"].setEnabled(0 <= i < n - 1)

    def _extra_menu(self, pos):
        item = self.extra_list.itemAt(pos)
        if item is not None:
            self.extra_list.setCurrentItem(item)
        self._extra_buttons()
        m = QMenu(self)
        m.addAction(self.extra_actions["add"])
        m.addAction(self.extra_actions["remove"])
        m.addSeparator()
        m.addAction(self.extra_actions["up"])
        m.addAction(self.extra_actions["down"])
        m.popup(self.extra_list.viewport().mapToGlobal(pos))
        return m

    def pick_extra_folder(self):
        """選資料夾（作業系統的對話框；測試換掉這一個）。"""
        p = filedlg.folder_pick(self, title=translate("FontLibrary", "加入字型資料夾"), client_guid=EXTRA_GUID)
        return None if p is None else str(p)

    def _set_extra(self, lst, select):
        saved = self.lib.set_extra_dirs(lst)
        if saved is not None and not saved.ok:
            self.note.setText(translate("FontLibrary", "設定未能儲存（{0}）。").format(saved.code))
            return
        self.lib.rescan()
        self.refresh()
        self._fill_extra(select)

    def extra_add(self):
        p = self.pick_extra_folder()
        cur = extra_dirs(self.settings)
        if p and p not in cur and len(cur) < MAX_EXTRA_DIRS:
            self._set_extra([*cur, p], len(cur))

    def extra_remove(self):
        cur = extra_dirs(self.settings)
        i = self.extra_list.currentRow()
        if 0 <= i < len(cur):
            del cur[i]
            self._set_extra(cur, i)

    def extra_move(self, step):
        cur = extra_dirs(self.settings)
        i = self.extra_list.currentRow()
        j = i + step
        if 0 <= i < len(cur) and 0 <= j < len(cur):
            cur[i], cur[j] = cur[j], cur[i]
            self._set_extra(cur, j)

    def showEvent(self, e):
        super().showEvent(e)
        QTimer.singleShot(0, self, self.search.setFocus)
