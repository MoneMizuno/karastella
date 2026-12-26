"""介面語言（settings `general.ui_language`）。

- 字串一律經 Qt 翻譯。原始碼裡寫繁中原文，呼叫寫成 `translate("情境", "原文")`（情境與原文都要是字串常數，
  `pyside6-lupdate` 才抓得到；`tools/check_i18n.py` 會檢查）。原文裡的參數寫成 `{0}`、`{name}`，翻譯後再 `format`。
- 代碼（診斷、錯誤、執行期記錄）的句子在情境 `Codes`，鍵是代碼（diagnostics §4.1）；用 `translate_key`。
- 產品名稱：句子裡寫佔位 `{app}`（不寫死名稱），由 `translate` 代入（`brand.py`；branding §1）。
- 翻譯檔：`karastella_<語言>.qm`（`cargo xtask i18n` 從 `apps/i18n/*.ts` 編），外加 Qt 自己的 qtbase、qtdeclarative。
- 換語言照 design/lyrics-ui §8：重新啟動後生效（這裡只在啟動時裝一次）。
"""

from dataclasses import dataclass, field
from pathlib import Path

from PySide6.QtCore import QCoreApplication

from karastella_qt import brand

# settings 的值 → Qt 的語言碼與數字、日期格式用的地區
LANGUAGES = {
    "zh-Hant-TW": ("zh_TW", "zh_TW"),
    "ja": ("ja", "ja_JP"),
    "en": ("en", "en_US"),
    # 韓文：測試版的翻譯（PV-118，待校對）
    "ko": ("ko", "ko_KR"),
}
SYSTEM = "system"
# 目前裝上的介面語言（`install` 記下；標題用的產品名稱照它選，brand.title）
_language = "zh-Hant-TW"


def language():
    """目前裝上的介面語言（`zh-Hant-TW`／`ja`／`en`／`ko`）。"""
    return _language


def translate(context, text, disambiguation=None, n=-1):
    """`QCoreApplication.translate`；情境與原文要是字串常數（lupdate 照名稱 `translate` 抓）。
    句子裡的產品名稱佔位 `{app}` 在這裡代入（docs/design/branding.md），呼叫端照常 `format`。"""
    return brand.substitute(QCoreApplication.translate(context, text, disambiguation, n))


def translate_key(context, key, n=-1):
    """查鍵（代碼表、選單目錄這種原文不在呼叫處的）；鍵另外由產生的模組交給 lupdate。`{app}` 同樣代入。"""
    return brand.substitute(QCoreApplication.translate(context, key, None, n))


def from_system(ui_languages):
    """作業系統的顯示語言 → 介面語言（settings Y-9）。

    `ui_languages` 是 BCP 47 的清單（`QLocale.system.uiLanguages`），照第一個判斷：
    繁體中文（台灣、香港、澳門，或寫明 Hant）→ zh-Hant-TW；日文 → ja；韓文 → ko；其他（含簡體中文）→ en。
    """
    if not ui_languages:
        return "en"
    parts = ui_languages[0].replace("_", "-").split("-")
    lang = parts[0].lower()
    rest = [p.lower() for p in parts[1:]]
    if lang == "ja":
        return "ja"
    if lang == "ko":
        return "ko"
    if lang == "zh":
        if "hans" in rest:
            return "en"
        if "hant" in rest or any(r in ("tw", "hk", "mo") for r in rest):
            return "zh-Hant-TW"
    return "en"


def resolve(setting):
    """設定值（`system` 或三種之一；看不懂的照 system）→ 實際用的介面語言。"""
    if setting in LANGUAGES:
        return setting
    from PySide6.QtCore import QLocale

    return from_system(QLocale.system().uiLanguages())


@dataclass
class Installed:
    language: str
    # 找不到或載不進來的翻譯檔（畫面會退回原文或英文；狀態列提示）
    missing: list = field(default_factory=list)


def install(app, language, qm_dir):
    """裝翻譯：Qt 自己的（qtbase、qtdeclarative；studio-ui §3.1）與本程式的 `karastella_<語言>.qm`。

    繁中也要裝本程式的檔：代碼的句子在裡面（鍵是代碼，不是繁中原文）。
    """
    from PySide6.QtCore import QLibraryInfo, QLocale, QTranslator

    global _language
    qt_name, locale_name = LANGUAGES[language]
    _language = language
    QLocale.setDefault(QLocale(locale_name))
    result = Installed(language)
    uninstall(app)
    qt_dir = QLibraryInfo.path(QLibraryInfo.LibraryPath.TranslationsPath)
    files = [(qt_dir, f"qtbase_{qt_name}"), (qt_dir, f"qtdeclarative_{qt_name}")]
    files.append((None if qm_dir is None else str(qm_dir), f"karastella_{qt_name}"))
    for folder, name in files:
        t = QTranslator(app)
        if folder is None or not Path(folder, name + ".qm").is_file() or not t.load(name, folder):
            result.missing.append(name)
            continue
        app.installTranslator(t)
        app._karastella_translators.append(t)
    return result


def uninstall(app):
    """拿掉 `install` 裝的翻譯（測試換語言用；程式本身換語言要重新啟動）。"""
    for t in getattr(app, "_karastella_translators", []):
        app.removeTranslator(t)
    app._karastella_translators = []
