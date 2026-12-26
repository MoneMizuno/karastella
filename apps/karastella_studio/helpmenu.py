"""說明選單（studio-ui §2.2「說明」；design/dialogs §10）：使用說明（快速上手）、鍵盤快捷鍵一覽、桌面歌詞支援的平台。

- 使用說明（F1）：用瀏覽器打開附在程式裡的使用手冊（karastella_qt.manual，照介面語言）。沒有手冊、瀏覽器開不了時，改開內建的
  「快速上手」（三語、離線）：開檔與工作目錄、打點、切分與改字、讀音與翻譯、匯出，每節寫出相關指令目前的快捷鍵（照你的設定）。

- 鍵盤快捷鍵一覽：依範圍分組的唯讀清單（studio-ui §4）——「全域」「指令面（歌詞表、時間軸）」從已登錄指令目前的快捷鍵算
  （之後自訂了也照實際的），歌詞表與打點模式直接處理的鍵照 §4.3、§4.4、§4.5 列出；可以複製。
- 桌面歌詞支援的平台：tech-stack §4 的支援矩陣，標出「你現在的平台」。
- 兩個都是對話框，只有「複製」「關閉」；清單有右鍵選單（複製）。對話框怎麼顯示可以換掉（測試用 `Help.run`）。
"""

import os
import re
import sys

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from karastella_qt.manual import open_manual
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication, QKeySequence
from PySide6.QtWidgets import QHBoxLayout, QLabel, QMenu, QPushButton, QTextBrowser, QTreeWidget, QTreeWidgetItem, QVBoxLayout


def tap_keys_text():
    """目前的打點鍵（「工具 ▸ 鍵盤快捷鍵…」可以改）：例「F 或 J（實體鍵位）」。"""
    from karastella_studio import tapping

    names = [QKeySequence(k).toString(QKeySequence.SequenceFormat.NativeText) for _sc, k in tapping.TAP_KEYS]
    return translate("Help", "{0}（實體鍵位）").format(translate("Help", " 或 ").join(names))


# macOS 的修飾鍵符號（原生的順序 ⌃⌥⇧⌘；Qt 在 macOS 上把 Ctrl 對到 ⌘、Meta 對到 ⌃）
MAC_MODS = {"Meta": "⌃", "Alt": "⌥", "Shift": "⇧", "Ctrl": "⌘"}


def mods(*names):
    """直接處理的鍵前面的修飾鍵：Windows、Linux 寫「Ctrl+」「Alt+Shift+」；macOS 寫原生符號「⌘」「⌥⇧」
    （macOS 實測：寫死的 Ctrl+ 在 macOS 上照字面按會按錯）。"""
    if sys.platform == "darwin":
        return "".join(MAC_MODS[m] for m in MAC_MODS if m in names)
    return "".join(f"{m}+" for m in names)


def fixed_keys():
    """歌詞表、打點模式、文字面板直接處理的鍵（studio-ui §4.3～§4.5）：[(範圍, [(動作, 按鍵)])]。"""
    return [
        (
            translate("Help", "指令面（歌詞表、時間軸）"),
            [
                (translate("Help", "上一個單位／下一個單位"), "←／→"),
                (translate("Help", "上一行／下一行"), "↑／↓"),
                (translate("Help", "延伸選取"), "{0}←／→、{0}↑／↓".format(mods("Shift"))),
                (translate("Help", "微調 −10 ms／+10 ms"), "{0}←／{0}→".format(mods("Alt"))),
                (translate("Help", "微調 −1 ms／+1 ms"), "{0}←／{0}→".format(mods("Alt", "Shift"))),
                (translate("Help", "右鍵選單"), translate("Help", "Menu 鍵／Shift+F10")),
            ],
        ),
        (
            translate("Help", "打點模式中"),
            [
                (translate("Help", "打點（蓋章）"), tap_keys_text()),
                (translate("Help", "邊打點邊切"), translate("Help", "{0}打點鍵").format(mods("Shift"))),
                (translate("Help", "打點對象：行頭／逐字／讀音行／假名／樁"), translate("Help", "1～5（實體鍵位）")),
                (translate("Help", "離開打點模式"), "Esc"),
                (translate("Help", "移動打點游標"), translate("Help", "←／→（上一站／下一站）；↑／↓（上一行／下一行）；加按 {0} 時作用相同").format(mods("Ctrl").rstrip("+"))),
            ],
        ),
        (translate("Help", "文字面板"), [(translate("Help", "套用文字面板的變更…"), mods("Ctrl") + ("↩" if sys.platform == "darwin" else "Enter"))]),
    ]


