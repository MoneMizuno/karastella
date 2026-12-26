"""驗證面板（studio-ui §1.3、§1.6、S14）。

- 清單由核心給（`Session.validate`）：讀檔的診斷（描述原檔）＋結構與時間規則（照目前的文件）。
  每次整份重跑：改了文件之後過一下才重跑（連續的改動合併成一次），打點中延後到離開打點中。
- 位置照 diagnostics §3.4 的寫法；雙擊、Enter 或「跳至目前問題」選到那一站（打點模式中移動打點游標）。
- 狀態列的診斷計數（錯誤、警告）按了打開面板。沒有問題時寫「沒有問題」，不是空清單。
- 辨識的建議：略過是一個復原步驟、存進專案（核心 `Session.skip_suggestion`）；那一行改了文字或開始時間就不再列（studio-ui §1.9）。
"""

import json

from karastella_qt import plain
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.texts import code_text
from PySide6.QtCore import QObject, Qt, QTimer
from PySide6.QtGui import QGuiApplication, QKeySequence, QShortcut
from PySide6.QtWidgets import QAbstractItemView, QApplication, QDockWidget, QMenu, QStyle, QToolButton, QTreeWidget, QTreeWidgetItem

from karastella_studio import source_mode
from karastella_studio.lyrics_table import track_name
from karastella_studio.metainfo import legacy_markers

# 改了文件之後過這麼久才重跑（連續的改動合併成一次）
DEBOUNCE_MS = 150
SEVERITIES = ("error", "warning", "info", "reminder")
FILTERS = {s: f"tools.validate.filter.{s}" for s in SEVERITIES}


# 提醒類的代碼 → `[reminders]` 的鍵（space-pullback §4）
REMINDER_KEYS = {"stall.untagged": "reminders.stall_autofill"}


def severity_text(severity):
    return {
        "error": translate("Validation", "錯誤"),
        "warning": translate("Validation", "警告"),
        "info": translate("Validation", "資訊"),
        "reminder": translate("Validation", "提醒"),
    }[severity]


def place_text(place):
    """位置欄（diagnostics §3.4）：IR 位置優先；行不在了時改寫原檔位置（不能跳至）。"""
    if place is None:
        return ""
    if place["number"] is not None:
        label = place["label"]
        text = translate("Validation", "第 {0} 行").format(place["number"]) if label is None else translate("Validation", "〈{0}〉 #{1}").format(track_name(label), place["number"])
        if place["word"] is not None:
            text += translate("Validation", "第 {0} 個").format(place["word"] + 1)
            if place["reading"] is not None:
                r = place["reading"]
                text += translate("Validation", "的讀音") if r == 0 else translate("Validation", "的第 {0} 份讀音").format(r + 1)
                if place["segment"] is not None:
                    text += translate("Validation", "第 {0} 段").format(place["segment"] + 1)
        return text
    if place["tag"] is not None:
        return translate("Validation", "檔頭標籤第 {0} 個").format(place["tag"] + 1)
    src = source_text(place)
    if src:
        return src
    if place["track"]:
        label = place["label"]
        return translate("Validation", "〈{0}〉").format(track_name(label) if label is not None else translate("LyricsTable", "主歌詞"))
    return ""


def source_text(place):
    if place is None or place["src_line"] is None:
        return ""
    if place["src_col"] is not None:
        return translate("Validation", "原檔第 {0} 行第 {1} 字").format(place["src_line"], place["src_col"])
    return translate("Validation", "原檔第 {0} 行").format(place["src_line"])


class Entry:
    def __init__(self, source, severity, code, args, message, place):
        self.source = source
        self.severity = severity
        self.code = code
        try:
            self.args = json.loads(args)
        except ValueError:
            self.args = {}
        self.message = message
        self.place = place

    @property
    def row(self):
        return None if self.place is None else self.place["row"]

    def key(self):
        p = self.place or {}
        row = p.get("row")
        return (row is None, row or 0, -1 if p.get("word") is None else p["word"], p.get("src_line") or 0, SEVERITIES.index(self.severity))


