"""桌面歌詞設定（design/lyrics-ui §1、§3）。

- 左側分頁清單、右側內容；分頁清單不設助記符，助記符只給目前這一頁的欄位（每頁不重複，`check_i18n` 驗）。
- **改了立即套用到桌面歌詞**（只改記憶體：`Lyrics.pending`），按「確定」才經設定模組寫檔；「取消」還原成開啟之前的值
  （包括這段期間從系統匣改的那幾項；PV-86），不動執行中的狀態（本首微調、顯示或隱藏、互動模式）。
- 開著時桌面歌詞一定顯示；沒有歌詞時顯示一段中性的示範文字（假名、漢字、拉丁字母、ルビ、同時歌詞、翻譯；不是歌詞）。
- 頁：顯示、字型與語系、樣式包、位置與螢幕、行為、時間、熱鍵、歌詞探索、播放器、一般（10 頁）。
- 樣式包能設定的欄位分層：內建預設 ← 樣式包 ← 你的覆寫；欄位旁標「沿用樣式包」或「已覆寫 ↺」（lyrics-ui §3.3）。
  `value()` 是實際用的值（含樣式包），`mine()` 是只有你設的（判斷已覆寫、改值時用）。
- 子類別可以只留幾頁（`PAGES`）、藏起幾欄（`HIDDEN`，欄後面的說明一起藏）、不給管理樣式包（`MANAGE_SKINS`）：
  Studio 的「預覽的獨立外觀」用同一套欄位（`karastella_studio/preview_look.py`）。
"""

import re
import sys

from karastella_qt import filedlg, winpos
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.filedlg import open_folder
from karastella_qt.i18n import translate
from karastella_qt.render.fonts import DEFAULT_MAP
from karastella_qt.render.style import LAYOUT_RANGES, OPACITY_RANGE, ROLES, SIZE_RANGE, SPACING_RANGE, clean_role
from PySide6.QtCore import Qt, QTimer, Signal
from PySide6.QtGui import QAction, QKeySequence, QPalette, QShortcut
from PySide6.QtWidgets import (
    QAbstractItemView,
    QApplication,
    QCheckBox,
    QComboBox,
    QDialog,
    QDoubleSpinBox,
    QFormLayout,
    QFrame,
    QHBoxLayout,
    QKeySequenceEdit,
    QLabel,
    QLineEdit,
    QListWidget,
    QMenu,
    QMessageBox,
    QPushButton,
    QScrollArea,
    QSpinBox,
    QStackedWidget,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
    QWidget,
)

# 介面狀態裡記位置與大小的名字（settings §9.2；karastella_qt/winpos.py）
WINDOW_KEY = "lyrics.settings"

# 取消時一起還原的、可以從系統匣改的鍵（lyrics-ui §1；PV-86）
TRAY_KEYS = (
    "overlay.translation_visible", "overlay.reading_display", "overlay.font_scale", "overlay.source",
    # 模式與視窗置頂也能從系統匣改
    "overlay.mode", "overlay.topmost",
    # 樣式包也能從系統匣換
    "overlay.skin",
)

# 字型表裡列出的文字系統（emoji 用系統字型、zh 由核心定好去處，不列）
SCRIPTS = ("ja", "zh-Hant", "zh-Hans", "ko", "latin", "other")

WEIGHTS = (100, 200, 300, 400, 500, 600, 700, 800, 900)

LAYERS = ("workdir", "sidecar", "folder", "embedded")
FOLDER_GUID = 0x6B6F746F_6E6F_6861_0010_000000000001
# 匯入樣式包的資料夾對話框（各自記住上次的位置）
SKIN_GUID = 0x6B6F746F_6E6F_6861_0010_000000000002


def demo_scene():
    """示範文字（固定字串；不是歌詞）：主歌詞「星の歌 Stella」帶ルビ、同時歌詞、翻譯。時刻 1000 時前兩個字唱過。"""

    def unit(text, font, start, end, ruby=None):
        u = {"runs": [{"text": text, "font": font}], "start": start, "end": end}
        if ruby:
            u["ruby"] = ruby
        return u

    def ruby(frm, to, text, start, end):
        return [{"from": frm, "to": to, "runs": [{"text": text, "font": "ja"}], "segs": [{"text": text, "start": start, "end": end}]}]

    return {
        "v": 2,
        "state": "lyrics",
        "reserve": {"main_reading": 0, "ruby": 1, "simultaneous": 1, "simultaneous_reading": 0},
        "rows": [
            {
                "role": "main",
                "units": [
                    unit("星", "ja", 0, 500, ruby(0, 1, "ほし", 0, 500)),
                    unit("の", "ja", 500, 900),
                    unit("歌", "ja", 900, 1500, ruby(2, 3, "うた", 900, 1500)),
                    unit(" Stella", "latin", 1500, 2500),
                ],
            },
            {"role": "simultaneous", "slot": 0, "units": [unit("ほしのうた", "ja", 600, 1800)]},
            {"role": "translation", "units": [unit("Song of the stars", "latin", None, None)]},
        ],
    }


def role_names():
    return {
        "main": translate("LyricsSettings", "主歌詞"),
        "ruby": translate("LyricsSettings", "振假名"),
        "simultaneous": translate("LyricsSettings", "同時歌詞"),
        "translation": translate("LyricsSettings", "翻譯與羅馬字"),
        "singer": translate("LyricsSettings", "演唱者名牌"),
    }


def script_names():
    return {
        "ja": translate("LyricsSettings", "日文"),
        "zh-Hant": translate("LyricsSettings", "繁體中文"),
        "zh-Hans": translate("LyricsSettings", "簡體中文"),
        "ko": translate("LyricsSettings", "韓文"),
        "latin": translate("LyricsSettings", "拉丁字母"),
        "other": translate("LyricsSettings", "其他文字"),
    }


def plain_label(text):
    """欄位名稱拿掉助記符「(&X)」（這一頁另有自己的助記符）與結尾的冒號。"""
    return re.sub(r"\(&\w\)|&", "", text).rstrip("：: ")


class FontPicker(Dialog):
    """選字型：程式自己的字型清單（字型管理庫列的：系統字型與字型資料夾裡的，停用的不列；不用 QFontDialog，lyrics-ui §12 的寫檔表）。
    清單最後的「管理字型…」打開字型管理庫（font-library §3）。"""

    def __init__(self, parent, current=None, settings=None, on_manage=None):
        from karastella_qt import fontlib

        super().__init__(parent)
        self.settings = settings
        self.setObjectName("dialog.fontPicker")
        self.setWindowTitle(translate("LyricsSettings", "選字型"))
        col = QVBoxLayout(self)
        label = QLabel(translate("LyricsSettings", "篩選(&F)："))
        self.filter = QLineEdit()
        self.filter.setObjectName("fontPicker.filter")
        label.setBuddy(self.filter)
        row = QHBoxLayout()
        row.addWidget(label)
        row.addWidget(self.filter, 1)
        col.addLayout(row)
        self.list = hinted(QListWidget())
        self.list.setObjectName("fontPicker.list")
        self.families = fontlib.library(settings).families()
        self.list.addItems(self.families)
        col.addWidget(self.list, 1)
        buttons = QHBoxLayout()
        if on_manage is not None:
            manage = QPushButton(translate("LyricsSettings", "管理字型…(&M)"))
            manage.setObjectName("fontPicker.manage")
            manage.setAutoDefault(False)
            manage.clicked.connect(lambda: self._manage(on_manage))
            buttons.addWidget(manage)
        buttons.addStretch(1)
        cancel = QPushButton(translate("LyricsSettings", "取消"))
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("LyricsSettings", "確定"))
        self.ok.setObjectName("fontPicker.ok")
        self.ok.setDefault(True)
        self.ok.clicked.connect(self.accept)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self.filter.textChanged.connect(self._filter)
        self.list.itemDoubleClicked.connect(lambda _i: self.accept())
        if current in self.families:
            self.list.setCurrentRow(self.families.index(current))
        self.resize(360, 460)

    def _manage(self, on_manage):
        from karastella_qt import fontlib

        on_manage()
        cur = self.value()
        self.families = fontlib.library(self.settings).families()
        self.list.clear()
        self.list.addItems(self.families)
        if cur in self.families:
            self.list.setCurrentRow(self.families.index(cur))
        self._filter(self.filter.text())

    def _filter(self, text):
        t = text.strip().casefold()
        for i in range(self.list.count()):
            item = self.list.item(i)
            item.setHidden(bool(t) and t not in item.text().casefold())

    def value(self):
        item = self.list.currentItem()
        return item.text() if item is not None and not item.isHidden() else None


def translation_choices(session, current):
    """「翻譯軌」的選項 [(設定的值, 畫面上的字)]：自動、常用語言、目前這首的翻譯軌（語言、軌名）、設定裡寫的別的值（lyrics-ui §3.1）。"""
    from karastella_lyrics.app import isolate

    out = [("auto", translate("LyricsSettings", "自動（第一條翻譯軌）"))]
    for code, name in (
        ("zh-Hant", translate("LyricsSettings", "繁體中文")), ("zh-Hans", translate("LyricsSettings", "簡體中文")),
        ("en", translate("LyricsSettings", "英文")), ("ja", translate("LyricsSettings", "日文")), ("ko", translate("LyricsSettings", "韓文")),
    ):
        out.append((f"lang:{code}", name))
    more = []
    for tid, role, _label in session.track_list() if session is not None else ():
        if role == "translation":
            spec = session.track_spec(tid) or {}
            more += [f"{k}:{spec[f]}" for k, f in (("lang", "lang"), ("name", "name")) if spec.get(f)]
    current = current if isinstance(current, str) else "auto"
    for v in [*more, current]:
        # 設定裡寫的別的值：這一首沒有也列，不換掉你的選擇；只差大小寫的算同一個（值照設定裡的寫法）
        same = next((i for i, (x, _t) in enumerate(out) if x.lower() == v.lower()), None)
        if same is not None:
            if v == current:
                out[same] = (v, out[same][1])
        elif v.startswith("lang:"):
            out.append((v, translate("LyricsSettings", "語言 {0}").format(v[5:])))
        elif v.startswith("name:"):
            out.append((v, translate("LyricsSettings", "名稱是「{0}」的軌").format(isolate(v[5:]))))
    return out


def player_menu(parent, lyr, player, info):
    """L8／L13：設為來源／改回自動 ― 安裝說明… ― 開啟外掛檔所在資料夾 ― 複製資訊。
    `player`：`hello.player` 的代號（沒有時「設為來源」停用）；`info`：複製用的一行文字。"""
    from karastella_lyrics.welcome import adapters_dir

    m = QMenu(parent)
    pin = m.addAction(translate("LyricsSettings", "設為來源(&S)"))
    pin.setObjectName("players.pin")
    pin.setEnabled(bool(player))
    pin.triggered.connect(lambda: lyr.pin_source(player))
    auto = m.addAction(translate("LyricsSettings", "改回自動(&A)"))
    auto.setObjectName("players.auto")
    auto.triggered.connect(lambda: lyr.pin_source("auto"))
    m.addSeparator()
    how = m.addAction(translate("LyricsSettings", "安裝說明…(&I)"))
    how.setObjectName("players.howto")
    how.triggered.connect(lyr.show_welcome)
    m.addSeparator()
    folder = adapters_dir(getattr(lyr, "program_dir", None))
    op = m.addAction(translate("LyricsSettings", "開啟外掛檔所在資料夾(&O)"))
    op.setObjectName("players.openFolder")
    op.setEnabled(folder is not None)
    op.triggered.connect(lambda: open_folder(folder))
    m.addSeparator()
    cp = m.addAction(translate("LyricsSettings", "複製資訊(&C)"))
    cp.setObjectName("players.copy")
    cp.setEnabled(bool(info))
    cp.triggered.connect(lambda: QApplication.clipboard().setText(info))
    return m


def tree_text(item):
    """清單一列的文字（各欄用定位字元接起來；複製用）。"""
    if item is None:
        return ""
    return "\t".join(item.text(i) for i in range(item.columnCount()) if item.text(i))


class KeyRecorder(QKeySequenceEdit):
    """錄一個按鍵組合（Enter、Esc 交給錄製欄位，不會按到確定或取消；Esc＝放棄這一次錄製，lyrics-ui §3.5）。"""

    recorded = Signal(str)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setMaximumSequenceLength(1)
        self._before = QKeySequence()
        self.editingFinished.connect(self._finished)

    def focusInEvent(self, e):
        self._before = self.keySequence()
        super().focusInEvent(e)

    def keyPressEvent(self, e):
        if e.key() == Qt.Key.Key_Escape and not e.modifiers():
            self.setKeySequence(self._before)
            self.clearFocus()
            e.accept()
            return
        super().keyPressEvent(e)

    def _finished(self):
        seq = self.keySequence()
        if seq == self._before:
            return
        self._before = seq
        self.recorded.emit(seq.toString(QKeySequence.SequenceFormat.PortableText))


# 樣式包能設定的欄位（lyrics-ui §3.3；角色、掃光配色、字型表另外列）→ 沒設、樣式包也沒設時畫面上顯示的值
SKIN_KEYS = {
    "overlay.opacity": 100,
    "overlay.align": "center",
    "overlay.sweep_easing": "linear",
    "overlay.line_flow": "scroll",
    "overlay.part_style": "dim",
    "overlay.emphasis_style": "line",
    "overlay.singer_chorus_color": None,
    "overlay.layout.anchor": None,
    "overlay.layout.margin": None,
    "overlay.layout.max_width": None,
    "overlay.layout.line_spacing": None,
}


