"""正式版的入口共用的部分：發行資料夾 `app\\run_<程式>.py` 只呼叫 `start`。

啟動程式（官方建置是 `Karastella Studio.exe`／`Karastella Lyrics.exe`，自行建置的版本用自己的名稱；crate `karastella-launcher`）執行
`runtime\\python.exe -I -B -X utf8 app\\run_<程式>.py --program-dir=<程式資料夾> <原本的參數>`。這裡：
1. 只認**第一個**參數的 `--program-dir=`（使用者自己給的同名參數排在後面，照一般參數處理）；
2. 交給核心（`karastella.set_program_dir`：設定的可攜標記、「工作目錄不得在程式資料夾裡」的檢查都以它為準）；
3. 設工作列身分（`Karastella.Studio`／`Karastella.Lyrics`），互相開啟、改語言後重開改用對方／自己的啟動程式（`instance.LAUNCHER`）；
4. 設定資料夾交 None（正式位置，settings §2；有可攜標記時核心自己改到程式資料夾）、翻譯在 `i18n\\`、外掛搜尋以程式資料夾為準，
   不帶任何開發用的路徑。

錯誤訊息寫到 stderr：啟動程式會讀最後幾行、用訊息方塊顯示（那時記錄檔還不存在）。
"""

import sys
from pathlib import Path

FLAG = "--program-dir="
# 工作列身分（捷徑帶同一個）
APP_IDS = {"studio": "Karastella.Studio", "lyrics": "Karastella.Lyrics"}


def launchers(kotonoha_module=None):
    """兩個啟動程式的檔名：{程式: 檔名}（名稱照核心的 `brand`，官方與非官方建置不同）。"""
    if kotonoha_module is None:
        import karastella as kotonoha_module
    return {app: kotonoha_module.brand_executable(app) for app in APP_IDS}


class StartError(Exception):
    """入口不是經啟動程式叫起來的，或程式資料夾不對；訊息給使用者看（啟動程式顯示）。"""


def take_program_dir(argv):
    """從 `argv`（含程式名稱）拿掉並回傳第一個參數的程式資料夾；不是就丟 StartError。"""
    if len(argv) < 2 or not argv[1].startswith(FLAG):
        raise StartError("Please start the program from {studio} or {lyrics}.".format(**launchers()))
    raw = argv.pop(1)[len(FLAG) :]
    d = Path(raw)
    if not d.is_absolute() or not d.is_dir():
        raise StartError(f"The program folder is not usable: {raw}")
    return d


def prepare(app, argv, kotonoha_module=None):
    """`start` 的前半（測試直接呼叫）：回傳 (程式資料夾, 給 main 的參數)。"""
    from karastella_qt import instance

    program_dir = take_program_dir(argv)
    if kotonoha_module is None:
        import karastella as kotonoha_module
    if not kotonoha_module.set_program_dir(str(program_dir)):
        raise StartError(f"The program folder could not be set: {program_dir}")
    # 建任何視窗之前（其他平台回 False，不算錯）
    kotonoha_module.set_app_id(APP_IDS[app])
    instance.LAUNCHER.clear()
    instance.LAUNCHER.update({name: program_dir / exe for name, exe in launchers(kotonoha_module).items()})
    return program_dir, {"argv": argv, "config_dir": None, "i18n_dir": program_dir / "i18n", "program_dir": program_dir}


def start(app):
    """正式版的入口：`app` 是 "studio" 或 "lyrics"。回傳結束碼。"""
    try:
        _program_dir, kwargs = prepare(app, sys.argv)
    except StartError as e:
        print(e, file=sys.stderr)
        return 2
    if app == "studio":
        from karastella_studio.app import main
    else:
        from karastella_lyrics.app import main
    return main(**kwargs)
