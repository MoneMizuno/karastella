r"""正式版 Studio 的入口（`Karastella Studio.exe` 呼叫）。

`sys.path` 由執行環境的 `python313._pth` 固定（標準函式庫、`Lib\\site-packages`、`..\app`），這裡不加任何路徑。
"""

import sys

from karastella_qt import release

sys.exit(release.start("studio"))
