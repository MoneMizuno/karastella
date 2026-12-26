"""工具 ▸ 批次轉換…（design/dialogs §9.1；D2）：加入資料夾（含子資料夾、不跟隨 junction）、認不出格式的標出、
批次內同名加編號、磁碟上同名的略過／取代（先確認）、停止（正在轉的丟棄、其餘未處理）、右鍵、結束前確認。"""

import subprocess
import sys
import threading

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_qt.texts import code_label
from karastella_studio import batch
from karastella_studio.app import build_main_window

LYRICS = "[00:01.00]あいう\n[00:03.00]えお\n"


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    work = tmp_path / "work"
    work.mkdir()
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    src = tmp_path / "src"
    (src / "sub").mkdir(parents=True)
    (src / "a.lrc").write_text(LYRICS, encoding="utf-8")
    (src / "b.lrc").write_text(LYRICS.replace("あいう", "かきく"), encoding="utf-8")
    (src / "sub" / "a.lrc").write_text(LYRICS.replace("えお", "けこ"), encoding="utf-8")
    (src / "noise.srt").write_bytes(bytes(range(256)) * 4)
    asked = []
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: asked.append(text) or True))
    monkeypatch.setattr(batch.BatchDialog, "pick_folder", lambda self: src)
    # 整套一起跑、機器很忙時也要等到列完（要測背景那條路的用 slow_listing）
    monkeypatch.setattr(batch, "LIST_NOW", 30)
    # 不顯示、不啟動對話框：非模態視窗搶到前景時，之後要焦點的測試會偶發失敗（全套 3 次有 1 次）
    d = batch.BatchDialog(win.batch)
    win.batch.dialog = d
    yield win, d, src, work, asked
    d.running = False
    d.deleteLater()


def slow_listing(monkeypatch):
    """列資料夾變得很慢：`go.set()` 之後才真的列，等的時候可以停下來。"""
    go, real = threading.Event(), karastella.list_files

    def slow(folder, extensions, recursive, stop):
        while not go.wait(0.01):
            if stop():
                return None
        return real(folder, extensions, recursive, stop)

    monkeypatch.setattr(karastella, "list_files", slow)
    monkeypatch.setattr(batch, "LIST_NOW", 0.05)
    return go, real


def run_all(qtbot, d, items=None):
    d.start(items)
    qtbot.waitUntil(lambda: not d.running, timeout=20_000)


def states(d):
    return {(i.path.parent.name, i.path.name): i.state for i in d.items}


def test_folder_convert_and_batch_name_clash(qtbot, studio):
    _win, d, src, work, _asked = studio
    d.subfolders.setChecked(True)
    d.add_folder()
    assert [(i.path.parent.name, i.path.name) for i in d.items] == [("src", "a.lrc"), ("src", "b.lrc"), ("src", "noise.srt"), ("sub", "a.lrc")]
    assert states(d)[("src", "noise.srt")] == batch.UNKNOWN
    d.format_box.setCurrentIndex(d.format_box.findData("srt"))
    run_all(qtbot, d)
    out = work / "批次輸出"
    assert sorted(p.name for p in out.iterdir()) == ["a (2).srt", "a.srt", "b.srt"]
    sub = next(i for i in d.items if i.path.parent.name == "sub")
    assert sub.renamed and "加了編號" in sub.detail
    assert "成功 3" in d.status.text() and "失敗 0" in d.status.text()
    # 來源沒被動過
    assert (src / "a.lrc").read_text(encoding="utf-8") == LYRICS
    # 第二次：已有同名的檔 → 略過
    d.collision_box.setCurrentIndex(d.collision_box.findData(batch.SKIP))
    run_all(qtbot, d)
    assert states(d)[("src", "a.lrc")] == batch.SKIPPED


def test_replace_asks_with_the_count_first(qtbot, studio):
    _win, d, _src, work, asked = studio
    d.add_folder()
    d.format_box.setCurrentIndex(d.format_box.findData("srt"))
    run_all(qtbot, d)
    before = (work / "批次輸出" / "a.srt").stat().st_mtime_ns
    d.collision_box.setCurrentIndex(d.collision_box.findData(batch.REPLACE))
    run_all(qtbot, d)
    assert any("2 個同名" in a for a in asked)
    # LRC → SRT 失去逐字時間：成功（有損）
    # 寫出失去哪幾類，不只是幾類（dialogs §9.1）
    assert states(d)[("src", "a.lrc")] == batch.LOSSY and "會失去：" in d.items[0].detail
    assert code_label("loss.duration_cap") in d.items[0].detail and "。。" not in d.items[0].detail
    assert sorted(p.name for p in (work / "批次輸出").iterdir()) == ["a.srt", "b.srt"]
    assert (work / "批次輸出" / "a.srt").stat().st_mtime_ns >= before


