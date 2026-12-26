"""自動存檔與崩潰後復原（design/dialogs §3.2）。

- 每隔 `general.autosave_minutes` 分鐘（預設 2；1～60 以外照預設）把有未存變更的文件寫到工作目錄的
  `autosave/<工作階段 id>.kstproj`：同一個工作階段改名取代同一份，不覆寫專案檔。
- 主執行緒只取快照（核心的 `autosave_snapshot`），寫成位元組與寫檔在背景執行緒（核心放開 GIL）。
- 打點中（播放中與停止後的寬限時間）延後，離開打點中才寫（tap-flow §1.2）；模態對話框開著時過一下再試
  （巢狀事件迴圈裡不呼叫核心，dialogs §1.1）。
- 正常存檔成功、正常關閉文件或結束時，刪掉這個工作階段的那一份；換過工作目錄後，舊位置的唯讀不刪。
- 啟動時列出還在的自動存檔（工作目錄 `autosave/` 裡的，加上之前選了「稍後再決定」的）：復原、捨棄…、
  稍後再決定。清單沒處理就關掉＝稍後再決定。
"""

import threading
import time
import uuid
from pathlib import Path

import karastella
from karastella_qt import jobs, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.texts import code_text
from PySide6.QtCore import QDateTime, QLocale, QObject, Qt, QThreadPool, QTimer
from PySide6.QtWidgets import (
    QAbstractItemView,
    QApplication,
    QDialogButtonBox,
    QLabel,
    QMessageBox,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

from karastella_studio.projext import PROJECT_EXTENSIONS, is_project_path

DEFAULT_MINUTES = 2
MINUTES_RANGE = (1, 60)
# 模態對話框開著、還在開檔時，過這麼久再試
RETRY_MS = 5000
# 登出、關機時寫自動存檔最多用這麼久（秒）：系統大約五秒後就強制結束
KEEP_S = 4.0
DIR = "autosave"


def interval_minutes(settings):
    value = settings.load().get("general.autosave_minutes") if settings is not None else None
    lo, hi = MINUTES_RANGE
    if isinstance(value, int) and not isinstance(value, bool) and lo <= value <= hi:
        return value
    return DEFAULT_MINUTES


def new_session_id():
    return uuid.uuid4().hex


def origin_of(session):
    """（種類, 路徑）：從沒存過的是 ("none", None)。"""
    path = session.path
    if path is None:
        return "none", None
    return ("project" if is_project_path(path) else "lyrics"), str(path)


def _same(a, b):
    try:
        return Path(a).resolve() == Path(b).resolve()
    except OSError:
        return False


class Autosaver(QObject):
    def __init__(self, win, document, tapping, settings=None, logger=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.tapping = tapping
        self.settings = settings
        self.logger = logger
        self.session_id = new_session_id()
        # 這個工作階段寫過的那一份：(路徑, 寫的時候的工作目錄)
        self.file = None
        self._written = None
        self._writing = False
        self._deferred = False
        # 背景正在寫的那一份：（世代, 工作階段 id, 工作目錄）
        self._flying = None
        # 系統要登出、關機：結束時不刪自動存檔（`keep_for_next_time`）
        self.keep = False
        # 存檔、換文件時加一：寫到一半的那一份回來時已經過時，就刪掉
        self._generation = 0
        self.timer = QTimer(self)
        self.timer.setInterval(interval_minutes(settings) * 60_000)
        self.timer.timeout.connect(self.tick)
        self.timer.start()
        self._retry = QTimer(self)
        self._retry.setSingleShot(True)
        self._retry.timeout.connect(self.tick)
        document.sessionChanged.connect(self._session_changed)
        document.saved.connect(self._saved)
        tapping.settled.connect(self._settled)

    def apply_interval(self):
        """選項改了間隔：馬上照新的算（從現在起重新計時）。"""
        self.timer.setInterval(interval_minutes(self.settings) * 60_000)

    def _workdir(self):
        wd = getattr(self.win, "workdir", None)
        return wd.path if wd is not None and wd.usable else None

    def _key(self, s):
        return (id(s), s.revision)

    def tick(self):
        s = self.doc.session
        if not s.dirty and self.file is not None and not self._writing:
            # 復原回到「和存檔一樣」：先前寫的那一份已經不需要
            self.discard_own()
            return
        if not s.dirty or s.read_only is not None or self._key(s) == self._written:
            return
        if self.tapping.busy:
            self._deferred = True
            return
        if self._writing:
            return
        if QApplication.activeModalWidget() is not None or self.doc.busy:
            self._retry.start(RETRY_MS)
            return
        workdir = self._workdir()
        if workdir is None:
            # 工作目錄不能用：要寫檔的功能都停用，狀態列已經寫明（dialogs §1）
            return
        kind, path = origin_of(s)
        snap = s.autosave_snapshot(self.session_id, kind, path)
        key, generation = self._key(s), self._generation
        config_dir = self.doc.config_dir
        self._writing = True
        self._flying = (generation, self.session_id, workdir)

        def done(written):
            self._writing = False
            if generation != self._generation:
                # 寫的時候文件已經存好或換掉了：這一份不需要
                self._remove(Path(written), workdir)
                return
            self._written = key
            self.file = (Path(written), workdir)

        def failed(err):
            self._writing = False
            code = err.args[0] if isinstance(err, karastella.SaveFailed) and err.args else "io.write_failed"
            where = str(err.args[1]) if isinstance(err, karastella.SaveFailed) and len(err.args) > 1 else ""
            if self.logger is not None:
                self.logger.event("warning", code, str(err.args[2] if isinstance(err, karastella.SaveFailed) and len(err.args) > 2 else err), path=where)
            self.win.statusBar().showMessage(translate("Autosave", "自動存檔失敗：{0}").format(code_text(code, {"path": where})), 8000)

        jobs.run(lambda: snap.write(str(workdir), config_dir=config_dir), done, failed)

    def _settled(self):
        if self._deferred:
            self._deferred = False
            self.tick()

    def _remove(self, path, workdir):
        """刪掉一份自動存檔；換過工作目錄時舊位置的不刪（在沙箱外）。"""
        current = self._workdir()
        if current is None or not _same(current, workdir) or not path.exists():
            return
        try:
            karastella.autosave_remove(str(current), path.name, config_dir=self.doc.config_dir)
        except karastella.SaveFailed as e:
            if self.logger is not None:
                self.logger.event("warning", e.args[0] if e.args else "io.write_failed", str(e), path=str(path))

    def discard_own(self):
        """刪掉這個工作階段的那一份（正常存檔、正常關閉文件時）。之後的用新的代號：背景還在寫的那一份寫完才會刪，
        同名的話會刪到之後新寫的。"""
        self._generation += 1
        self.session_id = new_session_id()
        self._written = None
        if self.file is not None:
            self._remove(*self.file)
            self.file = None

    def _saved(self):
        self.discard_own()

    def _session_changed(self):
        self.discard_own()
        adopted = self.doc.take_adopted()
        self._deferred = False
        if adopted is not None:
            # 復原的：沿用那一份的工作階段 id，之後的自動存檔取代它，存檔後清掉
            self.session_id, path, workdir = adopted
            self.file = (Path(path), workdir)
        else:
            self.session_id = new_session_id()

    def keep_for_next_time(self):
        """系統要登出、關機（更新後自動重新開機、安裝程式關閉程式也是）：不等詢問，接著就結束行程。還沒存的變更馬上寫進
        自動存檔，結束時留著，下次啟動時列出來。打點中、對話框開著也寫；這時不能跑事件迴圈，太久就放手（不擋關機）。"""
        s = self.doc.session
        # 寫不進去（沒有工作目錄、磁碟滿）時，先前寫的那一份照樣留著
        self.keep = s.dirty
        workdir = self._workdir()
        if not s.dirty or s.read_only is not None or workdir is None or self._key(s) == self._written:
            return
        end = time.monotonic() + KEEP_S
        if self._writing and not QThreadPool.globalInstance().waitForDone(int(KEEP_S * 500)):
            # 背景還在寫比較舊的一份：這一份用新的代號，才不會被它晚一步蓋掉；它寫完就刪掉
            self._generation += 1
            self.session_id = new_session_id()
        elif self._writing and self._flying[0] != self._generation:
            # 寫的時候文件存好了：那一份不需要，等不到它自己的回報來刪
            self._remove(Path(self._flying[2]) / DIR / f"{self._flying[1]}.kstproj", self._flying[2])
        kind, path = origin_of(s)
        snap, key, config_dir, got = s.autosave_snapshot(self.session_id, kind, path), self._key(s), self.doc.config_dir, []

        def write():
            try:
                got.append(snap.write(str(workdir), config_dir=config_dir))
            except Exception as e:  # noqa: BLE001 — 所有失敗都記下，不影響結束
                got.append(e)

        t = threading.Thread(target=write, daemon=True)
        t.start()
        t.join(max(0.0, end - time.monotonic()))
        if got and not isinstance(got[0], Exception):
            self._written, self.file = key, (Path(got[0]), workdir)
        elif self.logger is not None:
            e = got[0] if got else None
            code = e.args[0] if isinstance(e, karastella.SaveFailed) and e.args else "io.write_failed"
            self.logger.event("warning", code, str(e) if e is not None else "autosave before logging off took too long")

    def shutdown(self):
        """結束時：等寫到一半的寫完，再刪掉這個工作階段的那一份（登出、關機時留著）。"""
        self.timer.stop()
        self._retry.stop()
        if self.keep:
            return
        QThreadPool.globalInstance().waitForDone(5000)
        QApplication.processEvents()
        self.discard_own()


# ---------------------------------------------------------------------- 崩潰後復原


class Entry:
    """復原清單的一項。"""

    def __init__(self, path, session_id, origin, origin_path, saved_at, in_workdir, pending):
        self.path = Path(path)
        self.session_id = session_id
        self.origin = origin
        self.origin_path = None if origin_path is None else Path(origin_path)
        self.saved_at = saved_at
        self.in_workdir = in_workdir
        self.pending = pending

    @property
    def name(self):
        return self.origin_path.name if self.origin_path is not None else translate("Autosave", "未命名")


def collect(settings, workdir):
    """工作目錄 `autosave/` 裡的，加上待決清單裡（可能在舊的工作目錄）還在的；不見了、看不懂的從待決清單拿掉。"""

    def entry(path, info, **where):
        session_id, origin, origin_path, saved_at = info
        # 原來的檔記在使用者沒有用過的主機上（別人給的自動存檔）：當作沒有存過，不去看它在不在
        if origin_path is not None and settings is not None and not settings.may_look(origin_path, path):
            origin, origin_path = "none", None
        return Entry(path, session_id, origin, origin_path, saved_at, **where)

    out, seen = [], set()
    pending = settings.pending_autosaves()[0] if settings is not None else []
    pending_paths = {str(Path(p["path"])) for p in pending}
    if workdir is not None:
        folder = Path(workdir) / DIR
        # 改名前的版本留下的 .ktnproj 也列（docs/design/branding.md §3）
        files = sorted(f for e in PROJECT_EXTENSIONS for f in folder.glob(f"*.{e}")) if folder.is_dir() else []
        for f in files:
            info = karastella.autosave_peek(str(f))
            if info is None or not f.is_file():
                continue
            seen.add(str(f))
            out.append(entry(f, info, in_workdir=True, pending=str(f) in pending_paths))
    for p in pending:
        path = Path(p["path"])
        if str(path) in seen:
            continue
        info = karastella.autosave_peek(str(path)) if path.is_file() else None
        if info is None:
            settings.remove_pending_autosave(path)
            continue
        out.append(entry(path, info, in_workdir=False, pending=True))
    return out


def _local(dt):
    return QLocale().toString(dt.toLocalTime(), QLocale.FormatType.ShortFormat)


def saved_at_text(entry):
    dt = QDateTime.fromString(entry.saved_at, Qt.DateFormat.ISODate)
    return _local(dt) if dt.isValid() else entry.saved_at


def project_saved_text(entry):
    """專案檔最後儲存的時間；從沒存成專案（新的、歌詞檔）或專案檔不見了時照實寫。"""
    if entry.origin != "project" or entry.origin_path is None:
        return translate("Autosave", "從未儲存")
    try:
        mtime = entry.origin_path.stat().st_mtime
    except OSError:
        return translate("Autosave", "找不到專案檔")
    return _local(QDateTime.fromSecsSinceEpoch(int(mtime)))


def ask_discard(parent, entry):
    """捨棄前先確認（預設按鈕是取消）。"""
    if entry.in_workdir:
        text = translate("Autosave", "要刪除「{0}」的自動存檔嗎？刪除後將無法復原。").format(entry.name)
    else:
        text = translate("Autosave", "此自動存檔位於先前的工作目錄，{app} 無法將其刪除（只會寫入目前的工作目錄）。要從清單中移除嗎？如不再需要，請自行刪除：\n{0}").format(
            entry.path
        )
    box = QMessageBox(QMessageBox.Icon.Warning, translate("Autosave", "捨棄自動存檔"), text, QMessageBox.StandardButton.NoButton, parent)
    box.setTextFormat(Qt.TextFormat.PlainText)
    ok = box.addButton(
        translate("Autosave", "捨棄(&D)") if entry.in_workdir else translate("Autosave", "從清單移除(&R)"), QMessageBox.ButtonRole.DestructiveRole
    )
    cancel = box.addButton(translate("Autosave", "取消"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(cancel)
    box.exec()
    return box.clickedButton() is ok


class RecoveryDialog(Dialog):
    """復原清單（dialogs §3.2）：專案名稱、自動存檔時間、專案檔最後儲存時間。"""

    def __init__(self, parent, entries, crashed, on_discard):
        super().__init__(parent)
        self.setObjectName("recoveryDialog")
        self.setWindowTitle(translate("Autosave", "崩潰後復原"))
        self.entries = list(entries)
        self.chosen = None
        self._on_discard = on_discard
        col = QVBoxLayout(self)
        head = QLabel(
            translate("Autosave", "上次未正常結束。以下是當時自動儲存的文件，要復原嗎？")
            if crashed
            else translate("Autosave", "以下是先前選擇「稍後再決定」的自動存檔。")
        )
        head.setWordWrap(True)
        head.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(head)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("recoveryDialog.list")
        self.tree.setRootIsDecorated(False)
        self.tree.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.tree.setHeaderLabels([translate("Autosave", "專案"), translate("Autosave", "自動存檔時間"), translate("Autosave", "專案檔最後儲存")])
        # D13：復原 ― 捨棄… ― 開啟所在資料夾
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        col.addWidget(self.tree, 1)
        self.where = QLabel()
        self.where.setObjectName("recoveryDialog.where")
        self.where.setWordWrap(True)
        self.where.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.where)
        buttons = QDialogButtonBox()
        self.recover_button = QPushButton(translate("Autosave", "復原(&R)"))
        self.discard_button = QPushButton(translate("Autosave", "捨棄…(&D)"))
        self.later_button = QPushButton(translate("Autosave", "稍後再決定(&L)"))
        buttons.addButton(self.recover_button, QDialogButtonBox.ButtonRole.AcceptRole)
        buttons.addButton(self.discard_button, QDialogButtonBox.ButtonRole.ActionRole)
        buttons.addButton(self.later_button, QDialogButtonBox.ButtonRole.RejectRole)
        self.recover_button.setDefault(True)
        self.recover_button.clicked.connect(self._recover)
        self.discard_button.clicked.connect(self._discard)
        self.later_button.clicked.connect(self.reject)
        col.addWidget(buttons)
        self.tree.currentItemChanged.connect(lambda *_: self._show_where())
        self.tree.itemDoubleClicked.connect(lambda *_: self._recover())
        self._fill()
        self.resize(560, 300)

    def _fill(self):
        self.tree.clear()
        for e in self.entries:
            item = QTreeWidgetItem([e.name, saved_at_text(e), project_saved_text(e)])
            item.setToolTip(0, plain.tip(e.origin_path))
            self.tree.addTopLevelItem(item)
        for i in range(3):
            self.tree.resizeColumnToContents(i)
        if self.entries:
            self.tree.setCurrentItem(self.tree.topLevelItem(0))
        self._show_where()

    def current(self):
        i = self.tree.indexOfTopLevelItem(self.tree.currentItem()) if self.tree.currentItem() is not None else -1
        return self.entries[i] if 0 <= i < len(self.entries) else None

    def _show_where(self):
        e = self.current()
        has = e is not None
        self.recover_button.setEnabled(has)
        self.discard_button.setEnabled(has)
        if e is None:
            self.where.setText("")
        elif not e.in_workdir:
            self.where.setText(translate("Autosave", "此份位於先前的工作目錄：可以復原，但 {app} 無法將其刪除（{0}）。").format(e.path))
        elif e.origin == "lyrics":
            self.where.setText(translate("Autosave", "原始歌詞檔：{0}（復原後將以未儲存的專案開啟）").format(e.origin_path))
        else:
            self.where.setText("")

    def build_context_menu(self):
        from PySide6.QtCore import QUrl
        from PySide6.QtGui import QAction, QDesktopServices
        from PySide6.QtWidgets import QMenu

        menu = QMenu(self)
        e = self.current()
        for group in (
            (("recoveryDialog.menu.recover", translate("Autosave", "復原(&R)"), self._recover),),
            (("recoveryDialog.menu.discard", translate("Autosave", "捨棄…(&D)"), self._discard),),
            (
                (
                    "recoveryDialog.menu.open",
                    translate("Autosave", "開啟所在資料夾(&O)"),
                    lambda: QDesktopServices.openUrl(QUrl.fromLocalFile(str(e.path.parent))),
                ),
            ),
        ):
            if menu.actions():
                menu.addSeparator()
            for name, text, slot in group:
                a = QAction(text, menu)
                a.setObjectName(name)
                a.setEnabled(e is not None)
                a.triggered.connect(slot)
                menu.addAction(a)
        return menu

    def _recover(self):
        e = self.current()
        if e is not None:
            self.chosen = e
            self.accept()

    def _discard(self):
        e = self.current()
        if e is not None and self._on_discard(e):
            self.entries.remove(e)
            self._fill()
            if not self.entries:
                self.accept()

    @property
    def remaining(self):
        return [e for e in self.entries if e is not self.chosen]


def discard(win, settings, entry, ask=ask_discard):
    """捨棄一項（先確認）。工作目錄裡的刪檔；舊位置的只從待決清單拿掉。回 True 表示已從清單拿掉。"""
    if not ask(win, entry):
        return False
    if entry.in_workdir:
        workdir = win.workdir.path
        try:
            karastella.autosave_remove(str(workdir), entry.path.name, config_dir=win.document.config_dir)
        except karastella.SaveFailed as e:
            code = e.args[0] if e.args else "io.write_failed"
            plain.warning(win, translate("Autosave", "無法捨棄"), code_text(code, {"path": str(entry.path)}))
            return False
    if entry.pending and settings is not None:
        settings.remove_pending_autosave(entry.path)
    return True


def offer(win, settings, crashed, run=None, ask=ask_discard):
    """啟動時：有自動存檔就列出來（dialogs §3.2）。`run`：顯示對話框（測試換掉；預設 `exec`）。回對話框（沒有可列的時 None）。"""
    wd = getattr(win, "workdir", None)
    entries = collect(settings, wd.path if wd is not None and wd.usable else None)
    if not entries:
        return None
    dlg = RecoveryDialog(win, entries, crashed, lambda e: discard(win, settings, e, ask))
    (run or (lambda d: d.exec()))(dlg)
    if settings is not None:
        for e in dlg.remaining:
            if not e.pending:
                settings.add_pending_autosave(e.path, e.session_id)
    chosen = dlg.chosen
    if chosen is not None:
        if chosen.pending and settings is not None:
            settings.remove_pending_autosave(chosen.path)
        win.document.recover(chosen, adopt=chosen.in_workdir)
    return dlg