ARROWS = {"Left": "←", "Right": "→", "Up": "↑", "Down": "↓"}


def key_text(seq):
    """按鍵的寫法：macOS 照原生（⌘ 等符號）；其他平台用可攜寫法、方向鍵寫成箭頭
    （Qt 的中文翻譯把 Left 譯成「左鍵」，容易被看成滑鼠左鍵）。"""
    if sys.platform == "darwin":
        return seq.toString(QKeySequence.SequenceFormat.NativeText)
    text = seq.toString(QKeySequence.SequenceFormat.PortableText)
    return re.sub(r"\b(Left|Right|Up|Down)\b", lambda m: ARROWS[m.group(1)], text)


def plain_name(text):
    """選單文字拿掉助記符：「停止(&S)」→「停止」、「&Open」→「Open」、另外寫在最前面的「&J  First Line」→「First Line」，`&&` 留一個 `&`。"""
    text = re.sub(r"^&[^&]  |\s*\(&[^)]\)", "", text)
    return text.replace("&&", "\0").replace("&", "").replace("\0", "&")


def shortcut_groups(registry):
    """[(範圍, [(動作, 按鍵)])]：已登錄指令的快捷鍵（全域、指令面），加上直接處理的鍵。"""
    glob, surface = [], []
    for cid in registry.ids():
        a = registry.action(cid)
        keys = [key_text(k) for k in a.shortcuts() if not k.isEmpty()]
        if not keys:
            continue
        name = plain_name(registry.base_text(cid))
        row = (name, translate("Help", "、").join(keys))
        (surface if a.shortcutContext() == Qt.ShortcutContext.WidgetShortcut else glob).append(row)
    fixed = fixed_keys()
    out = [(translate("Help", "全域"), glob)]
    head, rows = fixed[0]
    out.append((head, surface + rows))
    out.extend(fixed[1:])
    return out


def current_platform():
    """現在的平台（tech-stack §4 的列）：windows、x11、macos、wayland-gnome、wayland-other。"""
    if sys.platform.startswith("win"):
        return "windows"
    if sys.platform == "darwin":
        return "macos"
    if os.environ.get("WAYLAND_DISPLAY") or os.environ.get("XDG_SESSION_TYPE") == "wayland":
        desk = os.environ.get("XDG_CURRENT_DESKTOP", "").lower()
        return "wayland-gnome" if "gnome" in desk else "wayland-other"
    return "x11"


def platform_rows():
    """tech-stack §4：[(鍵, 平台, 桌面歌詞, 說明)]。"""
    return [
        ("windows", translate("Help", "Windows 11"), translate("Help", "✅ 完整"), translate("Help", "無框、置頂、不搶焦點、滑鼠穿透")),
        ("x11", translate("Help", "Linux X11"), translate("Help", "✅ 完整"), translate("Help", "同上")),
        ("macos", translate("Help", "macOS 13 以上"), translate("Help", "✅ 可用"), translate("Help", "疊在其他程式的全螢幕上為盡力支援")),
        ("wayland-other", translate("Help", "Linux Wayland（KDE、Sway 等）"), translate("Help", "✅ 原生"), translate("Help", "layer-shell；只能以螢幕邊與邊距定位")),
        ("wayland-gnome", translate("Help", "Linux Wayland（GNOME）"), translate("Help", "⚠ 相容模式"), translate("Help", "桌面歌詞經 XWayland 執行")),
        ("flatpak", translate("Help", "Flatpak 版"), translate("Help", "⚠ 部分"), translate("Help", "沙箱內無法使用 layer-shell 時，採用 X11 相容模式")),
    ]


