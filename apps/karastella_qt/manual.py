"""使用手冊（`docs/manual/`，一種語言一個網頁）：在哪裡、用瀏覽器打開。

- 正式版在程式資料夾的 `manual/<語言>.html`；開發版在工作區的 `target/studio/manual/`（`cargo xtask studio` 產生）。
- 照介面語言開；沒有那種語言的手冊（韓文）開英文版。
- 只交給系統的瀏覽器打開，不連線；沒有手冊、開不了時回 False，由呼叫的地方說明。
"""

from pathlib import Path

import karastella
from PySide6.QtCore import QUrl
from PySide6.QtGui import QDesktopServices

from karastella_qt import i18n

# 介面語言 → 手冊的檔名；其他語言用英文版
PAGES = {"zh-Hant-TW": "zh-TW", "ja": "ja"}
OTHER = "en"


def manual_dir():
    """放手冊的資料夾（正式版、開發版；找不到時 None）。"""
    dev = Path(__file__).resolve().parents[2] / "target" / "studio" / "manual"
    pd = karastella.program_dir()
    for p in (Path(pd) / "manual" if pd is not None else None, dev):
        if p is not None and (p / f"{OTHER}.html").is_file():
            return p
    return None


def manual_file(language=None):
    """這種介面語言要開的那一頁；沒有手冊時 None。"""
    folder = manual_dir()
    if folder is None:
        return None
    page = folder / f"{PAGES.get(language or i18n.language(), OTHER)}.html"
    return page if page.is_file() else folder / f"{OTHER}.html"


def open_manual(language=None):
    page = manual_file(language)
    return page is not None and QDesktopServices.openUrl(QUrl.fromLocalFile(str(page)))
