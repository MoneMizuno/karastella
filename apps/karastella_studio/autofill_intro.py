"""打點時自動補停留字元的說明（space-pullback §7.1 P-2；時機暫定，PV-106）。

- 第一次進打點模式時（`timing.stall_autofill_write` 是 `off`、`[reminders] stall_autofill_intro` 不是 `never`）跳出來：
  說明效果、展示套用前後（本專案自己的示範句，不是任何歌詞），選「每蓋一下就補」或「離開打點模式時列出來」後按
  「開啟」；按「確認」先不開（下次進打點模式還會跳）；勾「不再提醒」就不再跳。
- 預設關：一般人可能覺得是非預期的行為（你 說）；開了之後也只補完全沒有時間的空格與標點，既有的時間不動。
"""

from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtGui import QFontDatabase
from PySide6.QtWidgets import (
    QButtonGroup,
    QCheckBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QRadioButton,
    QVBoxLayout,
)

KEY = "timing.stall_autofill_write"
REMINDER = "reminders.stall_autofill_intro"
# 示範：本專案自己的句子（逗號與空白沒有時間 → 補在下一個字前 75 ms）
BEFORE = "[00:12.00]<00:12.00>Hello, <00:12.80>world"
AFTER = "[00:12.00]<00:12.00>Hello<00:12.73>, <00:12.80>world"


def should_show(settings):
    """要不要跳：自動補完還是關的、沒有勾過「不再提醒」。"""
    loaded = settings.load() if settings is not None else None
    if loaded is None:
        return False
    return (loaded.get(KEY) or "off") == "off" and loaded.get(REMINDER) != "never"


class AutofillIntro(Dialog):
    # 測試換掉對話框的顯示方式：run(dialog) → exec 的結果（conftest 預設不顯示、當作「確認」）
    run = staticmethod(lambda d: d.exec())

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setObjectName("dialog.autofillIntro")
        self.setWindowTitle(translate("AutofillIntro", "打點時自動補停留字元"))
        col = QVBoxLayout(self)
        intro = QLabel(translate(
            "AutofillIntro",
            "打點時，沒有時間的空格與標點（例如「Hello, world」中的「, 」）會被掃光緩慢掃過，看起來像是字被拉長。"
            "啟用自動補完後，{app} 會為這些位置補上一個時間（下一個字前 75 ms），讓前一個字亮到最後，空格與標點只在最後一瞬間掃過。"
            "您已標記的時間一律不變更。預設為關閉。"))
        intro.setWordWrap(True)
        intro.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(intro)
        mono = QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont)
        form = QFormLayout()
        for label, text, name in ((translate("AutofillIntro", "套用前："), BEFORE, "before"), (translate("AutofillIntro", "套用後："), AFTER, "after")):
            v = QLabel(text)
            v.setObjectName("autofillIntro." + name)
            v.setFont(mono)
            v.setTextFormat(Qt.TextFormat.PlainText)
            v.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
            form.addRow(label, v)
        col.addLayout(form)
        # 補的時候標點會切成自己的一格，第一次就說清楚
        cell = QLabel(translate(
            "AutofillIntro",
            "補上時間時，標點與空格會切成獨立的一格（例如「Hello」「, 」「world」），打點時游標會跳過它們，不需要您蓋章。"
            "若要自行決定某個標點的時間，請先不要啟用，依一般的站蓋章。"))
        cell.setObjectName("autofillIntro.cell")
        cell.setWordWrap(True)
        cell.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(cell)
        self.mode_tap = QRadioButton(translate("AutofillIntro", "每蓋一次章即補上剛經過的那一段(&T)"))
        self.mode_tap.setObjectName("autofillIntro.tap")
        self.mode_exit = QRadioButton(translate("AutofillIntro", "離開打點模式時列出，勾選後套用(&E)"))
        self.mode_exit.setObjectName("autofillIntro.exit")
        group = QButtonGroup(self)
        group.addButton(self.mode_tap)
        group.addButton(self.mode_exit)
        self.mode_tap.setChecked(True)
        col.addWidget(self.mode_tap)
        col.addWidget(self.mode_exit)
        note = QLabel(translate("AutofillIntro", "日後可在「選項 ▸ 時間與補完」變更。"))
        note.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(note)
        self.never = QCheckBox(translate("AutofillIntro", "不再提醒(&N)"))
        self.never.setObjectName("autofillIntro.never")
        col.addWidget(self.never)
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.confirm = QPushButton(translate("AutofillIntro", "確認（先不開）(&C)"))
        self.confirm.setObjectName("autofillIntro.confirm")
        self.confirm.setAutoDefault(False)
        self.confirm.clicked.connect(self.reject)
        self.enable = QPushButton(translate("AutofillIntro", "開啟(&O)"))
        self.enable.setObjectName("autofillIntro.enable")
        self.enable.setDefault(True)
        self.enable.clicked.connect(self.accept)
        buttons.addWidget(self.confirm)
        buttons.addWidget(self.enable)
        col.addLayout(buttons)

    def mode(self):
        return "exit" if self.mode_exit.isChecked() else "tap"


def ask(win, settings):
    """跳說明（要跳的話）；照按的按鈕存設定。回傳存完之後的模式（`off`｜`tap`｜`exit`）。"""
    if not should_show(settings):
        loaded = settings.load() if settings is not None else None
        return (loaded.get(KEY) if loaded is not None else None) or "off"
    dlg = AutofillIntro(win)
    accepted = AutofillIntro.run(dlg) == QDialog.DialogCode.Accepted
    changes = {}
    if accepted:
        changes[KEY] = dlg.mode()
    if dlg.never.isChecked():
        changes[REMINDER] = "never"
    if changes:
        settings.save(changes)
    return changes.get(KEY, "off")
