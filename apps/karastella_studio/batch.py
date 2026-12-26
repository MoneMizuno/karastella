"""工具 ▸ 批次轉換…（design/dialogs §9.1；右鍵 D2）。

- 不強制回應：不改目前開的文件。來源唯讀讀取（加入檔案、加入資料夾；含子資料夾時不跟隨符號連結與 junction，
  由核心的 `karastella.list_files` 經沙箱列出）；加入時先偵測格式與編碼（`karastella.detect_path`），認不出的標 ✗、
  編碼信心低的標 ⚠（可逐檔指定編碼）。
- 輸出：格式與「匯出歌詞」相同（`Session.export`，沒指定的編碼、BOM、換行照原檔的寫法與設定）；寫在工作目錄底下的
  輸出資料夾（預設「批次輸出」）。檔名相同時：加上編號另存／略過／取代（取代先列出會取代幾個並確認）；批次內兩個
  來源對到同一個輸出名時一律加編號並標出；來源和輸出是同一個檔時擋下。
- 讀檔之後的辨識照設定（和 Studio 開檔一樣）；「這首記住的設定」預設不照（結果才可重現），勾了才照，寫出的檔也得到
  紀錄（dialogs §9.3）。有記住設定的檔在結果標出（照了或沒照）。
- 一次轉一個，開檔與寫出在背景執行緒；進度同時顯示在狀態列。打點中自動暫停、離開打點中才繼續。
- 停止：正在轉的那一個丟棄（不寫）、已轉完的保留，寫明「已完成 N 個、未處理 M 個」；執行中按 Esc 或關閉＝停止
  （先確認）；結束程式時也先確認（`confirm_quit`）。
- 對話框怎麼問可以換掉（測試用 `BatchDialog.confirm`、`pick_files`、`pick_folder`、`pick_encoding`）。
"""

import hashlib
import json
import threading
from pathlib import Path

import karastella
from karastella_qt import filedlg, jobs, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.fieldnames import spoken
from karastella_qt.i18n import translate
from karastella_qt.texts import code_text, file_label, visible_bidi
from PySide6.QtCore import QObject, Qt, QTimer, QUrl
from PySide6.QtGui import QAction, QDesktopServices, QGuiApplication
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
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)
from shiboken6 import isValid

from karastella_studio.document import lyric_patterns, summary_text
from karastella_studio.export import ENCODINGS, NEWLINES, ext_of, format_names, output_paths, side_name

PICK_GUID = 0x6B6F746F_6E6F_6861_0007_000000000001
FOLDER_GUID = 0x6B6F746F_6E6F_6861_0007_000000000002
# 加入資料夾：一律在背景列，畫面最多等這麼久（秒）——一般的資料夾一下就好（不閃讀取中），一個資料夾讀很久（網路、休眠的硬碟）也不會卡住畫面
LIST_NOW = 0.1


def list_folder(folder, extensions, recursive, finished):
    """列出資料夾裡的檔（不限個數與層數）：`finished((檔案, 略過的子資料夾數)，或停下來時 None，或 OSError)`。

    很快就列得完的直接叫 `finished`、回 None；還沒列完的回一個 `threading.Event`：`set()`＝停下來，列好才叫 `finished`。
    """
    stop, ready, box = threading.Event(), threading.Event(), []

    def work():
        try:
            box.append(karastella.list_files(str(folder), extensions, recursive, stop.is_set))
        except OSError as e:
            box.append(e)
        ready.set()

    early = []
    jobs.run(work, lambda _r: early or finished(box[0]), lambda _e: early or finished(None))
    if ready.wait(LIST_NOW):
        early.append(True)
        finished(box[0])
        return None
    return stop


def exts(plugins):
    """「加入資料夾」收的副檔名。"""
    return [p.removeprefix("*.") for p in lyric_patterns(plugins)]


