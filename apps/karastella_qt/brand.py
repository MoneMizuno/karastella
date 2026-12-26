"""產品名稱（docs/design/branding.md）：名稱只在核心的 `brand` 模組定義一次，這裡只轉接。

- 只有官方建置（我方發行流程帶 `KARASTELLA_OFFICIAL_BRAND=1` 建的）顯示正式名稱 Karastella；
  其他任何建置顯示中性名稱「Lyric Studio／Desktop Lyrics（非官方建置）」。
- 介面句子裡的名稱寫佔位 `{app}`（講個別程式時用 `{studio}`、`{lyrics}`），由 `i18n.translate` 代入（句中一律英文，
  不帶「非官方建置」標示——標示只在標題）。
- `app`＝"product"／"studio"／"lyrics"。
"""

import karastella

PLACEHOLDER = "{app}"
OFFICIAL = karastella.brand_official()
IN_SENTENCE = karastella.brand_in_sentence()
# [(佔位, 名稱)]：{app}、{studio}、{lyrics}
PLACEHOLDERS = tuple(karastella.brand_placeholders())


def title(app, ui_language=None):
    """標題用的名稱（視窗標題、關於、系統匣）：官方建置 zh-TW 是「英文｜中文」，其他語言只有英文。
    `ui_language` 省略時照目前裝上的介面語言（i18n.language）。"""
    if ui_language is None:
        from karastella_qt import i18n

        ui_language = i18n.language()
    return karastella.brand_title(app, ui_language)


def version():
    """（版本標示, 是不是發行版）：發行版 `0.1.0-alpha.<序號>`，開發版只有套件版本。"""
    label, release = karastella.brand_version()
    return label, release


def english(app):
    """英文名稱（程式名稱、工作列這種各語言相同的地方）。"""
    return karastella.brand_english(app)


def desktop_id(app):
    """Linux 桌面環境認程式的識別名稱（`.desktop` 的檔名、圖示名稱、視窗的 `WM_CLASS`）。"""
    return karastella.brand_desktop_id(app)


def chinese_line(app, ui_language=None):
    """關於對話框的中文那一行（只有官方建置的 zh-TW 有；其他回 None）。"""
    if ui_language is None:
        from karastella_qt import i18n

        ui_language = i18n.language()
    return karastella.brand_chinese_line(app, ui_language)


def substitute(text):
    """把句子裡的品牌佔位換成名稱（`{app}`、`{studio}`、`{lyrics}`）。"""
    if "{" not in text:
        return text
    for key, name in PLACEHOLDERS:
        text = text.replace(key, name)
    return text