class ListDialog(Dialog):
    """唯讀清單＋複製、關閉。`groups`：[(群組, [(欄…)])]；`columns`：欄名；`mark`：要標出的列（第一欄的值）。"""

    def __init__(self, win, name, title, intro, columns, groups, mark=None):
        super().__init__(win)
        self.setObjectName(name)
        self.setWindowTitle(title)
        col = QVBoxLayout(self)
        if intro:
            lab = QLabel(intro)
            lab.setWordWrap(True)
            lab.setTextFormat(Qt.TextFormat.PlainText)
            col.addWidget(lab)
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName(name + ".list")
        self.tree.setHeaderLabels(columns)
        self.tree.setUniformRowHeights(True)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(self._menu)
        for group, rows in groups:
            parent = None
            if group is not None:
                parent = QTreeWidgetItem([group] + [""] * (len(columns) - 1))
                self.tree.addTopLevelItem(parent)
            for r in rows:
                it = QTreeWidgetItem(list(r))
                if mark is not None and r and r[0] == mark:
                    f = it.font(0)
                    f.setBold(True)
                    for c in range(len(columns)):
                        it.setFont(c, f)
                (parent.addChild(it) if parent is not None else self.tree.addTopLevelItem(it))
            if parent is not None:
                parent.setExpanded(True)
        for c in range(len(columns)):
            self.tree.resizeColumnToContents(c)
        col.addWidget(self.tree, 1)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.copy_button = QPushButton(translate("Help", "複製(&C)"))
        self.copy_button.setObjectName(name + ".copy")
        self.copy_button.clicked.connect(self.copy_all)
        close = QPushButton(translate("Help", "關閉"))
        close.setObjectName(name + ".close")
        close.clicked.connect(self.reject)
        close.setDefault(True)
        buttons.addWidget(self.copy_button)
        buttons.addWidget(close)
        col.addLayout(buttons)
        self.resize(720, 520)

    def text(self):
        lines = []
        for i in range(self.tree.topLevelItemCount()):
            top = self.tree.topLevelItem(i)
            cols = self.tree.columnCount()
            if top.childCount():
                lines.append(top.text(0))
                for k in range(top.childCount()):
                    it = top.child(k)
                    lines.append("\t" + "\t".join(it.text(c) for c in range(cols)))
            else:
                lines.append("\t".join(top.text(c) for c in range(cols)))
        return "\n".join(lines)

    def copy_all(self):
        QGuiApplication.clipboard().setText(self.text())

    def build_context_menu(self):
        menu = QMenu(self)
        a = QAction(translate("Help", "複製(&C)"), menu)
        a.setObjectName("help.list.copy")
        a.triggered.connect(self.copy_all)
        menu.addAction(a)
        return menu

    def _menu(self, pos):
        self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos))


def quick_tap_pad():
    """遊戲手把的那一句（目前只有 Windows 讀得到手把；其他平台不寫）。"""
    if sys.platform != "win32":
        return ""
    text = translate(
        "Help",
        "亦可使用 Xbox 相容的遊戲手把打點：按鍵與延遲校正位於「工具 ▸ 選項 ▸ 打點 ▸ 遊戲手把」，請先完成鍵盤的延遲校正，再校正手把。",
    )
    return "\n" + text