# 一項的狀態
READY, UNKNOWN, LOW, DONE, LOSSY, FAILED, SKIPPED, STOPPED = "ready", "unknown", "low", "done", "lossy", "failed", "skipped", "stopped"
# 剛加入、還在背景偵測格式與編碼
DETECTING = "detecting"
# 一次加入不超過這麼多個就當場偵測，超過的在背景（上千個檔時畫面才不會停住）
DETECT_NOW = 50
# 檔名相同時
NUMBER, SKIP, REPLACE = "number", "skip", "replace"


def sniff(path, plugins, config_dir):
    """一個檔的格式與編碼；讀不到時回那個例外（在背景執行緒跑，不碰畫面）。"""
    try:
        return karastella.detect_path(path, plugins, config_dir)
    except OSError as e:
        return e


class Item:
    def __init__(self, path):
        self.path = Path(path)
        self.format = None
        self.encoding = None
        self.level = None
        self.forced_encoding = None
        self.state = READY
        self.detail = ""
        self.outputs = []
        self.renamed = False
        self.record = None

    @property
    def low(self):
        return self.forced_encoding is None and self.level in ("guess", "probable")


class BatchDialog(Dialog):
    # 要不要做：按鈕直接寫動作、預設是取消（dialogs §1）
    confirm = staticmethod(
        lambda parent, title, text: plain.confirm(
            parent,
            title,
            text,
            translate("Batch", "取代(&R)") if title == translate("Batch", "取代檔案") else translate("Batch", "停止(&S)"),
            translate("Batch", "取消"),
        )
    )

    def __init__(self, owner):
        super().__init__(owner.win)
        self.owner = owner
        self.win = owner.win
        self.setObjectName("dialog.batch")
        self.setWindowTitle(translate("Batch", "批次轉換"))
        self.items = []
        self.running = False
        self.stopping = False
        # 這次批次已經寫出的檔
        self.written = set()
        self.queue = []
        self.current = None
        self._generation = 0
        # 還在背景偵測的批數
        self.detecting = 0
        # 正在背景列資料夾時的停止旗標（`list_folder`）
        self.listing = None
        col = QVBoxLayout(self)

        src = QHBoxLayout()
        src.addWidget(QLabel(translate("Batch", "來源（唯讀讀取）：")))
        self.add_files_button = QPushButton(translate("Batch", "加入檔案…(&F)"))
        self.add_files_button.setObjectName("batch.addFiles")
        self.add_files_button.clicked.connect(self.add_files)
        self.add_folder_button = QPushButton(translate("Batch", "加入資料夾…(&D)"))
        self.add_folder_button.setObjectName("batch.addFolder")
        self.add_folder_button.clicked.connect(self.add_folder)
        self.subfolders = QCheckBox(translate("Batch", "含子資料夾(&U)"))
        self.subfolders.setObjectName("batch.subfolders")
        for w in (self.add_files_button, self.add_folder_button, self.subfolders):
            src.addWidget(w)
        src.addStretch(1)
        col.addLayout(src)

        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("batch.list")
        self.tree.setRootIsDecorated(False)
        self.tree.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        self.tree.setHeaderLabels([translate("Batch", "檔案"), translate("Batch", "狀態"), translate("Batch", "說明")])
        # 檔名常常很長；可以拉
        for c, w in enumerate((300, 120)):
            self.tree.setColumnWidth(c, w)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        col.addWidget(self.tree, 1)

        form = QFormLayout()
        self._build_options(form)
        self.folder_edit = QLineEdit(self.default_folder())
        self.folder_edit.setObjectName("batch.folder")
        form.addRow(translate("Batch", "輸出位置(&O)：工作目錄／"), self.folder_edit)
        self.collision_box = QComboBox()
        self.collision_box.setObjectName("batch.collision")
        self.collision_box.addItem(translate("Batch", "加上編號另存"), NUMBER)
        self.collision_box.addItem(translate("Batch", "略過"), SKIP)
        self.collision_box.addItem(translate("Batch", "取代"), REPLACE)
        form.addRow(translate("Batch", "檔名相同時(&N)："), self.collision_box)
        self._build_records(form)
        col.addLayout(form)

        self.progress = QProgressBar()
        self.progress.setObjectName("batch.progress")
        self.progress.setFormat("%v／%m")
        col.addWidget(self.progress)
        self.status = QLabel()
        self.status.setObjectName("batch.status")
        self.status.setWordWrap(True)
        self.status.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.status)

        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.close_button = QPushButton(translate("Batch", "關閉(&C)"))
        self.close_button.setObjectName("batch.close")
        self.close_button.clicked.connect(self.close)
        self.start_button = QPushButton(translate("Batch", "開始(&T)"))
        self.start_button.setObjectName("batch.start")
        self.start_button.clicked.connect(self.start_or_stop)
        for b in (self.close_button, self.start_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        col.addLayout(buttons)
        self._update()
        self.resize(760, 560)

    # ------------------------------------------------------------------ 子類別換掉的地方（批次整理曲目資訊）

    def default_folder(self):
        return translate("Batch", "批次輸出")

    def _build_options(self, form):
        owner = self.owner
        self.format_box = QComboBox()
        self.format_box.setObjectName("batch.format")
        for fid, name, _ext in format_names(owner.plugins):
            self.format_box.addItem(name, fid)
        default = owner.default_format()
        self.format_box.setCurrentIndex(max(0, self.format_box.findData(default)))
        form.addRow(translate("Batch", "輸出格式(&M)："), self.format_box)
        opts = QHBoxLayout()
        self.encoding_box = QComboBox()
        self.encoding_box.setObjectName("batch.encoding")
        self.encoding_box.addItem(translate("Batch", "依原檔與設定"), None)
        for e in ENCODINGS:
            self.encoding_box.addItem(e, e)
        self.bom_box = QComboBox()
        self.bom_box.setObjectName("batch.bom")
        self.bom_box.setAccessibleName(spoken(translate("Options", "BOM(&Y)：")))
        self.bom_box.addItem(translate("Batch", "BOM：依原檔與設定"), None)
        self.bom_box.addItem(translate("Batch", "加 BOM"), True)
        self.bom_box.addItem(translate("Batch", "不加 BOM"), False)
        self.newline_box = QComboBox()
        self.newline_box.setObjectName("batch.newline")
        self.newline_box.setAccessibleName(spoken(translate("Options", "換行(&N)：")))
        self.newline_box.addItem(translate("Batch", "換行：依原檔與設定"), None)
        for k, label in NEWLINES:
            self.newline_box.addItem(label, k)
        for w in (self.encoding_box, self.bom_box, self.newline_box):
            opts.addWidget(w)
        opts.addStretch(1)
        enc_label = QLabel(translate("Batch", "編碼(&E)："))
        enc_label.setBuddy(self.encoding_box)
        form.addRow(enc_label, opts)

    def _build_records(self, form):
        self.records_box = QCheckBox(translate("Batch", "使用這首記住的設定(&R)（各檔分別套用；預設不勾選，以確保結果可重現）"))
        self.records_box.setObjectName("batch.records")
        form.addRow("", self.records_box)

    def option_widgets(self):
        return [self.format_box, self.encoding_box, self.bom_box, self.newline_box, self.records_box]

    def output_ext(self, item):
        return ext_of(self.fmt(), self.owner.plugins)

    def work_for(self, item):
        """背景執行緒裡做的事：回傳 (session, export 的結果)。"""
        fmt, choice, records = self.fmt(), self.choice(), self.records_box.isChecked()
        owner = self.owner

        def work():
            s = karastella.Session.open(
                str(item.path),
                config_dir=owner.config_dir,
                encoding=item.forced_encoding,
                plugins=owner.plugins,
                records=records,
            )
            return s, s.export(fmt, plugins=owner.plugins, config_dir=owner.config_dir, **choice)

        return work

    def nothing_text(self):
        return translate("Batch", "無需寫入")

    def result_notes(self, session, out, path):
        notes = []
        recog = summary_text(session.recognition_summary())
        if recog:
            notes.append(recog)
        notes.append(self._record_note(session, out, path))
        return notes

    # ------------------------------------------------------------------ 來源

    def pick_files(self):
        return filedlg.file_open(
            self,
            title=translate("Batch", "加入檔案"),
            client_guid=PICK_GUID,
            filters=[(translate("Batch", "歌詞檔"), lyric_patterns(self.owner.plugins)), (translate("Batch", "全部檔案"), ["*.*"])],
            multi=True,
        )

    def pick_folder(self):
        return filedlg.folder_pick(self, title=translate("Batch", "加入資料夾"), client_guid=FOLDER_GUID)

    def add_files(self):
        chosen = self.pick_files()
        if chosen:
            self.add_paths(chosen)

    def add_folder(self):
        folder = self.pick_folder()
        if not folder:
            return
        self.status.setText("")
        self.listing = list_folder(folder, exts(self.owner.plugins), self.subfolders.isChecked(), self._listed)
        if self.listing is not None:
            self.status.setText(translate("Batch", "正在列出資料夾…"))
            # 進度列畫成進行中（還不知道有幾個）
            self._shown_progress = (self.progress.maximum(), self.progress.value())
            self.progress.setRange(0, 0)
            self._update()

    def _listed(self, got):
        if not isValid(self):
            return
        if self.listing is not None:
            self.listing = None
            top, value = self._shown_progress
            self.progress.setRange(0, top)
            self.progress.setValue(value)
        if isinstance(got, Exception):
            self.status.setText(translate("Batch", "無法讀取這個資料夾：{0}").format(got.args[0] if got.args else ""))
        elif got is None:
            self.status.setText(translate("Batch", "已停止加入資料夾。"))
        else:
            paths, skipped = got
            self.status.setText(translate("Batch", "有 {0} 個子資料夾無法讀取，已略過。").format(skipped) if skipped else "")
            self.add_paths(paths)
        self._update()

    def add_paths(self, paths):
        known = {str(i.path).casefold() for i in self.items}
        fresh = []
        for p in paths:
            key = str(Path(p)).casefold()
            if key in known:
                continue
            known.add(key)
            item = Item(p)
            fresh.append(item)
            self.items.append(item)
        if len(fresh) <= DETECT_NOW:
            for item in fresh:
                self._detect(item)
        else:
            self._detect_in_background(fresh)
        self._fill()

    def _detect_in_background(self, items):
        """先全部列出來，偵測完一次填回；這段時間不能開始轉換。"""
        for item in items:
            item.state, item.detail = DETECTING, translate("Batch", "正在偵測…")
        plugins, config_dir = self.owner.plugins, self.owner.config_dir
        paths = [str(i.path) for i in items]
        self.detecting += 1

        def finished(results):
            if not isValid(self):
                return
            self.detecting -= 1
            for item, result in zip(items, results, strict=True):
                self._apply_detected(item, result)
            self._fill()

        jobs.run(lambda: [sniff(p, plugins, config_dir) for p in paths], finished, lambda e: finished([e] * len(items)))

    def _detect(self, item):
        self._apply_detected(item, sniff(str(item.path), self.owner.plugins, self.owner.config_dir))

    def _apply_detected(self, item, result):
        if isinstance(result, Exception):
            item.state, item.detail = FAILED, code_text(result.args[0], {"path": str(item.path)}) if result.args else ""
            return
        fmt, enc, level, _method = result
        item.format, item.encoding, item.level = fmt, enc, level
        if fmt is None:
            item.state, item.detail = UNKNOWN, translate("Batch", "無法辨識格式")
        elif item.low:
            item.state, item.detail = LOW, translate("Batch", "編碼信心低（{0}）：可以按右鍵指定編碼").format(enc)
        else:
            item.state, item.detail = READY, f"{fmt} · {enc}"

    # ------------------------------------------------------------------ 清單

    def _mark(self, item):
        return {
            READY: "✓",
            LOW: "⚠",
            UNKNOWN: "✗",
            DONE: translate("Batch", "成功"),
            LOSSY: translate("Batch", "成功（有損）"),
            FAILED: translate("Batch", "失敗"),
            SKIPPED: translate("Batch", "略過"),
            STOPPED: translate("Batch", "未處理"),
            DETECTING: "",
        }[item.state]

    def _fill(self):
        self.tree.clear()
        for item in self.items:
            row = QTreeWidgetItem([file_label(item.path), self._mark(item), item.detail])
            row.setToolTip(0, plain.tip(visible_bidi(item.path)))
            self.tree.addTopLevelItem(row)
        self._update()

    def _refresh_row(self, item):
        i = self.items.index(item)
        row = self.tree.topLevelItem(i)
        if row is not None:
            row.setText(1, self._mark(item))
            row.setText(2, item.detail)

    def selected(self):
        rows = sorted({self.tree.indexOfTopLevelItem(r) for r in self.tree.selectedItems()})
        return [self.items[r] for r in rows if 0 <= r < len(self.items)]

    def build_context_menu(self):
        """D2：移除 ― 重試（失敗的） ― 開啟來源所在資料夾／開啟輸出所在資料夾 ― 複製結果；外加指定編碼。"""
        menu = QMenu(self)
        sel = self.selected()

        def add(name, text, slot, enabled=True):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(enabled)
            a.triggered.connect(slot)
            menu.addAction(a)
            return a

        add("batch.menu.remove", translate("Batch", "移除(&R)"), self.remove_selected, bool(sel) and not self.running)
        menu.addSeparator()
        add("batch.menu.retry", translate("Batch", "重試(&T)"), self.retry_selected, not self.running and any(i.state == FAILED for i in sel))
        add("batch.menu.encoding", translate("Batch", "指定編碼…(&E)"), self.choose_encoding, len(sel) == 1 and sel[0].format is not None and not self.running)
        menu.addSeparator()
        add("batch.menu.openSource", translate("Batch", "開啟來源所在資料夾(&S)"), lambda: self._open_folder(sel[0].path.parent), len(sel) == 1)
        add(
            "batch.menu.openOutput",
            translate("Batch", "開啟輸出所在資料夾(&O)"),
            lambda: self._open_folder(sel[0].outputs[0].parent),
            len(sel) == 1 and bool(sel[0].outputs),
        )
        menu.addSeparator()
        add("batch.menu.copy", translate("Batch", "複製結果(&C)"), self.copy_results, bool(self.items))
        return menu

    def remove_selected(self):
        for item in self.selected():
            self.items.remove(item)
        self._fill()

    def retry_selected(self):
        retry = [i for i in self.selected() if i.state == FAILED]
        for i in retry:
            self._detect(i)
        self._fill()
        self.start(retry)

    @staticmethod
    def pick_encoding(parent, current):
        choices = list(ENCODINGS)
        index = choices.index(current) if current in choices else 0
        value, ok = QInputDialog.getItem(parent, translate("Batch", "指定編碼"), translate("Batch", "編碼："), choices, index, False)
        return value if ok else None

    def choose_encoding(self):
        sel = self.selected()
        if len(sel) != 1:
            return
        item = sel[0]
        enc = self.pick_encoding(self, item.forced_encoding or item.encoding)
        if not enc:
            return
        item.forced_encoding = enc
        item.state, item.detail = READY, translate("Batch", "指定的編碼：{0}").format(enc)
        self._refresh_row(item)
        self._update()

    def _open_folder(self, folder):
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(folder)))

    def results_text(self):
        return "\n".join(f"{i.path}\t{self._mark(i)}\t{i.detail}" for i in self.items)

    def copy_results(self):
        QGuiApplication.clipboard().setText(self.results_text())

    # ------------------------------------------------------------------ 輸出

    def fmt(self):
        return self.format_box.currentData()

    def choice(self):
        c = {}
        for key, box in (("encoding", self.encoding_box), ("bom", self.bom_box), ("newline", self.newline_box)):
            if box.currentData() is not None:
                c[key] = box.currentData()
        return c

    def out_dir(self):
        wd = self.owner.workdir()
        name = self.folder_edit.text().strip()
        if wd is None:
            return None
        target = (Path(wd) / name).resolve() if name else Path(wd).resolve()
        try:
            target.relative_to(Path(wd).resolve())
        except ValueError:
            return None
        return target

    def plan(self, items):
        """每一項的輸出路徑：批次內同名一律加編號（標出）；`(路徑, 加了編號？)`。和磁碟上已有的檔另外處理。"""
        out = self.out_dir()
        used = {}
        names = {}
        for item in items:
            ext = self.output_ext(item)
            base = f"{item.path.stem}.{ext}"
            n = 1
            name = base
            while name.casefold() in used:
                n += 1
                name = f"{item.path.stem} ({n}).{ext}"
            used[name.casefold()] = item
            names[id(item)] = (out / name, n > 1)
        return names

    def _number_free(self, path, out):
        """加編號到主檔與另存的翻譯檔都沒有同名的為止。"""
        n = 2
        p = path
        while any(x.exists() for x in output_paths(p, out)):
            p = path.with_name(f"{path.stem} ({n}){path.suffix}")
            n += 1
        return p

    def runnable(self, items=None):
        return [
            i for i in (items if items is not None else self.items) if i.state in (READY, LOW, FAILED, STOPPED, DONE, LOSSY, SKIPPED) and i.format is not None
        ]

    # ------------------------------------------------------------------ 執行

    def start_or_stop(self):
        if self.stop_listing():
            return
        if self.running:
            self.request_stop()
        else:
            self.start()

    def start(self, items=None):
        if self.running:
            return
        todo = self.runnable(items)
        if not todo:
            self.status.setText(translate("Batch", "沒有可轉換的檔案。"))
            return
        out = self.out_dir()
        if out is None:
            self.status.setText(translate("Batch", "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」），輸出位置必須位於工作目錄內。"))
            return
        self.names = self.plan(todo)
        collision = self.collision_box.currentData()
        if collision == REPLACE:
            existing = [p for p, _r in self.names.values() if p.exists()]
            if existing and not self.confirm(
                self, translate("Batch", "取代檔案"), translate("Batch", "輸出位置已有 {0} 個同名的檔案。要取代嗎？").format(len(existing))
            ):
                return
        self.running = True
        self.stopping = False
        self.written = set()
        self.queue = list(todo)
        self.total = len(todo)
        self.done_count = 0
        self.progress.setRange(0, self.total)
        self.progress.setValue(0)
        self._update()
        self._next()

    def request_stop(self):
        if self.running and self.confirm(self, translate("Batch", "停止批次轉換"), translate("Batch", "要停止嗎？正在轉換的檔案將會捨棄，已完成的檔案會保留。")):
            self.stop()

    def stop(self):
        self.stopping = True
        if self.current is None:
            self._finish()

    def _tapping_busy(self):
        tapping = getattr(self.win, "tapping", None)
        return tapping is not None and tapping.busy

    def _next(self):
        if self.stopping or not self.queue:
            self._finish()
            return
        if self._tapping_busy():
            text = translate("Batch", "批次轉換暫停：打點中，離開打點中才繼續。")
            self.status.setText(text)
            self.win.statusBar().showMessage(text, 3000)
            QTimer.singleShot(500, self, self._next)
            return
        item = self.queue.pop(0)
        self.current = item
        text = translate("Batch", "{0}／{1}　目前：{2}").format(self.done_count + 1, self.total, item.path.name)
        self.status.setText(text)
        self.win.statusBar().showMessage(translate("Batch", "批次轉換 ") + text, 3000)
        generation = self._generation
        work = self.work_for(item)

        jobs.run(work, lambda r: self._converted(item, r, generation), lambda e: self._failed(item, e, generation))

    def _converted(self, item, result, generation):
        if generation != self._generation:
            return
        session, out = result
        self.current = None
        if out is None and not self.stopping:
            # 沒有要寫的（批次整理：沒有要整理的地方）
            item.state, item.detail = SKIPPED, self.nothing_text()
            return self._advance(item)
        if self.stopping:
            # 正在轉的那一個丟棄、不留半個檔
            item.state, item.detail = STOPPED, translate("Batch", "停止時正在轉換：未寫出")
            self._refresh_row(item)
            self._finish()
            return
        path, renamed = self.names[id(item)]
        collision = self.collision_box.currentData()
        # 另存的翻譯檔也算；這次批次才寫出來的不取代，加編號
        paths = output_paths(path, out)
        if collision == REPLACE and any(p in self.written for p in paths):
            collision = NUMBER
        sources = {i.path.resolve() for i in self.items}
        if path.resolve() == item.path.resolve() or (collision == REPLACE and any(p.resolve() in sources for p in paths)):
            item.state, item.detail = FAILED, translate("Batch", "來源與輸出是同一個檔案：不寫入")
            return self._advance(item)
        if any(p.exists() for p in paths):
            if collision == SKIP:
                item.state, item.detail = SKIPPED, translate("Batch", "已有同名的檔案：略過")
                return self._advance(item)
            if collision == NUMBER:
                path, renamed = self._number_free(path, out), True
        files = [(str(path), out["files"][0]["bytes"])]
        for f in out["files"][1:]:
            files.append((str(side_name(path, f)), f["bytes"]))
        try:
            karastella.write_files(str(self.owner.workdir()), files, self.owner.config_dir, make_parents=True)
        except karastella.SaveFailed as e:
            code = e.args[0] if e.args else "io.write_failed"
            item.state, item.detail = FAILED, code_text(code, {"path": str(path)})
            return self._advance(item)
        item.outputs = [Path(p) for p, _b in files]
        self.written.update(item.outputs)
        item.renamed = renamed
        notes = []
        if renamed:
            notes.append(translate("Batch", "同名，加了編號：{0}").format(path.name))
        losses = len(out["losses"])
        if losses:
            from karastella_studio.export import lost_names

            notes.append(translate("Batch", "會失去：{0}。").format(lost_names(out["losses"])))
        notes.extend(self.result_notes(session, out, path))
        item.state = LOSSY if losses else DONE
        item.detail = " ".join(n for n in notes if n) or translate("Batch", "→ {0}").format(path.name)
        self._advance(item)

    def _record_note(self, session, out, path):
        """有記住設定的檔標出照了或沒照；照了的話紀錄轉到新檔（dialogs §9.3）。"""
        settings = self.owner.settings
        key = session.source_key
        if settings is None or key is None:
            return ""
        sha, fmt, enc = key
        record = settings.record("lyrics", {"sha256": sha, "format": fmt, "encoding": enc})
        if record is None:
            return ""
        if not self.records_box.isChecked():
            return translate("Batch", "有這首記住的設定（未套用）。")
        if not out["shortcut"]:
            data = out["files"][0]["bytes"]
            found = karastella.detect_bytes(data, path.suffix.lstrip("."), self.owner.plugins)
            if found is not None:
                settings.remember("lyrics", {"sha256": hashlib.sha256(data).hexdigest(), "format": found[0], "encoding": found[1]}, record)
        return translate("Batch", "已套用這首記住的設定。")

    def _failed(self, item, e, generation):
        if generation != self._generation:
            return
        self.current = None
        if isinstance(e, karastella.ExportBlocked):
            code, args, _count, _msg = e.args if len(e.args) == 4 else ("write.failed", "{}", 0, str(e))
            try:
                parsed = json.loads(args)
            except ValueError:
                parsed = {}
            item.detail = code_text(code, parsed)
        elif isinstance(e, karastella.OpenFailed):
            from karastella_studio.document import failure_text

            item.detail = failure_text(e, item.path)
        else:
            item.detail = str(e)
        item.state = FAILED
        if self.stopping:
            self._refresh_row(item)
            self._finish()
            return
        self._advance(item)

    def _advance(self, item):
        self.done_count += 1
        self.progress.setValue(self.done_count)
        self._refresh_row(item)
        self._next()

    def _finish(self):
        for item in self.queue:
            item.state, item.detail = STOPPED, ""
            self._refresh_row(item)
        self.queue = []
        left = sum(1 for i in self.items if i.state == STOPPED)
        self.running = False
        self.current = None
        ok = sum(1 for i in self.items if i.state in (DONE, LOSSY))
        lossy = sum(1 for i in self.items if i.state == LOSSY)
        failed = sum(1 for i in self.items if i.state == FAILED)
        if self.stopping:
            text = translate("Batch", "已停止：已完成 {0} 個、未處理 {1} 個。").format(self.done_count, left)
        else:
            text = translate("Batch", "結果：成功 {0}（其中有損 {1}）、失敗 {2}。").format(ok, lossy, failed)
        self.stopping = False
        self.status.setText(text)
        self.win.statusBar().showMessage(translate("Batch", "批次轉換 ") + text, 8000)
        self._update()

    def _update(self):
        busy = self.running or self.listing is not None
        self.start_button.setText(translate("Batch", "停止(&T)") if busy else translate("Batch", "開始(&T)"))
        for w in [self.add_files_button, self.add_folder_button, self.subfolders, self.folder_edit, self.collision_box, *self.option_widgets()]:
            w.setEnabled(not busy)
        self.start_button.setEnabled(busy or (self.detecting == 0 and bool(self.runnable())))

    # ------------------------------------------------------------------ 關閉

    def closeEvent(self, e):
        if self.running:
            if not self.confirm(self, translate("Batch", "停止批次轉換"), translate("Batch", "批次轉換仍在執行中。要停止並關閉嗎？")):
                e.ignore()
                return
            self._generation += 1
            self.stopping = True
            self.current = None
            self._finish()
        self.stop_listing()
        super().closeEvent(e)

    def stop_listing(self):
        """停止背景列資料夾（沒有在列時不做事）；回傳有沒有停。"""
        if self.listing is None:
            return False
        self.listing.set()
        return True

    def reject(self):
        # Esc：正在列資料夾＝停止列；執行中＝停止（先確認）
        if self.stop_listing():
            return
        if self.running:
            self.request_stop()
            return
        super().reject()


