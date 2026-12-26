"""文件：新增、開啟、關閉，標題列、開檔後的提示列、開檔失敗的說明（design/studio-ui §1.6、§1.7；dialogs §3）。

- 開檔在背景執行緒（核心放開 GIL）；開檔中再要求開檔時只提示、不排隊。
- 失敗就寫失敗（gui-style §5）：讀不到檔案與讀檔失敗分開寫，認不出格式時寫偵測的說明；記錄檔也記一筆。
- 工作目錄外的檔：唯讀開啟，標題列與狀態列標「唯讀」（存檔時導向工作目錄，存檔那一步做）。
- 有未存變更時，關閉、開啟別的檔、新增專案、結束之前先問（儲存／不儲存／取消；dialogs §3）。
- 從自動存檔復原（dialogs §3.2）：開自動存檔的版本、專案檔先不動，這份文件指向原來的檔、算未存變更。
"""

import json
from pathlib import Path

import karastella
from karastella_qt import brand, filedlg, ime, jobs, plain, waiting
from karastella_qt.i18n import translate
from karastella_qt.texts import code_text, encoding_name, file_label
from PySide6.QtCore import QObject, Qt, Signal
from PySide6.QtWidgets import QFrame, QHBoxLayout, QLabel, QMessageBox, QStackedWidget, QToolButton, QVBoxLayout, QWidget

from karastella_studio.lyrics_table import LyricsTable
from karastella_studio.projext import PROJECT_EXTENSIONS, PROJECT_PATTERNS, is_project_path

# 作業系統分開記「開啟」「另存專案」這兩個對話框的位置（karastella-shell 的 client_guid）
OPEN_GUID = 0x6B6F746F_6E6F_6861_0003_000000000001
SAVE_GUID = 0x6B6F746F_6E6F_6861_0004_000000000001
LYRIC_PATTERNS = ["*.lrc", "*.kra", "*.txt", "*.srt", "*.vtt", "*.ass", "*.ssa"]


def lyric_patterns(plugins):
    """歌詞檔的篩選：內建的，後面接外掛格式的副檔名。"""
    return LYRIC_PATTERNS + [f"*.{e}" for e in (plugins.read_extensions() if plugins is not None else [])]


def summary_text(s):
    """開檔後提示列的文字（studio-ui §1.7）；沒有要說的時候回空字串。"""
    done, attention = [], []
    if s["translation"]:
        done.append(translate("Document", "%n 行分到翻譯軌", None, s["translation"]))
    if s["romanization"]:
        done.append(translate("Document", "%n 行分到羅馬字軌", None, s["romanization"]))
    if s["reading"]:
        done.append(translate("Document", "%n 行變成讀音", None, s["reading"]))
    if s["other"]:
        done.append(translate("Document", "%n 項其他辨識（資訊行、結尾標記等）", None, s["other"]))
    if s["suggested"]:
        attention.append(translate("Document", "%n 行可能是同時歌詞", None, s["suggested"]))
    if s["unclassified"]:
        attention.append(translate("Document", "%n 行無法辨識", None, s["unclassified"]))
    if s["doubts"]:
        attention.append(translate("Document", "%n 處可能分軌錯誤", None, s["doubts"]))
    if s["incomplete"]:
        attention.append(translate("Document", "自動分軌未完成，本次整首未分軌"))
    # 開頭像「名字：」、前綴辨識沒有拿掉的行很多（3 行以上、至少三分之一）：建議打開前綴辨識
    like, total = s.get("prefix_like", 0), s.get("lyric_lines", 0)
    if like >= 3 and like * 3 >= total:
        attention.append(
            translate(
                "Document",
                "%n 行開頭類似「名字：」（如需視為演唱者，請在「選項 ▸ 慣例」中開啟「辨識演唱者前綴」，再重新開啟檔案）",
                None,
                like,
            )
        )
    sep = translate("Document", "、")
    parts = []
    if done:
        parts.append(translate("Document", "開檔時已辨識：{0}。").format(sep.join(done)))
    if attention:
        parts.append(translate("Document", "請留意：{0}。").format(sep.join(attention)))
    return " ".join(parts)


