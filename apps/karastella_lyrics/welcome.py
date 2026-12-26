"""第一次啟動的說明（design/lyrics-ui §7）。

- 播放器外掛：四個播放器都列出來，各附安裝說明；偵測到已安裝的標「已偵測到」（唯讀：只查常見的安裝位置是否有執行檔，
  可攜安裝的偵測不到，所以一律全部列出）。程式**不自動安裝外掛**（要寫到播放器的資料夾，在工作目錄以外）：
  只提供「開啟外掛檔所在資料夾」與「複製路徑」。
- 系統匣圖示在哪裡、透明 KTV 平時滑鼠點得過去；你的平台支援到什麼程度（tech-stack §4，標出你現在的平台）。
- 工作目錄還沒設定時：請你選一個（不在工作目錄以外自己建資料夾）。
- 「已顯示過」記在介面狀態（經設定模組）；記不住時每次都顯示並說明原因。之後從「設定 ▸ 播放器」再看。
"""

import os
import sys
from pathlib import Path

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QHBoxLayout, QLabel, QPushButton, QTreeWidget, QTreeWidgetItem, QVBoxLayout

STATE_KEY = "lyrics_welcome_shown"
PLUGIN_FILES = {"fb2k": "foo_karastella.fb2k-component"}
# 每個播放器的外掛在發行版裡各自一個資料夾（tools/release.py 的 ADAPTERS）；開發版的 target/adapters/ 直接放最上層
PLUGIN_DIRS = {"fb2k": "foobar2000"}


def player_rows():
    """（代號, 名稱, 常見的執行檔位置）。只查存在與否（唯讀）。"""
    pf = [os.environ.get(k) for k in ("ProgramFiles", "ProgramFiles(x86)", "ProgramW6432")]
    pf = [Path(p) for p in dict.fromkeys(pf) if p]
    return [
        ("fb2k", "foobar2000", [p / "foobar2000" / "foobar2000.exe" for p in pf]),
        ("aimp", "AIMP", [p / "AIMP" / "AIMP.exe" for p in pf]),
        ("winamp", "Winamp", [p / "Winamp" / "winamp.exe" for p in pf]),
        ("vlc", "VLC", [p / "VideoLAN" / "VLC" / "vlc.exe" for p in pf]),
    ]


def detected(paths, exists=None):
    exists = exists or (lambda p: p.is_file())
    return any(_safe(exists, p) for p in paths)


def _safe(exists, p):
    try:
        return bool(exists(p))
    except OSError:
        return False


def adapters_dir(program_dir):
    """外掛檔所在的資料夾：程式資料夾的 adapters（開發版是工作區的 target/adapters）。"""
    if program_dir is None:
        return None
    for d in (Path(program_dir) / "adapters", Path(program_dir).parent / "adapters"):
        if d.is_dir():
            return d
    return None


def current_platform():
    if sys.platform == "win32":
        return "windows"
    if sys.platform == "darwin":
        return "macos"
    if os.environ.get("WAYLAND_DISPLAY"):
        return "gnome" if "GNOME" in os.environ.get("XDG_CURRENT_DESKTOP", "").upper() else "wayland"
    return "x11"