class SettingsDialog(QDialog):
    # 要建的頁（None＝全部）、藏起來的欄（設定鍵）、樣式包頁給不給匯入／刪除／開啟資料夾、記位置用的名字
    PAGES = None
    HIDDEN = ()
    MANAGE_SKINS = True
    WINDOW_KEY = WINDOW_KEY

    def __init__(self, lyrics):
        super().__init__(None)
        self.lyr = lyrics
        self.setObjectName("dialog.lyricsSettings")
        self.setWindowTitle(translate("LyricsSettings", "桌面歌詞設定"))
        lyrics.pending = {}
        # 開啟之前的值（取消時還原）：畫面上的欄位與系統匣能改的那幾項
        self.initial = {}
        # 只顯示的共用設定、畫面上寫秒的欄位（重讀時用）
        self.shared, self.in_seconds = {}, set()
        self.widgets = {}
        # 樣式包能設定的欄位：名稱、沒設時的值、旁邊的狀態與 ↺
        self.labels = {}
        self.defaults = dict(SKIN_KEYS)
        self.states = {}
        # 欄位後面的說明（設定鍵 → [說明]；藏欄時一起藏）
        self.notes = {}
        self.page_keys = []
        col = QVBoxLayout(self)
        body = QHBoxLayout()
        self.list = QListWidget()
        self.list.setObjectName("lyricsSettings.pages")
        self.list.setFixedWidth(170)
        self.stack = QStackedWidget()
        body.addWidget(self.list)
        body.addWidget(self.stack, 1)
        col.addLayout(body, 1)
        self.message = QLabel(translate("LyricsSettings", "變更會即時套用到桌面歌詞；按「確定」才會儲存。沒有播放時顯示示範文字。"))
        self.message.setObjectName("lyricsSettings.message")
        self.message.setWordWrap(True)
        self.message.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.message)
        for key, name, build in (
            ("display", translate("LyricsSettings", "顯示"), self._page_display),
            ("fonts", translate("LyricsSettings", "字型與語系"), self._page_fonts),
            ("skins", translate("LyricsSettings", "樣式包"), self._page_skins),
            ("position", translate("LyricsSettings", "位置與螢幕"), self._page_position),
            ("behavior", translate("LyricsSettings", "行為"), self._page_behavior),
            ("time", translate("LyricsSettings", "時間"), self._page_time),
            ("hotkeys", translate("LyricsSettings", "熱鍵"), self._page_hotkeys),
            ("discovery", translate("LyricsSettings", "歌詞探索"), self._page_discovery),
            ("players", translate("LyricsSettings", "播放器"), self._page_players),
            ("general", translate("LyricsSettings", "一般"), self._page_general),
            # 最後一頁「關於」（右鍵選單與設定兩邊都放）
            ("about", translate("LyricsSettings", "關於"), self._page_about),
        ):
            if self.PAGES is not None and key not in self.PAGES:
                continue
            w = QWidget()
            w.setObjectName(f"lyricsSettings.page.{key}.body")
            self._page_start = len(self.widgets)
            build(w)
            # 每頁可以捲：整個對話框的最小高度不跟著最高的那一頁（字型頁很高）變得比螢幕還高
            scroll = QScrollArea()
            scroll.setObjectName(f"lyricsSettings.page.{key}")
            scroll.setWidgetResizable(True)
            scroll.setFrameShape(QFrame.Shape.NoFrame)
            scroll.setWidget(w)
            self.page_keys.append(key)
            self.list.addItem(name)
            self.stack.addWidget(scroll)
        for key in self.HIDDEN:
            if key in self.widgets:
                self._hide_row(self.widgets[key])
                for n in self.notes.get(key, ()):
                    self._hide_row(n)
        self.list.currentRowChanged.connect(self.stack.setCurrentIndex)
        self.list.setCurrentRow(0)
        # 分頁切換（dialogs §1：Ctrl+Tab／Ctrl+Shift+Tab、Ctrl+PgDn／Ctrl+PgUp）
        for seq, step in (("Ctrl+Tab", 1), ("Ctrl+PgDown", 1), ("Ctrl+Shift+Tab", -1), ("Ctrl+PgUp", -1)):
            QShortcut(QKeySequence(seq), self, activated=lambda s=step: self.list.setCurrentRow((self.list.currentRow() + s) % self.list.count()))
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        cancel = QPushButton(translate("LyricsSettings", "取消"))
        cancel.setObjectName("lyricsSettings.cancel")
        cancel.setAutoDefault(False)
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("LyricsSettings", "確定"))
        self.ok.setObjectName("lyricsSettings.ok")
        self.ok.setDefault(True)
        self.ok.clicked.connect(self.accept)
        buttons.addWidget(cancel)
        buttons.addWidget(self.ok)
        col.addLayout(buttons)
        self._show_states()
        self._fill_overrides()
        self.list.currentRowChanged.connect(self._page_shown)
        for k in TRAY_KEYS:
            self.initial.setdefault(k, lyrics.conf(k))
        if lyrics.settings is not None and not lyrics.settings.load().writable:
            self.ok.setEnabled(False)
            self.message.setText(translate("LyricsSettings", "設定檔無法解析，或由較新的版本寫入：此處僅供檢視，無法儲存。"))
            if lyrics.settings.load().state == "corrupt":
                # 壞檔改名備份後重建（lyrics-ui §5；先問，預設是取消）
                fix = QPushButton(translate("Options", "改用預設值，並將毀損的檔案重新命名保留(&B)"))
                fix.setObjectName("lyricsSettings.resetCorrupt")
                fix.setAutoDefault(False)
                fix.clicked.connect(self._reset_corrupt)
                buttons.insertWidget(0, fix)
        self._begin()
        self.resize(860, 600)
        winpos.widen(self, [(self.stack.widget(i), self.stack) for i in range(self.stack.count())])
        # 上次的位置與大小（介面狀態；那個螢幕不在了就交給系統放）。顯示之後再放進螢幕裡一次（showEvent）
        self._placed = winpos.restore(self, lyrics.settings, self.WINDOW_KEY)

    def _shared_now(self):
        """只在 Studio 改的共用設定目前的值：{哪一項: 畫面上的字}。"""
        shared = self.lyr.settings.load() if self.lyr.settings is not None else None
        look = shared.get("general.appearance") if shared is not None else None
        looks = {"light": translate("Options", "淺色"), "dark": translate("Options", "深色")}
        return {
            "workdir": str((shared.get("general.workdir") if shared is not None else None) or "—"),
            "appearance": looks.get(look, translate("Options", "跟隨系統")),
        }

    def reread(self):
        """另一個程式改了設定：畫面上沒動過的項目重讀（lyrics-ui §1）；改過的照畫面上的。"""
        for where, text in self._shared_now().items():
            self.shared[where].setText(text)
        for key, w in self.widgets.items():
            if key in self.lyr.pending:
                continue
            v = self.value(key)
            v = self.defaults.get(key) if v is None else v
            w.blockSignals(True)
            if isinstance(w, QComboBox):
                w.setCurrentIndex(max(w.findData(v), 0))
            elif isinstance(w, QCheckBox):
                w.setChecked(bool(v))
            elif isinstance(w, QSpinBox) and isinstance(v, int) and not isinstance(v, bool):
                # 畫面上是秒、設定檔裡是毫秒的那幾個
                w.setValue(round(v / 1000) if key in self.in_seconds else v)
            w.blockSignals(False)
        self._sync_opacity()
        self._refresh_after_skin()

    def _reset_corrupt(self):
        """設定檔毀損：改名備份，之後照預設值、存得進去；設定畫面重開一次。"""
        from karastella_qt import plain

        text = translate("LyricsSettings", "要將毀損的設定檔重新命名並保留，然後以預設值重新建立嗎？")
        act = translate("LyricsSettings", "重新建立(&R)")
        if not plain.confirm(self, translate("LyricsSettings", "設定檔已毀損"), text, act, translate("LyricsSettings", "取消")):
            return
        saved, renamed = self.lyr.settings.reset_corrupt()
        if not saved.ok:
            self.message.setText(translate("Options", "無法變更（{0}）。").format(saved.code))
            return
        self.lyr.settings.invalidate()
        self.reject()
        self.lyr.notify_tip(translate("Options", "毀損的設定檔已重新命名並保留：{0}").format(renamed))
        self.lyr.open_settings()

    def _begin(self):
        """開著時一定顯示，沒有歌詞時顯示示範文字。"""
        self.was_hidden = not self.lyr.overlay.visible
        self.lyr.presenter.set_demo(demo_scene())
        if self.was_hidden:
            self.lyr.overlay.show()

    # ── 共用

    def show_page(self, key):
        self.list.setCurrentRow(self.page_keys.index(key))

    def value(self, key):
        return self.lyr.conf(key)

    def mine(self, key):
        """只有你設的值（不含樣式包與內建預設；沒設是 None）。"""
        return self.lyr.user_conf(key, default=False)

    def change(self, key, value):
        """畫面上改了一個值：記在記憶體、立即套用。"""
        if key not in self.initial:
            self.initial[key] = self.mine(key)
        self.lyr.pending[key] = value
        self.lyr.apply_settings([key])
        self._show_states()

    def _form(self, page):
        form = QFormLayout(page)
        return form

    def _note(self, form, text):
        n = QLabel(text)
        n.setWordWrap(True)
        n.setTextFormat(Qt.TextFormat.PlainText)
        form.addRow("", n)
        # 算在這一頁上一個欄位的說明（藏欄時一起藏）
        keys = list(self.widgets)[getattr(self, "_page_start", 0):]
        if keys:
            self.notes.setdefault(keys[-1], []).append(n)
        return n

    @staticmethod
    def _hide_row(w):
        parent = w.parentWidget()
        if parent is not None and getattr(parent, "first", None) is w:
            # 和狀態標示排成一列的：藏整列（欄位本身也算藏起來）
            w.hide()
            w, parent = parent, parent.parentWidget()
        form = parent.layout() if parent is not None else None
        if isinstance(form, QFormLayout):
            form.setRowVisible(w, False)
        else:
            w.hide()

    def _bool(self, form, key, label):
        w = QCheckBox(label)
        w.setObjectName("lyricsSettings." + key)
        w.setChecked(bool(self.value(key)))
        w.toggled.connect(lambda on, k=key: self.change(k, bool(on)))
        self.widgets[key] = w
        form.addRow(w)
        return w

    def _enum(self, form, key, label, choices):
        w = QComboBox()
        w.setObjectName("lyricsSettings." + key)
        for v, text in choices:
            w.addItem(text, v)
        cur = self.value(key)
        vals = [v for v, _t in choices]
        w.setCurrentIndex(vals.index(cur) if cur in vals else 0)
        w.currentIndexChanged.connect(lambda _i, k=key, box=w: self.change(k, box.currentData()))
        self._row(form, label, self._with_state(key, label, w))
        self.widgets[key] = w
        return w

    def _int(self, form, key, label, lo, hi, suffix="", step=1):
        w = QSpinBox()
        w.setObjectName("lyricsSettings." + key)
        w.setRange(lo, hi)
        w.setSingleStep(step)
        w.setSuffix(suffix)
        v = self.value(key)
        w.setValue(int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and lo <= v <= hi else lo)
        w.valueChanged.connect(lambda x, k=key: self.change(k, int(x)))
        self._row(form, label, self._with_state(key, label, w))
        self.widgets[key] = w
        return w

    def _seconds_ms(self, form, key, label, lo, hi, suffix=""):
        """畫面上是整數秒、設定檔裡是毫秒。"""
        w = QSpinBox()
        w.setObjectName("lyricsSettings." + key)
        w.setRange(lo, hi)
        w.setSuffix(suffix)
        v = self.value(key)
        ok = isinstance(v, (int, float)) and not isinstance(v, bool) and lo * 1000 <= v <= hi * 1000
        w.setValue(round(v / 1000) if ok else lo)
        self.in_seconds.add(key)
        w.valueChanged.connect(lambda x, k=key: self.change(k, int(x) * 1000))
        self._row(form, label, w)
        self.widgets[key] = w
        return w

    def _page_shown(self, i):
        """換到樣式包頁：總覽照其他頁剛改的值重列。"""
        if 0 <= i < len(self.page_keys) and self.page_keys[i] == "skins":
            self._fill_overrides()

    def _row(self, form, label, w):
        lab = QLabel(label)
        # 好幾個元件排成一列的（_line）：Alt＋字母到第一個
        lab.setBuddy(getattr(w, "first", w))
        form.addRow(lab, w)

    def _with_state(self, key, label, w):
        """樣式包能設定的欄位：旁邊標「沿用樣式包」或「已覆寫 ↺」（lyrics-ui §3.3）；其他欄位照原樣。"""
        if key not in SKIN_KEYS:
            return w
        self.labels[key] = plain_label(label)
        state = QLabel()
        state.setObjectName(f"lyricsSettings.state.{key}")
        reset = QPushButton("↺")
        reset.setObjectName(f"lyricsSettings.reset.{key}")
        reset.setAccessibleName(translate("LyricsSettings", "改回樣式包"))
        reset.setToolTip(translate("LyricsSettings", "改回樣式包"))
        reset.setAutoDefault(False)
        reset.clicked.connect(lambda _c=False, k=key: self._reset_field(k))
        self.states[key] = (state, reset)
        return self._line(w, state, reset)

    def _reset_field(self, key):
        """↺：拿掉你的那一項，畫面上的值改成樣式包（或內建預設）的。"""
        self._reset_key(key)
        self._refresh_after_skin()
        self._fill_overrides()

    def _is_mine(self, key):
        """這一欄你設了沒（角色、掃光配色、字型表是表格裡的一格）。"""
        parts = key.split(".")
        if parts[1] == "fonts":
            return parts[3] in self._role_value(parts[2])
        if parts[1] in ("sweep_colors", "script_font_map"):
            v = self.mine(f"overlay.{parts[1]}")
            return isinstance(v, dict) and parts[2] in v
        return self.mine(key) is not None

    def _state_text(self, key):
        """這一欄的值從哪裡來：已覆寫、跟著主歌詞（同時歌詞沒設、樣式包也沒設）、沿用樣式包。"""
        if self._is_mine(key):
            return translate("LyricsSettings", "已覆寫")
        parts = key.split(".")
        if parts[1] == "fonts" and parts[2] == "simultaneous" and parts[3] != "size":
            main = {**self._skin_role("main"), **self._role_value("main")}
            if parts[3] not in self._skin_role("simultaneous") and parts[3] in main:
                return translate("LyricsSettings", "跟隨主歌詞")
        return translate("LyricsSettings", "沿用樣式包")

    def _sync_opacity(self):
        self.widgets["overlay.opacity"].setEnabled(self.widgets["overlay.mode"].currentData() == "window")

    def _show_states(self):
        for key, (state, reset) in self.states.items():
            state.setText(self._state_text(key))
            reset.setEnabled(self._is_mine(key))

    # ── 顯示

    def _page_display(self, page):
        form = self._form(page)
        # 模式：透明 KTV／視窗樣式；視窗樣式的背景不透明度（只作用在背景）與置頂
        mode = self._enum(form, "overlay.mode", translate("LyricsSettings", "模式(&D)："), (
            ("ktv", translate("LyricsSettings", "透明 KTV")), ("window", translate("LyricsSettings", "視窗樣式"))))
        op = self._int(form, "overlay.opacity", translate("LyricsSettings", "視窗樣式的背景不透明度(&O)："), *OPACITY_RANGE, " %", 5)
        if self.value("overlay.opacity") is None:
            op.blockSignals(True)
            op.setValue(100)
            op.blockSignals(False)
        # 只在視窗樣式時可調（lyrics-ui §3.2）
        self._sync_opacity()
        mode.currentIndexChanged.connect(lambda _i: self._sync_opacity())
        self._bool(form, "overlay.topmost", translate("LyricsSettings", "視窗樣式時置頂(&W)"))
        self._enum(form, "overlay.high_contrast", translate("LyricsSettings", "高對比(&H)："), (
            ("system", translate("LyricsSettings", "跟隨系統")), ("on", translate("LyricsSettings", "開")), ("off", translate("LyricsSettings", "關"))))
        # 對齊、掃光方式（樣式包能設定的）
        self._enum(form, "overlay.align", translate("LyricsSettings", "對齊(&A)："), (
            ("center", translate("LyricsSettings", "置中")), ("left", translate("LyricsSettings", "靠左")), ("right", translate("LyricsSettings", "靠右")),
            ("alternate", translate("LyricsSettings", "左右交錯（KTV）"))))
        self._enum(form, "overlay.sweep_easing", translate("LyricsSettings", "掃光(&E)："), (
            ("linear", translate("LyricsSettings", "等速")), ("ease", translate("LyricsSettings", "緩動（每個字慢—快—慢）"))))
        # 換句方式與顯示行數：和對齊分開、可以任意搭配
        self._enum(form, "overlay.line_flow", translate("LyricsSettings", "換句方式(&I)："), (
            ("scroll", translate("LyricsSettings", "捲動（目前行在最上面）")),
            ("slots", translate("LyricsSettings", "固定位置輪替（KTV：唱完的那一格換成下一句）"))))
        lines = self._int(form, "overlay.lines_shown", translate("LyricsSettings", "顯示行數(&B)："), 2, 4, translate("LyricsSettings", " 行"))
        if not isinstance(self.value("overlay.lines_shown"), int):
            lines.blockSignals(True)
            lines.setValue(2)
            lines.blockSignals(False)
        self._enum(form, "overlay.reading_display", translate("LyricsSettings", "讀音顯示(&R)："), (
            ("ruby", translate("LyricsSettings", "ルビ")), ("dual", translate("LyricsSettings", "雙行")), ("none", translate("LyricsSettings", "不顯示"))))
        self._bool(form, "overlay.translation_visible", translate("LyricsSettings", "顯示翻譯(&T)"))
        now = getattr(self.lyr, "result", None)
        self._enum(form, "overlay.translation_track", translate("LyricsSettings", "翻譯軌："),
                   translation_choices(getattr(now, "session", None), self.value("overlay.translation_track")))
        self._enum(form, "overlay.translation_fallback", translate("LyricsSettings", "指定的翻譯軌找不到時(&F)："), (
            ("first", translate("LyricsSettings", "用第一條翻譯軌")), ("none", translate("LyricsSettings", "不顯示翻譯"))))
        self._bool(form, "overlay.romaji", translate("LyricsSettings", "顯示羅馬字(&M)"))
        self._bool(form, "overlay.simultaneous", translate("LyricsSettings", "顯示同時歌詞(&S)"))
        # 標成伴唱、強調的字（樣式包也能設定；PV-570）。這一頁的助記符用完了
        self._enum(form, "overlay.part_style", translate("LyricsSettings", "伴唱的字："), (
            ("dim", translate("LyricsSettings", "淡化")), ("dim_small", translate("LyricsSettings", "淡化並縮小")),
            ("plain", translate("LyricsSettings", "不區分"))))
        self._enum(form, "overlay.emphasis_style", translate("LyricsSettings", "強調的字："), (
            ("line", translate("LyricsSettings", "下方加底線")), ("large", translate("LyricsSettings", "放大")),
            ("plain", translate("LyricsSettings", "不區分"))))
        self._note(form, translate("LyricsSettings", "只影響在 Studio 的「歌詞 ▸ 標註」標示為伴唱或強調的字；沒有標示的字維持原樣。"))
        # 演唱者（singer-display §4）
        from karastella_qt.render import singers

        self._enum(form, "overlay.singer_style", translate("LyricsSettings", "演唱者標示(&U)："), singers.style_labels())
        self._bool(form, "overlay.singer_single", translate("LyricsSettings", "只有一位演唱者時也標(&V)"))
        self._enum(form, "overlay.singer_plates", translate("LyricsSettings", "多人同唱的名牌(&Z)："), singers.plates_labels())
        # 目前這首的歌詞沒有標演唱者（不拿曲目的演唱者來猜；否則容易誤以為名牌壞了）
        display = getattr(self.lyr.presenter, "display", None)
        if display is not None and not getattr(display, "singers_marked", True):
            self._note(form, translate("LyricsSettings", "此歌曲的歌詞未標示演唱者，因此不會顯示名牌與演唱者的顏色（不會以曲目的演唱者推測）。"))
        self._bool(form, "conventions.recognize_prefix", translate("LyricsSettings", "辨識演唱者前綴(&Y)"))
        self._note(form, translate("LyricsSettings", "將行首的「名字：」辨識為演唱者（與 Studio 的「選項 ▸ 慣例」為同一個開關）；下一首或重新尋找歌詞時生效。"
                                                     "顏色：唱最多句的演唱者使用已唱色，其他人依色盤；一起唱的句子使用合唱色。"))
        # 製作資訊名牌
        from karastella_qt.render import credits

        self._enum(form, "overlay.credit_style", translate("LyricsSettings", "製作資訊的名牌(&Q)："), credits.style_labels())
        self._seconds_ms(form, "overlay.intro_countdown_ms", translate("LyricsSettings", "前奏倒數(&C)："), 0, 60, translate("LyricsSettings", " 秒以上的間隔"))
        self._note(form, translate("LyricsSettings", "行前的空白超過這個秒數時，最後 3 秒顯示倒數的點；0＝不顯示。"))
        # 前奏、間奏、尾奏
        from karastella_qt.render import hints

        self._seconds_ms(form, "overlay.interlude_gap_ms", translate("LyricsSettings", "間奏的門檻(&G)："), 1, 600,
                         translate("LyricsSettings", " 秒以上的空白"))
        self._note(form, translate("LyricsSettings", "兩句之間有空白行，且空白達到此秒數時視為間奏；第一句之前與最後一句之後為前奏與尾奏。"
                                                     "若要為個別歌曲另行設定，請使用右鍵選單的「這首的間奏門檻」。"))
        self._enum(form, "overlay.interlude_hint", translate("LyricsSettings", "間奏的提示(&J)："), hints.kind_labels())
        text = QLineEdit(str(self.value("overlay.interlude_hint_text") or ""))
        text.setObjectName("lyricsSettings.overlay.interlude_hint_text")
        text.setMaxLength(hints.CUSTOM_MAX)
        text.setPlaceholderText(translate("LyricsSettings", "例：{title}，間奏中"))
        text.textChanged.connect(lambda t: self.change("overlay.interlude_hint_text", t))
        self._row(form, translate("LyricsSettings", "自訂的提示(&X)："), text)
        self.widgets["overlay.interlude_hint_text"] = text
        self._note(form, translate("LyricsSettings", "自訂文字可使用 {title}（曲名）、{artist}（歌手）；提示僅顯示於畫面，不會寫入歌詞檔。"))
        # 空格與標點的掃光（space-pullback §7.1 P-4；和 Studio 共用）
        self._enum(form, "timing.stall_untagged_safe_render", translate("LyricsSettings", "空格與標點的掃光(&K)："), (
            (True, translate("LyricsSettings", "安全呈現（沒有時間的空格與標點只在最後一瞬掃過）")),
            (False, translate("LyricsSettings", "依檔案原樣"))))
        self._note(form, translate("LyricsSettings", "建議在 Studio 編輯時處理（停留字元補完）；此處僅影響顯示，不會修改歌詞檔。"))
        self._enum(form, "overlay.when_no_lyrics", translate("LyricsSettings", "找不到歌詞時(&N)："), (
            ("title", translate("LyricsSettings", "顯示曲名")), ("blank", translate("LyricsSettings", "留空"))))
        self._enum(form, "overlay.when_player_stopped", translate("LyricsSettings", "播放器停止時(&P)："), (
            ("idle", translate("LyricsSettings", "閒置（淡色顯示曲名）")), ("hide", translate("LyricsSettings", "隱藏"))))
        self._enum(form, "overlay.when_player_closed", translate("LyricsSettings", "播放器關閉時(&L)："), (
            ("hide", translate("LyricsSettings", "隱藏")), ("idle", translate("LyricsSettings", "閒置"))))

    # ── 字型與語系

    def _role_value(self, role):
        """你對這個角色的覆寫（只有你設的欄位）。"""
        v = self.mine(f"overlay.fonts.{role}")
        return clean_role(v) if isinstance(v, dict) else {}

    def _skin_role(self, role):
        """樣式包對這個角色寫了的欄位。"""
        skin = getattr(self.lyr, "skin", None)
        v = ((skin.overlay if skin is not None else {}).get("fonts") or {}).get(role)
        return clean_role(v) if isinstance(v, dict) else {}

    def _set_role_field(self, field, value):
        role = self.role_box.currentData()
        cur = self._role_value(role)
        if value is None and field == "shadow":
            # 改回樣式包：陰影的四個欄位一起
            for k in ("shadow", "shadow_alpha", "shadow_dx", "shadow_dy"):
                cur.pop(k, None)
        elif value is None and field == "outline":
            # 改回樣式包：外框色與外框粗細一起
            for k in ("outline", "outline_width"):
                cur.pop(k, None)
        elif value is None:
            cur.pop(field, None)
        else:
            cur[field] = value
        self.change(f"overlay.fonts.{role}", cur or None)
        self._show_role()

    def _page_fonts(self, page):
        form = self._form(page)
        self._role_form = form
        self.role_box = QComboBox()
        self.role_box.setObjectName("lyricsSettings.role")
        for r in ROLES:
            self.role_box.addItem(role_names()[r], r)
        self._row(form, translate("LyricsSettings", "角色(&O)："), self.role_box)
        # 大小
        self.size_box = QSpinBox()
        self.size_box.setObjectName("lyricsSettings.role.size")
        self.size_box.setRange(*SIZE_RANGE)
        self.size_box.setSuffix(" px")
        self.size_state = QLabel()
        self.size_reset = self._reset_button("size")
        self._row(form, translate("LyricsSettings", "字級(&Z)："), self._line(self.size_box, self.size_state, self.size_reset))
        # 字重
        self.weight_box = QComboBox()
        self.weight_box.setObjectName("lyricsSettings.role.weight")
        names = {100: translate("LyricsSettings", "極細"), 300: translate("LyricsSettings", "細"), 400: translate("LyricsSettings", "標準"), 500: translate("LyricsSettings", "中等"),
                 600: translate("LyricsSettings", "半粗"), 700: translate("LyricsSettings", "粗"), 900: translate("LyricsSettings", "特粗")}
        for w in WEIGHTS:
            self.weight_box.addItem(f"{names.get(w, '')} ({w})".strip(), w)
        self.weight_state = QLabel()
        self.weight_reset = self._reset_button("weight")
        self._row(form, translate("LyricsSettings", "字重(&W)："), self._line(self.weight_box, self.weight_state, self.weight_reset))
        # 顏色
        self.color_button = QPushButton()
        self.color_button.setObjectName("lyricsSettings.role.color")
        self.color_button.setAutoDefault(False)
        self.color_button.clicked.connect(lambda: self._pick_role_color("color"))
        self.color_state = QLabel()
        self.color_reset = self._reset_button("color")
        self._row(form, translate("LyricsSettings", "顏色(&K)："), self._line(self.color_button, self.color_state, self.color_reset))
        # 外框
        self.outline_on = QCheckBox(translate("LyricsSettings", "外框(&E)"))
        self.outline_on.setObjectName("lyricsSettings.role.outline")
        self.outline_button = QPushButton()
        self.outline_button.setObjectName("lyricsSettings.role.outlineColor")
        self.outline_button.setAutoDefault(False)
        self.outline_button.clicked.connect(lambda: self._pick_role_color("outline"))
        # 外框粗細（0～8 px、0.5 一格；0＝沒有外框；PV-417）
        from karastella_qt.render.style import OUTLINE_WIDTH_RANGE

        self.outline_width_box = QDoubleSpinBox()
        self.outline_width_box.setObjectName("lyricsSettings.role.outlineWidth")
        self.outline_width_box.setRange(*OUTLINE_WIDTH_RANGE)
        self.outline_width_box.setSingleStep(0.5)
        self.outline_width_box.setDecimals(1)
        self.outline_width_box.setSuffix(" px")
        self.outline_width_box.setSpecialValueText(translate("LyricsSettings", "0 px（沒有外框）"))
        tip = translate("LyricsSettings", "外框粗細")
        self.outline_width_box.setToolTip(tip)
        self.outline_width_box.setAccessibleName(tip)
        self.outline_width_box.valueChanged.connect(
            lambda v: self._set_role_field("outline_width", round(float(v) * 2) / 2) if not self._showing else None
        )
        self.outline_state = QLabel()
        self.outline_reset = self._reset_button("outline")
        form.addRow(self._line(self.outline_on, self.outline_button, self.outline_width_box, self.outline_state, self.outline_reset))
        # 名牌讀音的大小（singer-display §3.7、PV-445）：只有「演唱者名牌」角色有這一列
        from karastella_qt.render.singers import plate_ruby_labels

        self.plate_ruby_box = QComboBox()
        self.plate_ruby_box.setObjectName("lyricsSettings.role.rubyScale")
        for v, label in plate_ruby_labels():
            self.plate_ruby_box.addItem(label, v)
        # 不顯示存 0（整數），其他存小數（同 Rust 版）
        self.plate_ruby_box.currentIndexChanged.connect(
            lambda _i: self._set_role_field("ruby_scale", 0 if self.plate_ruby_box.currentData() == 0 else float(self.plate_ruby_box.currentData()))
            if not self._showing
            else None
        )
        self.plate_ruby_state = QLabel()
        self.plate_ruby_reset = self._reset_button("ruby_scale")
        self._row(form, translate("LyricsSettings", "讀音大小(&Y)："), self._line(self.plate_ruby_box, self.plate_ruby_state, self.plate_ruby_reset))
        # 陰影（顏色、不透明度、位移）
        from karastella_qt.render.style import SHADOW_ALPHA_RANGE, SHADOW_OFFSET_RANGE

        self.shadow_on = QCheckBox(translate("LyricsSettings", "陰影(&B)"))
        self.shadow_on.setObjectName("lyricsSettings.role.shadow")
        self.shadow_button = QPushButton()
        self.shadow_button.setObjectName("lyricsSettings.role.shadowColor")
        self.shadow_button.setAutoDefault(False)
        self.shadow_button.clicked.connect(lambda: self._pick_role_color("shadow"))
        self.shadow_boxes = {}
        for key, rng, suffix, tip in (
            ("shadow_alpha", SHADOW_ALPHA_RANGE, " %", translate("LyricsSettings", "陰影的不透明度")),
            ("shadow_dx", SHADOW_OFFSET_RANGE, " px", translate("LyricsSettings", "陰影往右移")),
            ("shadow_dy", SHADOW_OFFSET_RANGE, " px", translate("LyricsSettings", "陰影往下移")),
        ):
            b = QSpinBox()
            b.setObjectName(f"lyricsSettings.role.{key}")
            b.setRange(*rng)
            b.setSuffix(suffix)
            b.setToolTip(tip)
            b.setAccessibleName(tip)
            b.valueChanged.connect(lambda v, k=key: self._set_role_field(k, int(v)) if not self._showing else None)
            self.shadow_boxes[key] = b
        self.shadow_state = QLabel()
        self.shadow_reset = self._reset_button("shadow")
        self.shadow_on.toggled.connect(lambda on: self._shadow_toggled(on) if not self._showing else None)
        form.addRow(self._line(self.shadow_on, self.shadow_button, *self.shadow_boxes.values(), self.shadow_state, self.shadow_reset))
        # 字距
        self.spacing_box = QDoubleSpinBox()
        self.spacing_box.setObjectName("lyricsSettings.role.spacing")
        self.spacing_box.setRange(*SPACING_RANGE)
        self.spacing_box.setDecimals(1)
        self.spacing_box.setSuffix(" px")
        self.spacing_state = QLabel()
        self.spacing_reset = self._reset_button("letter_spacing")
        self._row(form, translate("LyricsSettings", "字距(&G)："), self._line(self.spacing_box, self.spacing_state, self.spacing_reset))
        # 掃光配色
        self.sweep_buttons = {}
        for which, label in (("unsung", translate("LyricsSettings", "未唱(&U)：")), ("sung", translate("LyricsSettings", "已唱(&D)："))):
            b = QPushButton()
            b.setObjectName(f"lyricsSettings.sweep.{which}")
            b.setAutoDefault(False)
            b.clicked.connect(lambda _c=False, w=which: self._pick_sweep(w))
            self.sweep_buttons[which] = b
            key = f"overlay.sweep_colors.{which}"
            self.labels[key] = plain_label(label)
            state = QLabel()
            state.setObjectName(f"lyricsSettings.state.{key}")
            reset = QPushButton("↺")
            reset.setObjectName(f"lyricsSettings.reset.{key}")
            reset.setAccessibleName(translate("LyricsSettings", "改回樣式包"))
            reset.setToolTip(translate("LyricsSettings", "改回樣式包"))
            reset.setAutoDefault(False)
            reset.clicked.connect(lambda _c=False, k=key: self._reset_field(k))
            self.states[key] = (state, reset)
            self._row(form, label, self._line(b, state, reset))
        self._show_sweep()
        self._singer_colors_section(form)
        # 字型風格與字型管理庫（font-library §3）
        self.style_box = QComboBox()
        self.style_box.setObjectName("lyricsSettings.overlay.font_style")
        self._fill_styles()
        self.style_box.currentIndexChanged.connect(lambda _i: self._style_picked())
        manage = QPushButton(translate("LyricsSettings", "管理字型…(&M)"))
        manage.setObjectName("lyricsSettings.fonts.manage")
        manage.setAutoDefault(False)
        manage.clicked.connect(self.open_font_library)
        self._row(form, translate("LyricsSettings", "字型風格(&S)："), self._line(self.style_box, manage))
        self.widgets["overlay.font_style"] = self.style_box
        # 文字系統 → 字型（自訂時才出現）
        tree_label = QLabel(translate("LyricsSettings", "文字系統 → 字型（缺字時改用下一個，最後為系統預設）："))
        form.addRow(tree_label)
        self.font_tree = hinted(QTreeWidget())
        self.font_tree.setObjectName("lyricsSettings.scriptFonts")
        self.font_tree.setHeaderLabels([translate("LyricsSettings", "文字系統"), translate("LyricsSettings", "字型")])
        self.font_tree.setRootIsDecorated(True)
        self.font_tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.font_tree.customContextMenuRequested.connect(self._font_menu)
        form.addRow(self.font_tree)
        self.font_actions = self._font_actions()
        row = QHBoxLayout()
        for a in self.font_actions.values():
            if a is None:
                continue
            b = QPushButton(a.text())
            b.setObjectName("lyricsSettings.button." + a.objectName())
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: b.setEnabled(a.isEnabled()))
            row.addWidget(b)
        row.addStretch(1)
        wrap = QWidget()
        wrap.setLayout(row)
        form.addRow(wrap)
        self._custom_rows = (tree_label, self.font_tree, wrap)
        self._show_custom()
        self._fill_fonts()
        self.font_tree.currentItemChanged.connect(lambda *_a: self._font_buttons())
        # 中日漢字、整體縮放
        self._enum(form, "overlay.cjk_default", translate("LyricsSettings", "中日漢字無法判定時當作(&J)："), (
            ("ja", translate("LyricsSettings", "日文")), ("zh-Hant", translate("LyricsSettings", "繁體中文")), ("zh-Hans", translate("LyricsSettings", "簡體中文"))))
        self._int(form, "overlay.font_scale", translate("LyricsSettings", "整體縮放(&L)："), 50, 200, " %", 10)
        self.role_box.currentIndexChanged.connect(lambda _i: self._show_role())
        self.size_box.valueChanged.connect(lambda v: self._set_role_field("size", float(v)) if not self._showing else None)
        self.weight_box.currentIndexChanged.connect(lambda _i: self._set_role_field("weight", self.weight_box.currentData()) if not self._showing else None)
        self.outline_on.toggled.connect(lambda on: self._outline_toggled(on) if not self._showing else None)
        self.spacing_box.valueChanged.connect(lambda v: self._set_role_field("letter_spacing", round(float(v), 1)) if not self._showing else None)
        self._showing = False
        self._show_role()

    @staticmethod
    def _line(*widgets):
        w = QWidget()
        w.first = widgets[0]
        row = QHBoxLayout(w)
        row.setContentsMargins(0, 0, 0, 0)
        for x in widgets:
            row.addWidget(x)
        row.addStretch(1)
        return w

    def _reset_button(self, field):
        b = QPushButton("↺")
        b.setObjectName(f"lyricsSettings.role.reset.{field}")
        b.setAccessibleName(translate("LyricsSettings", "改回樣式包"))
        b.setToolTip(translate("LyricsSettings", "改回樣式包"))
        b.setAutoDefault(False)
        b.clicked.connect(lambda _c=False, f=field: self._set_role_field(f, None))
        return b

    def _effective_roles(self):
        from karastella_qt.render.style import resolve_roles

        fonts = self.value("overlay.fonts")
        fonts = fonts if isinstance(fonts, dict) else {}
        from karastella_qt import fontlib
        from karastella_qt.render.fonts import available_packs, font_style
        from karastella_qt.render.style import default_weights

        packs = available_packs(fontlib.library(self.lyr.settings))
        style = font_style(self.value("overlay.font_style"), self.value("overlay.script_font_map"), packs)
        return resolve_roles({r: clean_role(fonts.get(r)) for r in ROLES}, default_weights(style))

    def _show_role(self):
        """目前選的角色：顯示實際的值，與它是「已覆寫」還是預設（同時歌詞沒設的是「跟著主歌詞」）。"""
        self._showing = True
        try:
            role = self.role_box.currentData()
            mine = self._role_value(role)
            eff = self._effective_roles()[role]
            theirs = self._skin_role(role)
            main = {**self._skin_role("main"), **self._role_value("main")}

            def state(field):
                if field in mine:
                    return translate("LyricsSettings", "已覆寫")
                if role == "simultaneous" and field != "size" and field not in theirs and field in main:
                    return translate("LyricsSettings", "跟隨主歌詞")
                return translate("LyricsSettings", "沿用樣式包")

            self.size_box.setValue(round(eff["size"]))
            self.weight_box.setCurrentIndex(WEIGHTS.index(eff["weight"]) if eff["weight"] in WEIGHTS else WEIGHTS.index(400))
            color = eff["color"] or self._sweep()[0]
            self.color_button.setText(color)
            self.outline_on.setChecked(eff["outline"] != "")
            self.outline_button.setText(eff["outline"] or "#202020")
            self.outline_button.setEnabled(eff["outline"] != "")
            self.outline_width_box.setValue(eff.get("outline_width", 0.0))
            self.outline_width_box.setEnabled(eff["outline"] != "")
            self.spacing_box.setValue(eff["letter_spacing"])
            self.shadow_on.setChecked(eff["shadow"] != "")
            self.shadow_button.setText(eff["shadow"] or "#000000")
            self.shadow_button.setEnabled(eff["shadow"] != "")
            for k, b in self.shadow_boxes.items():
                b.setValue(int(eff[k]))
                b.setEnabled(eff["shadow"] != "")
            # 名牌讀音的大小：樣式包或手改的別的值顯示最接近的一檔
            now = eff.get("ruby_scale", 0.55)
            n = self.plate_ruby_box.count()
            self.plate_ruby_box.setCurrentIndex(min(range(n), key=lambda i: abs(self.plate_ruby_box.itemData(i) - now)))
            for field, lab, reset in (
                ("size", self.size_state, self.size_reset),
                ("weight", self.weight_state, self.weight_reset),
                ("color", self.color_state, self.color_reset),
                ("outline", self.outline_state, self.outline_reset),
                ("letter_spacing", self.spacing_state, self.spacing_reset),
                ("shadow", self.shadow_state, self.shadow_reset),
                ("ruby_scale", self.plate_ruby_state, self.plate_ruby_reset),
            ):
                if field == "outline" and "outline" not in mine and "outline_width" in mine:
                    lab.setText(translate("LyricsSettings", "已覆寫"))
                else:
                    lab.setText(state(field))
                reset.setEnabled(
                    field in mine
                    or (field == "shadow" and any(k in mine for k in ("shadow_alpha", "shadow_dx", "shadow_dy")))
                    or (field == "outline" and "outline_width" in mine)
                )
            # 演唱者名牌調大小、字重、陰影與外框（外框是名牌的邊框；顏色照演唱者，字距不用；
            # 陰影，PV-362）。整列藏起來（連同標籤）；各列是 _line 包起來的那一個
            plate = role == "singer"
            for w in (self.color_button, self.spacing_box):
                self._role_form.setRowVisible(w.parentWidget(), not plate)
            self._role_form.setRowVisible(self.plate_ruby_box.parentWidget(), plate)
        finally:
            self._showing = False

    def _shadow_toggled(self, on):
        eff = self._effective_roles()[self.role_box.currentData()]
        self._set_role_field("shadow", (eff["shadow"] or "#000000") if on else "")

    def _outline_toggled(self, on):
        eff = self._effective_roles()[self.role_box.currentData()]
        self._set_role_field("outline", (eff["outline"] or "#202020") if on else "")

    def _pick_role_color(self, field):
        from karastella_qt.colorpicker import ColorPicker

        current = {"color": self.color_button, "outline": self.outline_button, "shadow": self.shadow_button}[field].text()
        dlg = ColorPicker(self, current)
        if dlg.exec() == QDialog.DialogCode.Accepted and dlg.value():
            self._set_role_field(field, dlg.value())

    def _sweep(self):
        from karastella_qt.render.style import sweep_colors

        return sweep_colors(self.value("overlay.sweep_colors"))

    def _show_sweep(self):
        unsung, sung = self._sweep()
        self.sweep_buttons["unsung"].setText(unsung)
        self.sweep_buttons["sung"].setText(sung)

    def _pick_sweep(self, which):
        from karastella_qt.colorpicker import ColorPicker

        unsung, sung = self._sweep()
        dlg = ColorPicker(self, unsung if which == "unsung" else sung)
        if dlg.exec() == QDialog.DialogCode.Accepted and dlg.value():
            cur = self.mine("overlay.sweep_colors")
            cur = dict(cur) if isinstance(cur, dict) else {}
            cur[which] = dlg.value()
            self.change("overlay.sweep_colors", cur)
            self._show_sweep()
            self._show_role()

    # 演唱者的顏色（singer-display §6；暫定 PV-352）

    def _singer_colors_section(self, form):
        from karastella_qt.render.singers import CHORUS_DEFAULT

        self._chorus_default = CHORUS_DEFAULT
        self.chorus_button = QPushButton()
        self.chorus_button.setObjectName("lyricsSettings.singerChorus")
        self.chorus_button.setAutoDefault(False)
        self.chorus_button.clicked.connect(self._pick_chorus)
        self.chorus_reset = QPushButton(translate("LyricsSettings", "重設"))
        self.chorus_reset.setObjectName("lyricsSettings.singerChorus.reset")
        self.chorus_reset.setAutoDefault(False)
        self.chorus_reset.clicked.connect(lambda: (self.change("overlay.singer_chorus_color", None), self._show_singer_colors()))
        # 樣式包也能設合唱色：旁邊標從哪裡來；「重設」＝改回樣式包（沒有樣式包設時是內建的）
        chorus_state = QLabel()
        chorus_state.setObjectName("lyricsSettings.state.overlay.singer_chorus_color")
        self.states["overlay.singer_chorus_color"] = (chorus_state, self.chorus_reset)
        self.labels["overlay.singer_chorus_color"] = plain_label(translate("LyricsSettings", "合唱色(&C)："))
        self._row(form, translate("LyricsSettings", "合唱色(&C)："), self._line(self.chorus_button, chorus_state, self.chorus_reset))
        form.addRow(QLabel(translate("LyricsSettings", "指定演唱者的顏色（未指定者：演唱最多句的使用已唱色，其餘依色盤）：")))
        self.singer_list = hinted(QTreeWidget())
        self.singer_list.setObjectName("lyricsSettings.singerColors")
        self.singer_list.setHeaderLabels([translate("LyricsSettings", "名字"), translate("LyricsSettings", "顏色")])
        self.singer_list.setRootIsDecorated(False)
        self.singer_list.setMaximumHeight(120)
        self.singer_list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.singer_list.customContextMenuRequested.connect(self._singer_menu)
        self.singer_list.itemSelectionChanged.connect(self._singer_buttons)
        self.singer_list.itemDoubleClicked.connect(lambda _i, _c: self._singer_recolor())
        form.addRow(self.singer_list)
        self.singer_actions = {}
        row = QHBoxLayout()
        for key, text, slot in (
            ("add", translate("LyricsSettings", "新增…(&I)"), self._singer_add),
            ("color", translate("LyricsSettings", "變更顏色…(&R)"), self._singer_recolor),
            ("remove", translate("LyricsSettings", "移除(&X)"), self._singer_remove),
        ):
            a = QAction(text, self)
            a.setObjectName(f"singerColors.{key}")
            a.triggered.connect(slot)
            self.singer_actions[key] = a
            b = QPushButton(text)
            b.setObjectName(f"lyricsSettings.singerColors.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: b.setEnabled(a.isEnabled()))
            row.addWidget(b)
        row.addStretch(1)
        form.addRow(row)
        self._show_singer_colors()

    def _singer_map(self):
        v = self.mine("overlay.singer_colors")
        return {str(k): str(x) for k, x in v.items() if isinstance(x, str)} if isinstance(v, dict) else {}

    def _show_singer_colors(self, select=None):
        from PySide6.QtGui import QColor

        chorus = self.value("overlay.singer_chorus_color")
        self.chorus_button.setText(chorus if isinstance(chorus, str) and chorus else self._chorus_default)
        self.chorus_reset.setEnabled(self.mine("overlay.singer_chorus_color") is not None)
        if select is None and self.singer_list.currentItem() is not None:
            select = self.singer_list.currentItem().text(0)
        self.singer_list.clear()
        for name, color in sorted(self._singer_map().items()):
            item = QTreeWidgetItem([name, color])
            # 色塊：那個顏色本身是資料，只畫在那一格
            item.setBackground(1, QColor(color))
            self.singer_list.addTopLevelItem(item)
            if name == select:
                self.singer_list.setCurrentItem(item)
        self._singer_buttons()

    def _singer_buttons(self):
        on = self.singer_list.currentItem() is not None
        self.singer_actions["color"].setEnabled(on)
        self.singer_actions["remove"].setEnabled(on)

    def _singer_menu(self, pos):
        """演唱者顏色清單的右鍵：新增… ― 變更顏色…／移除（和下面的按鈕同一組動作）。"""
        self._singer_buttons()
        m = QMenu(self)
        m.addAction(self.singer_actions["add"])
        m.addSeparator()
        m.addAction(self.singer_actions["color"])
        m.addAction(self.singer_actions["remove"])
        m.popup(self.singer_list.viewport().mapToGlobal(pos))
        return m

    def _ask_color(self, current):
        """選色（測試換掉）：回 #rrggbb 或 None。"""
        from karastella_qt.colorpicker import ColorPicker

        dlg = ColorPicker(self, current)
        return dlg.value() if dlg.exec() == QDialog.DialogCode.Accepted and dlg.value() else None

    def _ask_singer_name(self):
        """要指定顏色的演唱者名字（測試換掉）：回名字或 None。"""
        from PySide6.QtWidgets import QInputDialog

        text, ok = QInputDialog.getText(self, translate("LyricsSettings", "指定演唱者的顏色"), translate("LyricsSettings", "演唱者的名稱（與歌詞中的寫法相同）："))
        text = text.strip()
        return text if ok and text else None

    def _pick_chorus(self):
        color = self._ask_color(self.chorus_button.text())
        if color is not None:
            self.change("overlay.singer_chorus_color", color)
            self._show_singer_colors()

    def _singer_add(self):
        name = self._ask_singer_name()
        if name is None:
            return
        cur = self._singer_map()
        color = self._ask_color(cur.get(name))
        if color is None:
            return
        cur[name] = color
        self.change("overlay.singer_colors", cur)
        self._show_singer_colors(select=name)

    def _singer_recolor(self):
        item = self.singer_list.currentItem()
        if item is None:
            return
        name = item.text(0)
        cur = self._singer_map()
        color = self._ask_color(cur.get(name))
        if color is None:
            return
        cur[name] = color
        self.change("overlay.singer_colors", cur)
        self._show_singer_colors(select=name)

    def _singer_remove(self):
        item = self.singer_list.currentItem()
        if item is None:
            return
        cur = self._singer_map()
        cur.pop(item.text(0), None)
        self.change("overlay.singer_colors", cur or None)
        self._show_singer_colors()

    # 文字系統 → 字型

    def _font_map(self, layered=False):
        """你設的「文字系統 → 字型」（`layered`：含樣式包的）。"""
        v = self.value("overlay.script_font_map") if layered else self.mine("overlay.script_font_map")
        return {k: list(x) for k, x in v.items() if k in SCRIPTS and isinstance(x, list)} if isinstance(v, dict) else {}

    def _families(self, code):
        """這種文字的清單（你設的、樣式包的，或內建預設）。"""
        m = self._font_map(layered=True)
        return m[code] if code in m else list(DEFAULT_MAP.get(code, ()))

    # 字型風格與字型管理庫

    def _style(self):
        from karastella_qt import fontlib
        from karastella_qt.render.fonts import available_packs, font_style

        packs = available_packs(fontlib.library(self.lyr.settings))
        return font_style(self.value("overlay.font_style"), self.mine("overlay.script_font_map"), packs)

    def _gothic_available(self):
        from karastella_qt import fontlib
        from karastella_qt.render.fonts import pack_families

        have = set(fontlib.library(self.lyr.settings).families())
        return all(f in have for f in pack_families("gothic"))

    def _fill_styles(self):
        cur = self._style()
        box = self.style_box
        box.blockSignals(True)
        box.clear()
        for v, text in (
            ("mincho", translate("LyricsSettings", "明體")),
            ("gothic", translate("LyricsSettings", "黑體")),
            ("system", translate("LyricsSettings", "系統字型")),
            ("custom", translate("LyricsSettings", "自訂（依文字系統分別選擇）")),
        ):
            # 黑體要有黑體包才出現；已經選了黑體的照樣列
            if v == "gothic" and cur != "gothic" and not self._gothic_available():
                continue
            box.addItem(text, v)
        box.setCurrentIndex(max(box.findData(cur), 0))
        box.blockSignals(False)

    def _style_picked(self):
        from karastella_qt.render.fonts import style_map

        new = self.style_box.currentData()
        before = self._style()
        if new == before:
            return
        if new == "custom" and not self.mine("overlay.script_font_map"):
            # 改成自訂：從剛才那個風格的清單開始（看到的不會突然變）
            base = style_map(before)
            self.change("overlay.script_font_map", {c: list(base[c]) for c in SCRIPTS if base.get(c)})
        self.change("overlay.font_style", new)
        self._show_custom()
        self._fill_fonts()

    def _show_custom(self):
        on = self._style() == "custom"
        form = getattr(self, "_role_form", None)
        for w in getattr(self, "_custom_rows", ()):
            if isinstance(form, QFormLayout):
                form.setRowVisible(w, on)
            else:
                w.setVisible(on)

    def open_font_library(self):
        """字型管理庫（font-library §3）。"""
        from karastella_qt.fontlib_dialog import FontLibraryDialog
        from karastella_qt.render.style import sweep_colors

        table = getattr(self.lyr, "fonts", None)
        skin_fonts = getattr(self.lyr, "skin_fonts", None)
        dlg = FontLibraryDialog(self, self.lyr.settings, usage=table.usage() if table is not None else None,
                                colors=sweep_colors(self.value("overlay.sweep_colors")),
                                skin_families=getattr(skin_fonts, "families", ()) if skin_fonts is not None else ())
        try:
            self.run_library(dlg)
        finally:
            dlg.deleteLater()
        self._fill_styles()
        self._fill_fonts()

    # 對話框怎麼顯示（測試換掉這一個）
    run_library = staticmethod(lambda d: d.exec())

    def glyphs_changed(self):
        """桌面歌詞剛發現某一種文字缺字：字型頁開著時重列（標出是哪一種）。"""
        if self.isVisible() and hasattr(self, "font_tree"):
            self._fill_fonts()

    def _fill_fonts(self):
        from karastella_qt import fontlib
        from karastella_qt.texts import code_text

        cur = self._selected()
        self.font_tree.clear()
        installed = set(self.lyr.fonts.installed) if getattr(self.lyr, "fonts", None) is not None else set()
        installed |= set(fontlib.library(self.lyr.settings).families())
        mine = self._font_map()
        missing = getattr(getattr(self.lyr, "fonts", None), "missing_glyphs", ())
        for code in SCRIPTS:
            fams = self._families(code)
            top = QTreeWidgetItem([script_names()[code], " → ".join([*fams, translate("LyricsSettings", "系統預設")])])
            top.setData(0, Qt.ItemDataRole.UserRole, (code, None))
            title = script_names()[code]
            if code in mine:
                title += translate("LyricsSettings", "（已覆寫）")
            if code in missing:
                # 清單裡每個字型都沒有的字，改用系統的字型顯示（lyrics-ui §5）
                title += translate("LyricsSettings", "（缺字）")
                top.setToolTip(0, code_text("overlay.glyph_missing", {"script": code}))
            top.setText(0, title)
            for i, f in enumerate(fams):
                note = "" if f in installed else translate("LyricsSettings", "（沒有安裝）")
                child = QTreeWidgetItem(["", f + note])
                child.setData(0, Qt.ItemDataRole.UserRole, (code, i))
                top.addChild(child)
            self.font_tree.addTopLevelItem(top)
            top.setExpanded(True)
            if cur is not None and cur[0] == code:
                self.font_tree.setCurrentItem(top.child(cur[1]) if cur[1] is not None and cur[1] < top.childCount() else top)
        self.font_tree.resizeColumnToContents(0)
        self._font_buttons()

    def _selected(self):
        item = self.font_tree.currentItem() if hasattr(self, "font_tree") else None
        return item.data(0, Qt.ItemDataRole.UserRole) if item is not None else None

    def _font_actions(self):
        acts = {}
        for key, text, slot in (
            ("change", translate("LyricsSettings", "變更字型…(&H)"), self._font_change),
            ("add", translate("LyricsSettings", "新增備用字型…(&A)"), self._font_add),
            ("remove", translate("LyricsSettings", "移除(&V)"), self._font_remove),
            ("up", translate("LyricsSettings", "上移(&P)"), lambda: self._font_move(-1)),
            ("down", translate("LyricsSettings", "下移(&N)"), lambda: self._font_move(1)),
            ("reset", translate("LyricsSettings", "重設為預設(&T)"), self._font_reset),
        ):
            a = QAction(text, self)
            a.setObjectName(f"fonts.{key}")
            a.triggered.connect(slot)
            acts[key] = a
        return acts

    def _font_buttons(self):
        sel = self._selected()
        a = self.font_actions
        on_font = sel is not None and sel[1] is not None
        fams = self._families(sel[0]) if sel is not None else []
        a["change"].setEnabled(on_font)
        a["add"].setEnabled(sel is not None and len(fams) < 16)
        a["remove"].setEnabled(on_font)
        a["up"].setEnabled(on_font and sel[1] > 0)
        a["down"].setEnabled(on_font and sel[1] < len(fams) - 1)
        a["reset"].setEnabled(sel is not None and sel[0] in self._font_map())

    def _font_menu(self, pos):
        """L4（lyrics-ui §11）：變更字型…／新增備用字型…／移除 ― 上移／下移 ― 重設為預設。"""
        self._font_buttons()
        m = QMenu(self)
        a = self.font_actions
        m.addAction(a["change"])
        m.addAction(a["add"])
        m.addAction(a["remove"])
        m.addSeparator()
        m.addAction(a["up"])
        m.addAction(a["down"])
        m.addSeparator()
        m.addAction(a["reset"])
        m.popup(self.font_tree.viewport().mapToGlobal(pos))
        return m

    def _set_families(self, code, fams, select=None):
        m = self._font_map()
        if fams is None:
            m.pop(code, None)
        else:
            m[code] = fams
        if self.value("overlay.font_style") != "custom":
            # 動了逐文字系統的表＝自訂（拿掉最後一項也不會跳回別的風格）
            self.change("overlay.font_style", "custom")
        self.change("overlay.script_font_map", m or None)
        self._fill_fonts()
        top = self.font_tree.topLevelItem(SCRIPTS.index(code))
        if select is not None and select < top.childCount():
            self.font_tree.setCurrentItem(top.child(select))
        else:
            self.font_tree.setCurrentItem(top)

    def _font_change(self):
        code, i = self._selected()
        fams = self._families(code)
        dlg = FontPicker(self, fams[i], self.lyr.settings, self.open_font_library)
        if dlg.exec() == QDialog.DialogCode.Accepted and dlg.value():
            fams[i] = dlg.value()
            self._set_families(code, list(dict.fromkeys(fams)), i)

    def _font_add(self):
        code, i = self._selected()
        fams = self._families(code)
        dlg = FontPicker(self, None, self.lyr.settings, self.open_font_library)
        if dlg.exec() == QDialog.DialogCode.Accepted and dlg.value() and dlg.value() not in fams:
            at = len(fams) if i is None else i + 1
            fams.insert(at, dlg.value())
            self._set_families(code, fams, at)

    def _font_remove(self):
        code, i = self._selected()
        fams = self._families(code)
        del fams[i]
        self._set_families(code, fams, min(i, len(fams) - 1) if fams else None)

    def _font_move(self, step):
        code, i = self._selected()
        fams = self._families(code)
        j = i + step
        fams[i], fams[j] = fams[j], fams[i]
        self._set_families(code, fams, j)

    def _font_reset(self):
        code, _i = self._selected()
        self._set_families(code, None)

    # ── 位置與螢幕

    # ── 樣式包（lyrics-ui §3.3、§3.6；右鍵 L3、L11、L12）

    def _page_about(self, page):
        """關於（和系統匣「關於 {lyrics}」同一份內容；頁裡沒有「確定」，用設定視窗自己的取消／確定）。"""
        from karastella_studio.about import AboutBody

        lyr = self.lyr
        handlers = {
            "licenses": getattr(lyr, "open_licenses", None),
            "privacy": getattr(lyr, "open_privacy", None),
        }
        col = QVBoxLayout(page)
        self.about = AboutBody(page, app="lyrics", handlers=handlers)
        col.addWidget(self.about)
        col.addStretch(1)

    def _page_skins(self, page):
        col = QVBoxLayout(page)
        lab = QLabel(translate("LyricsSettings", "樣式包(&K)："))
        col.addWidget(lab)
        self.skin_list = hinted(QListWidget())
        self.skin_list.setObjectName("lyricsSettings.skins")
        self.skin_list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.skin_list.customContextMenuRequested.connect(self._skin_menu)
        self.skin_list.currentRowChanged.connect(lambda _r: self._show_skin())
        self.skin_list.itemDoubleClicked.connect(lambda _i: self._skin_apply())
        lab.setBuddy(self.skin_list)
        col.addWidget(self.skin_list, 1)
        self.skin_info = QLabel()
        self.skin_info.setObjectName("lyricsSettings.skinInfo")
        self.skin_info.setWordWrap(True)
        self.skin_info.setTextFormat(Qt.TextFormat.PlainText)
        self.skin_info.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        col.addWidget(self.skin_info)
        self.skin_actions = {}
        row = QHBoxLayout()
        for key, text, slot in (
            ("apply", translate("LyricsSettings", "套用(&Y)"), self._skin_apply),
            ("import", translate("LyricsSettings", "匯入…(&I)"), self._skin_import),
            ("delete", translate("LyricsSettings", "刪除…(&D)"), self._skin_delete),
            ("folder", translate("LyricsSettings", "開啟所在資料夾(&F)"), self._skin_folder),
        ):
            a = QAction(text, self)
            a.setObjectName(f"skins.{key}")
            a.triggered.connect(slot)
            self.skin_actions[key] = a
            b = QPushButton(text)
            b.setObjectName(f"lyricsSettings.skins.{key}")
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: b.setEnabled(a.isEnabled()))
            if key != "apply" and not self.MANAGE_SKINS:
                # 樣式包資料夾是兩邊共用的：這裡只套用，管理到桌面歌詞設定
                b.hide()
            row.addWidget(b)
        row.addStretch(1)
        col.addLayout(row)
        if self.MANAGE_SKINS:
            # 不是按「確定」才生效的（lyrics-ui §1 的表）
            once = QLabel(translate("LyricsSettings", "匯入與刪除會立即生效，按「取消」也不會復原。"))
            once.setWordWrap(True)
            once.setForegroundRole(QPalette.ColorRole.PlaceholderText)
            col.addWidget(once)
        # 樣式包能設定的每一欄：名稱、目前的值、狀態（lyrics-ui §2「總覽」）；你設過的排在最前面
        lab2 = QLabel(translate("LyricsSettings", "樣式包可設定的欄位（已覆寫的排在前面）(&V)："))
        col.addWidget(lab2)
        self.override_list = hinted(QTreeWidget())
        self.override_list.setObjectName("lyricsSettings.overrides")
        self.override_list.setHeaderLabels([translate("LyricsSettings", "欄位"), translate("LyricsSettings", "目前的值"), translate("LyricsSettings", "狀態")])
        self.override_list.setRootIsDecorated(False)
        self.override_list.setUniformRowHeights(True)
        self.override_list.currentItemChanged.connect(lambda *_a: self._override_buttons())
        self.override_list.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.override_list.customContextMenuRequested.connect(self._override_menu)
        lab2.setBuddy(self.override_list)
        col.addWidget(self.override_list, 1)
        self.override_actions = {}
        for key, text, slot in (
            ("reset", translate("LyricsSettings", "改回樣式包(&R)"), self._override_reset),
            ("copy", translate("LyricsSettings", "複製(&C)"), self._override_copy),
        ):
            a = QAction(text, self)
            a.setObjectName(f"overrides.{key}")
            a.triggered.connect(slot)
            self.override_actions[key] = a
        reset_all = QPushButton(translate("LyricsSettings", "全部改回樣式包(&A)"))
        reset_all.setObjectName("lyricsSettings.overrides.resetAll")
        reset_all.setAutoDefault(False)
        reset_all.clicked.connect(self._override_reset_all)
        self.override_reset_all = reset_all
        one = QPushButton(self.override_actions["reset"].text())
        one.setObjectName("lyricsSettings.overrides.resetOne")
        one.setAutoDefault(False)
        one.clicked.connect(self.override_actions["reset"].trigger)
        self.override_actions["reset"].changed.connect(lambda b=one, a=self.override_actions["reset"]: b.setEnabled(a.isEnabled()))
        r2 = QHBoxLayout()
        r2.addWidget(one)
        r2.addWidget(reset_all)
        r2.addStretch(1)
        col.addLayout(r2)
        if self.MANAGE_SKINS:
            self._note_box(col, translate("LyricsSettings", "樣式包僅決定外觀；螢幕、位置、行為、熱鍵與時間偏移屬於您的個人設定，不受樣式包影響。您的樣式包存放在工作目錄的 skins/ 資料夾。"))
        else:
            self._note_box(col, translate("LyricsSettings", "樣式包和桌面歌詞共用同一個資料夾：要匯入或刪除，到桌面歌詞設定的「樣式包」頁。"))
        self._fill_skins()

    def _note_box(self, col, text):
        n = QLabel(text)
        n.setWordWrap(True)
        n.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(n)

    def _skin_current(self):
        from karastella_qt import skinpack

        return self.mine("overlay.skin") or skinpack.DEFAULT_ID

    def _fill_skins(self, select=None):
        from karastella_lyrics.app import isolate

        self.skin_entries = self.lyr.skin_list(fresh=True)
        cur = self._skin_current()
        want = select or (self.skin_list.currentItem().data(Qt.ItemDataRole.UserRole) if self.skin_list.currentItem() else cur)
        self.skin_list.clear()
        row = 0
        for i, e in enumerate(self.skin_entries):
            text = (e.name if e.builtin else isolate(e.name)) + (
                translate("LyricsSettings", "（內建）") if e.builtin else translate("LyricsSettings", "（您的）"))
            if e.id == cur:
                text += translate("LyricsSettings", "（目前）")
            if e.view is None:
                text += translate("LyricsSettings", "（無法使用）")
            self.skin_list.addItem(text)
            self.skin_list.item(i).setData(Qt.ItemDataRole.UserRole, e.id)
            if e.id == want:
                row = i
        self.skin_list.setCurrentRow(row)
        self._show_skin()
        self._fill_overrides()

    def _selected_skin(self):
        i = self.skin_list.currentRow() if hasattr(self, "skin_list") else -1
        entries = getattr(self, "skin_entries", [])
        return entries[i] if 0 <= i < len(entries) else None

    def _skin_text(self, e):
        """選到的樣式包的說明（名稱類照 PV-92 用隔離字元包起來；驗證不過的寫原因）。"""
        from karastella_qt.texts import code_text
        from PySide6.QtCore import QLocale

        from karastella_lyrics.app import isolate, visible_bidi

        if e.view is None:
            reason, _detail = e.error or ("", "")
            if reason == "not_found":
                return code_text("skin.not_found", {"skin": e.name})
            return code_text("skin.rejected", {"skin": e.name, "reason": reason})
        v = e.view
        lines = []
        if v.get("author"):
            lines.append(translate("LyricsSettings", "作者：{0}").format(isolate(v["author"])))
        if v.get("description"):
            lines.append(isolate(v["description"]))
        lines.append(translate("LyricsSettings", "{0} 個檔案，{1}").format(v.get("files", 0), QLocale().formattedDataSize(int(v.get("bytes", 0)))))
        fams = [isolate(f["family"]) for f in v.get("fonts") or []]
        if fams:
            lines.append(translate("LyricsSettings", "附的字型：{0}").format("、".join(fams)))
        if v.get("notes"):
            lines.append(translate("LyricsSettings", "略過 {0} 項（樣式包無法設定的鍵、值不正確的鍵、系統產生的檔案等）").format(len(v["notes"])))
        if not e.builtin:
            # 路徑類：雙向控制字元以可見符號顯示（PV-92；資料夾可能是你直接放進去的）
            lines.append(visible_bidi(str(e.folder)))
        return "\n".join(lines)

    def _show_skin(self):
        e = self._selected_skin()
        self.skin_info.setText(self._skin_text(e) if e is not None else "")
        a = self.skin_actions
        usable = self.lyr.workdir_path() is not None and self.MANAGE_SKINS
        a["apply"].setEnabled(e is not None and e.view is not None and e.id != self._skin_current())
        a["delete"].setEnabled(e is not None and not e.builtin and usable)
        a["import"].setEnabled(usable)
        a["folder"].setEnabled(e is not None and not e.builtin and e.folder.is_dir() and self.MANAGE_SKINS)

    def _skin_menu(self, pos):
        """L3：套用 ― 匯入…／刪除…（內建的停用） ― 開啟所在資料夾。"""
        item = self.skin_list.itemAt(pos)
        if item is not None:
            self.skin_list.setCurrentItem(item)
        self._show_skin()
        m = QMenu(self)
        a = self.skin_actions
        m.addAction(a["apply"])
        if self.MANAGE_SKINS:
            m.addSeparator()
            m.addAction(a["import"])
            m.addAction(a["delete"])
            m.addSeparator()
            m.addAction(a["folder"])
        m.popup(self.skin_list.viewport().mapToGlobal(pos))
        return m

    def _skin_apply(self):
        """套用選到的：先預覽（保留你的覆寫）；按「確定」時你有覆寫過才問一次要不要保留（lyrics-ui §3.3）。"""
        e = self._selected_skin()
        if e is None or e.view is None:
            return
        self.change("overlay.skin", e.id)
        self._refresh_after_skin()
        self._fill_skins(e.id)

    def _refresh_after_skin(self):
        for f in (self._show_role, self._show_sweep, self._fill_fonts, self._show_singer_colors):
            try:
                f()
            except AttributeError:
                pass
        # 「顯示」「位置與螢幕」頁上樣式包能設定的欄位：照新的樣式包（你沒改過的）重設畫面上的值
        for key in SKIN_KEYS:
            w = self.widgets.get(key)
            if w is None:
                continue
            v = self.value(key)
            v = self.defaults.get(key) if v is None else v
            w.blockSignals(True)
            if isinstance(w, QComboBox):
                i = w.findData(v)
                w.setCurrentIndex(max(i, 0))
            elif isinstance(v, int) and not isinstance(v, bool):
                w.setValue(v)
            w.blockSignals(False)
        self._show_states()

    def pick_skin_folder(self):
        """選要匯入的資料夾（作業系統的對話框；測試換掉這一個）。"""

        p = filedlg.folder_pick(self, title=translate("LyricsSettings", "匯入樣式包"), client_guid=SKIN_GUID)
        return None if p is None else str(p)

    def _skin_import(self):
        """匯入（lyrics-ui §3.6）：選資料夾 → 唯讀驗證（不複製任何東西）→ 顯示結果 → 經沙箱複製到 skins/ → 載入。"""
        import json
        from pathlib import Path

        import karastella
        from karastella_qt import skinpack

        wd = self.lyr.workdir_path()
        src = self.pick_skin_folder()
        if not src or wd is None:
            return None
        try:
            skin = karastella.skin_load(Path(src), self.lyr.skin_fonts.installed())
            view = json.loads(skin.view())
            entry = skinpack.Entry(Path(src).name, Path(src), False, view=view, skin=skin)
            error = None
        except karastella.SkinRejected as ex:
            entry = skinpack.Entry(Path(src).name, Path(src), False, error=(ex.args + ("", ""))[:2])
            error = entry.error
        folder = skinpack.folder_name(Path(src).name)
        dlg = SkinImport(self, entry, folder, self.skin_entries)
        if error is not None or dlg.exec() != QDialog.DialogCode.Accepted:
            if error is not None:
                dlg.exec()
            return None
        folder, replace = dlg.folder, dlg.replace
        self.lyr.importing_skin = True
        if replace:
            self.lyr.unwatch_skin()
        try:
            skin.install(Path(wd), folder, replace, self.lyr.config_dir)
        except karastella.SaveFailed as ex:
            from karastella_qt.texts import code_text

            code = ex.args[0] if ex.args else "io.write_failed"
            self.message.setText(code_text(code, {"path": str(Path(wd) / "skins" / folder)}))
            return None
        finally:
            self.lyr.importing_skin = False
        if replace and self._skin_current() == folder:
            self.lyr.reload_skin()
        else:
            self.lyr._watch_skin()
        self._fill_skins(folder)
        return folder

    def _skin_delete(self):
        """刪除（lyrics-ui §3.6）：先確認、寫明無法復原；刪掉的是目前套用的 → 改用內建預設並提示。不要求驗證通過。"""
        from pathlib import Path

        import karastella
        from karastella_qt import skinpack

        from karastella_lyrics.app import isolate

        e = self._selected_skin()
        wd = self.lyr.workdir_path()
        if e is None or e.builtin or wd is None:
            return False
        box = QMessageBox(QMessageBox.Icon.Warning, translate("LyricsSettings", "刪除樣式包"),
                          translate("LyricsSettings", "要刪除樣式包 {0} 嗎？整個資料夾將會刪除，且無法復原。").format(isolate(e.name)), parent=self)
        box.setTextFormat(Qt.TextFormat.PlainText)
        yes = box.addButton(translate("LyricsSettings", "刪除(&D)"), QMessageBox.ButtonRole.DestructiveRole)
        box.addButton(translate("LyricsSettings", "取消"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(QMessageBox.StandardButton.NoButton)
        if not self.confirm(box, yes):
            return False
        self.lyr.unwatch_skin()
        try:
            karastella.skin_remove(Path(wd), e.folder.name, self.lyr.config_dir)
        except karastella.SaveFailed as ex:
            from karastella_qt.texts import code_text

            code = ex.args[0] if ex.args else "io.write_failed"
            self.message.setText(code_text(code, {"path": str(e.folder)}))
            self.lyr._watch_skin()
            return False
        if self._skin_current() == e.id:
            self.change("overlay.skin", skinpack.DEFAULT_ID)
            self.message.setText(translate("LyricsSettings", "已刪除目前套用的樣式包：改用內建的 KTV 經典。"))
            self._refresh_after_skin()
        self.lyr._watch_skin()
        self._fill_skins()
        return True

    def confirm(self, box, yes):
        """問一次（測試換掉這一個）。"""
        box.exec()
        return box.clickedButton() is yes

    def _skin_folder(self):
        e = self._selected_skin()
        if e is not None and not e.builtin:
            open_folder(e.folder)

    # 覆寫總覽（L11）

    def skin_fields(self):
        """樣式包能設定的每一欄：[(設定鍵, 名稱, 目前的值, 狀態)]。你設過的排在最前面，其餘照各頁的順序（lyrics-ui §2「總覽」）。"""
        from karastella_qt.render.singers import plate_ruby_labels

        none = translate("Recent", "（沒有）")
        rows = []

        def add(key, name, value):
            rows.append((key, name, value, self._state_text(key)))

        def shown(key):
            w = self.widgets.get(key)
            if isinstance(w, QComboBox):
                return w.currentText()
            if isinstance(w, QSpinBox):
                return w.text()
            v = self.value(key)
            return "—" if v is None else str(v)

        for key in ("overlay.opacity", "overlay.align", "overlay.sweep_easing", "overlay.line_flow", "overlay.part_style", "overlay.emphasis_style"):
            if key in self.labels:
                add(key, self.labels[key], shown(key))
        if "overlay.singer_chorus_color" in self.labels:
            add("overlay.singer_chorus_color", self.labels["overlay.singer_chorus_color"], self.chorus_button.text())
        eff = self._effective_roles()
        names = role_names()
        scales = plate_ruby_labels()
        for r in ROLES:
            e = eff[r]
            fields = [
                ("size", translate("LyricsSettings", "字級(&Z)："), f"{round(e['size'])} px"),
                ("weight", translate("LyricsSettings", "字重(&W)："), self.weight_box.itemText(WEIGHTS.index(e["weight"])) if e["weight"] in WEIGHTS else str(e["weight"])),
            ]
            if r != "singer":
                fields += [
                    ("color", translate("LyricsSettings", "顏色(&K)："), e["color"] or self._sweep()[0]),
                    ("letter_spacing", translate("LyricsSettings", "字距(&G)："), f"{e['letter_spacing']:g} px"),
                ]
            fields += [
                ("outline", translate("LyricsSettings", "外框(&E)"), e["outline"] or none),
                ("outline_width", translate("LyricsSettings", "外框粗細"), f"{e.get('outline_width', 0.0):g} px"),
                ("shadow", translate("LyricsSettings", "陰影(&B)"), e["shadow"] or none),
                ("shadow_alpha", translate("LyricsSettings", "陰影的不透明度"), f"{int(e['shadow_alpha'])} %"),
                ("shadow_dx", translate("LyricsSettings", "陰影往右移"), f"{int(e['shadow_dx'])} px"),
                ("shadow_dy", translate("LyricsSettings", "陰影往下移"), f"{int(e['shadow_dy'])} px"),
            ]
            if r == "singer":
                now = e.get("ruby_scale", 0.55)
                fields.append(("ruby_scale", translate("LyricsSettings", "讀音大小(&Y)："), min(scales, key=lambda x: abs(x[0] - now))[1]))
            for f, label, value in fields:
                add(f"overlay.fonts.{r}.{f}", f"{names[r]}・{plain_label(label)}", value)
        for which, value in zip(("unsung", "sung"), self._sweep(), strict=True):
            add(f"overlay.sweep_colors.{which}", self.labels[f"overlay.sweep_colors.{which}"], value)
        font = translate("LyricsSettings", "字型")
        for code, name in script_names().items():
            add(f"overlay.script_font_map.{code}", f"{font}・{name}", " → ".join([*self._families(code), translate("LyricsSettings", "系統預設")]))
        for f in ("anchor", "margin", "max_width", "line_spacing"):
            key = f"overlay.layout.{f}"
            if key in self.labels:
                add(key, self.labels[key], shown(key))
        # 視窗樣式的背景色沒有自己的欄位：你（在設定檔裡）或樣式包設了才列
        if self.value("overlay.window_background") is not None:
            add("overlay.window_background", translate("LyricsSettings", "視窗樣式的背景色"), str(self.value("overlay.window_background")))
        # 色盤也沒有欄位：樣式包（或你在設定檔裡）設了才列
        palette = self.value("overlay.singer_palette")
        if isinstance(palette, list) and palette:
            add("overlay.singer_palette", translate("LyricsSettings", "演唱者的色盤"), " ".join(str(c) for c in palette))
        return sorted(rows, key=lambda x: not self._is_mine(x[0]))

    def overrides(self):
        """你的覆寫：[(設定鍵, 值)]——只列樣式包能設定的欄位。"""
        out = []
        for k in ("sweep_colors", "align", "sweep_easing", "line_flow", "part_style", "emphasis_style", "singer_chorus_color", "window_background",
                  "opacity", "script_font_map"):
            v = self.mine(f"overlay.{k}")
            if v is None:
                continue
            if isinstance(v, dict):
                out.extend((f"overlay.{k}.{sub}", x) for sub, x in v.items())
            else:
                out.append((f"overlay.{k}", v))
        for r in ROLES:
            out.extend((f"overlay.fonts.{r}.{f}", x) for f, x in self._role_value(r).items())
        for f in ("anchor", "margin", "max_width", "line_spacing"):
            v = self.mine(f"overlay.layout.{f}")
            if v is not None:
                out.append((f"overlay.layout.{f}", v))
        return out

    def _fill_overrides(self):
        if not hasattr(self, "override_list") or "overlay.sweep_colors.sung" not in self.labels:
            return
        item = self.override_list.currentItem()
        keep = self.override_keys[self.override_list.indexOfTopLevelItem(item)] if item is not None else None
        self.override_list.clear()
        self.override_keys = []
        for key, name, value, state in self.skin_fields():
            it = QTreeWidgetItem([name, value, state])
            it.setToolTip(1, value)
            if self._is_mine(key):
                font = it.font(0)
                font.setBold(True)
                it.setFont(0, font)
            self.override_list.addTopLevelItem(it)
            self.override_keys.append(key)
        for i in range(3):
            self.override_list.resizeColumnToContents(i)
        # 很長的值（字型的順序）不把狀態擠到畫面外；整串看提示
        self.override_list.setColumnWidth(1, min(self.override_list.columnWidth(1), 240))
        if keep in self.override_keys:
            self.override_list.setCurrentItem(self.override_list.topLevelItem(self.override_keys.index(keep)))
        self.override_reset_all.setEnabled(bool(self.overrides()))
        self._override_buttons()

    def _override_row(self):
        item = self.override_list.currentItem()
        return self.override_list.indexOfTopLevelItem(item) if item is not None else -1

    def _override_buttons(self):
        i = self._override_row()
        on = 0 <= i < len(self.override_keys)
        self.override_actions["reset"].setEnabled(on and self._is_mine(self.override_keys[i]))
        self.override_actions["copy"].setEnabled(on)

    def _override_menu(self, pos):
        """L11：改回樣式包 ― 複製。"""
        item = self.override_list.itemAt(pos)
        if item is not None:
            self.override_list.setCurrentItem(item)
        self._override_buttons()
        m = QMenu(self)
        m.addAction(self.override_actions["reset"])
        m.addSeparator()
        m.addAction(self.override_actions["copy"])
        m.popup(self.override_list.viewport().mapToGlobal(pos))
        return m

    def _reset_key(self, key):
        """改回樣式包：拿掉你的那一項。角色欄位與字型表的一種文字是表格裡的一格，整張表重寫。"""
        parts = key.split(".")
        if parts[1] == "fonts" and len(parts) == 4:
            role, field = parts[2], parts[3]
            cur = self._role_value(role)
            cur.pop(field, None)
            self.change(f"overlay.fonts.{role}", cur or None)
        elif len(parts) == 3 and parts[1] in ("sweep_colors", "script_font_map"):
            cur = self.mine(f"overlay.{parts[1]}")
            cur = dict(cur) if isinstance(cur, dict) else {}
            cur.pop(parts[2], None)
            self.change(f"overlay.{parts[1]}", cur or None)
        else:
            self.change(key, None)

    def _override_reset(self):
        i = self._override_row()
        if 0 <= i < len(self.override_keys):
            self._reset_key(self.override_keys[i])
            self._refresh_after_skin()
            self._fill_overrides()

    def _override_reset_all(self):
        for key, _value in self.overrides():
            self._reset_key(key)
        self._refresh_after_skin()
        self._fill_overrides()

    def _override_copy(self):
        item = self.override_list.currentItem()
        if item is not None:
            QApplication.clipboard().setText(f"{item.text(0)} = {item.text(1)}")

    def _page_position(self, page):
        from PySide6.QtGui import QGuiApplication

        from karastella_lyrics.overlay import ANCHORS, DEFAULT_ANCHOR, LINE_SPACING_PX, MARGIN_PX, MAX_WIDTH_PX, screen_id

        form = self._form(page)
        names = {
            "top_left": translate("LyricsSettings", "左上"), "top": translate("LyricsSettings", "上方置中"),
            "top_right": translate("LyricsSettings", "右上"), "left": translate("LyricsSettings", "左側置中"),
            "center": translate("LyricsSettings", "正中間"), "right": translate("LyricsSettings", "右側置中"),
            "bottom_left": translate("LyricsSettings", "左下"), "bottom": translate("LyricsSettings", "下方置中"),
            "bottom_right": translate("LyricsSettings", "右下"),
        }
        box = self._enum(form, "overlay.layout.anchor", translate("LyricsSettings", "錨點(&A)："), [(a, names[a]) for a in ANCHORS])
        self.defaults["overlay.layout.anchor"] = DEFAULT_ANCHOR
        if box.currentData() != (self.value("overlay.layout.anchor") or DEFAULT_ANCHOR):
            box.blockSignals(True)
            box.setCurrentIndex(ANCHORS.index(DEFAULT_ANCHOR))
            box.blockSignals(False)
        for key, label, default, step in (
            ("overlay.layout.margin", translate("LyricsSettings", "邊距(&M)："), MARGIN_PX, 4),
            ("overlay.layout.max_width", translate("LyricsSettings", "最大寬度(&W)："), MAX_WIDTH_PX, 20),
            ("overlay.layout.line_spacing", translate("LyricsSettings", "行距(&L)："), LINE_SPACING_PX, 1),
        ):
            lo, hi = LAYOUT_RANGES[key.rsplit(".", 1)[1]]
            self.defaults[key] = default
            w = self._int(form, key, label, lo, hi, " px", step)
            if not isinstance(self.value(key), int):
                w.blockSignals(True)
                w.setValue(default)
                w.blockSignals(False)
        self.monitor_box = QComboBox()
        self.monitor_box.setObjectName("lyricsSettings.overlay.layout.monitor")
        self.monitor_box.addItem(translate("LyricsSettings", "主螢幕"), "")
        for s in QGuiApplication.screens():
            label = s.name() if not s.model() else f"{s.model()} ({s.name()})"
            self.monitor_box.addItem(label, screen_id(s))
        want = self.value("overlay.layout.monitor") or ""
        i = self.monitor_box.findData(want)
        self.monitor_box.setCurrentIndex(max(0, i))
        self.monitor_box.currentIndexChanged.connect(lambda _i: self.change("overlay.layout.monitor", self.monitor_box.currentData() or None))
        self._row(form, translate("LyricsSettings", "顯示在哪個螢幕(&S)："), self.monitor_box)
        self._note(form, translate("LyricsSettings", "依螢幕的名稱與型號記住，不依連接順序；更換連接的螢幕後仍可找回。找不到時使用主螢幕。"))
        back = QPushButton(translate("LyricsSettings", "回到錨點位置(&B)"))
        back.setObjectName("lyricsSettings.layout.back")
        back.setAutoDefault(False)
        back.clicked.connect(self.back_to_anchor)
        form.addRow(back)
        self._note(form, translate("LyricsSettings", "在互動模式拖移過的位置會依螢幕記住，優先於錨點與邊距；「回到錨點位置」會移除此螢幕記住的位置。"))

    def back_to_anchor(self):
        from karastella_lyrics.overlay import screen_id

        s = self.lyr.overlay.target_screen()
        pos = self.value("overlay.layout.positions")
        pos = dict(pos) if isinstance(pos, dict) else {}
        pos.pop(screen_id(s), None)
        self.change("overlay.layout.positions", pos or None)

    # ── 行為、時間、一般

    def _page_behavior(self, page):
        form = self._form(page)
        self._bool(form, "overlay.click_through", translate("LyricsSettings", "滑鼠穿透(&T)"))
        self._note(form, translate("LyricsSettings", "僅於透明 KTV 有作用。關閉時可直接以滑鼠拖移桌面歌詞、按右鍵開啟選單，但無法操作歌詞下方的視窗。"))
        w = self._int(form, "overlay.interactive_timeout_s", translate("LyricsSettings", "互動模式閒置多久回到穿透(&I)："), 0, 600, translate("LyricsSettings", " 秒"), 5)
        w.setSpecialValueText(translate("LyricsSettings", "不自動結束"))
        self._note(form, translate("LyricsSettings", "互動模式可拖移桌面歌詞；設定秒數時，閒置超過該時間即恢復滑鼠穿透。不自動結束時，請按 Esc 或從選單結束。"))
        # 系統匣圖示的左鍵與連按兩下
        from karastella_lyrics import menus

        self._enum(form, "overlay.tray_left_click", translate("LyricsSettings", "按一下系統匣圖示(&L)："), menus.tray_clicks(translate, "toggle_visible"))
        self._enum(form, "overlay.tray_double_click", translate("LyricsSettings", "連按兩下系統匣圖示(&D)："), menus.tray_clicks(translate, "panel"))
        self._note(form, translate("LyricsSettings", "按右鍵一律開啟選單。連按兩下設為「不做事」時，按一下會立即反應；設定動作時，按一下需等系統的連按間隔過後才會反應。"))

    def _page_time(self, page):
        form = self._form(page)
        self._int(form, "overlay.offset_ms", translate("LyricsSettings", "全域時間偏移(&O)："), -10000, 10000, " ms", 10)
        self._note(form, translate("LyricsSettings", "正值＝歌詞延後出現，負值＝提早出現；不會修改歌詞檔。只有個別歌曲偏移時，請使用系統匣的「時間微調」（換曲時歸零），或在 Studio 修改歌詞檔。"))
        self._note(form, translate("LyricsSettings", "更換輸出裝置（喇叭、耳機）後聲音較晚時，亦可在此處補償。"))

    # ── 熱鍵

    def _page_hotkeys(self, page):
        from karastella_lyrics.hotkeys import NAMES

        form = self._form(page)
        labels = {
            "visible": translate("LyricsSettings", "顯示桌面歌詞(&V)："),
            "interactive": translate("LyricsSettings", "互動模式(&I)："),
            "adjust_plus10": translate("LyricsSettings", "時間微調 +10 ms(&P)："),
            "adjust_minus10": translate("LyricsSettings", "時間微調 −10 ms(&M)："),
            "adjust_reset": translate("LyricsSettings", "時間微調歸零(&R)："),
            "align": translate("LyricsSettings", "按一下對齊(&A)："),
            "menu": translate("LyricsSettings", "叫出桌面歌詞選單(&U)："),
        }
        self.recorders = {}
        self.hotkey_state = {}
        for name in NAMES:
            rec = KeyRecorder()
            rec.setObjectName(f"lyricsSettings.hotkey.{name}")
            from karastella_lyrics.hotkeys import DEFAULTS

            mine = self.value("overlay.hotkeys")
            text = mine.get(name) if isinstance(mine, dict) and name in mine else DEFAULTS.get(name)
            if isinstance(text, str):
                from PySide6.QtGui import QKeySequence

                rec.setKeySequence(QKeySequence.fromString(text, QKeySequence.SequenceFormat.PortableText))
            rec.recorded.connect(lambda t, n=name: self._hotkey_recorded(n, t))
            # L7：欄位本身（裡面的輸入框不另外給選單，交給欄位）
            for child in rec.findChildren(QLineEdit):
                child.setContextMenuPolicy(Qt.ContextMenuPolicy.NoContextMenu)
            rec.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
            rec.customContextMenuRequested.connect(lambda pos, n=name: self._hotkey_menu(n, pos))
            state = QLabel()
            state.setObjectName(f"lyricsSettings.hotkey.{name}.state")
            clear = QPushButton(translate("LyricsSettings", "清除"))
            clear.setObjectName(f"lyricsSettings.hotkey.{name}.clear")
            clear.setAutoDefault(False)
            clear.clicked.connect(lambda _c=False, n=name: self._hotkey_recorded(n, ""))
            self.recorders[name] = rec
            self.hotkey_state[name] = state
            self._row(form, labels[name], self._line(rec, clear, state))
        self._note(form, translate("LyricsSettings", "預設不指派。按一下欄位後再按下要使用的組合鍵（至少包含 Ctrl、Alt、Shift 或 Win 其中之一；F1～F24 可單獨使用）；錄製完成即向系統註冊並顯示結果。按 Esc 可取消本次錄製。"))
        self._note(form, translate("LyricsSettings", "「叫出桌面歌詞選單」預設為 Ctrl+Alt+Shift+L：檔案總管異常終止或系統匣圖示消失時，可用它叫出選單或結束桌面歌詞。"))
        self._show_hotkeys()

    def _hotkey_menu(self, name, pos):
        """L7：錄製／清除 ― 重設為預設（預設是不指派）。"""
        rec = self.recorders[name]
        m = QMenu(self)
        r = m.addAction(translate("LyricsSettings", "錄製(&R)"))
        r.setObjectName("hotkey.record")
        r.triggered.connect(lambda: rec.setFocus(Qt.FocusReason.OtherFocusReason))
        c = m.addAction(translate("LyricsSettings", "清除(&C)"))
        c.setObjectName("hotkey.clear")
        c.setEnabled(not rec.keySequence().isEmpty())
        c.triggered.connect(lambda: self._hotkey_recorded(name, ""))
        m.addSeparator()
        d = m.addAction(translate("LyricsSettings", "重設為預設(&D)"))
        d.setObjectName("hotkey.default")
        d.setEnabled(self.mine(f"overlay.hotkeys.{name}") is not None)
        d.triggered.connect(lambda: self._hotkey_default(name))
        m.popup(rec.mapToGlobal(pos))
        return m

    def _hotkey_default(self, name):
        """拿掉你的指派：有預設的（叫出選單）回到預設的組合，其他沒有指派。"""
        from karastella_lyrics.hotkeys import DEFAULTS

        rec = self.recorders[name]
        rec.setKeySequence(QKeySequence.fromString(DEFAULTS.get(name, ""), QKeySequence.SequenceFormat.PortableText))
        rec._before = rec.keySequence()
        self.change(f"overlay.hotkeys.{name}", None)
        self._show_hotkeys()

    def _hotkey_recorded(self, name, text):
        from karastella_lyrics.hotkeys import DEFAULTS

        if not text:
            self.recorders[name].clear()
        # 有預設的（叫出選單）清除時寫空字串：你明確不要，不再套預設
        self.change(f"overlay.hotkeys.{name}", text or ("" if name in DEFAULTS else None))
        self._show_hotkeys()

    def _show_hotkeys(self):
        status = self.lyr.hotkeys.status
        texts = {
            "ok": translate("LyricsSettings", "已註冊"),
            "none": translate("LyricsSettings", "沒有指派"),
            "taken": translate("LyricsSettings", "被其他程式佔用"),
            "invalid": translate("LyricsSettings", "此按鍵無法作為熱鍵"),
            "unsupported": translate("LyricsSettings", "這個平台還不支援全域熱鍵"),
        }
        for name, lab in self.hotkey_state.items():
            s = status.get(name, "none")
            lab.setText(texts.get(s, translate("LyricsSettings", "註冊失敗（{0}）").format(s)))

    # ── 歌詞探索

    def layer_names(self):
        return {
            "workdir": translate("LyricsSettings", "工作目錄"),
            "sidecar": translate("LyricsSettings", "音檔旁（同名）"),
            "folder": translate("LyricsSettings", "歌詞資料夾"),
            "embedded": translate("LyricsSettings", "內嵌歌詞"),
        }

    def _page_discovery(self, page):
        from PySide6.QtWidgets import QListWidgetItem

        form = self._form(page)
        form.addRow(QLabel(translate("LyricsSettings", "歌詞的搜尋順序（僅搜尋已勾選的項目；順序較前者優先）：")))
        self.layers = hinted(QListWidget())
        self.layers.setObjectName("lyricsSettings.discovery.order")
        order = self.value("discovery.order")
        order = [x for x in order if x in LAYERS] if isinstance(order, list) else list(LAYERS)
        for key in [*order, *[x for x in LAYERS if x not in order]]:
            item = QListWidgetItem(self.layer_names()[key])
            item.setData(Qt.ItemDataRole.UserRole, key)
            item.setFlags(item.flags() | Qt.ItemFlag.ItemIsUserCheckable)
            item.setCheckState(Qt.CheckState.Checked if key in order else Qt.CheckState.Unchecked)
            self.layers.addItem(item)
        self.layers.setFixedHeight(self.layers.sizeHintForRow(0) * 4 + 8)
        self.layers.itemChanged.connect(lambda _i: self._layers_changed())
        self.layers.setDragDropMode(QAbstractItemView.DragDropMode.InternalMove)
        self.layers.model().rowsMoved.connect(lambda *_a: self._layers_changed())
        form.addRow(self.layers)
        up = QPushButton(translate("LyricsSettings", "上移(&U)"))
        up.setObjectName("lyricsSettings.discovery.up")
        down = QPushButton(translate("LyricsSettings", "下移(&D)"))
        down.setObjectName("lyricsSettings.discovery.down")
        for b, step in ((up, -1), (down, 1)):
            b.setAutoDefault(False)
            b.clicked.connect(lambda _c=False, s=step: self._move_layer(s))
        form.addRow(self._line(up, down))
        self.layers.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.layers.customContextMenuRequested.connect(self._layers_menu)
        self._note(form, translate("LyricsSettings", "工作目錄僅搜尋最上層；請在 Studio 變更工作目錄。"))
        form.addRow(QLabel(translate("LyricsSettings", "歌詞資料夾：")))
        self.folders = hinted(QTreeWidget())
        self.folders.setObjectName("lyricsSettings.discovery.folders")
        self.folders.setHeaderLabels([translate("LyricsSettings", "資料夾"), translate("LyricsSettings", "含子資料夾")])
        self.folders.setRootIsDecorated(False)
        self.folders.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.folders.customContextMenuRequested.connect(self._folder_menu)
        form.addRow(self.folders)
        self.folder_actions = {}
        for key, text, slot in (
            ("add", translate("LyricsSettings", "新增…(&A)"), self._folder_add),
            ("recursive", translate("LyricsSettings", "含子資料夾(&S)"), self._folder_recursive),
            ("remove", translate("LyricsSettings", "移除(&V)"), self._folder_remove),
        ):
            a = QAction(text, self)
            a.setObjectName(f"folders.{key}")
            a.triggered.connect(slot)
            self.folder_actions[key] = a
        self.folder_actions["recursive"].setCheckable(True)
        row = []
        for a in self.folder_actions.values():
            b = QPushButton(a.text())
            b.setObjectName("lyricsSettings.button." + a.objectName())
            b.setAutoDefault(False)
            b.clicked.connect(a.trigger)
            a.changed.connect(lambda b=b, a=a: b.setEnabled(a.isEnabled()))
            row.append(b)
        form.addRow(self._line(*row))
        self._note(form, translate("LyricsSettings", "不跟隨捷徑、符號連結與 junction。"))
        self._fill_folders()
        self.folders.currentItemChanged.connect(lambda *_a: self._folder_buttons())
        self._bool(form, "discovery.fuzzy_match", translate("LyricsSettings", "模糊比對檔名(&F)"))
        self._note(form, translate("LyricsSettings", "找不到完全相同的檔名時，會忽略括號內的註記與語言、版本等後綴再比對一次（大小寫、全形半形與多餘的空白原本就不區分）。"))

    def _layers_menu(self, pos):
        """L5：上移／下移 ― 啟用 ☑。"""
        i = self.layers.currentRow()
        m = QMenu(self)
        up = m.addAction(translate("LyricsSettings", "上移(&U)"))
        up.setObjectName("layers.up")
        up.setEnabled(i > 0)
        up.triggered.connect(lambda: self._move_layer(-1))
        down = m.addAction(translate("LyricsSettings", "下移(&D)"))
        down.setObjectName("layers.down")
        down.setEnabled(0 <= i < self.layers.count() - 1)
        down.triggered.connect(lambda: self._move_layer(1))
        m.addSeparator()
        en = m.addAction(translate("LyricsSettings", "啟用(&E)"))
        en.setObjectName("layers.enable")
        en.setCheckable(True)
        item = self.layers.item(i) if i >= 0 else None
        en.setEnabled(item is not None)
        en.setChecked(item is not None and item.checkState() == Qt.CheckState.Checked)
        en.toggled.connect(lambda on: item.setCheckState(Qt.CheckState.Checked if on else Qt.CheckState.Unchecked) if item is not None else None)
        m.popup(self.layers.viewport().mapToGlobal(pos))
        return m

    def _layers_changed(self):
        order = []
        for i in range(self.layers.count()):
            item = self.layers.item(i)
            if item.checkState() == Qt.CheckState.Checked:
                order.append(item.data(Qt.ItemDataRole.UserRole))
        self.change("discovery.order", order)

    def _move_layer(self, step):
        i = self.layers.currentRow()
        j = i + step
        if i < 0 or not 0 <= j < self.layers.count():
            return
        item = self.layers.takeItem(i)
        self.layers.insertItem(j, item)
        self.layers.setCurrentRow(j)
        self._layers_changed()

    def _folder_list(self):
        v = self.value("discovery.lyric_folders")
        out = []
        for f in v if isinstance(v, list) else []:
            if isinstance(f, dict) and isinstance(f.get("path"), str):
                out.append({"path": f["path"], "recursive": bool(f.get("recursive", False))})
        return out

    def _fill_folders(self, select=None):
        self.folders.clear()
        for f in self._folder_list():
            item = QTreeWidgetItem([f["path"], translate("LyricsSettings", "是") if f["recursive"] else ""])
            self.folders.addTopLevelItem(item)
        self.folders.resizeColumnToContents(0)
        if select is not None and 0 <= select < self.folders.topLevelItemCount():
            self.folders.setCurrentItem(self.folders.topLevelItem(select))
        self._folder_buttons()

    def _folder_index(self):
        item = self.folders.currentItem()
        return self.folders.indexOfTopLevelItem(item) if item is not None else -1

    def _folder_buttons(self):
        i = self._folder_index()
        lst = self._folder_list()
        a = self.folder_actions
        a["add"].setEnabled(True)  # 歌詞資料夾不限個數
        a["remove"].setEnabled(i >= 0)
        a["recursive"].setEnabled(i >= 0)
        a["recursive"].setChecked(i >= 0 and lst[i]["recursive"])

    def _folder_menu(self, pos):
        """L6：新增…／移除 ― 上移／下移 ― 含子資料夾 ☑ ― 開啟所在資料夾。"""
        self._folder_buttons()
        i = self._folder_index()
        n = len(self._folder_list())
        a = self.folder_actions
        m = QMenu(self)
        m.addAction(a["add"])
        m.addAction(a["remove"])
        m.addSeparator()
        up = m.addAction(translate("LyricsSettings", "上移(&U)"))
        up.setObjectName("folders.up")
        up.setEnabled(i > 0)
        up.triggered.connect(lambda: self._folder_move(-1))
        down = m.addAction(translate("LyricsSettings", "下移(&D)"))
        down.setObjectName("folders.down")
        down.setEnabled(0 <= i < n - 1)
        down.triggered.connect(lambda: self._folder_move(1))
        m.addSeparator()
        m.addAction(a["recursive"])
        m.addSeparator()
        op = m.addAction(translate("LyricsSettings", "開啟所在資料夾(&O)"))
        op.setObjectName("folders.open")
        op.setEnabled(i >= 0)
        op.triggered.connect(lambda: open_folder(self._folder_list()[i]["path"]) if i >= 0 else None)
        m.popup(self.folders.viewport().mapToGlobal(pos))
        return m

    def _folder_move(self, step):
        i = self._folder_index()
        lst = self._folder_list()
        j = i + step
        if i < 0 or not 0 <= j < len(lst):
            return
        lst[i], lst[j] = lst[j], lst[i]
        self._set_folders(lst, j)

    def _set_folders(self, lst, select=None):
        self.change("discovery.lyric_folders", lst)
        self._fill_folders(select)

    def pick_folder(self):
        """選資料夾（作業系統的對話框；測試換掉這一個）。"""

        p = filedlg.folder_pick(self, title=translate("LyricsSettings", "加入歌詞資料夾"), client_guid=FOLDER_GUID)
        return None if p is None else str(p)

    def _folder_add(self):
        p = self.pick_folder()
        lst = self._folder_list()
        if not p or any(f["path"].casefold() == p.casefold() for f in lst):
            return
        lst.append({"path": p, "recursive": False})
        self._set_folders(lst, len(lst) - 1)

    def _folder_recursive(self):
        i = self._folder_index()
        if i < 0:
            return
        lst = self._folder_list()
        lst[i]["recursive"] = not lst[i]["recursive"]
        self._set_folders(lst, i)

    def _folder_remove(self):
        i = self._folder_index()
        if i < 0:
            return
        lst = self._folder_list()
        del lst[i]
        self._set_folders(lst, min(i, len(lst) - 1))

    # ── 播放器

    def _page_players(self, page):
        form = self._form(page)
        form.addRow(QLabel(translate("LyricsSettings", "播放器的連線狀態：")))
        self.player_tree = hinted(QTreeWidget())
        self.player_tree.setObjectName("lyricsSettings.players")
        self.player_tree.setHeaderLabels([
            translate("LyricsSettings", "播放器"), translate("LyricsSettings", "狀態"),
            translate("LyricsSettings", "播放器版本"), translate("LyricsSettings", "外掛版本"),
        ])
        self.player_tree.setRootIsDecorated(False)
        self.player_tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.player_tree.customContextMenuRequested.connect(self._players_menu)
        form.addRow(self.player_tree)
        self.source_box = QComboBox()
        self.source_box.setObjectName("lyricsSettings.overlay.source")
        self._row(form, translate("LyricsSettings", "歌詞跟隨的播放器(&S)："), self.source_box)
        self.source_box.currentIndexChanged.connect(lambda _i: self.change("overlay.source", self.source_box.currentData()) if not self._filling else None)
        if sys.platform.startswith("linux"):
            # 桌面環境的播放器資訊
            self._bool(form, "overlay.mpris", translate("LyricsSettings", "讀取桌面環境的播放器資訊（MPRIS）(&D)"))
            self._bool(form, "overlay.mpris_browsers", translate("LyricsSettings", "包含瀏覽器(&B)"))
            self._note(form, translate("LyricsSettings", "多數播放器不需安裝外掛即可顯示歌詞。僅讀取曲目與播放位置，不會控制播放器。"))
        self.offset_player = QComboBox()
        self.offset_player.setObjectName("lyricsSettings.offsetPlayer")
        self.offset_box = QSpinBox()
        self.offset_box.setObjectName("lyricsSettings.playerOffset")
        self.offset_box.setRange(-5000, 5000)
        self.offset_box.setSingleStep(1)
        self.offset_box.setSuffix(" ms")
        self.offset_note = QLabel()
        self._row(form, translate("LyricsSettings", "播放器的時間偏移(&O)："), self._line(self.offset_player, self.offset_box, self.offset_note))
        self._note(form, translate("LyricsSettings", "已量測的播放器有內建值；聲音與歌詞不同步時可在此微調，正值＝歌詞延後。"))
        self.offset_player.currentIndexChanged.connect(lambda _i: self._show_player_offset())
        self.offset_box.valueChanged.connect(lambda v: self._set_player_offset(v) if not self._filling else None)
        form.addRow(QLabel(translate("LyricsSettings", "最近的錯誤（外掛送來的，最多 100 筆）：")))
        self.errors = hinted(QTreeWidget())
        self.errors.setObjectName("lyricsSettings.playerErrors")
        self.errors.setHeaderLabels([translate("LyricsSettings", "時間"), translate("LyricsSettings", "播放器"), translate("LyricsSettings", "代碼"), translate("LyricsSettings", "訊息")])
        self.errors.setRootIsDecorated(False)
        self.errors.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.errors.customContextMenuRequested.connect(self._errors_menu)
        form.addRow(self.errors)
        self._note(form, translate("LyricsSettings", "安裝：將 foo_karastella.fb2k-component 拖放至 foobar2000 的「File ▸ Preferences ▸ Components」，按 OK 後重新啟動 foobar2000。"))
        welcome = QPushButton(translate("LyricsSettings", "顯示第一次啟動的說明…(&W)"))
        welcome.setObjectName("lyricsSettings.welcome")
        welcome.setAutoDefault(False)
        welcome.clicked.connect(lambda: self.lyr.show_welcome())
        form.addRow(welcome)
        self._filling = False
        self.refresh_players()
        # 綁定方法（對話框刪掉時自動斷開）
        self.lyr.source.sources.connect(self._on_sources)
        self.lyr.source.active.connect(self._on_sources)

    def _players_menu(self, pos):
        """L8：設為來源／改回自動 ― 安裝說明… ― 開啟外掛檔所在資料夾 ― 複製資訊。"""
        item = self.player_tree.currentItem()
        # 沒連上的也能設為來源（連上之後就跟著它）
        player = item.data(0, Qt.ItemDataRole.UserRole) if item is not None else None
        m = player_menu(self, self.lyr, player, tree_text(item) if player else "")
        m.popup(self.player_tree.viewport().mapToGlobal(pos))
        return m

    def _errors_menu(self, pos):
        """L9：複製 ― 開啟記錄檔位置。"""
        item = self.errors.currentItem()
        m = QMenu(self)
        cp = m.addAction(translate("LyricsSettings", "複製(&C)"))
        cp.setObjectName("errors.copy")
        cp.setEnabled(item is not None)
        cp.triggered.connect(lambda: QApplication.clipboard().setText(tree_text(item)))
        m.addSeparator()
        logger = getattr(self.lyr, "logger", None)
        folder = getattr(logger, "folder", None) if logger is not None else None
        op = m.addAction(translate("LyricsSettings", "開啟記錄檔位置(&L)"))
        op.setObjectName("errors.openLogs")
        op.setEnabled(folder is not None)
        op.triggered.connect(lambda: open_folder(folder))
        m.popup(self.errors.viewport().mapToGlobal(pos))
        return m

    def _on_sources(self, *_args):
        self.refresh_players()

    def _player_names(self):
        from karastella_lyrics.app import PLAYER_OFFSETS

        names = []
        for s in self.lyr.source.list:
            if s.get("player") and s["player"] not in names:
                names.append(s["player"])
        offsets = self.value("overlay.player_offsets")
        for n in [*PLAYER_OFFSETS, *(offsets if isinstance(offsets, dict) else {})]:
            if n not in names:
                names.append(n)
        pinned = self.value("overlay.source")
        if pinned not in (None, "auto") and pinned not in names:
            names.append(str(pinned))
        return names

    def refresh_players(self):
        """連線狀態、來源、偏移、最近的錯誤（來源清單變了就重填）。"""
        src = self.lyr.source
        self._filling = True
        try:
            self.player_tree.clear()
            for s in src.list:
                if s.get("conn") == src.active_conn:
                    state = translate("LyricsSettings", "已連線（目前的來源）")
                else:
                    state = translate("LyricsSettings", "已連線")
                from karastella_lyrics.app import isolate, one_line, player_name

                name = player_name(s.get("player", ""))
                if s.get("number", 1) > 1:
                    name = f"{name} ({s.get('number')})"
                # 外部字串：播放器名稱用隔離字元、版本收成一行（lyrics-ui §9.1）
                row = QTreeWidgetItem([isolate(name), state, one_line(s.get("player_version") or "", 64), one_line(s.get("adapter_version") or "", 64)])
                row.setData(0, Qt.ItemDataRole.UserRole, s.get("player") or None)
                self.player_tree.addTopLevelItem(row)
            # 沒連上的也列（lyrics-ui §3.1）：這個平台支援的播放器，加上這次連過、現在斷了的
            here = {s.get("player") for s in src.list}
            from karastella_lyrics.app import PLAYER_OFFSETS, isolate, player_name

            states = {
                "lost": translate("LyricsSettings", "連線中斷"),
                "plugin_old": translate("LyricsSettings", "外掛版本不符：請更新外掛"),
                "lyrics_old": translate("LyricsSettings", "外掛版本不符：請更新桌面歌詞"),
            }
            for p in [*PLAYER_OFFSETS, *(x for x in src.gone if x not in PLAYER_OFFSETS)]:
                if p not in here:
                    state = states.get(src.gone.get(p), translate("LyricsSettings", "未連線"))
                    row = QTreeWidgetItem([isolate(player_name(p)), state, "", ""])
                    row.setData(0, Qt.ItemDataRole.UserRole, p)
                    self.player_tree.addTopLevelItem(row)
            names = self._player_names()
            pinned = self.value("overlay.source")
            self.source_box.clear()
            self.source_box.addItem(translate("LyricsSettings", "自動（最近開始播放或換曲的播放器）"), "auto")
            for n in names:
                self.source_box.addItem(player_name(n), n)
            i = self.source_box.findData(pinned if pinned not in (None,) else "auto")
            self.source_box.setCurrentIndex(max(0, i))
            cur = self.offset_player.currentData()
            self.offset_player.clear()
            for n in names:
                self.offset_player.addItem(player_name(n), n)
            if cur is not None and self.offset_player.findData(cur) >= 0:
                self.offset_player.setCurrentIndex(self.offset_player.findData(cur))
            self.errors.clear()
            for player, q in getattr(self.lyr, "adapter_errors", {}).items():
                from karastella_lyrics.app import isolate, one_line

                for when, _sev, code, msg in q:
                    self.errors.addTopLevelItem(QTreeWidgetItem([when, isolate(player_name(player)), one_line(code, 64), one_line(msg)]))
        finally:
            self._filling = False
        self._show_player_offset()

    def _show_player_offset(self):
        from karastella_lyrics.app import PLAYER_OFFSETS

        player = self.offset_player.currentData()
        self.offset_box.setEnabled(player is not None)
        if player is None:
            return
        mine = self.value(f"overlay.player_offsets.{player}")
        builtin = PLAYER_OFFSETS.get(player, 0)
        self._filling = True
        try:
            self.offset_box.setValue(int(mine) if isinstance(mine, int) and not isinstance(mine, bool) else builtin)
        finally:
            self._filling = False
        self.offset_note.setText(translate("LyricsSettings", "內建 {0} ms").format(f"{builtin:+d}"))

    def _set_player_offset(self, value):
        player = self.offset_player.currentData()
        if player is None:
            return
        from karastella_lyrics.app import PLAYER_OFFSETS

        # 和內建的值一樣＝拿掉你設的（只寫你設過的）
        self.change(f"overlay.player_offsets.{player}", None if value == PLAYER_OFFSETS.get(player, 0) else int(value))

    def _page_general(self, page):
        form = self._form(page)
        self._bool(form, "logging.lyrics", translate("LyricsSettings", "寫記錄檔（桌面歌詞）(&G)"))
        self._note(form, translate("LyricsSettings", "寫在工作目錄，有大小上限與輪替；和 Studio 的開關各自獨立。按「確定」後生效。"))
        folder = getattr(getattr(self.lyr, "logger", None), "folder", None)
        logs = QPushButton(translate("LyricsSettings", "開啟記錄檔位置(&O)"))
        logs.setObjectName("lyricsSettings.openLogs")
        logs.setAutoDefault(False)
        logs.setEnabled(folder is not None)
        logs.clicked.connect(lambda: open_folder(folder))
        form.addRow(logs)
        loc = QLabel(self.lyr.settings.location_text if self.lyr.settings is not None else translate("LyricsSettings", "（沒有設定檔）"))
        loc.setObjectName("lyricsSettings.location")
        loc.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        loc.setWordWrap(True)
        self._row(form, translate("LyricsSettings", "設定存放位置："), loc)
        # 介面語言：這裡也能改（和 Studio 共用；lyrics-ui §2 的例外）；重新啟動後生效
        self._enum(form, "general.ui_language", translate("LyricsSettings", "介面語言(&I)："), (
            ("system", translate("Options", "跟隨系統")), ("zh-Hant-TW", "繁體中文"), ("ja", "日本語"), ("en", "English"), ("ko", "한국어")))
        # 其他共用的設定只在 Studio 改（lyrics-ui §2）：這裡顯示目前值，按鈕開到那一頁
        shared = self._shared_now()
        for where, label in (
            ("workdir", translate("Options", "工作目錄：")),
            ("appearance", plain_label(translate("Options", "外觀(&P)：")) + "："),
        ):
            now = self.shared[where] = QLabel(shared[where])
            now.setObjectName(f"lyricsSettings.shared.{where}")
            now.setTextFormat(Qt.TextFormat.PlainText)
            now.setWordWrap(True)
            b = QPushButton(translate("LyricsSettings", "在 Studio 變更…"))
            b.setObjectName(f"lyricsSettings.shared.{where}.change")
            b.setAutoDefault(False)
            b.clicked.connect(lambda _c=False, p=where: self.lyr.open_studio_options(p))
            self._row(form, label, self._line(now, b))
        self._note(form, translate("LyricsSettings", "介面語言、工作目錄、外觀和 Studio 共用；介面語言在兩個程式都是重新啟動後生效。"))
        for kind, text in (
            ("audio", translate("LyricsSettings", "清除依音檔記住的選擇…(&A)")),
            ("lyrics", translate("LyricsSettings", "清除「這首記住的設定」…(&L)")),
        ):
            b = QPushButton(text)
            b.setObjectName(f"lyricsSettings.clear.{kind}")
            b.setAutoDefault(False)
            b.clicked.connect(lambda _c=False, k=kind: self.clear_records(k))
            form.addRow(b)
        self._note(form, translate("LyricsSettings", "清除會立即生效，按「取消」也不會復原。"))

    def clear_records(self, kind, confirm=True):
        """清除記住的紀錄（lyrics-ui §3.1「一般」；先確認，預設按鈕是取消）。"""
        if self.lyr.settings is None:
            return False
        if confirm:
            box = QMessageBox(self)
            box.setTextFormat(Qt.TextFormat.PlainText)
            box.setIcon(QMessageBox.Icon.Warning)
            box.setWindowTitle(translate("LyricsSettings", "清除記住的紀錄"))
            if kind == "audio":
                box.setText(translate("LyricsSettings", "要清除所有音檔記住的選擇（使用的歌詞、漢字當作、間奏門檻、微調）嗎？清除後無法復原。"))
            else:
                box.setText(translate("LyricsSettings", "清除每份歌詞檔記住的設定（Studio 的辨識結果）？無法復原。"))
            yes = box.addButton(translate("LyricsSettings", "清除(&C)"), QMessageBox.ButtonRole.DestructiveRole)
            no = box.addButton(translate("LyricsSettings", "取消"), QMessageBox.ButtonRole.RejectRole)
            box.setDefaultButton(no)
            box.exec()
            if box.clickedButton() is not yes:
                return False
        saved, _n = self.lyr.settings.clear_records(kind)
        if not saved.ok:
            self.message.setText(translate("LyricsSettings", "無法清除：無法寫入設定資料夾。"))
            return False
        self.message.setText(translate("LyricsSettings", "已清除。"))
        from karastella_qt import instance

        instance.deliver("studio", "settings_changed", None, what="records")
        return True

    # ── 確定、取消

    def changes(self):
        """按確定時要寫的：畫面上改過、而且和開啟時不同的值。"""
        out = {}
        for k, v in self.lyr.pending.items():
            if v != self.initial.get(k):
                out[k] = v
        return out

    def showEvent(self, event):
        super().showEvent(event)
        # 顯示之後才知道邊框多大：整個（含標題列）放進螢幕的可用範圍，標題列一定拖得到
        QTimer.singleShot(0, self, lambda: winpos.fit(self) if self.isVisible() else None)

    def done(self, result):
        # 確定、取消、Esc、關閉鈕都會經過這裡：記下位置與大小，下次在同一個地方開
        self.lyr.flush_settings()
        winpos.remember(self, self.lyr.settings, self.WINDOW_KEY)
        super().done(result)

    def accept(self):
        if "overlay.skin" in self.lyr.pending and self.lyr.pending["overlay.skin"] != self.initial.get("overlay.skin") and self.overrides():
            choice = self.ask_keep_overrides()
            if choice is None:
                return
            if choice == "replace":
                for key, _text in self.overrides():
                    self._reset_key(key)
        changes = self.changes()
        if changes and self.lyr.settings is not None:
            saved = self.save_changes(changes)
            if not saved.ok:
                self.message.setText(translate("LyricsSettings", "無法儲存：無法寫入設定檔（{0}）。變更僅在本次執行期間有效。").format(saved.code))
                return
        self.lyr.pending = {}
        if "logging.lyrics" in changes and getattr(self.lyr, "logger", None) is not None:
            wd = self.lyr._workdir() if callable(self.lyr._workdir) else self.lyr._workdir
            self.lyr.logger.reopen(self.lyr.settings, wd)
        self.lyr.apply_settings(changes.keys())
        if changes:
            self.announce(changes)
        self._finish()
        super().accept()

    def save_changes(self, changes):
        """按確定：經設定模組寫檔（回設定模組的結果）。"""
        self.lyr.flush_settings()
        return self.lyr.settings.save(changes)

    def announce(self, _changes):
        """存好之後告訴 Studio 重讀（沒在執行就略過；預覽的外觀跟著變）。"""
        from karastella_qt import instance

        instance.deliver("studio", "settings_changed", None, what="config")

    def reject(self):
        keys = list(self.lyr.pending)
        self.lyr.pending = {}
        # 這段期間從系統匣改的：寫回開啟之前的值
        restore = {k: self.initial[k] for k in TRAY_KEYS if self.lyr.conf(k) != self.initial.get(k)}
        if restore and self.lyr.settings is not None:
            self.lyr.flush_settings()
            self.lyr.settings.save(restore)
            if "overlay.translation_visible" in restore:
                self.lyr.reg.action("lyrics.translation").setChecked(bool(restore["overlay.translation_visible"]))
            if "overlay.reading_display" in restore:
                a = self.lyr.reg.action(f"lyrics.reading.{restore['overlay.reading_display']}")
                if a is not None:
                    a.setChecked(True)
            if "overlay.source" in restore:
                pinned = restore["overlay.source"]
                self.lyr.source.pin(None if pinned in (None, "auto") else str(pinned))
        self.lyr.apply_settings([*keys, *restore])
        self._finish()
        super().reject()

    def ask_keep_overrides(self):
        """換了樣式包、你有覆寫過：「保留我改過的」或「全部改用新樣式包」（lyrics-ui §3.3；測試換掉這一個）。"""
        box = QMessageBox(QMessageBox.Icon.Question, translate("LyricsSettings", "換樣式包"),
                          translate("LyricsSettings", "您已修改樣式包可設定的欄位（{0} 項）。要保留這些變更嗎？").format(len(self.overrides())), parent=self)
        box.setTextFormat(Qt.TextFormat.PlainText)
        keep = box.addButton(translate("LyricsSettings", "保留我的變更(&K)"), QMessageBox.ButtonRole.AcceptRole)
        new = box.addButton(translate("LyricsSettings", "全部改用新樣式包(&U)"), QMessageBox.ButtonRole.DestructiveRole)
        box.addButton(translate("LyricsSettings", "取消"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(keep)
        box.exec()
        return "keep" if box.clickedButton() is keep else "replace" if box.clickedButton() is new else None

    def _finish(self):
        self.lyr.presenter.set_demo(None)
        if self.was_hidden and not self.lyr.conf("overlay.visible"):
            self.lyr.overlay.hide()

    # 視窗的關閉鈕＝取消（QDialog 的 closeEvent 會呼叫 reject）


class SkinImport(Dialog):
    """匯入樣式包的驗證結果（lyrics-ui §3.6）：名稱、大小、檔案數；被拒的寫出原因（只有「關閉」）。
    同名時：和內建的顯示名稱一樣 → 要另取資料夾名；和你的資料夾同名 → 取代（無法復原）或另存新名稱。右鍵 L12：複製。"""

    def __init__(self, parent, entry, folder, entries):
        from karastella_qt import skinpack

        super().__init__(parent)
        self.setObjectName("lyricsSettings.skinImport")
        self.setWindowTitle(translate("LyricsSettings", "匯入樣式包"))
        self.entry = entry
        self.replace = False
        col = QVBoxLayout(self)
        self.result = QLabel(parent._skin_text(entry))
        self.result.setObjectName("lyricsSettings.skinImport.result")
        self.result.setWordWrap(True)
        self.result.setTextFormat(Qt.TextFormat.PlainText)
        self.result.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        self.result.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.result.customContextMenuRequested.connect(self._menu)
        self.copy_action = QAction(translate("LyricsSettings", "複製(&C)"), self)
        self.copy_action.setObjectName("skinImport.copy")
        self.copy_action.triggered.connect(lambda: QApplication.clipboard().setText(self.result.text()))
        col.addWidget(self.result)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.folder_edit = None
        if entry.view is not None:
            mine = {skinpack.fold(e.folder.name) for e in entries if not e.builtin}
            builtin_names = {skinpack.fold(e.name) for e in entries if e.builtin}
            clash_name = skinpack.fold(entry.view.get("name") or "") in builtin_names
            form = QFormLayout()
            self.folder_edit = QLineEdit(folder)
            self.folder_edit.setObjectName("lyricsSettings.skinImport.folder")
            lab = QLabel(translate("LyricsSettings", "放進 skins/ 的資料夾名(&N)："))
            lab.setBuddy(self.folder_edit)
            form.addRow(lab, self.folder_edit)
            col.addLayout(form)
            self.warn = QLabel()
            self.warn.setWordWrap(True)
            self.warn.setTextFormat(Qt.TextFormat.PlainText)
            col.addWidget(self.warn)
            if clash_name:
                self.warn.setText(translate("LyricsSettings", "顯示名稱與內建的樣式包相同：清單中將無法區分，請確認資料夾名稱。"))
            self.mine = mine
            self.ok = QPushButton(translate("LyricsSettings", "匯入(&I)"))
            self.ok.setObjectName("lyricsSettings.skinImport.ok")
            self.ok.setDefault(True)
            self.ok.clicked.connect(self._go)
            self.replace_button = QPushButton(translate("LyricsSettings", "取代(&R)"))
            self.replace_button.setObjectName("lyricsSettings.skinImport.replace")
            self.replace_button.setAutoDefault(False)
            self.replace_button.clicked.connect(self._replace)
            buttons.addWidget(self.replace_button)
            buttons.addWidget(self.ok)
            self.folder_edit.textChanged.connect(lambda _t: self._check())
            self._check()
        close = QPushButton(translate("LyricsSettings", "取消") if entry.view is not None else translate("LyricsSettings", "關閉"))
        close.setObjectName("lyricsSettings.skinImport.cancel")
        close.setAutoDefault(False)
        close.clicked.connect(self.reject)
        buttons.addWidget(close)
        col.addLayout(buttons)

    @property
    def folder(self):
        from karastella_qt import skinpack

        return skinpack.folder_name(self.folder_edit.text()) if self.folder_edit is not None else ""

    def _check(self):
        from karastella_qt import skinpack

        taken = skinpack.fold(self.folder) in self.mine
        self.ok.setEnabled(bool(self.folder) and not taken)
        self.replace_button.setVisible(taken)
        if taken:
            self.warn.setText(translate("LyricsSettings", "已經有同名的樣式包：可以取代（無法復原），或改一個資料夾名另存。"))

    def _go(self):
        self.replace = False
        self.accept()

    def _replace(self):
        self.replace = True
        self.accept()

    def _menu(self, pos):
        m = QMenu(self)
        m.addAction(self.copy_action)
        m.popup(self.result.mapToGlobal(pos))
        return m