def quick_start_sections(registry):
    """快速上手的各節：[(標題, 內文)]；內文裡的快捷鍵照目前的設定。"""

    def k(cid):
        a = registry.action(cid)
        seqs = a.shortcuts()
        return key_text(seqs[0]) if seqs else translate("Help", "沒有快捷鍵")

    return [
        (
            translate("Help", "開檔與工作目錄"),
            translate(
                "Help",
                "請先設定工作目錄（檔案 ▸ 工作目錄 ▸ 變更…）：存檔、匯出與自動存檔一律只寫入此處，其他位置皆為唯讀。使用「開啟」（{0}）開啟歌詞檔或專案；"
                "工作目錄以外的檔案以唯讀方式開啟，儲存時將另存至工作目錄。使用「載入音訊」（{1}）指定音檔。",
            ).format(k("file.open"), k("file.loadAudio")),
        ),
        (
            translate("Help", "打點"),
            translate(
                "Help",
                "初次使用時，請先執行「播放 ▸ 延遲校正…」，使時間與您聽到的聲音一致。按「打點模式」（{0}）開始，在聽到的瞬間按打點鍵（{1}）記下時間；"
                "按 1 至 5 切換打點對象（行頭、逐字、讀音行、假名、樁），按 Esc 離開。時間記錯時，請使用復原（{2}）。",
            ).format(k("tag.tapMode"), tap_keys_text(), k("edit.undo")),
        ),
        (
            translate("Help", "快速打點（全螢幕）"),
            translate(
                "Help",
                "需要專心打點時，請使用「時間標籤 ▸ 快速打點（全螢幕）」（{0}）：畫面僅保留大字的歌詞與打點區，按鈕上標示對應的按鍵；按 Esc 返回編輯器。整行需要重"
                "新打點時，請按「這一行重來」：僅清除該行的時間，並可復原。",
            ).format(k("tag.quickTap"))
            + quick_tap_pad(),
        ),
        (
            translate("Help", "切分與改字"),
            translate(
                "Help",
                "在歌詞表中選取一個單位，使用「合併單位」（{0}）或「分割單位」調整一個時間標籤涵蓋的字數；按 F2 或 Enter 可就地修改文字，保留的字時間不變。"
                "需要大幅修改整首歌詞時，請使用「文字」面板；按「套用」前會先列出受影響的行與時間。",
            ).format(k("lyric.seg.merge")),
        ),
        (
            translate("Help", "讀音與翻譯"),
            translate(
                "Help",
                "在「讀音」面板輸入整行假名，將自動對應至各個字；也可以選取文字後使用「輸入ルビ…」。在「翻譯」面板逐行輸入翻譯；"
                "新增翻譯、羅馬字或同時歌詞軌，請使用「歌詞 ▸ 軌」。",
            ),
        ),
        (
            translate("Help", "匯出"),
            translate(
                "Help",
                "使用「匯出副本」（{0}）選擇格式與編碼，寫出前會列出將遺失的資訊。在對話框中勾選「設為主要輸出」後，按「匯出」（{1}）即以相同的設定寫入同一個檔案。"
                "專案檔（.kstproj）保存完整的工作狀態；供播放器使用的檔案一律匯出為標準歌詞格式。",
            ).format(k("file.export"), k("file.quickExport")),
        ),
        (
            translate("Help", "桌面歌詞"),
            translate(
                "Help",
                "{lyrics} 是另一個程式：在您慣用的播放器播放歌曲時，將逐字歌詞疊加顯示於桌面（透明 KTV），或顯示於一般視窗中（視窗樣式）。"
                "歌詞依下列順序尋找：工作目錄、與音檔同名的歌詞檔、設定的歌詞資料夾、音檔內嵌的歌詞。外觀、熱鍵與歌詞資料夾可在其系統匣圖示 ▸ 設定中變更；"
                "在互動模式下可以拖曳、調整寬度，其他時候滑鼠操作會穿透視窗。",
            ),
        ),
        (
            translate("Help", "樣式包"),
            translate(
                "Help",
                "樣式包是一個資料夾（skin.toml，可附帶字型），存放於工作目錄的 skins\\ 中；內容變更後會自動重新讀取。"
                "請在桌面歌詞設定的「樣式包」頁匯入、選用或刪除；您在設定中變更的值會覆蓋樣式包，並可一鍵還原。樣式包不得包含程式或指令碼，僅接受文字與字型。",
            ),
        ),
        (
            translate("Help", "播放器外掛"),
            translate(
                "Help",
                "桌面歌詞需要播放器外掛，才能得知正在播放的歌曲與播放位置。可在安裝程式的「播放器外掛」頁直接安裝（播放器位於 Program Files 時，會出現一次系統管理員確認）。"
                "若要手動安裝，外掛位於程式資料夾的 adapters\\：foobar2000 請按兩下 .fb2k-component；Winamp 請將 gen_karastella.dll 放入 Plugins\\；"
                "VLC 3.0 請將 libkarastella_plugin.dll 放入 plugins\\control\\，以系統管理員身分執行 VLC 資料夾中的 vlc-cache-gen.exe（參數為 VLC 的 plugins 資料夾）以更新外掛清單，再於「工具 ▸ 偏好設定 ▸ 全部 ▸ 介面 ▸ 控制介面」勾選 {app}（尚不支援 VLC 4）；"
                "AIMP 請將 aimp_karastella 資料夾放入 Plugins\\。放入前請先關閉播放器。",
            ),
        ),
    ]