class Welcome(Dialog):
    def __init__(self, lyrics, exists=None):
        super().__init__(None)
        self.lyr = lyrics
        self.setObjectName("dialog.lyricsWelcome")
        self.setWindowTitle(translate("LyricsWelcome", "歡迎使用桌面歌詞"))
        col = QVBoxLayout(self)

        def para(text, name=None):
            lab = QLabel(text)
            lab.setWordWrap(True)
            lab.setTextFormat(Qt.TextFormat.PlainText)
            if name:
                lab.setObjectName(name)
            col.addWidget(lab)
            return lab

        para(translate("LyricsWelcome", "桌面歌詞需透過播放器外掛取得目前的播放位置。請在您使用的播放器中安裝外掛（本程式不會自動安裝，因為需要寫入播放器的資料夾）："))
        self.players = hinted(QTreeWidget())
        self.players.setObjectName("welcome.players")
        self.players.setHeaderLabels([translate("LyricsWelcome", "播放器"), translate("LyricsWelcome", "這台電腦"), translate("LyricsWelcome", "安裝方式")])
        self.players.setRootIsDecorated(False)
        # 怎麼裝（和 Studio「說明 ▸ 播放器外掛」同一套做法）
        how = {
            "fb2k": translate("LyricsWelcome", "將 foo_karastella.fb2k-component 拖放至 File ▸ Preferences ▸ Components，按 OK 後重新啟動"),
            "aimp": translate("LyricsWelcome", "請先關閉 AIMP，將 aimp_karastella 資料夾放入 AIMP 資料夾的 Plugins\\"),
            "winamp": translate("LyricsWelcome", "請先關閉 Winamp，將 gen_karastella.dll 放入 Winamp 資料夾的 Plugins\\"),
            "vlc": translate("LyricsWelcome", "VLC 3.0：請先關閉 VLC，將 libkarastella_plugin.dll 放入 plugins\\control\\，以系統管理員身分執行 VLC 資料夾中的 vlc-cache-gen.exe 更新外掛清單，再於「工具 ▸ 偏好設定 ▸ 全部 ▸ 介面 ▸ 控制介面」勾選 {app}"),
        }
        for code, name, paths in player_rows():
            found = detected(paths, exists)
            state = translate("LyricsWelcome", "已偵測到") if found else translate("LyricsWelcome", "未偵測到（無法偵測可攜版）")
            item = QTreeWidgetItem([name, state, how.get(code, "")])
            # 說明常比欄寬長：停在上面看得到全文
            item.setToolTip(2, item.text(2))
            self.players.addTopLevelItem(item)
        for c in (0, 1):
            self.players.resizeColumnToContents(c)
        # L13：同 L8（lyrics-ui §9.2）
        self.players.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.players.customContextMenuRequested.connect(self._players_menu)
        self.codes = [code for code, _n, _p in player_rows()]
        col.addWidget(self.players)
        self.folder = adapters_dir(getattr(lyrics, "program_dir", None))
        row = QHBoxLayout()
        open_b = QPushButton(translate("LyricsWelcome", "開啟外掛檔所在資料夾(&O)"))
        open_b.setObjectName("welcome.openFolder")
        copy_b = QPushButton(translate("LyricsWelcome", "複製路徑(&C)"))
        copy_b.setObjectName("welcome.copyPath")
        for b in (open_b, copy_b):
            b.setAutoDefault(False)
            b.setEnabled(self.folder is not None)
            row.addWidget(b)
        row.addStretch(1)
        open_b.clicked.connect(self.open_folder)
        copy_b.clicked.connect(self.copy_path)
        col.addLayout(row)
        # 有安裝套件格式的播放器：由播放器自己安裝（lyrics-ui §13 第 3 項；外掛是 .dll 的不提供，開啟並不會安裝）
        row = QHBoxLayout()
        self.install = QPushButton(translate("LyricsWelcome", "用 foobar2000 開啟外掛檔(&F)"))
        self.install.setObjectName("welcome.openWithPlayer")
        self.install.setAutoDefault(False)
        self.install.setEnabled(self.component() is not None)
        self.install.clicked.connect(self.open_with_player)
        row.addWidget(self.install)
        row.addWidget(QLabel(translate("LyricsWelcome", "將由 foobar2000 進行安裝，請在其視窗中確認。")), 1)
        col.addLayout(row)
        para(translate("LyricsWelcome", "播放器若以系統管理員身分執行，桌面歌詞亦須以相同的身分執行；身分不同時，外掛將拒絕連線。"), "welcome.rightsNote")
        para(translate("LyricsWelcome", "操作時，請在系統匣的圖示上按右鍵（Windows 可能將圖示收在工作列右側的「^」中）。透明 KTV 平時不攔截滑鼠；要拖移位置時，請使用系統匣的「互動模式」。"))
        plat = current_platform()
        names = {
            "windows": translate("LyricsWelcome", "Windows 10／11：完整支援"),
            "x11": translate("LyricsWelcome", "Linux X11：完整支援"),
            "macos": translate("LyricsWelcome", "macOS 13 以上：可用（疊在其他程式的全螢幕上為盡力支援）"),
            "wayland": translate("LyricsWelcome", "Linux Wayland（KDE、Sway 等）：原生支援，只能以螢幕邊的錨點＋邊距定位"),
            "gnome": translate("LyricsWelcome", "Linux Wayland（GNOME）：相容模式"),
        }
        lines = [("▶ " if k == plat else "　") + v + (translate("LyricsWelcome", "（您目前的平台）") if k == plat else "") for k, v in names.items()]
        para(translate("LyricsWelcome", "各平台的支援："))
        para("\n".join(lines), "welcome.platforms")
        self.workdir_note = None
        if self._no_workdir():
            self.workdir_note = para(translate("LyricsWelcome", "尚未設定工作目錄：歌詞探索將略過工作目錄，記錄檔暫停寫入。請選擇一個資料夾（建議在「文件」中建立 {app} 資料夾，可在選擇資料夾的對話框中建立）。"), "welcome.workdirNote")
            b = QPushButton(translate("LyricsWelcome", "選擇工作目錄…(&W)"))
            b.setObjectName("welcome.chooseWorkdir")
            b.setAutoDefault(False)
            b.clicked.connect(self.choose_workdir)
            col.addWidget(b)
        self.remember_note = para("", "welcome.rememberNote")
        self.remember_note.hide()
        if lyrics.settings is None or not lyrics.settings.load().writable:
            self.remember_note.setText(translate("LyricsWelcome", "無法寫入設定資料夾：無法記住「已顯示過」，下次啟動時仍會顯示此說明。"))
            self.remember_note.show()
        done = QHBoxLayout()
        done.addStretch(1)
        ok = QPushButton(translate("LyricsWelcome", "知道了(&K)"))
        ok.setObjectName("welcome.ok")
        ok.setDefault(True)
        ok.clicked.connect(self.accept)
        done.addWidget(ok)
        col.addLayout(done)
        self.resize(720, 560)

    def _players_menu(self, pos):
        from karastella_lyrics.settings_dialog import player_menu, tree_text

        item = self.players.currentItem()
        i = self.players.indexOfTopLevelItem(item) if item is not None else -1
        code = self.codes[i] if 0 <= i < len(self.codes) else None
        m = player_menu(self, self.lyr, code, tree_text(item))
        m.popup(self.players.viewport().mapToGlobal(pos))
        return m

    def _no_workdir(self):
        box = getattr(self.lyr, "workdir_box", None)
        wd = box.wd if box is not None else None
        return wd is None or getattr(wd, "path", None) is None

    def open_folder(self):
        from PySide6.QtCore import QUrl
        from PySide6.QtGui import QDesktopServices

        if self.folder is not None:
            QDesktopServices.openUrl(QUrl.fromLocalFile(str(self.folder)))

    def component(self):
        """foobar2000 的外掛套件檔；沒有時 None。"""
        if self.folder is None:
            return None
        name = PLUGIN_FILES["fb2k"]
        return next((p for p in (self.folder / PLUGIN_DIRS["fb2k"] / name, self.folder / name) if p.is_file()), None)

    def open_with_player(self):
        """交給系統開啟（副檔名關聯到 foobar2000）：安裝與確認都在 foobar2000 裡，本程式不寫它的資料夾。"""
        from PySide6.QtCore import QUrl
        from PySide6.QtGui import QDesktopServices

        p = self.component()
        if p is not None and not QDesktopServices.openUrl(QUrl.fromLocalFile(str(p))):
            self.remember_note.setText(translate("LyricsWelcome", "無法開啟外掛檔：請先安裝 foobar2000，或改用拖放的方式安裝。"))
            self.remember_note.show()

    def copy_path(self):
        if self.folder is not None:
            QApplication.clipboard().setText(str(self.component() or self.folder))

    def choose_workdir(self, pick=None):
        from karastella_qt import instance
        from karastella_qt import workdir as wdmod

        if self.lyr.settings is None:
            return None
        got = wdmod.choose(self, self.lyr.settings, pick=pick)
        if got is not None:
            box = getattr(self.lyr, "workdir_box", None)
            if box is not None:
                box.reload()
            self.lyr.finder.research()
            instance.deliver("studio", "settings_changed", None, what="workdir")
            if self.workdir_note is not None:
                self.workdir_note.setText(translate("LyricsWelcome", "工作目錄已設定。"))
        return got

    def accept(self):
        if not mark_shown(self.lyr.settings):
            # 記不住：下次照樣顯示，寫明原因（系統匣的提示）
            self.lyr.notify_tip(translate("LyricsWelcome", "無法寫入設定資料夾：無法記住「已顯示過」，下次啟動時仍會顯示此說明。"))
        super().accept()


def shown_before(settings):
    if settings is None:
        return False
    state, _kept, _diags = settings.ui_state()
    return isinstance(state, dict) and state.get(STATE_KEY) is True


def mark_shown(settings):
    if settings is None:
        return False
    state, _kept, _diags = settings.ui_state()
    state = dict(state) if isinstance(state, dict) else {}
    state[STATE_KEY] = True
    return settings.save_ui_state(state).ok
