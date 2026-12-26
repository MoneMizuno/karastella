"""隱私說明（design/lyrics-ui §10 要求揭露）：每種介面語言一份純文字，Studio 的「說明 ▸ 隱私說明」顯示，
發行物的 `licenses\\` 也放一份（tools/release.py）。

照各語言自己寫（不是從繁中逐句翻），所以不經 .ts；改內容時四份一起改。產品名稱寫佔位 `{app}`、`{studio}`、`{lyrics}`，
顯示時照 `brand` 代入（docs/design/branding.md §1；發行物的 `licenses\\` 那一份由 tools/release.py 代入正式名稱）。
"""

from pathlib import Path

from karastella_qt import brand

HERE = Path(__file__).resolve().parent / "privacy"
# 介面語言（settings 的值或 Qt 的地區名稱）→ 檔名
FILES = {"zh-Hant-TW": "zh_TW", "zh_TW": "zh_TW", "ja": "ja", "ja_JP": "ja", "en": "en", "en_US": "en", "ko": "ko", "ko_KR": "ko"}


def path(language):
    return HERE / f"privacy.{FILES.get(language, 'en')}.txt"


def text(language=None):
    """目前介面語言的隱私說明（沒給語言就照 Qt 目前的預設地區；看不懂的用英文）。"""
    if language is None:
        from PySide6.QtCore import QLocale

        language = QLocale().name()
    text = path(language).read_text(encoding="utf-8")
    for placeholder, name in brand.PLACEHOLDERS:
        text = text.replace(placeholder, name)
    return text