class QuickStartDialog(Dialog):
    def __init__(self, win, registry):
        super().__init__(win)
        self.setObjectName("dialog.quickStart")
        self.setWindowTitle(translate("Help", "快速上手"))
        col = QVBoxLayout(self)
        self.browser = QTextBrowser()
        self.browser.setObjectName("quickStart.text")
        self.browser.setOpenLinks(False)
        doc = self.browser.document()
        cursor = self.browser.textCursor()
        from PySide6.QtGui import QFont, QTextCharFormat

        head = QTextCharFormat()
        head.setFontWeight(QFont.Weight.Bold)
        head.setFontPointSize(self.font().pointSizeF() * 1.25)
        body = QTextCharFormat()
        # 內文一律純文字插入（不解讀成 HTML）
        for i, (title, text) in enumerate(quick_start_sections(registry)):
            if i:
                cursor.insertBlock()
                cursor.insertBlock()
            cursor.insertText(title, head)
            cursor.insertBlock()
            cursor.insertText(text, body)
        cursor.insertBlock()
        cursor.insertBlock()
        cursor.insertText(translate("Help", "完整的快捷鍵在「說明 ▸ 鍵盤快捷鍵一覽」。"), body)
        doc.setModified(False)
        col.addWidget(self.browser, 1)
        row = QHBoxLayout()
        row.addStretch(1)
        shortcuts = QPushButton(translate("Help", "鍵盤快捷鍵一覽…(&K)"))
        shortcuts.setObjectName("quickStart.shortcuts")
        shortcuts.clicked.connect(lambda: registry.action("help.shortcuts").trigger())
        close = QPushButton(translate("Help", "關閉"))
        close.setObjectName("quickStart.close")
        close.clicked.connect(self.accept)
        for b in (shortcuts, close):
            b.setAutoDefault(False)
            row.addWidget(b)
        col.addLayout(row)
        self.resize(640, 560)

    def text(self):
        return self.browser.toPlainText()


class TextDialog(Dialog):
    """一份純文字（隱私說明）：可以選取、複製；只有「複製」「關閉」。內文照純文字放，不解讀成 HTML。"""

    def __init__(self, win, name, title, text):
        super().__init__(win)
        self.setObjectName(name)
        self.setWindowTitle(title)
        col = QVBoxLayout(self)
        self.browser = QTextBrowser()
        self.browser.setObjectName(f"{name}.text")
        self.browser.setOpenLinks(False)
        self.browser.setPlainText(text)
        col.addWidget(self.browser, 1)
        row = QHBoxLayout()
        row.addStretch(1)
        copy = QPushButton(translate("Help", "複製(&C)"))
        copy.setObjectName(f"{name}.copy")
        copy.clicked.connect(lambda: QGuiApplication.clipboard().setText(self.browser.toPlainText()))
        close = QPushButton(translate("Help", "關閉"))
        close.setObjectName(f"{name}.close")
        close.clicked.connect(self.accept)
        for b in (copy, close):
            b.setAutoDefault(False)
            row.addWidget(b)
        col.addLayout(row)
        self.resize(680, 600)

    def text(self):
        return self.browser.toPlainText()


