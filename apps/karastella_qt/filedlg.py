"""檔案與資料夾對話框的唯一入口（design/dialogs §1.1）。

照平台分三條路（原本每個呼叫點直接用平台薄層，macOS 上一選工作目錄就丟
`NotImplementedError`、Studio 只能唯讀；畫面測試都把選檔換成假的，沒有測到真的對話框）：

1. **有平台薄層**（Windows、macOS）：`karastella.file_open`／`file_save`／`folder_pick`（Windows 是 Common Item Dialog，
   macOS 是 NSOpenPanel、NSSavePanel；都不經 Qt）。
2. **Linux**：Qt 的 `QFileDialog`（照桌面環境的平台外掛：GTK、xdg-desktop-portal 或 Qt 自己的）。它關閉時會把最近的資料夾
   寫進 Qt 的共用設定；`karastella_qt.settings.redirect_qt_settings` 已經把那份改到程式設定資料夾的 `qt/`（建 Settings 時做）。
3. **兩者都不能用**（Qt 的共用設定改不了位置的平台，不用 `QFileDialog`）：請使用者輸入完整路徑（PV-124）。

對話框只是「讓使用者指出路徑」：選到的路徑之後照樣經核心的沙箱閘門讀寫，這裡不碰檔案。
傳回值和平台薄層一樣：開檔＝`list[Path] | None`、存檔＝`(Path, 選的篩選序號) | None`、資料夾＝`Path | None`；取消回 `None`。
"""

import re
from pathlib import Path

import karastella
from PySide6.QtWidgets import QDialog, QFileDialog, QInputDialog, QMessageBox

from karastella_qt import plain, settings
from karastella_qt.i18n import translate


def _name_filters(filters):
    """`[(名稱, [樣式…])]` → Qt 的「名稱 (樣式 樣式)」。"""
    return [f"{name} ({' '.join(patterns)})" for name, patterns in filters]


def _exec(dlg):
    """顯示 Qt 的對話框（測試換成假的）。"""
    return dlg.exec()


def _ask_text(parent, title, label, text):
    """暫時的輸入路徑框（測試換成假的）；回 (文字, 按了確定)。"""
    return QInputDialog.getText(parent, title or "", label, text=text)


def _use_qt_dialog():
    return settings.qt_settings_dir() is not None


def _qt_dialog(parent, title, ok_label, folder, filters, filter_index, file_name):
    dlg = QFileDialog(parent, title or "")
    if folder:
        dlg.setDirectory(str(folder))
    names = _name_filters(filters or [])
    if names:
        dlg.setNameFilters(names)
        dlg.selectNameFilter(names[min(max(filter_index, 0), len(names) - 1)])
    if file_name:
        dlg.selectFile(file_name)
    if ok_label:
        dlg.setLabelText(QFileDialog.DialogLabel.Accept, ok_label)
    return dlg, names


def _typed(parent, title, label, default, must_exist, want_dir):
    """暫時的輸入路徑（macOS）：輸入、檢查存在與種類；不對就說明再問；取消回 None。"""
    text = default
    while True:
        value, ok = _ask_text(parent, title, label, text)
        if not ok or not value.strip():
            return None
        p = Path(value.strip().strip('"')).expanduser()
        if not must_exist or (p.is_dir() if want_dir else p.is_file()):
            return p
        plain.warning(parent, title or "", translate("FileDialog", "找不到「{0}」。").format(str(p)))
        text = value


def _matching_filter(path, filters, fallback):
    suffix = path.suffix.lower()
    for i, (_name, patterns) in enumerate(filters):
        if any(pat.lower() == "*" + suffix for pat in patterns):
            return i
    return fallback


def file_open(parent, *, title=None, ok_label=None, folder=None, client_guid=None, filters=(), filter_index=0, file_name=None, multi=False):
    """開啟檔案；取消回 None。"""
    try:
        return karastella.file_open(
            int(parent.winId()),
            title=title,
            ok_label=ok_label,
            folder=None if folder is None else str(folder),
            client_guid=client_guid,
            filters=list(filters),
            filter_index=filter_index,
            file_name=file_name,
            multi=multi,
        )
    except NotImplementedError:
        pass
    if not _use_qt_dialog():
        default = str(Path(folder) / file_name) if folder and file_name else str(folder or "")
        p = _typed(parent, title, translate("FileDialog", "請輸入檔案的完整路徑（此平台的檔案對話框尚未完成）："), default, True, False)
        return None if p is None else [p]
    dlg, _ = _qt_dialog(parent, title, ok_label, folder, filters, filter_index, file_name)
    dlg.setAcceptMode(QFileDialog.AcceptMode.AcceptOpen)
    dlg.setFileMode(QFileDialog.FileMode.ExistingFiles if multi else QFileDialog.FileMode.ExistingFile)
    if _exec(dlg) != QDialog.DialogCode.Accepted:
        return None
    paths = [Path(p) for p in dlg.selectedFiles()]
    return paths or None


