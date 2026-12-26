"""工具 ▸ 同曲多版本對齊…（design/dialogs §9；metadata-and-info-block §3；右鍵 D11、D12）。

- **歸群**：標題（曲目資訊的標題）正規化後相同就同群——全半形（NFKC）、大小寫、空白不算，括號裡的版本註記
  （例：TV size、Instrumental）不算；沒有標題的檔用檔名主幹（去掉語言、版本之類的後綴），和同一個主幹的檔同群。
  畫面上可以把檔移到別群或拆成新群（D11）。掃描時顯示進度、可取消。
- **對齊**：標題、演唱者、專輯與製作資訊（作詞、作曲、編曲、歌手、出處、其他，各取那個角色的第一筆）；
  某個版本缺的從別的版本補；同一欄各版本不一樣時列出來讓你逐欄選（預設選最多版本共用的值，同數時照清單順序）。
  歌詞與時間一律不動。改曲目資訊走「編輯曲目資訊」同一條路（`Session.meta_plan`／`meta_commit`，標籤跟著同步）。
- **結果另存**到工作目錄的子資料夾（預設「版本對齊」），檔名與格式照原檔，同名加編號；原檔與目前開的專案都不動。
  這首記住的設定不轉到另存的檔（dialogs §9.3）。不強制回應。
- 對話框怎麼問可以換掉（測試用 `AlignDialog.pick_group`、`pick_files`、`pick_folder`）。
"""

import re
import unicodedata
from pathlib import Path

import karastella
from karastella_qt import filedlg, jobs, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt, QTimer
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QComboBox,
    QFormLayout,
    QHBoxLayout,
    QInputDialog,
    QLabel,
    QLineEdit,
    QMenu,
    QProgressBar,
    QPushButton,
    QSplitter,
    QTableWidget,
    QTableWidgetItem,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)
from shiboken6 import isValid

from karastella_studio.batch import FOLDER_GUID, PICK_GUID, exts, list_folder, lyric_patterns
from karastella_studio.metainfo import ROLES, role_text

BRACKETS = re.compile(r"[\(（\[［【〔｛{<＜〈《][^\)）\]］】〕｝}>＞〉》]*[\)）\]］】〕｝}>＞〉》]")
SUFFIXES = {
    "ja", "jp", "jpn", "zh", "tw", "cn", "hk", "chs", "cht", "en", "eng", "ko", "kr", "romaji", "kana", "translation",
    "trans", "tv", "full", "short", "ver", "version", "inst", "instrumental", "offvocal", "karaoke", "lyrics",
}  # fmt: skip


def title_key(title):
    """標題的比較用鍵；空的時 None。"""
    if not title or not title.strip():
        return None
    s = unicodedata.normalize("NFKC", title)
    bare = " ".join(BRACKETS.sub(" ", s).split()).casefold()
    return bare or " ".join(s.split()).casefold()


def stem_key(path):
    """檔名主幹（去掉括號註記與語言、版本之類的後綴）。"""
    s = BRACKETS.sub(" ", unicodedata.normalize("NFKC", Path(path).stem)).casefold()
    tokens = [t for t in re.split(r"[._\-\s]+", s) if t]
    while len(tokens) > 1 and tokens[-1] in SUFFIXES:
        tokens.pop()
    return " ".join(tokens)


def fields_of(spec):
    """對齊的欄位：{欄位 id: 值}（空的不列）。製作資訊照角色各取第一筆：值是（標籤, 值）。"""
    out = {}
    if spec.get("title"):
        out["title"] = spec["title"]
    if spec.get("artists"):
        out["artists"] = tuple(spec["artists"])
    if spec.get("album"):
        out["album"] = spec["album"]
    for role, label, value in spec.get("credits", []):
        if value and f"credit:{role}" not in out:
            out[f"credit:{role}"] = (label, value)
    return out


def field_name(fid):
    if fid.startswith("credit:"):
        return role_text(fid.split(":", 1)[1])
    return {"title": translate("Align", "標題"), "artists": translate("Align", "演唱者"), "album": translate("Align", "專輯")}[fid]


def value_text(fid, v):
    if v is None:
        return "—"
    if fid == "artists":
        return translate("Align", "、").join(v)
    if fid.startswith("credit:"):
        return v[1]
    return v


FIELD_ORDER = ["title", "artists", "album"] + [f"credit:{r}" for r in ROLES]


class Version:
    def __init__(self, path, spec):
        self.path = Path(path)
        self.spec = spec
        self.fields = fields_of(spec)