class Help(QObject):
    run = staticmethod(lambda d: d.exec())
    open_manual = staticmethod(open_manual)

    def __init__(self, win, registry):
        super().__init__(win)
        self.win = win
        self.reg = registry
        registry.action("help.shortcuts").triggered.connect(self.shortcuts)
        registry.action("help.contents").triggered.connect(self.contents)
        registry.action("help.platforms").triggered.connect(self.platforms)
        registry.action("help.privacy").triggered.connect(self.privacy)
        if "help.about" in registry.ids():
            registry.action("help.about").triggered.connect(self.about)
        if "help.devStats" in registry.ids():
            registry.action("help.devStats").triggered.connect(self.dev_stats)

    def contents(self):
        if not self.open_manual():
            self.run(QuickStartDialog(self.win, self.reg))

    def shortcuts(self):
        groups = shortcut_groups(self.reg)
        dlg = ListDialog(
            self.win,
            "dialog.shortcuts",
            translate("Help", "鍵盤快捷鍵一覽"),
            translate("Help", "依作用範圍分組。「指令面」的鍵只在歌詞表或時間軸本身有焦點時作用；打點模式中另有自己的鍵。"),
            [translate("Help", "動作"), translate("Help", "按鍵")],
            groups,
        )
        self.run(dlg)

    def about(self):
        from karastella_studio.about import AboutDialog

        self.run(AboutDialog(self.win, self.reg))

    def privacy(self):
        from karastella_qt import privacy

        self.run(TextDialog(self.win, "dialog.privacy", translate("Help", "隱私說明"), privacy.text()))

    def dev_stats(self):
        """開發用統計：Studio 與桌面歌詞的次數，JSON；可以複製、歸零。"""
        import json

        from karastella_qt import usage

        c = getattr(self.win, "usage", None)
        if c is not None:
            c.flush()
        settings = getattr(self.win, "settings_store", None)
        note = translate("Help", "僅測試版會記錄：指令、對話框、打點、警告與錯誤的次數（不記錄歌詞、檔名、路徑）；僅儲存於此電腦，不會對外傳送。回饋時請按「複製」後貼上。")

        def body():
            data = {"studio": c.data if c is not None else None, "lyrics": usage.other(settings, "lyrics")}
            return note + "\n\n" + json.dumps(data, ensure_ascii=False, indent=1)

        dlg = TextDialog(self.win, "dialog.devStats", translate("Help", "開發用統計"), body())
        if c is not None:
            from PySide6.QtWidgets import QPushButton

            reset = QPushButton(translate("Help", "歸零(&R)"))
            reset.setObjectName("dialog.devStats.reset")
            reset.setAutoDefault(False)

            def do_reset():
                c.reset()
                dlg.browser.setPlainText(body())

            reset.clicked.connect(do_reset)
            dlg.layout().itemAt(1).layout().insertWidget(1, reset)
        self.run(dlg)

    def platforms(self):
        here = current_platform()
        rows = [(p, d, n) for k, p, d, n in platform_rows()]
        mark = next((p for k, p, d, n in platform_rows() if k == here), None)
        dlg = ListDialog(
            self.win,
            "dialog.platforms",
            translate("Help", "桌面歌詞支援的平台"),
            translate("Help", "粗體為您目前的平台。"),
            [translate("Help", "平台"), translate("Help", "桌面歌詞"), translate("Help", "說明")],
            [(None, rows)],
            mark=mark,
        )
        self.run(dlg)