def record_text(report, roles=None):
    """照這首記住的設定做了什麼（studio-ui §1.7）：`report` 是 `record_report`、`roles` 是 `record_roles`
    （指定每組的角色：True 套上了、False 套不上、None 沒記）；沒有要說的回空字串。"""
    if report is None:
        return ""
    no_split, applied, unmatched = report
    parts = []
    if roles is True:
        parts.append(translate("Document", "依這首記住的設定：依指定的角色分軌。"))
    elif roles is False:
        parts.append(translate("Document", "這首歌記住的角色無法套用（分組與記住時不同），已改依辨識結果。"))
    if no_split:
        parts.append(translate("Document", "依這首記住的設定：不自動分軌。"))
    if applied or unmatched:
        if unmatched:
            parts.append(
                translate("Document", "已依這首記住的設定還原 {0} 項；{1} 項無法對應，已略過。").format(applied, unmatched)
            )
        else:
            parts.append(translate("Document", "已依這首記住的設定還原 {0} 項。").format(applied))
    return " ".join(parts)


def ask_unsaved(win, name):
    """「{name} 有未儲存的變更」：回 save、discard、cancel（測試換掉這個函式）。"""
    box = QMessageBox(QMessageBox.Icon.Warning, translate("Document", "未儲存的變更"), translate("Document", "{0} 有未儲存的變更").format(name), QMessageBox.StandardButton.NoButton, win)
    box.setTextFormat(Qt.TextFormat.PlainText)
    box.setInformativeText(translate("Document", "要先儲存嗎？"))
    save = box.addButton(translate("Document", "儲存(&S)"), QMessageBox.ButtonRole.AcceptRole)
    discard = box.addButton(translate("Document", "不儲存(&N)"), QMessageBox.ButtonRole.DestructiveRole)
    box.addButton(translate("Document", "取消"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(save)
    box.exec()
    clicked = box.clickedButton()
    return "save" if clicked is save else "discard" if clicked is discard else "cancel"


def ask_unapplied(win, panel):
    """面板裡打了字、還沒按「套用」就要離開這份文件：要捨棄並繼續才回 True（測試換掉這個函式）。"""
    return plain.confirm(
        win,
        translate("Document", "尚未套用的變更"),
        translate("Document", "「{0}」面板中有尚未套用的變更，繼續將會捨棄。\n若要保留，請取消，並先按「套用」。").format(panel),
        translate("Document", "捨棄並繼續(&D)"),
        translate("Document", "取消"),
        icon=QMessageBox.Icon.Warning,
    )


def ask_unsaved_workdir(win, name, reason=None):
    """變更工作目錄前的未存變更（dialogs §3）：回 save（先存到目前位置）、keep（直接變更，改動保留）、cancel。
    目前位置無法使用時（`reason` 是原因）只給後兩個，並寫明改動會保留。測試換掉這個函式。"""
    box = QMessageBox(QMessageBox.Icon.Warning, translate("Document", "未儲存的變更"), translate("Document", "{0} 有未儲存的變更").format(name), QMessageBox.StandardButton.NoButton, win)
    box.setTextFormat(Qt.TextFormat.PlainText)
    save = None
    if reason:
        box.setInformativeText(translate("Document", "目前的工作目錄無法使用（{0}），無法儲存。若直接變更，修改內容將會保留，日後儲存至新位置。").format(reason))
    else:
        box.setInformativeText(translate("Document", "要先儲存至目前的工作目錄嗎？若直接變更，修改內容將會保留，日後儲存至新位置。"))
        save = box.addButton(translate("Document", "先存到目前位置(&S)"), QMessageBox.ButtonRole.AcceptRole)
    keep = box.addButton(translate("Document", "直接變更(&K)"), QMessageBox.ButtonRole.DestructiveRole)
    box.addButton(translate("Document", "取消"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(save or keep)
    box.exec()
    clicked = box.clickedButton()
    return "save" if save is not None and clicked is save else "keep" if clicked is keep else "cancel"


def ask_open_failure(win, text, path, kind):
    """開檔失敗（dialogs §3「開檔失敗」）：讀不到檔案（kind 是 io）給「重試／關閉」，讀檔失敗給「指定編碼…／指定格式…／
    關閉」；回 retry、encoding、format、close（測試換掉這個函式）。詳細資訊可複製（訊息框的文字可以選取）。"""
    box = QMessageBox(QMessageBox.Icon.Warning, translate("Document", "無法開啟檔案"), text, QMessageBox.StandardButton.NoButton, win)
    box.setTextFormat(Qt.TextFormat.PlainText)
    box.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
    box.setInformativeText(str(path))
    answers = {}
    if kind == "io":
        answers[box.addButton(translate("Document", "重試(&R)"), QMessageBox.ButtonRole.AcceptRole)] = "retry"
    else:
        answers[box.addButton(translate("Document", "指定編碼…(&E)"), QMessageBox.ButtonRole.ActionRole)] = "encoding"
        answers[box.addButton(translate("Document", "指定格式…(&F)"), QMessageBox.ButtonRole.ActionRole)] = "format"
    close = box.addButton(translate("Document", "關閉"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(close)
    box.exec()
    return answers.get(box.clickedButton(), "close")


def encoding_prompt(session):
    """開檔後提示列的編碼那一段（encoding-detection §7.2）：照記住的編碼開的，或級距是「猜的」時；回（文字, 要不要附「指定編碼…」）。"""
    info = session.source_encoding() if session.path is not None else None
    if info is None:
        return "", False
    label, confidence, remembered, _remembered_format = info

    if remembered:
        return translate("Document", "依先前為此檔案記住的編碼：{0}。").format(encoding_name(label)), True
    if confidence is not None and confidence <= 0.2:
        return translate("Document", "編碼可能不正確：已依{0}讀取（推測）。").format(encoding_name(label)), True
    return "", False


def failure_text(err, path):
    """OpenFailed → 畫面上的說明。"""
    kind, code, args, _message = err.args if len(err.args) == 4 else ("io", "io.read_failed", "{}", str(err))
    try:
        args = json.loads(args)
    except (TypeError, ValueError):
        args = {}
    if kind == "io":
        return code_text(code, {"path": str(path)})
    if kind == "unknown":
        lines = [code_text(d.get("code", ""), d.get("args", {})) for d in args] if isinstance(args, list) else []
        return "\n".join(lines) or code_text("format.unknown")
    if kind == "unavailable":
        return translate("Document", "無法使用此格式所需的擴充外掛：{0}").format(args.get("format", ""))
    return code_text(code, args if isinstance(args, dict) else {})


class Document(QObject):
    # 換了一份文件（開檔、新增、關閉）
    sessionChanged = Signal()
    # 存好了（自動存檔清掉這個工作階段的那一份）
    saved = Signal()

    def __init__(self, win, config_dir, logger=None, plugins=None):
        super().__init__(win)
        # 打點中的背景存檔：寫到一半、寫完要再存一次的位置
        self._saving = False
        self._save_again = None
        self.win = win
        self.config_dir = config_dir
        self.logger = logger
        # karastella.Plugins：開檔時外掛格式一起偵測、讀取（沒有時只認內建格式）
        self.plugins = plugins
        self.session = karastella.Session.new_empty()
        self.busy = False
        # 復原時交給自動存檔的（工作階段 id, 那一份的路徑, 工作目錄）；換文件時取走
        self._adopted = None

        self.table = LyricsTable()
        # 剛開程式時就有的空文件也要接上：不接的話還沒開檔就貼上、插入行，文件改了、表格卻是空的
        self.table.set_session(self.session)
        self.prompt = QFrame()
        self.prompt.setObjectName("promptBar")
        self.prompt.setFrameShape(QFrame.Shape.StyledPanel)
        self.prompt_text = QLabel()
        self.prompt_text.setObjectName("promptBar.text")
        self.prompt_text.setTextFormat(Qt.TextFormat.PlainText)
        self.prompt_text.setWordWrap(True)
        # 開檔後的辨識：「檢視…」打開辨識結果、「還原」一鍵還原（studio-ui §1.7；karastella_studio.recognition 接上）
        self.prompt_view = QToolButton()
        self.prompt_view.setObjectName("promptBar.view")
        self.prompt_view.setText(translate("Document", "檢視…"))
        self.prompt_view.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.prompt_revert = QToolButton()
        self.prompt_revert.setObjectName("promptBar.revert")
        self.prompt_revert.setText(translate("Document", "還原"))
        self.prompt_revert.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        # 自動分軌猜錯時：「角色不對？」指定每組的角色
        self.prompt_roles = QToolButton()
        self.prompt_roles.setObjectName("promptBar.roles")
        self.prompt_roles.setText(translate("Document", "角色不對？"))
        self.prompt_roles.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        # 編碼可能不對、或照記住的編碼開的：「指定編碼…」（encoding-detection §7.2）
        self.prompt_encoding = QToolButton()
        self.prompt_encoding.setObjectName("promptBar.encoding")
        self.prompt_encoding.setText(translate("Document", "指定編碼…"))
        self.prompt_encoding.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.prompt_encoding.clicked.connect(lambda: self.win.commands.action("file.reopenAs.encoding").trigger())
        # 照這首記住的設定對不回的項目：「從紀錄中移除」（studio-ui §1.7）
        self.prompt_forget = QToolButton()
        self.prompt_forget.setObjectName("promptBar.forget")
        self.prompt_forget.setText(translate("Document", "從紀錄中移除"))
        self.prompt_forget.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        # 讀音自動推測（design/auto-reading §2.4；karastella_studio.auto_reading 接上）
        self.prompt_auto = QToolButton()
        self.prompt_auto.setObjectName("promptBar.autoReading")
        self.prompt_auto.setText(translate("Document", "自動推測讀音…"))
        self.prompt_auto.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.prompt_auto_skip = QToolButton()
        self.prompt_auto_skip.setObjectName("promptBar.autoReadingSkip")
        self.prompt_auto_skip.setText(translate("Document", "此曲不使用"))
        self.prompt_auto_skip.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        close = QToolButton()
        close.setObjectName("promptBar.close")
        close.setText(translate("Document", "關閉"))
        close.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        close.clicked.connect(self.prompt.hide)
        row = QHBoxLayout(self.prompt)
        row.setContentsMargins(8, 4, 8, 4)
        row.addWidget(self.prompt_text, 1)
        row.addWidget(self.prompt_view)
        row.addWidget(self.prompt_revert)
        row.addWidget(self.prompt_roles)
        row.addWidget(self.prompt_forget)
        row.addWidget(self.prompt_encoding)
        row.addWidget(self.prompt_auto)
        row.addWidget(self.prompt_auto_skip)
        row.addWidget(close)
        self.prompt.hide()

        self.widget = QWidget()
        col = QVBoxLayout(self.widget)
        col.setContentsMargins(0, 0, 0, 0)
        col.setSpacing(0)
        col.addWidget(self.prompt)
        # 中央：歌詞表；原始碼模式（spec/source-mode.md）時換成原始碼（karastella_studio.source_mode 加進來）
        self.stack = QStackedWidget()
        self.stack.addWidget(self.table)
        col.addWidget(self.stack, 1)
        # 打到一半、離開那一格才算的字（原地改字、翻譯面板、屬性的時間）：先套用；回 False＝使用者取消或沒辦法套用
        self.settlers = []
        # 存檔、匯出、關閉、開檔之前要先做的（回 False＝那件事不做；例：原始碼模式先讀回）
        self.before_leave = [self.settle]
        # 要離開這份文件（關閉、開別的、新增、復原、結束）、問未存變更之前先做的；存檔不算（例：結束打點模式）
        self.leaving = []
        # 面板裡打了、還沒套用的字：有就回（面板的名稱, 打的字），沒有回 None；離開這份文件之前先問（存檔不問，字還在面板上）
        self.unapplied = []

        self.format_label = QLabel()
        self.format_label.setObjectName("status.format")
        self.format_label.setTextFormat(Qt.TextFormat.PlainText)
        win.statusBar().addPermanentWidget(self.format_label)
        self._show()

    # ------------------------------------------------------------------ 動作

    def new(self):
        if self.confirm_unsaved():
            self._use(karastella.Session.new_empty())

    def close(self):
        if self.confirm_unsaved():
            self._use(karastella.Session.new_empty())

    def settle(self):
        """打到一半的字先套用（存檔、匯出、關閉、進打點模式之前）。不然會寫「已儲存」而檔案裡沒有，或不問就丟掉。"""
        # 組字中的字先進輸入框（面板有沒有還沒套用的字也看得到它）
        ime.finish()
        return all(f() for f in self.settlers)

    def confirm_unsaved(self):
        """有未存變更時先問；可以繼續（存好了、不儲存、本來就沒有變更）回 True。"""
        for f in self.leaving:
            f()
        if not all(f() for f in self.before_leave):
            return False
        for f in self.unapplied:
            typed = f()
            if typed is not None and not ask_unapplied(self.win, typed[0]):
                return False
        s = self.session
        if not s.dirty:
            return True
        name = file_label(s.path) if s.path is not None else translate("Document", "未命名")
        answer = ask_unsaved(self.win, name)
        if answer == "save":
            return bool(self.save())
        return answer == "discard"

    def confirm_workdir_change(self):
        """變更工作目錄前（dialogs §3）：有未存變更時先問；可以繼續回 True。"""
        s = self.session
        if not s.dirty:
            return True
        from karastella_qt import workdir as wdmod

        wd = getattr(self.win, "workdir", None)
        reason = None if wd is not None and wd.usable else wdmod.reason_text(wd.status if wd is not None else "unset")
        name = file_label(s.path) if s.path is not None else translate("Document", "未命名")
        answer = ask_unsaved_workdir(self.win, name, reason)
        if answer == "save":
            return bool(self.save())
        return answer == "keep"

    def workdir_changed(self, wd):
        """換了工作目錄：目前的檔不在新位置就唯讀（存檔時導向新位置）。"""
        self.session.rebase_workdir(None if wd is None or wd.path is None else str(wd.path))
        self._show()

    def take_adopted(self):
        adopted, self._adopted = self._adopted, None
        return adopted

    def recover(self, entry, adopt=True):
        """從自動存檔復原（dialogs §3.2）。`adopt`：那一份在目前的工作目錄裡——沿用它的工作階段 id，之後的自動存檔取代它。"""
        if self._refuse_when_busy() or not self.confirm_unsaved():
            return
        wd = getattr(self.win, "workdir", None)
        workdir = wd.path if wd is not None and wd.usable else None
        self.busy = True
        before = self._mark()

        def work():
            # 自動存檔就在它自己的資料夾裡；算是哪個檔由下面的 recovered 決定
            session = karastella.Session.open(
                str(entry.path), config_dir=self.config_dir, workdir=str(Path(entry.path).parent), plugins=self.plugins, records=True
            )
            # 嵌入的音檔要從原專案檔拿回來（可能很大）：一起在背景做
            session.recovered(None if entry.origin_path is None else str(entry.origin_path), None if workdir is None else str(workdir))
            return session

        def done(session):
            self.busy = False
            if not self._still_leaving(before):
                return
            if adopt and workdir is not None:
                self._adopted = (entry.session_id, entry.path, workdir)
            self._use(session)
            from karastella_studio.autosave import saved_at_text

            when = saved_at_text(entry)
            if entry.origin == "project":
                text = translate("Document", "已從自動存檔復原（{0}）。專案檔尚未變更，儲存後才會更新。").format(when)
            elif entry.origin == "lyrics":
                text = translate("Document", "已從自動存檔復原（{0}）。原始歌詞檔：{1}；儲存時將另存為專案。").format(when, entry.origin_path)
            else:
                text = translate("Document", "已從自動存檔復原（{0}）。此文件從未儲存，儲存時將另存為專案。").format(when)
            self.show_prompt(text)

        def failed(err):
            self.busy = False
            text = failure_text(err, entry.path) if isinstance(err, karastella.OpenFailed) else str(err)
            box = QMessageBox(QMessageBox.Icon.Warning, translate("Document", "無法復原"), text, QMessageBox.StandardButton.Ok, self.win)
            box.setTextFormat(Qt.TextFormat.PlainText)
            box.setInformativeText(str(entry.path))
            box.exec()

        jobs.run(work, done, failed)

    def open_dialog(self):
        if self._refuse_when_busy():
            return
        wd = getattr(self.win, "workdir", None)
        paths = filedlg.file_open(
            self.win,
            title=translate("Document", "開啟"),
            folder=str(wd.path) if wd is not None and wd.path is not None else None,
            client_guid=OPEN_GUID,
            filters=[
                (translate("Document", "專案與歌詞檔"), PROJECT_PATTERNS + lyric_patterns(self.plugins)),
                (translate("Document", "{app} 專案"), PROJECT_PATTERNS),
                (translate("Document", "歌詞檔"), lyric_patterns(self.plugins)),
                (translate("Document", "所有檔案"), ["*.*"]),
            ],
        )
        if paths:
            self.open_path(Path(paths[0]))

    def open_path(self, path, format=None, encoding=None, data=None, plugin_options=None):
        """`data`：已經拿到的位元組（音檔的內嵌歌詞，兩個程式之間的 `import_embedded`）——給了就不讀 `path`，`path` 只當名稱。"""
        if self._refuse_when_busy() or not self.confirm_unsaved():
            return
        wd = getattr(self.win, "workdir", None)
        workdir = wd.path if wd is not None and wd.usable else None
        self.busy = True
        before = self._mark()
        opening = translate("Document", "開啟中：{0}").format(file_label(path))
        self.win.statusBar().showMessage(opening)

        def work():
            return karastella.Session.open(
                str(path),
                config_dir=self.config_dir,
                workdir=None if workdir is None else str(workdir),
                format=format,
                encoding=encoding,
                plugins=self.plugins,
                records=True,
                data=data,
                plugin_options=plugin_options,
            )

        def done(session):
            self.busy = False
            self._log_plugins()
            if not self._still_leaving(before):
                return
            if data is None and getattr(self.win, "settings", None) is not None:
                # 使用者自己從那裡開的：檔案裡記著同一台主機上的位置時就直接去看
                self.win.settings.host_used(path)
            self._use(session)
            if session.read_only is not None:
                self._refuse_read_only()
            # 換上文件時說明過別的事（找不到音檔、只能檢視…）就留著，不蓋掉
            if self.win.statusBar().currentMessage() in ("", opening):
                self.win.statusBar().showMessage(translate("Document", "已開啟：{0}").format(file_label(path)), 5000)
            self._log_session(session)

        def failed(err):
            self.busy = False
            self._log_plugins()
            self.win.statusBar().clearMessage()
            text = failure_text(err, path) if isinstance(err, karastella.OpenFailed) else str(err)
            if self.logger is not None and isinstance(err, karastella.OpenFailed) and len(err.args) == 4:
                self.logger.event("warning", err.args[1], err.args[3], path=str(path))
            kind = err.args[0] if isinstance(err, karastella.OpenFailed) and len(err.args) == 4 else "io"
            reopen = getattr(self.win, "reopen", None)
            if kind == "unknown" and reopen is not None:
                # 認不出格式：不開「開檔失敗」，改開指定格式（dialogs §3）
                required = "format.plugin_required" in str(err.args[2])
                reopen.open("format", path, reason=text, plugin_required=required)
                return
            answer = ask_open_failure(self.win, text, path, kind)
            if answer == "retry":
                # 剛才指定的照舊（格式、編碼、外掛格式的選項、內嵌歌詞的內容）
                self.open_path(path, format=format, encoding=encoding, data=data, plugin_options=plugin_options)
            elif answer in ("encoding", "format") and reopen is not None:
                reopen.open(answer, path, reason=text)

        jobs.run(work, done, failed)

    def save(self):
        """儲存專案（studio-ui §2.2）：工作目錄裡已經是專案檔就存回去，其他情況（新的、歌詞檔、工作目錄外）改開另存。"""
        if not all(f() for f in self.before_leave):
            return False
        s = self.session
        if s.path is not None and is_project_path(s.path) and not s.outside_workdir:
            return self._save_to(Path(s.path))
        return self.save_as()

    def _need_workdir(self):
        """能寫的工作目錄；沒有時說明原因，可以當場變更（dialogs §1）。還是沒有回 None。"""
        from karastella_qt import workdir as wdmod

        wd = getattr(self.win, "workdir", None)
        if wd is not None and wd.usable:
            return wd
        why = translate("Document", "請先設定工作目錄：專案僅儲存於工作目錄中。")
        if wd is not None and wd.path is not None:
            why = f"{wd.path}\n{wdmod.reason_text(wd.status)}\n\n{why}"
        act = translate("Document", "變更工作目錄…(&C)")
        if plain.confirm(self.win, translate("Document", "無法儲存"), why, act, translate("Document", "取消"), icon=QMessageBox.Icon.Warning):
            self.win.commands.action("file.workdir.change").trigger()
            wd = getattr(self.win, "workdir", None)
        return wd if wd is not None and wd.usable else None

    def save_as(self):
        """另存專案…：選工作目錄裡的位置（一律存成專案）。"""
        if not all(f() for f in self.before_leave):
            return False
        if self._refuse_read_only():
            return False
        wd = self._need_workdir()
        if wd is None:
            return False
        # 檔名預設：專案檔照原本的；還不是專案時用綁定的音檔的主檔名，沒有音檔才用歌詞檔的（dialogs §3）
        path, bound = self.session.path, self.session.audio()
        if path is not None and is_project_path(path):
            stem = Path(path).stem
        elif bound is not None and bound.get("file_name"):
            stem = Path(bound["file_name"]).stem
        else:
            stem = Path(path).stem if path is not None else translate("Document", "未命名")
        # 有綁定音檔時多一個「嵌入音訊」，寫明檔案會大多少（dialogs §3）
        size = self.session.embed_size()
        check = None
        if size is not None:
            text = translate("Document", "嵌入音訊（檔案約增加 {0} MB）(&E)").format(f"{max(0.1, size / 1048576):.1f}")
            check = (text, self.session.embed_wanted)
        chosen = filedlg.file_save(
            self.win,
            title=translate("Document", "另存專案"),
            folder=str(wd.path),
            client_guid=SAVE_GUID,
            filters=[(translate("Document", "{app} 專案"), PROJECT_PATTERNS)],
            file_name=f"{stem}.{PROJECT_EXTENSIONS[0]}",
            default_extension=PROJECT_EXTENSIONS[0],
            check=check,
        )
        if not chosen:
            return False
        if check is not None:
            self.session.embed_wanted = chosen[2]
        return self._save_to(Path(chosen[0]))

    def _refuse_read_only(self):
        why = self.session.read_only
        if why is None:
            return False
        if why == "newer":
            text = translate("Document", "此專案由較新版本的 {app} 儲存，目前版本僅供檢視，無法儲存。")
        else:
            text = translate("Document", "此專案的內容有結構上的問題（詳細資料請參閱記錄檔），目前僅供檢視，無法儲存。")
        plain.information(self.win, translate("Document", "只能檢視"), text)
        return True

    def _confirm_drops(self):
        """IR-8：這次會丟的看不懂的欄位先列出、問過才存。"""
        drops = self.session.would_drop()
        if not drops:
            return True
        count = sum(len(fields) for _key, fields in drops)
        return plain.confirm(
            self.win,
            translate("Document", "儲存專案"),
            translate("Document", "這個專案包含較新版本寫入的資料，其中 %n 個欄位位於您修改過的部分，儲存時將會捨棄。要繼續嗎？", None, count),
            translate("Document", "儲存(&S)"),
            translate("Document", "取消"),
            QMessageBox.Icon.Warning,
        )

    def _save_to(self, path):
        if self._refuse_read_only() or not self._confirm_drops():
            return False
        # 沒有能用的工作目錄就不寫（不拿檔案所在的資料夾頂替：只寫工作目錄）
        was_outside = self.session.outside_workdir
        wd = self._need_workdir()
        if wd is None:
            return False
        if self.session.outside_workdir and not was_outside:
            # 當場換了工作目錄，這份專案變成在外面：存到新位置（原本的路徑寫不進去）
            return self.save_as()
        if not self._embed_audio():
            return False
        tapping = getattr(self.win, "tapping", None)
        if tapping is not None and tapping.active:
            # 打點中：寫檔在背景執行緒，不擋打點鍵（tap-flow §1.2）
            return self._save_in_background(path, wd)
        # 組檔與寫檔在背景（嵌入音訊的專案可能很大），做完才往下
        session = self.session
        data, revision = session.save_begin(str(path))
        try:
            was_link = waiting.wait_for(self.win, lambda: data.write(str(wd.path), self.config_dir), translate("Document", "正在儲存專案…"))
        except karastella.SaveFailed as e:
            self._save_failed(path, e)
            return False
        session.save_finish(str(path), revision)
        self._saved_to(path, was_link)
        return True

    def _embed_audio(self):
        """要嵌入音檔的專案：存之前讀進來；讀不到時問要不要存成不含音訊的專案。"""
        name = waiting.wait_for(self.win, self.session.embed_pending, translate("Document", "正在讀取音檔…"))
        if name is None:
            return True
        text = translate("Document", "無法讀取音檔「{0}」，因此無法嵌入專案。要改存成不含音訊的專案嗎？").format(name)
        if not plain.confirm(self.win, translate("Document", "儲存專案"), text, translate("Document", "不含音訊儲存(&S)"), translate("Document", "取消")):
            return False
        self.session.embed_wanted = False
        return True

    def _saved_to(self, path, was_link=False):
        self._show()
        text = translate("Document", "已儲存：{0}").format(file_label(path))
        if was_link:
            text += translate("Document", "（原本是連結，儲存後改為一般檔案）")
        self.win.statusBar().showMessage(text, 5000)
        self.saved.emit()

    def _save_failed(self, path, e):
        code = e.args[0] if isinstance(e, karastella.SaveFailed) and e.args else "io.write_failed"
        if self.logger is not None:
            self.logger.event("warning", code, e.args[2] if len(e.args) > 2 else str(e), path=str(path))
        box = QMessageBox(QMessageBox.Icon.Warning, translate("Document", "無法儲存"), code_text(code, {"path": str(path)}), QMessageBox.StandardButton.Ok, self.win)
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.exec()

    def _save_in_background(self, path, wd):
        """取內容（很快）→ 背景執行緒寫 → 回到畫面執行緒記下存好了。寫的時候又按存檔：寫完接著再存一次。"""
        if self._saving:
            self._save_again = path
            return True
        session = self.session
        data, revision = session.save_begin(str(path))
        self._saving = True
        workdir, config_dir = str(wd.path), self.config_dir

        def work():
            return data.write(workdir, config_dir)

        def done(was_link):
            self._saving = False
            if self.session is session:
                session.save_finish(str(path), revision)
                self._saved_to(path, bool(was_link))
            again, self._save_again = self._save_again, None
            if again is not None and self.session is session:
                self._save_to(again)

        def failed(e):
            self._saving = False
            self._save_again = None
            self._save_failed(path, e)

        jobs.run(work, done, failed)
        return True

    # ------------------------------------------------------------------ 畫面

    def _refuse_when_busy(self):
        if self.busy:
            self.win.statusBar().showMessage(translate("Document", "還在開啟上一個檔案，請稍候。"), 3000)
        return self.busy

    def _mark(self):
        """開檔前（已經問過未存變更）記下目前的文件、它的修訂號與面板裡還沒套用的字。"""
        s = self.session
        return (s, s.revision, [f() for f in self.unapplied])

    def _still_leaving(self, before):
        """背景讀檔的期間舊文件又被改了：換上新文件前再問一次，不默默丟掉那些改動。
        可以換回 True；選取消就留在舊文件、丟掉剛讀好的那一份。"""
        old, revision, panels = before
        # 讀檔的期間開始打的字也算新的修改
        settled = self.session is not old or self.settle()
        same = (old.revision == revision or not old.dirty) and panels == [f() for f in self.unapplied]
        if settled and (self.session is not old or same):
            return True
        if settled and self.confirm_unsaved():
            return True
        self.win.statusBar().showMessage(translate("Document", "已取消開啟：讀檔期間此文件有新的修改。"), 5000)
        return False

    def _use(self, session):
        self.session = session
        self.table.set_session(session)
        self.sessionChanged.emit()
        text = summary_text(session.recognition_summary()) if session.path is not None else ""
        report = session.record_report() if session.path is not None else None
        more = record_text(report, session.record_roles() if report is not None else None)
        if more:
            text = translate("Document", "{0} {1}").format(text, more) if text else more
        ready = bool(text) and session.recognition_status() == "ready"
        enc_text, enc_button = encoding_prompt(session)
        if enc_text:
            text = translate("Document", "{0} {1}").format(enc_text, text) if text else enc_text
        self.show_prompt(text, view=ready, revert=ready, forget=bool(report and report[2]), encoding=enc_button, roles=ready)
        self._show()

    def show_prompt(self, text, view=False, revert=False, forget=False, encoding=False, roles=False, auto_reading=False):
        """歌詞表上方的提示列：`view`、`revert`、`forget`、`encoding`、`roles` 是要不要附「檢視…」「還原」「從紀錄中移除」
        「指定編碼…」「角色不對？」；`auto_reading`：附「自動推測讀音…」「這首不用」；沒有文字時收起來。"""
        self.prompt_auto.setVisible(auto_reading)
        self.prompt_auto_skip.setVisible(auto_reading)
        self.prompt_text.setText(text)
        self.prompt_view.setVisible(view)
        self.prompt_revert.setVisible(revert)
        self.prompt_roles.setVisible(roles)
        self.prompt_forget.setVisible(forget)
        self.prompt_encoding.setVisible(encoding)
        self.prompt.setVisible(bool(text))

    def _show(self):
        s = self.session
        app_name = brand.title("studio")
        if s.path is None:
            self.win.setWindowTitle(app_name)
        else:
            # 「[*]」是 Qt 的未存變更記號：檔名裡剛好有時寫兩次才照字面顯示
            name = file_label(s.path).replace("[*]", "[*][*]") + (" ●" if s.dirty else "")
            if s.outside_workdir or s.read_only is not None:
                name = translate("Document", "{0}（唯讀）").format(name)
            self.win.setWindowTitle(translate("Document", "{0} — {1}").format(name, app_name))
        fmt = s.format
        self.format_label.setText(translate("Document", "格式 {0}").format(fmt.upper()) if fmt else "")

    def _log_plugins(self):
        """外掛的事件（載入失敗、暫停…）寫進記錄檔。"""
        if self.logger is None or self.plugins is None:
            return
        try:
            for d in json.loads(self.plugins.take_diagnostics_json()):
                self.logger.write(d)
        except ValueError:
            pass

    def _log_session(self, session):
        """讀檔與辨識的診斷寫進記錄檔（diagnostics §1.6）。"""
        if self.logger is None:
            return
        for part in session.diagnostics_json():
            try:
                for d in json.loads(part):
                    self.logger.write(d)
            except ValueError:
                continue