PAIRS = "[00:01.00]夜の空に\n[00:01.00]在夜空裡\n[00:03.00]歌がひとつ\n[00:03.00]有一首歌\n[00:05.00]小さな声で\n[00:05.00]用小小的聲音\n[00:07.00]\n"


@pytest.mark.parametrize("how", [batch.NUMBER, batch.SKIP, batch.REPLACE])
def test_a_separate_translation_file_does_not_overwrite(qtbot, language, tmp_path, monkeypatch, how):
    """翻譯另存成一個檔時，那個檔也照「同名時」的設定；加入清單的原檔不管選什麼都不會被取代。"""
    language("zh-Hant-TW")
    work = tmp_path / "work"
    out = work / "批次輸出"
    out.mkdir(parents=True)
    settings = Settings(tmp_path / "config")
    settings.save({"output.translation": "separate"})
    win = build_main_window(config_dir=tmp_path / "config", settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    src = tmp_path / "song.lrc"
    src.write_text(PAIRS, encoding="utf-8")
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda *a: True))
    d = batch.BatchDialog(win.batch)
    win.batch.dialog = d
    d.format_box.setCurrentIndex(d.format_box.findData("a2"))
    d.add_paths([src])
    run_all(qtbot, d)
    first = sorted(p.name for p in out.iterdir())
    assert len(first) == 2, (first, d.items[0].detail)
    side = next(p for p in out.iterdir() if p.name != "song.lrc")
    # 主檔不在、翻譯檔是使用者自己的：不蓋掉
    (out / "song.lrc").unlink()
    side.write_text("自己的翻譯", encoding="utf-8")
    d.collision_box.setCurrentIndex(d.collision_box.findData(how))
    run_all(qtbot, d)
    names = sorted(p.name for p in out.iterdir())
    if how == batch.REPLACE:
        assert names == first and side.read_text(encoding="utf-8-sig") != "自己的翻譯"
    else:
        assert side.read_text(encoding="utf-8") == "自己的翻譯"
        assert len(names) == (3 if how == batch.NUMBER else 1), names
    # 翻譯檔本身也在清單裡：不取代
    side.write_text("[00:01.00]自己的翻譯\n", encoding="utf-8")
    (out / "song.lrc").unlink(missing_ok=True)
    d.add_paths([side])
    run_all(qtbot, d, [d.items[0]])
    assert side.read_text(encoding="utf-8") == "[00:01.00]自己的翻譯\n"
    d.running = False
    d.deleteLater()


def test_stop_discards_the_current_one(qtbot, studio):
    _win, d, _src, work, _asked = studio
    d.add_folder()
    d.start()
    assert d.running and d.current is not None
    d.stop()
    qtbot.waitUntil(lambda: not d.running, timeout=20_000)
    assert not (work / "批次輸出").exists() or list((work / "批次輸出").iterdir()) == []
    assert "已停止" in d.status.text() and "未處理 2 個" in d.status.text()
    assert states(d)[("src", "a.lrc")] == batch.STOPPED


def test_context_menu_copy_and_quit_confirm(qtbot, studio, monkeypatch):
    win, d, _src, _work, _asked = studio
    d.add_folder()
    d.tree.setCurrentItem(d.tree.topLevelItem(0))
    names = [a.objectName() for a in d.build_context_menu().actions() if a.objectName()]
    assert names == ["batch.menu.remove", "batch.menu.retry", "batch.menu.encoding", "batch.menu.openSource", "batch.menu.openOutput", "batch.menu.copy"]
    # 指定編碼
    monkeypatch.setattr(batch.BatchDialog, "pick_encoding", staticmethod(lambda parent, current: "shift_jis"))
    d.choose_encoding()
    assert d.items[0].forced_encoding == "shift_jis" and "shift_jis" in d.items[0].detail
    d.copy_results()
    assert "a.lrc" in d.results_text()
    # 執行中結束程式：先確認；不同意就不結束
    d.start()
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: False))
    assert not win.batch.confirm_quit()
    monkeypatch.setattr(batch.BatchDialog, "confirm", staticmethod(lambda parent, title, text: True))
    assert win.batch.confirm_quit()
    assert not d.running


