"""開發用的啟動器（studio.cmd 呼叫）。

可攜 Python 以 `-I -B` 執行：`-I` 會忽略 PYTHONPATH，所以這裡自己把 `target/studio/site/`
（`cargo xtask studio` 裝的 `karastella` 模組）與 `apps/` 放進 sys.path；程式設定資料夾用工作區裡的
`target/studio/config/`。
"""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "target" / "studio" / "site"

if not (SITE / "karastella").is_dir():
    print(f"還沒建開發用的執行環境：先在工作區跑 cargo xtask studio（找不到 {SITE}）", file=sys.stderr)
    sys.exit(2)

sys.path[:0] = [str(SITE), str(ROOT / "apps")]

# 開發版沒有安裝目錄的 fonts/：程式附的字型用 cargo xtask studio 排好的 target/studio/fonts/（明體包＋黑體包）
# （karastella.program_fonts_dir 先看這個環境變數；正式版不設，用程式資料夾的 fonts/；測試不設＝照系統字型）
# 還沒重跑過 cargo xtask studio 的，先用明體包
_FONTS = next((d for d in (ROOT / "target" / "studio" / "fonts", ROOT / "target" / "fontpack" / "mincho") if d.is_dir()), None)
if _FONTS is not None:
    import os

    os.environ.setdefault("KARASTELLA_PROGRAM_FONTS", str(_FONTS))

from karastella_studio.app import main

# 開發版的程式設定資料夾放在工作區裡（target/studio/config/）：正式的位置（%LOCALAPPDATA%\Karastella）
# 在工作目錄以外，開發中不寫那裡（只寫工作目錄）
# 翻譯檔由 cargo xtask studio 編到 target/studio/i18n/。
# 外掛：開發版的程式資料夾當作 target/studio/（設定的預設搜尋路徑 extensions 在它底下，沒有就是沒有），
# 另外加上工作區裡建好的外掛：範例（cargo xtask check 建）與本機另外建的外掛（target/local-extensions/，有才加）。
EXTRA = [d for d in (ROOT / "target" / "examples" / "extensions", ROOT / "target" / "local-extensions") if d.is_dir()]
sys.exit(
    main(
        config_dir=ROOT / "target" / "studio" / "config",
        i18n_dir=ROOT / "target" / "studio" / "i18n",
        program_dir=ROOT / "target" / "studio",
        extra_plugin_dirs=EXTRA,
    )
)
