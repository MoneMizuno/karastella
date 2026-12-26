"""產品名稱（docs/design/branding.md）：句子的佔位 `{app}` 由翻譯函式代入；開發版是非官方建置。"""

from karastella_qt import brand, i18n


def test_development_build_is_unofficial():
    # 測試用的建置不帶發行旗標：中性名稱（branding §1、§2）
    assert brand.OFFICIAL is False
    assert brand.IN_SENTENCE == "Lyric Studio"
    assert brand.english("studio") == "Lyric Studio"
    assert brand.english("lyrics") == "Desktop Lyrics"
    assert brand.title("studio", "zh-Hant-TW") == "Lyric Studio（非官方建置）"
    assert brand.title("lyrics", "en") == "Desktop Lyrics (Unofficial build)"
    assert brand.chinese_line("studio", "zh-Hant-TW") is None


def test_translate_substitutes_the_placeholder(qapp):
    # 沒有翻譯的句子照原文，`{app}` 仍要代入；其他參數留給呼叫端 format
    text = i18n.translate("BrandTest", "歡迎使用 {app}。{0}")
    assert text == "歡迎使用 Lyric Studio。{0}"
    assert text.format("x") == "歡迎使用 Lyric Studio。x"
    assert i18n.translate_key("BrandTest", "{app} 與 {app}") == "Lyric Studio 與 Lyric Studio"
    # 個別程式的名稱：不帶「非官方建置」標示
    assert i18n.translate("BrandTest", "關於 {studio}(&A)") == "關於 Lyric Studio(&A)"
    assert i18n.translate("BrandTest", "{lyrics} 是另一個程式") == "Desktop Lyrics 是另一個程式"


def test_title_follows_the_installed_language(qapp, monkeypatch):
    monkeypatch.setattr(i18n, "_language", "ja")
    assert brand.title("studio") == "Lyric Studio (非公式ビルド)"
    monkeypatch.setattr(i18n, "_language", "zh-Hant-TW")
    assert brand.title("lyrics") == "Desktop Lyrics（非官方建置）"