@pytest.mark.skipif(sys.platform != "win32", reason="junction 只在 Windows")
def test_subfolders_do_not_follow_junctions(qtbot, studio, tmp_path):
    _win, d, src, _work, _asked = studio
    loop = src / "sub" / "loop"
    made = subprocess.run(["cmd", "/c", "mklink", "/J", str(loop), str(src)], capture_output=True)
    if made.returncode != 0:
        pytest.skip("這台建不了 junction")
    d.subfolders.setChecked(True)
    d.add_folder()
    assert all("loop" not in str(i.path) for i in d.items)
    assert len(d.items) == 4


def test_menu_opens_one_dialog(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    # 只看建了哪一個對話框（不真的顯示，見上面的 fixture）
    monkeypatch.setattr(batch.BatchDialog, "show", lambda self: None)
    monkeypatch.setattr(batch.BatchDialog, "activateWindow", lambda self: None)
    win.commands.action("tools.batch").trigger()
    first = win.batch.dialog
    win.commands.action("tools.batch").trigger()
    assert first is not None and win.batch.dialog is first and first.objectName() == "dialog.batch"


def test_many_files_are_detected_in_the_background(qtbot, studio, tmp_path):
    """一次加入很多檔：馬上全部列出來，在背景偵測，偵測完才能開始。"""
    _win, d, _src, _work, _asked = studio
    src = tmp_path / "many"
    src.mkdir()
    paths = []
    for i in range(batch.DETECT_NOW + 10):
        p = src / f"{i:03}.lrc"
        p.write_text(LYRICS, encoding="utf-8")
        paths.append(str(p))
    noise = src / "noise.srt"
    noise.write_bytes(bytes(range(256)) * 4)
    paths.insert(0, str(noise))
    d.add_paths(paths)
    assert d.tree.topLevelItemCount() == len(paths)
    assert {i.state for i in d.items} == {batch.DETECTING} and not d.start_button.isEnabled()
    # 偵測中移除一個：不影響其他的
    d.items.remove(d.items[1])
    qtbot.waitUntil(lambda: d.detecting == 0, timeout=20_000)
    assert d.items[0].state == batch.UNKNOWN
    assert {i.state for i in d.items[1:]} == {batch.READY}
    assert d.tree.topLevelItemCount() == len(paths) - 1 and d.start_button.isEnabled()


def test_a_long_folder_listing_goes_to_the_background_and_can_be_stopped(qtbot, studio, monkeypatch):
    """讀很久的資料夾在背景列、畫面不等它：期間進度列是進行中、按鈕是「停止」；停下來什麼都不加，再加一次照樣加進來。"""
    _win, d, _src, _work, _asked = studio
    d.subfolders.setChecked(True)
    go, real = slow_listing(monkeypatch)
    d.add_folder()
    assert d.listing is not None and d.start_button.text().startswith("停止") and not d.add_folder_button.isEnabled()
    assert d.progress.maximum() == 0 and "正在列出" in d.status.text()
    d.start_button.click()
    qtbot.waitUntil(lambda: d.listing is None, timeout=20_000)
    assert d.items == [] and "已停止" in d.status.text() and d.progress.maximum() > 0
    assert d.start_button.text().startswith("開始") and d.add_folder_button.isEnabled()
    d.add_folder()
    assert d.listing is not None
    go.set()
    qtbot.waitUntil(lambda: d.listing is None and len(d.items) == 4, timeout=20_000)
    assert sorted(i.path.name for i in d.items) == ["a.lrc", "a.lrc", "b.lrc", "noise.srt"] and real


def test_list_files_stops_and_reports_a_missing_folder(tmp_path):
    (tmp_path / "x" / "y").mkdir(parents=True)
    (tmp_path / "x" / "y" / "a.LRC").write_text("", encoding="utf-8")
    assert karastella.list_files(str(tmp_path), ["lrc"], True) == ([tmp_path / "x" / "y" / "a.LRC"], 0)
    assert karastella.list_files(str(tmp_path), ["lrc"]) == ([], 0)
    assert karastella.list_files(str(tmp_path), ["lrc"], True, lambda: True) is None
    with pytest.raises(OSError):
        karastella.list_files(str(tmp_path / "none"), ["lrc"], True)