class Validation(QObject):
    def __init__(self, win, document, registry, editing, transport, tapping, settings=None):
        super().__init__(win)
        # 同一個代碼最多幾條（和讀檔同一個設定；diagnostics §8）
        value = settings.load().get("limits.diagnostics_per_code") if settings is not None else None
        self.per_code = value if isinstance(value, int) and not isinstance(value, bool) and value > 0 else 200
        self.settings = settings
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        self.tapping = tapping
        self.entries = []
        self._revision = None
        self._pending = False

        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("validation.list")
        self.tree.setRootIsDecorated(False)
        self.tree.setUniformRowHeights(True)
        self.tree.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.tree.setHeaderLabels([translate("Validation", "嚴重度"), translate("Validation", "位置"), translate("Validation", "訊息")])
        self.tree.itemActivated.connect(lambda *_: self.goto())
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos)))
        copy = QShortcut(QKeySequence(QKeySequence.StandardKey.Copy), self.tree, context=Qt.ShortcutContext.WidgetShortcut)
        copy.activated.connect(self.copy)
        self.dock = QDockWidget(translate("Validation", "驗證"), win)
        self.dock.setObjectName("dock.validation")
        self.dock.setWidget(self.tree)
        win.addDockWidget(Qt.DockWidgetArea.RightDockWidgetArea, self.dock)

        self.counts = QToolButton()
        self.counts.setObjectName("status.diagnostics")
        self.counts.setAutoRaise(True)
        self.counts.setToolTip(translate("Validation", "開啟驗證面板"))
        self.counts.clicked.connect(self.show_panel)
        win.statusBar().addPermanentWidget(self.counts)

        reg = registry
        panel = reg.action("view.panel.validation")
        panel.setChecked(True)
        panel.toggled.connect(self.dock.setVisible)
        self.dock.toggleViewAction().toggled.connect(panel.setChecked)
        reg.action("tools.validate.now").triggered.connect(self.refresh)
        reg.action("tools.validate.goto").triggered.connect(self.goto)
        reg.action("tools.validate.next").triggered.connect(lambda: self.step(1))
        reg.action("tools.validate.prev").triggered.connect(lambda: self.step(-1))
        reg.action("tools.validate.dontShow").triggered.connect(self.dont_show)
        reg.action("tools.validate.skip").triggered.connect(self.skip)
        self.tree.currentItemChanged.connect(lambda *_: self._update_item_actions())
        for cid in FILTERS.values():
            a = reg.action(cid)
            a.setChecked(True)
            a.toggled.connect(lambda _=False: self._fill())

        self._timer = QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.setInterval(DEBOUNCE_MS)
        self._timer.timeout.connect(self.refresh)
        editing.applied.connect(self._changed)
        document.sessionChanged.connect(self._new_document)
        transport.audioChanged.connect(self.refresh)
        tapping.settled.connect(self._settled)
        self.refresh()

    # ------------------------------------------------------------------ 重跑

    def _new_document(self):
        self.refresh()

    def _changed(self, _cs=None):
        if self.doc.session.revision != self._revision:
            self._timer.start()

    def _settled(self):
        if self._pending:
            self._pending = False
            self.refresh()

    def refresh(self):
        if self.tapping.busy:
            # 打點中不做吃重的 Python 工作（tap-flow §1.2）
            self._pending = True
            return
        self._timer.stop()
        s = self.doc.session
        data = self.transport.data
        duration = data.duration_ms if data is not None else None
        self._revision = s.revision
        entries = (
            Entry(*t)
            for t in s.validate(duration_ms=duration, per_code=self.per_code, stall=self.stall_reminder(), markers=legacy_markers(self.settings))
        )
        self.entries = sorted(entries, key=Entry.key)
        self._fill()

    def stall_reminder(self):
        """漏編的停留字元提醒（`[reminders] stall_autofill` 是 ask 時）要用的設定；不提醒時 None。"""
        from karastella_studio.tidy import stall_options

        loaded = self.settings.load() if self.settings is not None else None
        if loaded is not None and loaded.get("reminders.stall_autofill") == "never":
            return None
        return stall_options(self.settings, self.doc.session)

    def _fill(self):
        current = self.current()
        self.tree.clear()
        style = QApplication.style()
        icons = {
            "error": style.standardIcon(QStyle.StandardPixmap.SP_MessageBoxCritical),
            "warning": style.standardIcon(QStyle.StandardPixmap.SP_MessageBoxWarning),
            "info": style.standardIcon(QStyle.StandardPixmap.SP_MessageBoxInformation),
            "reminder": style.standardIcon(QStyle.StandardPixmap.SP_MessageBoxQuestion),
        }
        shown = [e for e in self.entries if self.reg.action(FILTERS[e.severity]).isChecked()]
        for e in shown:
            item = QTreeWidgetItem([severity_text(e.severity), place_text(e.place), code_text(e.code, e.args)])
            item.setIcon(0, icons[e.severity])
            src = source_text(e.place)
            if src and e.place["number"] is not None:
                # IR 位置和原檔位置都有：原檔位置放在工具提示（diagnostics §3.4）
                item.setToolTip(1, plain.tip(src))
            item.setToolTip(2, plain.tip(item.text(2)))
            item.setData(0, Qt.ItemDataRole.UserRole, e)
            self.tree.addTopLevelItem(item)
            if e is current or (current is not None and (e.code, e.place) == (current.code, current.place)):
                self.tree.setCurrentItem(item)
        if not shown:
            text = translate("Validation", "沒有問題") if not self.entries else translate("Validation", "篩選後沒有項目")
            item = QTreeWidgetItem(["", "", text])
            item.setFlags(Qt.ItemFlag.NoItemFlags)
            self.tree.addTopLevelItem(item)
        for i in range(2):
            self.tree.resizeColumnToContents(i)
        errors = sum(e.severity == "error" for e in self.entries)
        warnings = sum(e.severity == "warning" for e in self.entries)
        self.counts.setText(translate("Validation", "錯 {0}／警 {1}").format(errors, warnings))
        has = bool(shown)
        for cid in ("tools.validate.goto", "tools.validate.next", "tools.validate.prev"):
            self.reg.action(cid).setEnabled(has)
        self._update_item_actions()
        self._mark_table()

    def _mark_table(self):
        """即時驗證的錯誤與警告標在歌詞表的行與單位上（studio-ui §1.2；照面板的篩選）。讀檔的診斷描述原檔、改了也不會消失，不標。"""
        out = {}
        for e in self.entries:
            if e.source != "check" or e.severity not in ("error", "warning") or not self.reg.action(FILTERS[e.severity]).isChecked():
                continue
            p = e.place or {}
            key = (p.get("track_id"), p.get("line_id"))
            if None in key:
                continue
            worst, tips, units = out.get(key, (None, [], {}))
            text = code_text(e.code, e.args)
            word = p.get("word")
            if word is not None:
                text = translate("LyricsTable", "{0}：{1}").format(translate("Validation", "第 {0} 個").format(word + 1), text)
                if units.get(word) != "error":
                    units[word] = e.severity
            tips.append(text)
            out[key] = ("error" if "error" in (worst, e.severity) else "warning", tips, units)
        self.doc.table.model_.set_problems(out)

    # ------------------------------------------------------------------ 動作

    def current(self):
        item = self.tree.currentItem()
        return None if item is None else item.data(0, Qt.ItemDataRole.UserRole)

    def show_panel(self):
        self.dock.show()
        self.dock.raise_()
        self.tree.setFocus(Qt.FocusReason.OtherFocusReason)

    def goto(self):
        """跳至目前問題：選到那一站（打點模式中移動打點游標）。"""
        e = self.current()
        if e is None:
            return
        s = self.doc.session
        if e.row is None or e.row >= s.row_count():
            p = e.place or {}
            if p.get("line_id") is not None and p.get("track_id") in s.hidden_tracks():
                # 在隱藏的軌上：先把那條軌勾回來再跳（studio-ui §1.9）
                word = p.get("word")
                self.editing.on_click(p["track_id"], p["line_id"], word if word is not None else "head")
                self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)
                return
            self.win.statusBar().showMessage(translate("Validation", "此位置目前不在歌詞表上，無法跳至。"), 4000)
            return
        _kind, track, line = s.rows(e.row, e.row + 1)[0][:3]
        word = e.place["word"]
        kana = e.place.get("kana")
        if kana is not None and not (self.editing.tapping is not None and self.editing.tapping.active):
            # 指到讀音的某一段：選到那一段；打點中照舊選單位
            self.editing.on_click(track, line, ("kana", kana))
        else:
            self.editing.on_click(track, line, word if word is not None else "head")
        self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)

    def goto_unit(self):
        """選到目前問題的那個單位（不選讀音段；快速修正「清除此字讀音的時間」用）。"""
        e = self.current()
        s = self.doc.session
        if e is None or e.row is None or e.row >= s.row_count() or e.place.get("word") is None:
            return
        _kind, track, line = s.rows(e.row, e.row + 1)[0][:3]
        self.editing.on_click(track, line, e.place["word"])

    def step(self, delta):
        """下一個、上一個問題（到頭時繞回另一頭）。"""
        items = [self.tree.topLevelItem(i) for i in range(self.tree.topLevelItemCount())]
        items = [it for it in items if it.data(0, Qt.ItemDataRole.UserRole) is not None]
        if not items:
            return
        cur = self.tree.currentItem()
        i = items.index(cur) if cur in items else (-1 if delta > 0 else 0)
        self.tree.setCurrentItem(items[(i + delta) % len(items)])
        self.goto()

    def copy(self):
        e = self.current()
        if e is not None:
            parts = [severity_text(e.severity), place_text(e.place), code_text(e.code, e.args)]
            QGuiApplication.clipboard().setText("\t".join(p for p in parts if p))

    # ------------------------------------------------------------------ 提醒與辨識的建議

    def _update_item_actions(self):
        e = self.current()
        self.reg.action("tools.validate.dontShow").setEnabled(e is not None and e.severity == "reminder" and e.code in REMINDER_KEYS)
        self.reg.action("tools.validate.skip").setEnabled(e is not None and e.source == "recognize")

    def dont_show(self):
        """此類提醒不再顯示：`[reminders]` 的那一項設成 never（studio-ui §3.2；「工具 ▸ 重設所有提醒」改回）。"""
        e = self.current()
        key = REMINDER_KEYS.get(e.code) if e is not None and e.severity == "reminder" else None
        if key is None:
            return
        if self.settings is None:
            self.win.statusBar().showMessage(translate("Validation", "找不到程式設定資料夾：無法記住。"), 4000)
            return
        saved = self.settings.save({key: "never"})
        if not saved.ok:
            self.win.statusBar().showMessage(translate("Validation", "設定未能儲存（{0}）。").format(saved.code), 5000)
            return
        self.win.statusBar().showMessage(translate("Validation", "這一類提醒不再顯示（「工具 ▸ 重設所有提醒」可以改回）。"), 6000)
        self.refresh()

    def skip(self):
        """略過這一項：只用在辨識的建議（studio-ui §1.9）；一個復原步驟，存進專案。"""
        e = self.current()
        line = (e.place or {}).get("line_id") if e is not None else None
        if e is None or e.source != "recognize" or line is None:
            return
        cs = self.doc.session.skip_suggestion(e.code, line)
        if cs is not None:
            self.editing._apply(cs)
        self.refresh()

    def build_context_menu(self):
        """S14：跳至目前問題 ― 快速修正 ▸（依診斷代碼，都先預覽；辨識的建議另有移到軌 ▸、依慣例辨識）― 複製 ― 篩選 ▸
        ― 此類提醒不再顯示（只在提醒類）／略過這一項（只在辨識的建議）。"""
        from karastella_studio.tidy import QUICK_FIX

        menu = QMenu(self.tree)
        menu.setObjectName("validation.menu")
        menu.addAction(self.reg.action("tools.validate.goto"))
        e = self.current()
        fix = QUICK_FIX.get(e.code) if e is not None else None
        if fix is not None and fix in self.reg.ids():
            quick = menu.addMenu(translate("Validation", "快速修正(&Q)"))
            quick.setObjectName("validation.quickFix")
            quick.addAction(self.reg.action(fix))
        if e is not None and e.code in ("reading.time_before_base", "reading.after_next_tag"):
            # 讀音的時間落在這個字的範圍外：先選到那個字，再給「清除此字讀音的時間」
            readings = getattr(self.win, "readings", None)
            if readings is not None and e.place.get("word") is not None:
                quick = menu.addMenu(translate("Validation", "快速修正(&Q)"))
                quick.setObjectName("validation.quickFix")
                act = quick.addAction(translate("Validation", "清除此字讀音的時間(&R)"))
                act.setObjectName("validation.clearUnitReadingTimes")

                def fix(_c=False):
                    self.goto_unit()
                    readings.clear_unit_times()

                act.triggered.connect(fix)
                # 不是登錄的指令，不會跟著一起停用：打點中、原始碼模式自己問
                act.setEnabled(not self.tapping.active and not source_mode.locked(self.win))
        if e is not None and e.source == "recognize":
            # 定位到這一行，再給移到軌 ▸（同時歌詞的建議）或依慣例辨識（認不出的行）
            self.goto()
            quick = menu.addMenu(translate("Validation", "快速修正(&Q)"))
            quick.setObjectName("validation.quickFix")
            if e.code == "recognize.suggest_simultaneous":
                move = getattr(self.win, "menus", {}).get("menu.lyric.moveToTrack")
                if move is not None:
                    quick.addMenu(move)
            else:
                # 開預覽並定位到這一行（在那裡選分類）
                recognize = self.reg.action("tools.conventions.recognize")
                act = quick.addAction(recognize.text())
                act.setObjectName("validation.recognizeHere")
                act.setEnabled(recognize.isEnabled())
                line = (e.place or {}).get("line_id")
                act.triggered.connect(lambda _c=False: self.win.recognition.recognize_by_convention(line=line))
        menu.addSeparator()
        copy = menu.addAction(translate("Validation", "複製(&C)"))
        copy.setEnabled(self.current() is not None)
        copy.triggered.connect(self.copy)
        menu.addSeparator()
        sub = menu.addMenu(translate("Menu", "篩選(&F)", "menu.tools.validate.filter"))
        for cid in FILTERS.values():
            sub.addAction(self.reg.action(cid))
        self._update_item_actions()
        if e is not None and e.severity == "reminder":
            menu.addSeparator()
            menu.addAction(self.reg.action("tools.validate.dontShow"))
        if e is not None and e.source == "recognize":
            menu.addSeparator()
            menu.addAction(self.reg.action("tools.validate.skip"))
        return menu