class Batch(QObject):
    COMMAND = "tools.batch"
    DIALOG = BatchDialog

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.settings = settings
        self.dialog = None
        registry.action(self.COMMAND).triggered.connect(self.open)

    @property
    def plugins(self):
        return self.win.document.plugins

    @property
    def config_dir(self):
        return self.win.document.config_dir

    def workdir(self):
        wd = getattr(self.win, "workdir", None)
        return wd.path if wd is not None and wd.usable else None

    def default_format(self):
        """新文件的預設格式（全域疊上目前專案的覆寫；設定沒寫時 A2）。"""
        from karastella_studio.projsettings import effective

        return effective(self.settings, self.win.document.session).get("output.format", "a2")

    def open(self):
        if self.dialog is None:
            self.dialog = self.DIALOG(self)
        self.dialog.show()
        self.dialog.raise_()
        self.dialog.activateWindow()
        return self.dialog

    def confirm_quit(self):
        """結束程式前：批次轉換還在執行就先確認（dialogs §9.1）；可以結束回 True。"""
        d = self.dialog
        if d is None or not d.running:
            return True
        if not d.confirm(self.win, translate("Batch", "停止批次轉換"), translate("Batch", "批次轉換仍在執行中。要停止並結束嗎？")):
            return False
        d._generation += 1
        d.stopping = True
        d.current = None
        d._finish()
        return True
