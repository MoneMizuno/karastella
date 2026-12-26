"""工具 ▸ 修復捷徑…（sandbox-paths §4 的具名例外）。

開始功能表、桌面的 Karastella Studio／Karastella Lyrics 捷徑，與登入時啟動桌面歌詞（Startup 資料夾）。勾好、按確定、
再確認一次才寫；只建或刪這五個名字，別人的同名捷徑不動（karastella-shell 的 shortcut）。只在正式版（有程式資料夾）
的 Windows 上提供。
"""

from karastella_qt import brand, plain
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtGui import QPalette
from PySide6.QtWidgets import QCheckBox, QDialog, QDialogButtonBox, QHBoxLayout, QLabel, QStyle, QVBoxLayout

ROWS = (("menu", "studio"), ("menu", "lyrics"), ("desktop", "studio"), ("desktop", "lyrics"), ("startup", "lyrics"))


def available(program_dir):
    import karastella

    return program_dir is not None and hasattr(karastella, "shortcut_state")


def row_text(place, app):
    # 捷徑的名稱（品牌模組；修復捷徑只在正式版出現＝官方建置，docs/design/branding.md §3）
    name = brand.english("studio") if app == "studio" else translate("Links", "{lyrics}（桌面歌詞）")
    if place == "menu":
        return translate("Links", "開始功能表：{0}").format(name)
    if place == "desktop":
        return translate("Links", "桌面：{0}").format(name)
    return translate("Links", "登入 Windows 時自動啟動 {0}").format(name)


def status_text(status, target):
    if status == "current":
        return translate("Links", "（已建立）")
    if status == "stale":
        return translate("Links", "（指向舊的位置：{0}；按「確定」後將修復）").format(target or "")
    if status == "other":
        return translate("Links", "（已有同名但不屬於 {app} 的捷徑：{0}；不會變更）").format(target or "")
    return translate("Links", "（未建立）")


def status_line(status, target):
    """勾選下面那一行的現況：和 `status_text` 同一句，去掉頭尾的括號（兩行版面）。"""
    s = status_text(status, target).strip()
    if s[:1] in ("（", "(") and s[-1:] in ("）", ")"):
        s = s[1:-1].strip()
    return s