def file_save(parent, *, title=None, ok_label=None, folder=None, client_guid=None, filters=(), filter_index=0, file_name=None, default_extension=None, overwrite_prompt=True, check=None):
    """另存新檔；取消回 None，否則回 (路徑, 選的篩選序號)。

    `check`：(文字, 一開始有沒有勾)——多一個核取方塊，這時回 (路徑, 篩選序號, 有沒有勾)。
    """
    try:
        r = karastella.file_save(
            int(parent.winId()),
            title=title,
            ok_label=ok_label,
            folder=None if folder is None else str(folder),
            client_guid=client_guid,
            filters=list(filters),
            filter_index=filter_index,
            file_name=file_name,
            default_extension=default_extension,
            overwrite_prompt=overwrite_prompt,
            check=check,
        )
        return r if r is None or check is not None else r[:2]
    except NotImplementedError:
        pass
    if not _use_qt_dialog():
        default = str(Path(folder) / (file_name or "")) if folder else (file_name or "")
        p = _typed(parent, title, translate("FileDialog", "請輸入要儲存的完整路徑（此平台的檔案對話框尚未完成）："), default, False, False)
        if p is None:
            return None
        if not p.suffix and default_extension:
            p = p.with_suffix("." + default_extension)
        if overwrite_prompt and p.exists():
            ask = plain.question(parent, title or "", translate("FileDialog", "「{0}」已經存在。要取代嗎？").format(str(p)))
            if ask != QMessageBox.StandardButton.Yes:
                return None
        return _with_check(parent, title, check, p, _matching_filter(p, list(filters), filter_index))
    dlg, names = _qt_dialog(parent, title, ok_label, folder, filters, filter_index, file_name)
    dlg.setAcceptMode(QFileDialog.AcceptMode.AcceptSave)
    dlg.setFileMode(QFileDialog.FileMode.AnyFile)
    if default_extension:
        dlg.setDefaultSuffix(default_extension)
    if not overwrite_prompt:
        dlg.setOption(QFileDialog.Option.DontConfirmOverwrite, True)
    if _exec(dlg) != QDialog.DialogCode.Accepted:
        return None
    chosen = dlg.selectedFiles()
    if not chosen:
        return None
    selected = dlg.selectedNameFilter()
    index = names.index(selected) if selected in names else 0
    return _with_check(parent, title, check, Path(chosen[0]), index)


def _with_check(parent, title, check, path, index):
    """沒有平台薄層時對話框裡放不進核取方塊：選好位置之後再問一次（預設照原本有沒有勾）。"""
    if check is None:
        return path, index
    text, on = check
    B = QMessageBox.StandardButton
    text = re.sub(r"\(&\w\)", "", text)
    answer = plain.question(parent, title or "", text, B.Yes | B.No, B.Yes if on else B.No)
    return path, index, answer == B.Yes


def folder_pick(parent, *, title=None, ok_label=None, folder=None, client_guid=None):
    """選資料夾；取消回 None。"""
    try:
        return karastella.folder_pick(
            int(parent.winId()),
            title=title,
            ok_label=ok_label,
            folder=None if folder is None else str(folder),
            client_guid=client_guid,
        )
    except NotImplementedError:
        pass
    if not _use_qt_dialog():
        return _typed(parent, title, translate("FileDialog", "請輸入資料夾的完整路徑（此平台尚未提供資料夾對話框）："), str(folder or ""), True, True)
    dlg, _ = _qt_dialog(parent, title, ok_label, folder, (), 0, None)
    dlg.setAcceptMode(QFileDialog.AcceptMode.AcceptOpen)
    dlg.setFileMode(QFileDialog.FileMode.Directory)
    dlg.setOption(QFileDialog.Option.ShowDirsOnly, True)
    if _exec(dlg) != QDialog.DialogCode.Accepted:
        return None
    chosen = dlg.selectedFiles()
    return Path(chosen[0]) if chosen else None


def open_folder(path):
    """「開啟所在資料夾」（lyrics-ui §9.2）：只用檔案總管打開、不寫入任何檔案；檔案取上一層，確認是資料夾才開（不會執行檔案）。"""
    from pathlib import Path

    from PySide6.QtCore import QUrl
    from PySide6.QtGui import QDesktopServices

    if not path:
        return False
    p = Path(path)
    target = p if p.is_dir() else p.parent
    if not target.is_dir():
        return False
    return QDesktopServices.openUrl(QUrl.fromLocalFile(str(target)))
