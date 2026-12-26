"""說明 ▸ 關於（docs/design/branding.md §5）：圖示、名稱、版本、是不是官方建置、授權與隱私說明的入口。

- 名稱與版本都從核心的 `brand` 取（karastella_qt.brand）：只有官方建置顯示正式名稱，zh-TW 多一行中文名稱。
- 「第三方授權」「隱私說明」直接觸發選單上同名的指令（help.licenses、help.privacy），不另開一套。
- 建置號（打包流程的 YYYYMMDD.NN）程式取不到，不顯示；版本是發行序號（`0.1.0-alpha.<n>`），開發版另標「開發版」。
- 內容是 `AboutBody`：對話框與桌面歌詞設定的最後一頁「關於」共用。
- 桌面歌詞共用同一個對話框（`app="lyrics"`）：名稱、圖示、說明換成桌面歌詞的；它沒有 Studio 的選單指令，
  授權與隱私說明由呼叫端給 `handlers`（{"licenses": 函式, "privacy": 函式}）。
"""

from karastella_qt import brand, icons
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialogButtonBox, QHBoxLayout, QLabel, QPushButton, QVBoxLayout, QWidget


def version_text():
    """「版本 0.1.0」；開發版是「版本 0.1.0（開發版）」。"""
    label, release = brand.version()
    if release:
        return translate("About", "版本 {0}").format(label)
    return translate("About", "版本 {0}（開發版）").format(label)


def description(app):
    if app == "lyrics":
        return translate("About", "播放器播放時，將逐字歌詞顯示於桌面。授權：MIT／Apache-2.0。")
    return translate("About", "動態（逐字）歌詞編輯器。授權：MIT／Apache-2.0。")


class AboutBody(QWidget):
    """關於的內容（圖示、名稱、版本、建置、說明，以及授權與隱私說明兩顆按鈕）：對話框與桌面歌詞設定的最後一頁「關於」
    共用同一份（藍圖 bp-lyrics-about-tab.png）。沒有「確定」：對話框自己加，設定頁用它的取消／確定。"""

    def __init__(self, parent=None, registry=None, app="studio", handlers=None):
        super().__init__(parent)
        self.app = app
        self.setObjectName(f"about.{app}")
        col = QVBoxLayout(self)
        col.setContentsMargins(0, 0, 0, 0)
        top = QHBoxLayout()
        icon = QLabel()
        icon.setPixmap(icons.app_icon(app).pixmap(64, 64))
        icon.setAlignment(Qt.AlignmentFlag.AlignTop)
        top.addWidget(icon)
        text = QVBoxLayout()
        self.name = QLabel(brand.english(app))
        f = self.name.font()
        f.setPointSizeF(f.pointSizeF() * 1.6)
        f.setBold(True)
        self.name.setFont(f)
        text.addWidget(self.name)
        # 中文名稱只在官方建置的 zh-TW（branding §1）
        self.chinese = None
        line = brand.chinese_line(app)
        if line:
            self.chinese = QLabel(line)
            g = self.chinese.font()
            g.setPointSizeF(g.pointSizeF() * 1.2)
            self.chinese.setFont(g)
            text.addWidget(self.chinese)
        self.version = QLabel(version_text())
        self.version.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        text.addWidget(self.version)
        if brand.OFFICIAL:
            self.build = QLabel(translate("About", "官方建置"))
        else:
            # 刻意寫正式名稱：說明這不是 Karastella 的官方發行版（branding §2）
            self.build = QLabel(translate("About", "非官方建置：這是從原始碼建置的版本，不是 Karastella 的官方發行版。"))
            self.build.setWordWrap(True)
        text.addWidget(self.build)
        text.addSpacing(8)
        desc = QLabel(description(app))
        desc.setWordWrap(True)
        text.addWidget(desc)
        top.addLayout(text, 1)
        col.addLayout(top)
        self.buttons = QHBoxLayout()
        self.licenses = QPushButton(translate("About", "第三方授權(&L)…"))
        self.privacy = QPushButton(translate("About", "隱私說明(&P)…"))
        for b, key, cmd in ((self.licenses, "licenses", "help.licenses"), (self.privacy, "privacy", "help.privacy")):
            b.setAutoDefault(False)
            if handlers is not None and handlers.get(key) is not None:
                b.clicked.connect(lambda _c=False, f=handlers[key]: f())
            elif registry is not None and cmd in registry.ids():
                b.clicked.connect(registry.action(cmd).trigger)
            else:
                b.setEnabled(False)
            self.buttons.addWidget(b)
        self.buttons.addStretch(1)
        col.addLayout(self.buttons)


class AboutDialog(Dialog):
    def __init__(self, parent, registry=None, app="studio", handlers=None):
        super().__init__(parent)
        self.app = app
        self.setObjectName("dialog.about")
        if app == "lyrics":
            self.setWindowTitle(translate("About", "關於 {lyrics}"))
        else:
            self.setWindowTitle(translate("About", "關於 {studio}"))
        col = QVBoxLayout(self)
        self.body = AboutBody(self, registry, app, handlers)
        col.addWidget(self.body)
        # 測試與呼叫端照舊用這幾個名字
        for k in ("name", "chinese", "version", "build", "licenses", "privacy"):
            setattr(self, k, getattr(self.body, k))
        box = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok)
        box.accepted.connect(self.accept)
        self.body.buttons.addWidget(box)
        self.setMinimumWidth(460)
