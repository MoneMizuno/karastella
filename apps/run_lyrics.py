"""開發用的啟動器（lyrics.cmd 呼叫）。

和 Studio 共用同一個開發用執行環境（`cargo xtask lyrics`＝`cargo xtask studio`，裝到 `target/studio/site/`）與同一個
程式設定資料夾 `target/studio/config/`（兩個程式的共用設定要一致；正式的位置在工作目錄以外，開發中不寫那裡）。
"""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "target" / "studio" / "site"

if not (SITE / "karastella").is_dir():
    print(f"還沒建開發用的執行環境：先在工作區跑 cargo xtask lyrics（找不到 {SITE}）", file=sys.stderr)
    sys.exit(2)

sys.path[:0] = [str(SITE), str(ROOT / "apps")]

# 開發版沒有安裝目錄的 fonts/：程式附的字型用 cargo xtask studio 排好的 target/studio/fonts/（明體包＋黑體包）
# （karastella.program_fonts_dir 先看這個環境變數；正式版不設，用程式資料夾的 fonts/；測試不設＝照系統字型）
# 還沒重跑過 cargo xtask studio 的，先用明體包
_FONTS = next((d for d in (ROOT / "target" / "studio" / "fonts", ROOT / "target" / "fontpack" / "mincho") if d.is_dir()), None)
if _FONTS is not None:
    import os

    os.environ.setdefault("KARASTELLA_PROGRAM_FONTS", str(_FONTS))

from karastella_lyrics.app import main

EXTRA = [d for d in (ROOT / "target" / "examples" / "extensions", ROOT / "target" / "local-extensions") if d.is_dir()]
sys.exit(
    main(
        config_dir=ROOT / "target" / "studio" / "config",
        i18n_dir=ROOT / "target" / "studio" / "i18n",
        program_dir=ROOT / "target" / "studio",
        extra_plugin_dirs=EXTRA,
    )
)
