"""介面語言：三語的選單與助記符、Qt 自己的翻譯、代碼的句子、跟隨系統的判斷。"""

import re

import pytest
from karastella_qt import i18n
from karastella_qt.codes_table import CODES
from karastella_studio import menus
from karastella_studio.app import build_main_window

MNEMONIC = re.compile(r"&(?!&)(.)")


@pytest.mark.parametrize(
    "tags, want",
    [
        (["zh-Hant-TW", "zh-TW"], "zh-Hant-TW"),
        (["zh-Hant-HK"], "zh-Hant-TW"),
        (["zh-MO"], "zh-Hant-TW"),
        (["zh_TW"], "zh-Hant-TW"),
        (["zh-Hans-CN"], "en"),
        (["zh-CN"], "en"),
        (["ja-JP"], "ja"),
        (["ja"], "ja"),
        (["ko-KR"], "ko"),
        (["en-US"], "en"),
        (["fr-FR", "ja-JP"], "en"),
        ([], "en"),
    ],
)
def test_system_language(tags, want):
    # 照作業系統的第一個顯示語言（settings Y-9）
    assert i18n.from_system(tags) == want


def test_setting_overrides_system():
    assert i18n.resolve("ja") == "ja"
    assert i18n.resolve("en") == "en"
    assert i18n.resolve("zh-Hant-TW") == "zh-Hant-TW"
    assert i18n.resolve("ko") == "ko"
    # 看不懂的值照 system
    assert i18n.resolve("xx") in i18n.LANGUAGES


def mnemonic(text):
    m = MNEMONIC.findall(text)
    return m[0].lower() if len(m) == 1 else None


@pytest.mark.parametrize(
    "lang, file_menu, about_qt",
    [
        ("zh-Hant-TW", "檔案(&F)", "關於 Qt(&Q)"),
        ("ja", "ファイル(&F)", "Qt について(&Q)"),
        ("en", "&File", "About &Qt"),
    ],
)
def test_menus_follow_the_language(qtbot, language, lang, file_menu, about_qt):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    assert win.menus["menu.file"].title() == file_menu
    assert win.commands.action("help.aboutQt").text() == about_qt
    # 實際建出來的選單：每一層助記符都有、不重複
    bar = win.menuBar()
    groups = [[a.text() for a in bar.actions()]]
    stack = [a.menu() for a in bar.actions()]
    while stack:
        m = stack.pop()
        items = [a for a in m.actions() if not a.isSeparator()]
        groups.append([a.text() for a in items])
        stack.extend(a.menu() for a in items if a.menu() is not None)
    for texts in groups:
        keys = [mnemonic(t) for t in texts]
        assert None not in keys and len(set(keys)) == len(keys), texts


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_whole_catalog_is_translated(language, lang):
    # 完整的選單目錄（含還沒做的指令）在這種語言都有譯文、每一層助記符不重複（同 tools/check_i18n.py，這裡走 .qm）
    language(lang)
    top = menus.catalog(i18n.translate)
    stack = [("選單列", top), ("右鍵專用", menus.context_only(i18n.translate))]
    stack += [(m.id, m.children) for _p, m in menus.walk(top) if isinstance(m, menus.Menu)]
    stack += [(m.id, m.children) for m in top]
    for group, nodes in stack:
        keys = [mnemonic(n.text) for n in nodes if n is not None]
        assert None not in keys and len(set(keys)) == len(keys), (lang, group, [n.text for n in nodes if n])


@pytest.mark.parametrize("lang", ["ja", "en"])
def test_keyboard_only_commands_are_translated(language, lang):
    # 只有快捷鍵的指令沒有助記符，但要有譯文（快捷鍵編輯器與工具提示用）
    language(lang)
    source = {n.id: n.text for n in menus.keyboard_only(lambda _ctx, text, *_: text)}
    for n in menus.keyboard_only(i18n.translate):
        assert n.text and n.text != source[n.id] and "&" not in n.text


def test_qt_own_translations_are_loaded(language):
    from PySide6.QtCore import QCoreApplication

    language("ja")
    # qtbase 的標準按鈕（QMessageBox 等用）
    assert QCoreApplication.translate("QPlatformTheme", "Cancel") == "キャンセル"
    language("zh-Hant-TW")
    assert QCoreApplication.translate("QPlatformTheme", "Cancel") == "取消"


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "ja", "en"])
def test_every_code_has_sentence_and_label(language, lang):
    language(lang)
    for code, (_cat, _sev, _args, select, values) in CODES.items():
        keys = [code, f"{code}#label"] + [f"{code}#{select}={v}" for v in values]
        for key in keys:
            text = i18n.translate_key("Codes", key, 1)
            assert text and text != key, (lang, key)


def test_english_sentences_use_plural_forms(language):
    language("en")
    one = i18n.translate_key("Codes", "write.negative_time", 1)
    many = i18n.translate_key("Codes", "write.negative_time", 3)
    assert one != many and "{count}" in one and "{count}" in many
    assert "becomes" in one and "become " in many
