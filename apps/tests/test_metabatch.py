"""工具 ▸ 批次整理曲目資訊…（dialogs §9；metadata-and-info-block §3；D15）：輸出到「批次整理」、
檔名與格式照原檔、原檔不動；標題字首大寫、演唱者分隔符、製作資訊行的冒號與標籤頭；歌詞行與時間不動；
沒有要整理的略過；逐檔預覽。樣本是合成的句子（不是歌詞）。"""

import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import batch, metabatch
from karastella_studio.app import build_main_window

A = "[ti:hello world]\n[ar:A / B]\n[00:01.00]作詞者 : 山田\n[00:02.00]<00:02.00>あ<00:02.50>い<00:03.00>\n"
CLEAN = "[ti:Already Fine]\n[00:01.00]<00:01.00>う<00:01.50>え<00:02.00>\n"


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    work = tmp_path / "work"
    work.mkdir()
    settings = Settings(tmp_path / "config")
    assert settings.save({"metadata.normalize_title_case": "title", "metadata.artist_separators": ["/"]}).ok
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    src = tmp_path / "src"
    src.mkdir()
    (src / "a.lrc").write_text(A, encoding="utf-8")
    (src / "clean.lrc").write_text(CLEAN, encoding="utf-8")
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: True))
    monkeypatch.setattr(batch.BatchDialog, "pick_folder", lambda self: src)
    # 整套一起跑、機器很忙時也要等到列完（要測背景那條路的用 slow_listing）
    monkeypatch.setattr(batch, "LIST_NOW", 30)
    d = metabatch.MetaBatchDialog(win.metabatch)
    win.metabatch.dialog = d
    yield win, d, src, work
    d.running = False
    d.deleteLater()


def test_tidy_writes_same_name_and_format(qtbot, studio):
    _win, d, src, work = studio
    assert d.windowTitle() == "批次整理曲目資訊" and d.folder_edit.text() == "批次整理"
    assert d.case_box.currentData() == "title"
    d.add_folder()
    # 逐檔預覽
    d.tree.setCurrentItem(d.tree.topLevelItem(0))
    qtbot.waitUntil(lambda: "→" in d.preview.toPlainText(), timeout=10_000)
    assert "Hello World" in d.preview.toPlainText() and "作詞：山田" in d.preview.toPlainText()
    d.start()
    qtbot.waitUntil(lambda: not d.running, timeout=20_000)
    out = work / "批次整理"
    assert sorted(p.name for p in out.iterdir()) == ["a.lrc"]
    text = (out / "a.lrc").read_text(encoding="utf-8")
    assert "[ti:Hello World]" in text and "[ar:A、B]" in text and "作詞：山田" in text
    # 歌詞行與時間照原樣
    assert "[00:02.00]<00:02.00>あ<00:02.50>い<00:03.00>" in text
    assert (src / "a.lrc").read_text(encoding="utf-8") == A
    clean = next(i for i in d.items if i.path.name == "clean.lrc")
    assert clean.state == batch.SKIPPED and "沒有需要整理" in clean.detail
    a = next(i for i in d.items if i.path.name == "a.lrc")
    assert "整理了" in a.detail
    names = [x.objectName() for x in d.build_context_menu().actions() if x.objectName()]
    assert "batch.menu.retry" not in names and "batch.menu.encoding" not in names and "batch.menu.copy" in names


def test_menu_and_quit_guard(qtbot, studio, monkeypatch):
    win, d, _src, _work = studio
    monkeypatch.setattr(metabatch.MetaBatchDialog, "show", lambda self: None)
    monkeypatch.setattr(metabatch.MetaBatchDialog, "activateWindow", lambda self: None)
    win.commands.action("tools.batchMeta").trigger()
    assert win.metabatch.dialog is d
    d.add_folder()
    d.start()
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: False))
    assert not win.metabatch.confirm_quit()
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: True))
    assert win.metabatch.confirm_quit()


def test_artist_separators_default_when_the_setting_is_unset(qtbot, language, tmp_path, monkeypatch):
    """設定檔沒寫 artist_separators 時照預設值拆（例如 /），不是什麼都不拆。"""
    language("zh-Hant-TW")
    work = tmp_path / "work"
    work.mkdir()
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    src = tmp_path / "src"
    src.mkdir()
    (src / "a.lrc").write_text("[ti:x]\n[ar:A/B]\n[00:01.00]<00:01.00>あ<00:02.00>\n", encoding="utf-8")
    monkeypatch.setattr(batch.BatchDialog, "pick_folder", lambda self: src)
    # 整套一起跑、機器很忙時也要等到列完（要測背景那條路的用 slow_listing）
    monkeypatch.setattr(batch, "LIST_NOW", 30)
    d = metabatch.MetaBatchDialog(win.metabatch)
    d.add_folder()
    assert "/" in d.options()["separators"]
    d.tree.setCurrentItem(d.tree.topLevelItem(0))
    qtbot.waitUntil(lambda: "A/B → A、B" in d.preview.toPlainText(), timeout=10_000)
    d.deleteLater()