class LinksDialog(Dialog):
    """`state` 回 [(place, app, status, target)]；`apply(place, app, enable)` 回 (status, target)。測試換掉這兩個。"""

    def __init__(self, parent, state, apply):
        super().__init__(parent)
        self.setObjectName("dialog.links")
        self.setWindowTitle(translate("Links", "修復捷徑"))
        self._apply = apply
        # 會換行的說明與路徑讓對話框縮得太窄：至少約 40 個全形字寬（藍圖 560 px，PV-123）
        self.setMinimumWidth(self.fontMetrics().horizontalAdvance("言") * 40)
        col = QVBoxLayout(self)
        note = QLabel(translate("Links", "請勾選需要的捷徑；取消勾選會刪除既有的捷徑。按「確定」後，將再次列出要執行的動作。僅會建立或刪除 {app} 本身的捷徑。"))
        note.setWordWrap(True)
        col.addWidget(note)
        self.boxes = {}
        self.statuses = {}
        self.before = {}
        style = self.style()
        # 現況那一行和勾選的文字對齊：方框寬＋方框與文字的間距
        indent = style.pixelMetric(QStyle.PixelMetric.PM_IndicatorWidth) + style.pixelMetric(QStyle.PixelMetric.PM_CheckBoxLabelSpacing)
        for place, app, status, target in state():
            b = QCheckBox(row_text(place, app))
            b.setObjectName(f"dialog.links.{place}.{app}")
            b.setChecked(status in ("current", "stale"))
            b.setEnabled(status != "other")
            line = QHBoxLayout()
            line.setContentsMargins(indent, 0, 0, 0)
            line.setSpacing(4)
            if status == "other":
                icon = QLabel()
                size = style.pixelMetric(QStyle.PixelMetric.PM_SmallIconSize)
                icon.setPixmap(style.standardIcon(QStyle.StandardPixmap.SP_MessageBoxWarning).pixmap(size, size))
                icon.setAlignment(Qt.AlignmentFlag.AlignTop)
                line.addWidget(icon)
            s = QLabel(status_line(status, target))
            s.setObjectName(f"dialog.links.{place}.{app}.status")
            s.setWordWrap(True)
            s.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)  # 路徑可以選起來複製
            f = s.font()
            f.setPointSizeF(f.pointSizeF() * 0.9)
            s.setFont(f)
            if status != "other":
                s.setForegroundRole(QPalette.ColorRole.PlaceholderText)  # 一般的現況淡一點；警示那一列用正常的字色
            line.addWidget(s, 1)
            row = QVBoxLayout()
            row.setSpacing(0)
            row.addWidget(b)
            row.addLayout(line)
            col.addLayout(row)
            self.boxes[(place, app)] = b
            self.statuses[(place, app)] = s
            self.before[(place, app)] = status
        bb = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        bb.accepted.connect(self.accept)
        bb.rejected.connect(self.reject)
        col.addWidget(bb)

    def changes(self):
        """要做的事：[(place, app, enable)]。勾了而且不是 current、或沒勾而且現在是我們的。"""
        out = []
        for key, b in self.boxes.items():
            before = self.before[key]
            if not b.isEnabled():
                continue
            if b.isChecked() and before != "current":
                out.append((*key, True))
            elif not b.isChecked() and before in ("current", "stale"):
                out.append((*key, False))
        return out

    def confirm_text(self, changes):
        lines = []
        for place, app, enable in changes:
            verb = translate("Links", "建立") if enable else translate("Links", "刪除")
            lines.append(f"・{verb}：{row_text(place, app)}")
        return translate("Links", "要執行下列動作嗎？") + "\n\n" + "\n".join(lines)

    def run_changes(self, changes):
        """套用；回傳失敗的 [(row 文字, 原因)]。"""
        failed = []
        for place, app, enable in changes:
            try:
                status, target = self._apply(place, app, enable)
            except OSError as e:
                failed.append((row_text(place, app), str(e)))
                continue
            if status == "other":
                failed.append((row_text(place, app), status_text(status, target)))
        return failed


class Links:
    """把指令接上（Studio 的 app.py 在正式版登錄 `tools.repairShortcuts`）。"""

    ask = staticmethod(lambda parent, title, text: plain.confirm(parent, title, text, translate("Links", "修復(&R)"), translate("Links", "取消")))
    tell = staticmethod(lambda parent, title, text: plain.information(parent, title, text))
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, registry, program_dir, state=None, apply=None):
        import karastella

        self.win = win
        self.program_dir = program_dir
        self._state = state or (lambda: karastella.shortcut_state(str(program_dir)))
        self._apply = apply or (lambda place, app, enable: karastella.shortcut_apply(str(program_dir), place, app, enable))
        registry.action("tools.repairShortcuts").triggered.connect(self.open)

    def open(self):
        try:
            dlg = LinksDialog(self.win, self._state, self._apply)
        except OSError as e:
            self.tell(self.win, translate("Links", "修復捷徑"), translate("Links", "無法讀取捷徑的狀態：{0}").format(e))
            return
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        changes = dlg.changes()
        if not changes:
            return
        if not self.ask(self.win, translate("Links", "修復捷徑"), dlg.confirm_text(changes)):
            return
        failed = dlg.run_changes(changes)
        if failed:
            body = "\n".join(f"・{row}：{why}" for row, why in failed)
            self.tell(self.win, translate("Links", "修復捷徑"), translate("Links", "下列項目未能完成：") + "\n\n" + body)
        else:
            self.tell(self.win, translate("Links", "修復捷徑"), translate("Links", "已依您選取的項目設定捷徑。"))
