"""擴充外掛的載入（extension-and-abi §2；settings §8.12 `[plugins]`）。

- 搜尋路徑照設定（預設 `extensions`）；相對路徑以程式資料夾為準（和 CLI 相同）。開發版另外加上工作區裡建好的
  外掛資料夾（`apps/run_studio.py` 給 `extra`）。
- 執行環境建不起來時照常執行、只認內建格式，原因寫進記錄檔與狀態列（失敗就寫失敗）。
"""

from pathlib import Path

import karastella

# 掃到的外掛：外掛 id → 名稱、格式 id → 名稱（診斷的句子寫名稱用；每次 `load` 更新）
NAMES = {}
FORMATS = {}


def search_dirs(settings, program_dir, extra=()):
    values = settings.load().get("plugins.search_paths", ["extensions"]) if settings is not None else ["extensions"]
    out = []
    for v in values or []:
        p = Path(v)
        if not p.is_absolute():
            if program_dir is None:
                continue
            p = Path(program_dir) / p
        out.append(p)
    out.extend(Path(e) for e in extra)
    return out


def load(settings, program_dir, extra=(), config_dir=None):
    """回傳 (karastella.Plugins 或 None, 失敗的說明或 None)。"""
    dirs = [str(d) for d in search_dirs(settings, program_dir, extra)]
    try:
        found = karastella.Plugins(dirs, config_dir=None if config_dir is None else str(config_dir))
    except RuntimeError as e:
        return None, str(e)
    remember_names(found)
    # 啟動時就在背景編好，開第一個檔時畫面不必等
    found.warm_up()
    return found, None


def remember_names(found):
    """記下名稱；同一個外掛掃到兩份時用的是排前面、有載入的那一份。"""
    NAMES.clear()
    FORMATS.clear()
    for d in found.details():
        if d.get("name"):
            NAMES.setdefault(d["id"], d["name"])
        for fid, name, _read, _write in d["formats"]:
            if name:
                FORMATS.setdefault(fid, name)
