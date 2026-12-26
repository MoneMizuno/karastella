"""打開使用手冊（karastella_qt.manual）：照介面語言找檔、沒有那種語言時開英文版、沒有手冊時不假裝成功。不真的叫出瀏覽器。"""

import pytest
from karastella_qt import manual


@pytest.fixture
def pages(tmp_path, monkeypatch):
    """假的程式資料夾，裡面有三種語言的手冊。"""
    folder = tmp_path / "manual"
    folder.mkdir()
    for lang in ("zh-TW", "en", "ja"):
        (folder / f"{lang}.html").write_text(lang, encoding="utf-8")
    monkeypatch.setattr(manual.karastella, "program_dir", lambda: str(tmp_path))
    opened = []
    monkeypatch.setattr(manual.QDesktopServices, "openUrl", lambda url: opened.append(url.toLocalFile()) or True)
    return folder, opened


@pytest.mark.parametrize(("language", "page"), [("zh-Hant-TW", "zh-TW"), ("ja", "ja"), ("en", "en"), ("ko", "en")])
def test_opens_the_page_for_the_interface_language(qapp, pages, language, page):
    folder, opened = pages
    assert manual.manual_file(language) == folder / f"{page}.html"
    assert manual.open_manual(language)
    assert opened[-1].endswith(f"/manual/{page}.html")


def test_falls_back_to_english_and_says_so_when_there_is_none(qapp, pages, monkeypatch):
    folder, opened = pages
    (folder / "ja.html").unlink()
    assert manual.manual_file("ja") == folder / "en.html"
    monkeypatch.setattr(manual, "manual_dir", lambda: None)
    assert manual.manual_file("ja") is None and not manual.open_manual("ja") and not opened


def test_every_built_language_is_known():
    """tools/manual 做出來的每一種語言，這裡都認得。"""
    import sys
    from pathlib import Path

    tools = str(Path(__file__).resolve().parents[2] / "tools" / "manual")
    sys.path.insert(0, tools)
    try:
        import build
    finally:
        sys.path.remove(tools)
    assert set(build.LANGS) == {*manual.PAGES.values(), manual.OTHER}
