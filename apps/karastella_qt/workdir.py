"""工作目錄：你的檔案唯一可寫的位置（design/dialogs §3「選擇工作目錄」「變更工作目錄」；settings 的 `general.workdir`）。

- 選之前由核心檢查（`ConfigStore.check_workdir`）：擋下設定資料夾、程式資料夾、外掛搜尋路徑相關的位置；
  磁碟根目錄、家目錄、系統資料夾要你確認；實際寫一個暫存檔再刪掉，確認寫得進去。
- 選資料夾用平台薄層（`karastella.folder_pick`，不經 Qt 的對話框）。
- 記到設定經設定模組（`Settings.save`）。
"""

import sys
from dataclasses import dataclass
from pathlib import Path

from karastella_qt.i18n import translate

# 作業系統分開記「選工作目錄」這個對話框的位置（karastella-shell 的 client_guid）
PICK_GUID = 0x6B6F746F_6E6F_6861_0002_000000000001


def reason_text(code):
    """檢查結果的說明（給畫面）；ok 回空字串。"""
    if code == "ok":
        return ""
    if code.startswith("read_only"):
        return translate("Workdir", "無法寫入這個資料夾（唯讀或沒有權限）。")
    return {
        "unset": translate("Workdir", "尚未設定工作目錄。"),
        "missing": translate("Workdir", "這個資料夾不存在（例如外接磁碟已移除）。"),
        "not_directory": translate("Workdir", "這不是資料夾。"),
        "settings_folder": translate("Workdir", "無法使用程式設定資料夾，也無法使用包含它或位於其中的資料夾。"),
        "program_folder": translate("Workdir", "無法使用程式所在的資料夾，也無法使用包含它或位於其中的資料夾。"),
        "plugin_path": translate("Workdir", "工作目錄不得與擴充外掛的搜尋路徑互相包含。"),
        "needs_confirm": translate("Workdir", "這是磁碟根目錄、家目錄或系統資料夾。"),
    }.get(code, translate("Workdir", "無法使用這個資料夾。"))


@dataclass
class Workdir:
    # 設定裡的工作目錄；None＝還沒選
    path: Path | None
    # 檢查結果：ok、missing、read_only:…、unset（還沒選）等
    status: str

    @property
    def usable(self):
        return self.path is not None and self.status == "ok"


def resolve(value):
    """設定裡的值 → 路徑。可攜模式存的相對路徑以程式資料夾為準（settings §2）。"""
    if not value:
        return None
    p = Path(value)
    return p if p.is_absolute() else Path(sys.executable).resolve().parent / p


def current(settings):
    """目前的工作目錄與狀態（啟動時與變更後呼叫；結果要更新到狀態列）。"""
    path = resolve(settings.load().get("general.workdir"))
    if path is None:
        return Workdir(None, "unset")
    # 已經用了的位置不再要求確認根目錄等（那時已確認過）
    return Workdir(path, settings.check_workdir(path, True))


def suggested_folder():
    """建議的起點：文件資料夾（提示建議在底下建一個以產品名稱命名的資料夾，由使用者在對話框裡建立）。"""
    from PySide6.QtCore import QStandardPaths

    docs = QStandardPaths.standardLocations(QStandardPaths.StandardLocation.DocumentsLocation)
    return Path(docs[0]) if docs else None


def change_text(old, new):
    """變更工作目錄前列出的：目前與新的位置、連帶影響（dialogs §3「變更工作目錄」）。"""
    return "\n".join(
        (
            translate("Workdir", "目前：{0}").format(old),
            translate("Workdir", "新的：{0}").format(new),
            "",
            translate("Workdir", "・之後的歌詞、專案、匯出、自動存檔與記錄檔都寫入新的位置；舊位置的檔案留在原處，不會搬移。"),
            translate("Workdir", "・桌面歌詞將一併改用新的位置；在新位置找不到目前的樣式包時，改用內建的預設樣式。"),
            translate("Workdir", "・目前的專案不在新位置時改為唯讀，儲存時另存至新位置；已設定的主要輸出將失效。"),
        )
    )


def choose(parent, settings, start=None, pick=None, confirm=None, warn=None, change=None):
    """讓你選一個工作目錄、檢查、記到設定；取消或沒選成回 None。

    `pick(start) -> Path|None`、`confirm(path) -> bool`、`warn(text)` 預設是真的對話框，測試時可以換掉；
    `change(path) -> bool`：選好、檢查過之後要不要真的改（沒給＝不問；第一次選的時候不用問）。
    """
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QMessageBox

    from karastella_qt import filedlg, plain

    if pick is None:

        def pick(folder):
            p = filedlg.folder_pick(
                parent,
                title=translate("Workdir", "選擇工作目錄"),
                ok_label=translate("Workdir", "選擇這個資料夾"),
                folder=None if folder is None else str(folder),
                client_guid=PICK_GUID,
            )
            return None if p is None else Path(p)

    if confirm is None:

        def confirm(path):
            box = QMessageBox(QMessageBox.Icon.Warning, translate("Workdir", "確認工作目錄"), translate("Workdir", "「{0}」是磁碟根目錄、家目錄或系統資料夾。歌詞、專案與匯出的檔案都將寫入此處，範圍過大。確定要使用嗎？").format(path), QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No, parent)
            box.setTextFormat(Qt.TextFormat.PlainText)
            box.setDefaultButton(QMessageBox.StandardButton.No)
            return box.exec() == QMessageBox.StandardButton.Yes

    if warn is None:

        def warn(text):
            plain.warning(parent, translate("Workdir", "無法使用這個資料夾"), text)

    folder = start if start is not None else suggested_folder()
    while True:
        path = pick(folder)
        if path is None:
            return None
        code = settings.check_workdir(path, False)
        if code == "needs_confirm":
            if not confirm(path):
                folder = path
                continue
            code = settings.check_workdir(path, True)
        if code != "ok":
            warn(reason_text(code))
            folder = path
            continue
        if change is not None and not change(path):
            return None
        saved = settings.save({"general.workdir": str(path)})
        if not saved.ok:
            warn(translate("Workdir", "無法儲存設定：工作目錄未變更。（{0}）").format(saved.code))
            return None
        return path


def first_run(parent, settings):
    """第一次啟動、還沒有工作目錄時（dialogs §3「選擇工作目錄」）：選擇…／稍後。回選到的路徑或 None。"""
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QMessageBox

    box = QMessageBox(parent)
    box.setTextFormat(Qt.TextFormat.PlainText)
    box.setIcon(QMessageBox.Icon.Information)
    box.setWindowTitle(translate("Workdir", "選擇工作目錄"))
    box.setText(translate("Workdir", "{app} 只會將您的檔案（歌詞、專案、匯出、自動存檔、記錄檔）寫入工作目錄，其他位置一律唯讀。"))
    box.setInformativeText(translate("Workdir", "建議在文件資料夾中建立「{app}」資料夾。若選擇「稍後」，存檔與匯出等需要寫入檔案的功能將暫時停用；日後可從「檔案 ▸ 工作目錄 ▸ 變更…」設定。"))
    choose_btn = box.addButton(translate("Workdir", "選擇…(&C)"), QMessageBox.ButtonRole.AcceptRole)
    box.addButton(translate("Workdir", "稍後(&L)"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(choose_btn)
    box.exec()
    if box.clickedButton() is not choose_btn:
        return None
    return choose(parent, settings)