def group_versions(versions):
    """V-1：同標題同群；沒有標題的檔照檔名主幹併進同一個主幹的群。回傳 [[Version…]…]（照清單順序）。"""
    parent = list(range(len(versions)))

    def find(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    def union(a, b):
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[max(ra, rb)] = min(ra, rb)

    by_title, by_stem = {}, {}
    for i, v in enumerate(versions):
        k = title_key(v.spec.get("title"))
        if k is not None:
            if k in by_title:
                union(i, by_title[k])
            by_title.setdefault(k, i)
        by_stem.setdefault(stem_key(v.path), []).append(i)
    for i, v in enumerate(versions):
        if title_key(v.spec.get("title")) is None:
            for j in by_stem[stem_key(v.path)]:
                union(i, j)
    groups = {}
    for i in range(len(versions)):
        groups.setdefault(find(i), []).append(versions[i])
    return [groups[k] for k in sorted(groups)]


def plan_group(group, chosen=None):
    """每個欄位要採用的值與各版本的值：[(欄位, [各版本的值], 採用的值, 有衝突?)]；`chosen` 是你選過的。"""
    chosen = chosen or {}
    rows = []
    for fid in FIELD_ORDER:
        vals = [v.fields.get(fid) for v in group]
        present = [x for x in vals if x is not None]
        if not present:
            continue
        distinct = []
        for x in present:
            if x not in distinct:
                distinct.append(x)
        conflict = len(distinct) > 1
        if fid in chosen and chosen[fid] in distinct:
            pick = chosen[fid]
        else:
            # 最多版本共用的值；同數時照清單順序
            pick = max(distinct, key=lambda x: (present.count(x), -distinct.index(x)))
        rows.append((fid, vals, pick, conflict))
    return rows


def new_spec(version, rows):
    """這個版本對齊後的曲目資訊（完整的，給 meta_plan）；沒有要改的時 None。"""
    spec = version.spec
    title = spec.get("title")
    artists = list(spec.get("artists") or [])
    album = spec.get("album")
    credits = [tuple(c) for c in spec.get("credits", [])]
    changed = False
    for fid, _vals, pick, _conflict in rows:
        if version.fields.get(fid) == pick:
            continue
        changed = True
        if fid == "title":
            title = pick
        elif fid == "artists":
            artists = list(pick)
        elif fid == "album":
            album = pick
        else:
            role = fid.split(":", 1)[1]
            label, value = pick
            idx = next((k for k, c in enumerate(credits) if c[0] == role), None)
            if idx is None:
                credits.append((role, label, value))
            else:
                credits[idx] = (role, credits[idx][1], value)
    if not changed:
        return None
    return {"title": title, "title_display": spec.get("title_display"), "artists": artists, "album": album, "credits": credits}


class AlignDialog(Dialog):
    @staticmethod
    def pick_group(parent, names):
        name, ok = QInputDialog.getItem(parent, translate("Align", "移到其他群"), translate("Align", "移到："), names, 0, False)
        return names.index(name) if ok else None

    def __init__(self, owner):
        super().__init__(owner.win)
        self.owner = owner
        self.win = owner.win
        self.setObjectName("dialog.alignVersions")
        self.setWindowTitle(translate("Align", "同曲多版本對齊"))
        self.versions = []
        self.groups = []
        self.chosen = {}
        self.scanning = False
        self._scan_gen = 0
        # 正在套用：（做好幾個, 停）；沒在套用時 None
        self._applying = None
        # 正在背景列資料夾時的停止旗標（`batch.list_folder`）、略過幾個讀不了的子資料夾
        self.listing = None
        self.skipped = 0
        col = QVBoxLayout(self)
        src = QHBoxLayout()
        src.addWidget(QLabel(translate("Align", "來源（唯讀讀取）：")))
        self.add_files_button = QPushButton(translate("Align", "加入檔案…(&F)"))
        self.add_files_button.setObjectName("align.addFiles")
        self.add_files_button.clicked.connect(self.add_files)
        self.add_folder_button = QPushButton(translate("Align", "加入資料夾…(&D)"))
        self.add_folder_button.setObjectName("align.addFolder")
        self.add_folder_button.clicked.connect(self.add_folder)
        self.subfolders = QCheckBox(translate("Align", "含子資料夾(&U)"))
        self.subfolders.setObjectName("align.subfolders")
        self.cancel_button = QPushButton(translate("Align", "取消掃描(&X)"))
        self.cancel_button.setObjectName("align.cancelScan")
        self.cancel_button.clicked.connect(self.cancel_scan)
        self.cancel_button.hide()
        self.stop_button = QPushButton(translate("Align", "取消套用(&X)"))
        self.stop_button.setObjectName("align.cancelApply")
        self.stop_button.clicked.connect(self.cancel_apply)
        self.stop_button.hide()
        self._watch = QTimer(self)
        self._watch.setInterval(100)
        self._watch.timeout.connect(self._show_applied)
        for w in (self.add_files_button, self.add_folder_button, self.subfolders, self.cancel_button, self.stop_button):
            src.addWidget(w)
        src.addStretch(1)
        col.addLayout(src)
        self.progress = QProgressBar()
        self.progress.setObjectName("align.progress")
        self.progress.setFormat("%v／%m")
        self.progress.hide()
        col.addWidget(self.progress)
        split = QSplitter()
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("align.groups")
        self.tree.setHeaderLabels([translate("Align", "群與檔案")])
        self.tree.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_group_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        self.tree.currentItemChanged.connect(lambda *_: self.show_table())
        self.table = hinted(QTableWidget(0, 0))
        self.table.setObjectName("align.table")
        self.table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.table.customContextMenuRequested.connect(lambda pos: self.build_table_menu().exec(self.table.viewport().mapToGlobal(pos)))
        split.addWidget(self.tree)
        split.addWidget(self.table)
        split.setStretchFactor(1, 3)
        col.addWidget(split, 1)
        form = QFormLayout()
        self.folder_edit = QLineEdit(translate("Align", "版本對齊"))
        self.folder_edit.setObjectName("align.folder")
        form.addRow(translate("Align", "輸出位置(&O)：工作目錄／"), self.folder_edit)
        col.addLayout(form)
        self.status = QLabel()
        self.status.setObjectName("align.status")
        self.status.setWordWrap(True)
        self.status.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.status)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        close = QPushButton(translate("Align", "關閉(&C)"))
        close.setObjectName("align.close")
        close.clicked.connect(self.close)
        self.apply_button = QPushButton(translate("Align", "套用(&A)"))
        self.apply_button.setObjectName("align.apply")
        self.apply_button.clicked.connect(self.apply)
        for b in (close, self.apply_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        col.addLayout(buttons)
        self._update()
        self.resize(900, 600)

    # ------------------------------------------------------------------ 來源與掃描

    def pick_files(self):
        return filedlg.file_open(
            self,
            title=translate("Align", "加入檔案"),
            client_guid=PICK_GUID,
            filters=[(translate("Align", "歌詞檔"), lyric_patterns(self.owner.plugins))],
            multi=True,
        )

    def pick_folder(self):
        return filedlg.folder_pick(self, title=translate("Align", "加入資料夾"), client_guid=FOLDER_GUID)

    def add_files(self):
        chosen = self.pick_files()
        if chosen:
            self.scan(chosen)

    def add_folder(self):
        folder = self.pick_folder()
        if not folder:
            return
        self.skipped = 0
        self.listing = list_folder(folder, exts(self.owner.plugins), self.subfolders.isChecked(), self._listed)
        if self.listing is not None:
            # 還不知道有幾個檔：進度列畫成進行中
            self.scanning = True
            self.progress.setRange(0, 0)
            self.progress.show()
            self.cancel_button.show()
            self.status.setText(translate("Align", "正在列出資料夾…"))
            self._update()

    def _listed(self, got):
        if not isValid(self):
            return
        listing, self.listing = self.listing, None
        if isinstance(got, Exception) or got is None:
            if listing is not None:
                self._scan_done([], cancelled=got is None)
            if got is not None:
                self.status.setText(translate("Align", "無法讀取這個資料夾：{0}").format(got.args[0] if got.args else ""))
            return
        paths, self.skipped = got
        if not self.scan(paths) and (listing is not None or self.skipped):
            self._scan_done([])

    def scan(self, paths):
        """一個一個開（背景執行緒）讀曲目資訊；顯示進度、可取消。"""
        known = {str(v.path).casefold() for v in self.versions}
        todo = [Path(p) for p in paths if str(Path(p)).casefold() not in known]
        if not todo:
            return False
        self._scan_gen += 1
        gen = self._scan_gen
        self.scanning = True
        self.progress.setRange(0, len(todo))
        self.progress.setValue(0)
        self.progress.show()
        self.cancel_button.show()
        self._update()
        owner = self.owner
        failed = []

        def step(k):
            if gen != self._scan_gen:
                return
            if k >= len(todo):
                self._scan_done(failed)
                return
            path = todo[k]

            def work():
                s = karastella.Session.open(str(path), config_dir=owner.config_dir, plugins=owner.plugins, records=False)
                return s.meta_spec()

            def done(spec):
                if gen != self._scan_gen:
                    return
                self.versions.append(Version(path, dict(spec)))
                self.progress.setValue(k + 1)
                step(k + 1)

            def fail(_e):
                if gen != self._scan_gen:
                    return
                failed.append(path.name)
                self.progress.setValue(k + 1)
                step(k + 1)

            jobs.run(work, done, fail)

        step(0)
        return True

    def done(self, r):
        # 關閉：背景還在列資料夾就停下來
        if self.listing is not None:
            self.listing.set()
        # 套用到一半關掉：停下來、什麼都不寫
        self.cancel_apply()
        super().done(r)

    def cancel_scan(self):
        if self.listing is not None:
            self.listing.set()
            return
        self._scan_gen += 1
        self._scan_done([], cancelled=True)

    def _scan_done(self, failed, cancelled=False):
        self.scanning = False
        self.progress.hide()
        self.cancel_button.hide()
        self.groups = group_versions(self.versions)
        self.chosen = {}
        self.fill_groups()
        parts = [translate("Align", "{0} 個檔案、{1} 群。").format(len(self.versions), len(self.groups))]
        if failed:
            parts.append(translate("Align", "無法開啟的 {0} 個：{1}").format(len(failed), "、".join(failed[:5])))
        if self.skipped:
            parts.append(translate("Align", "有 {0} 個子資料夾無法讀取，已略過。").format(self.skipped))
            self.skipped = 0
        if cancelled:
            parts.append(translate("Align", "已取消掃描。"))
        self.status.setText(" ".join(parts))
        self._update()

    # ------------------------------------------------------------------ 群（D11）

    def group_name(self, g):
        t = next((v.spec.get("title") for v in g if v.spec.get("title")), None)
        return t or g[0].path.stem

    def fill_groups(self, select=0):
        self.tree.clear()
        for gi, g in enumerate(self.groups):
            top = QTreeWidgetItem([translate("Align", "{0}（{1} 個版本）").format(self.group_name(g), len(g))])
            top.setData(0, Qt.ItemDataRole.UserRole, (gi, None))
            for vi, v in enumerate(g):
                child = QTreeWidgetItem([v.path.name])
                child.setToolTip(0, plain.tip(v.path))
                child.setData(0, Qt.ItemDataRole.UserRole, (gi, vi))
                top.addChild(child)
            self.tree.addTopLevelItem(top)
            top.setExpanded(True)
        if self.groups:
            self.tree.setCurrentItem(self.tree.topLevelItem(min(select, len(self.groups) - 1)))
        self.show_table()

    def current(self):
        item = self.tree.currentItem()
        return None if item is None else item.data(0, Qt.ItemDataRole.UserRole)

    def build_group_menu(self):
        """D11：移到其他群…／拆成新群 ― 複製。"""
        menu = QMenu(self)
        cur = self.current()
        is_file = cur is not None and cur[1] is not None
        for name, text, slot, enabled in (
            ("align.menu.move", translate("Align", "移到其他群…(&M)"), self.move_current, is_file and len(self.groups) > 1),
            ("align.menu.split", translate("Align", "拆成新群(&N)"), self.split_current, is_file and len(self.groups[cur[0]]) > 1 if is_file else False),
        ):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(enabled)
            a.triggered.connect(slot)
            menu.addAction(a)
        menu.addSeparator()
        c = QAction(translate("Align", "複製(&C)"), menu)
        c.setObjectName("align.menu.copyGroups")
        c.triggered.connect(lambda: QGuiApplication.clipboard().setText(self.groups_text()))
        menu.addAction(c)
        return menu

    def groups_text(self):
        return "\n".join(f"{self.group_name(g)}\t" + "\t".join(v.path.name for v in g) for g in self.groups)

    def _take(self, gi, vi):
        v = self.groups[gi].pop(vi)
        self.chosen.pop(gi, None)
        return v

    def move_current(self):
        cur = self.current()
        if cur is None or cur[1] is None:
            return
        gi, vi = cur
        others = [i for i in range(len(self.groups)) if i != gi]
        target = self.pick_group(self, [self.group_name(self.groups[i]) for i in others])
        if target is None:
            return
        dest = others[target]
        v = self._take(gi, vi)
        self.groups[dest].append(v)
        self.chosen.pop(dest, None)
        self.groups = [g for g in self.groups if g]
        self.chosen = {}
        self.fill_groups(min(dest, len(self.groups) - 1))

    def split_current(self):
        cur = self.current()
        if cur is None or cur[1] is None or len(self.groups[cur[0]]) < 2:
            return
        v = self._take(*cur)
        self.groups.append([v])
        self.chosen = {}
        self.fill_groups(len(self.groups) - 1)

    # ------------------------------------------------------------------ 差異表（D12）

    def show_table(self):
        self.table.clear()
        cur = self.current()
        if cur is None:
            self.table.setRowCount(0)
            self.table.setColumnCount(0)
            self._update()
            return
        gi = cur[0]
        g = self.groups[gi]
        rows = plan_group(g, self.chosen.get(gi))
        self.table.setColumnCount(len(g) + 1)
        self.table.setHorizontalHeaderLabels([v.path.name for v in g] + [translate("Align", "採用")])
        self.table.setRowCount(len(rows))
        self.table.setVerticalHeaderLabels([field_name(fid) for fid, *_ in rows])
        self._rows = rows
        for r, (fid, vals, pick, conflict) in enumerate(rows):
            for c, v in enumerate(vals):
                item = QTableWidgetItem(value_text(fid, v))
                item.setFlags(Qt.ItemFlag.ItemIsSelectable | Qt.ItemFlag.ItemIsEnabled)
                if v is None:
                    item.setToolTip(translate("Align", "這個版本沒有：會補上"))
                self.table.setItem(r, c, item)
            if conflict:
                box = QComboBox()
                box.setObjectName(f"align.pick.{fid}")
                distinct = []
                for v in vals:
                    if v is not None and v not in distinct:
                        distinct.append(v)
                for v in distinct:
                    box.addItem(value_text(fid, v), v)
                box.setCurrentIndex(distinct.index(pick))
                box.currentIndexChanged.connect(lambda _i, f=fid, b=box: self.choose(f, b.currentData()))
                self.table.setCellWidget(r, len(g), box)
            else:
                item = QTableWidgetItem(value_text(fid, pick))
                item.setFlags(Qt.ItemFlag.ItemIsSelectable | Qt.ItemFlag.ItemIsEnabled)
                self.table.setItem(r, len(g), item)
        self._update()

    def choose(self, fid, value):
        cur = self.current()
        if cur is None:
            return
        self.chosen.setdefault(cur[0], {})[fid] = value
        self.show_table()

    def build_table_menu(self):
        """D12：採用這個值 ― 複製。"""
        menu = QMenu(self)
        cur = self.current()
        r, c = self.table.currentRow(), self.table.currentColumn()
        ok = cur is not None and 0 <= r < len(getattr(self, "_rows", [])) and 0 <= c < len(self.groups[cur[0]]) and self._rows[r][1][c] is not None
        a = QAction(translate("Align", "採用這個值(&U)"), menu)
        a.setObjectName("align.menu.adopt")
        a.setEnabled(ok)
        a.triggered.connect(self.adopt_current)
        menu.addAction(a)
        menu.addSeparator()
        cp = QAction(translate("Align", "複製(&C)"), menu)
        cp.setObjectName("align.menu.copy")
        cp.triggered.connect(lambda: QGuiApplication.clipboard().setText(self.table.currentItem().text() if self.table.currentItem() else ""))
        menu.addAction(cp)
        return menu

    def adopt_current(self):
        r, c = self.table.currentRow(), self.table.currentColumn()
        rows = getattr(self, "_rows", [])
        if 0 <= r < len(rows):
            fid, vals, _pick, _conflict = rows[r]
            if 0 <= c < len(vals) and vals[c] is not None:
                self.choose(fid, vals[c])

    # ------------------------------------------------------------------ 套用

    def plans(self):
        """要另存的：[(Version, 新的曲目資訊)]。"""
        out = []
        for gi, g in enumerate(self.groups):
            if len(g) < 2:
                continue
            rows = plan_group(g, self.chosen.get(gi))
            for v in g:
                spec = new_spec(v, rows)
                if spec is not None:
                    out.append((v, spec))
        return out

    def out_dir(self):
        wd = self.owner.workdir()
        if wd is None:
            return None
        name = self.folder_edit.text().strip()
        target = (Path(wd) / name).resolve() if name else Path(wd).resolve()
        try:
            target.relative_to(Path(wd).resolve())
        except ValueError:
            return None
        return target

    def _update(self):
        n = len(self.plans()) if not self.scanning else 0
        self.apply_button.setText(translate("Align", "套用（另存 %n 個檔案）(&A)", None, n))
        busy = self.scanning or self._applying is not None
        self.apply_button.setEnabled(n > 0 and not busy)
        for w in (self.add_files_button, self.add_folder_button, self.subfolders):
            w.setEnabled(not busy)

    def apply(self):
        out = self.out_dir()
        if out is None:
            self.status.setText(translate("Align", "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」），輸出位置必須位於工作目錄內。"))
            return
        todo = self.plans()
        if not todo:
            return
        owner = self.owner
        join = owner.join()
        self.apply_button.setEnabled(False)
        # 全部做好才一起寫：中途取消時一個檔都還沒寫
        job = self._applying = {"done": 0, "stop": False}

        def work():
            results = []
            for v, spec in todo:
                if job["stop"]:
                    return None
                s = karastella.Session.open(str(v.path), config_dir=owner.config_dir, plugins=owner.plugins, records=False)
                p = s.meta_plan(join=join, **spec)
                s.meta_commit(p["revision"])
                results.append((v, s.export(None, plugins=owner.plugins, config_dir=owner.config_dir)))
                job["done"] += 1
            return None if job["stop"] else results

        self.progress.setRange(0, len(todo))
        self.progress.setValue(0)
        self.progress.show()
        self.stop_button.setEnabled(True)
        self.stop_button.show()
        self._update()
        self._watch.start()
        jobs.run(work, lambda results: self._write(out, results), lambda e: self._failed(e))

    def cancel_apply(self):
        """取消套用：做到一半的那個檔做完就停；還沒寫任何檔案。"""
        if self._applying is not None:
            self._applying["stop"] = True
            self.stop_button.setEnabled(False)

    def _show_applied(self):
        if self._applying is not None:
            self.progress.setValue(self._applying["done"])

    def _applied(self):
        self._applying = None
        self._watch.stop()
        self.progress.hide()
        self.stop_button.hide()

    def _failed(self, e):
        self._applied()
        self.status.setText(translate("Align", "未能套用：{0}").format(e.args[0] if getattr(e, "args", None) else str(e)))
        self._update()

    def _write(self, out, results):
        # 都做完了、還沒寫之前按了取消，一樣算取消
        stopped = self._applying is not None and self._applying["stop"]
        self._applied()
        if results is None or stopped:
            self.status.setText(translate("Align", "已取消套用：未寫入任何檔案。"))
            self._update()
            return
        used = set()
        files = []
        for v, res in results:
            name = v.path.name
            target = out / name
            n = 2
            while target.name.casefold() in used or target.exists():
                target = out / f"{v.path.stem} ({n}){v.path.suffix}"
                n += 1
            used.add(target.name.casefold())
            files.append((str(target), res["files"][0]["bytes"]))
        try:
            karastella.write_files(str(self.owner.workdir()), files, self.owner.config_dir, make_parents=True)
        except karastella.SaveFailed as e:
            from karastella_qt.texts import code_text

            why = code_text(e.args[0] if e.args else "io.write_failed", {"path": str(out)})
            # 寫到一半才失敗：前面幾個已經在輸出資料夾裡（檔名都是原本沒有的）
            self.written = [Path(p) for p, _b in files if Path(p).exists()]
            self.status.setText(f"{self._saved_text(out)} {why}" if self.written else why)
            self._update()
            return
        self.written = [Path(p) for p, _b in files]
        self.status.setText(self._saved_text(out))
        self.win.statusBar().showMessage(self.status.text(), 8000)
        self._update()

    def _saved_text(self, out):
        return translate("Align", "已另存 %n 個檔案至「{0}」。", None, len(self.written)).format(out.name)


class Align(QObject):
    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.settings = settings
        self.dialog = None
        registry.action("tools.alignVersions").triggered.connect(self.open)

    @property
    def plugins(self):
        return self.win.document.plugins

    @property
    def config_dir(self):
        return self.win.document.config_dir

    def workdir(self):
        wd = getattr(self.win, "workdir", None)
        return wd.path if wd is not None and wd.usable else None

    def join(self):
        from karastella_studio.projsettings import effective

        v = effective(self.settings, None).get("metadata.artist_join_separator", "、")
        return v if isinstance(v, str) and v else "、"

    def open(self):
        if self.dialog is None:
            self.dialog = AlignDialog(self)
        self.dialog.show()
        self.dialog.raise_()
        self.dialog.activateWindow()
        return self.dialog
