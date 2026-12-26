"""工具 ▸ 同曲多版本對齊…（dialogs §9；D11、D12）：歸群（標題正規化、沒有標題時檔名主幹）、
差異表（缺的補、衝突預設最多版本共用的、可以改選）、移群與拆群、另存到「版本對齊」（檔名與格式照原檔，原檔不動）。
樣本是合成的句子（不是歌詞）。"""

from pathlib import Path

import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import align
from karastella_studio.app import build_main_window
from test_batch import slow_listing

BODY = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n"


def test_keys_and_grouping_rules():
    assert align.title_key("Ｓｏｎｇ  (TV size)") == align.title_key("song") == "song"
    assert align.title_key("[Inst] Song") == "song"
    assert align.title_key("  ") is None
    assert align.stem_key("Song_JP") == align.stem_key("song.translation") == "song"
    assert align.stem_key("Song (Instrumental)") == "song"
    v = [
        align.Version(Path("a.lrc"), {"title": "Song", "artists": ["A"], "credits": []}),
        align.Version(Path("b.lrc"), {"title": "song (TV size)", "artists": [], "credits": []}),
        align.Version(Path("song_jp.lrc"), {"title": None, "artists": [], "credits": []}),
        align.Version(Path("song.lrc"), {"title": "Song", "artists": ["B"], "credits": [("lyrics", "作詞", "X")]}),
        align.Version(Path("other.lrc"), {"title": "Other", "artists": [], "credits": []}),
    ]
    groups = align.group_versions(v)
    assert [[x.path.name for x in g] for g in groups] == [["a.lrc", "b.lrc", "song_jp.lrc", "song.lrc"], ["other.lrc"]]
    rows = {fid: (vals, pick, conflict) for fid, vals, pick, conflict in align.plan_group(groups[0])}
    # 標題：Song 有兩個版本共用 → 採用 Song；演唱者衝突、同數照順序（A）；作詞只有一個版本有 → 補
    assert rows["title"][1] == "Song" and rows["title"][2] is True
    assert rows["artists"][1] == ("A",) and rows["artists"][2] is True
    assert rows["credit:lyrics"][1] == ("作詞", "X") and rows["credit:lyrics"][2] is False
    chosen = {fid: pick for fid, (_v, pick, _c) in rows.items()}
    chosen["artists"] = ("B",)
    plan = align.plan_group(groups[0], chosen)
    spec = align.new_spec(groups[0][0], plan)
    assert spec["artists"] == ["B"] and spec["credits"] == [("lyrics", "作詞", "X")] and spec["title"] == "Song"
    assert align.new_spec(groups[0][3], plan) is None


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    work = tmp_path / "work"
    work.mkdir()
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    src = tmp_path / "src"
    src.mkdir()
    (src / "song.lrc").write_text("[ti:Song]\n[ar:A]\n" + BODY, encoding="utf-8")
    (src / "song.translation.lrc").write_text("[ti:Song (TV size)]\n" + BODY, encoding="utf-8")
    (src / "song_jp.lrc").write_text(BODY, encoding="utf-8")
    (src / "other.lrc").write_text("[ti:Other]\n" + BODY, encoding="utf-8")
    d = align.AlignDialog(win.align)
    win.align.dialog = d
    yield win, d, src, work
    d.deleteLater()


def scan(qtbot, d, src):
    d.scan(sorted(src.iterdir()))
    qtbot.waitUntil(lambda: not d.scanning, timeout=20_000)


def test_scan_table_and_apply(qtbot, studio):
    _win, d, src, work = studio
    scan(qtbot, d, src)
    names = [[v.path.name for v in g] for g in d.groups]
    assert ["other.lrc"] in names
    song = next(g for g in d.groups if len(g) == 3)
    gi = d.groups.index(song)
    d.tree.setCurrentItem(d.tree.topLevelItem(gi))
    # 差異表：最後一欄是採用的值；標題衝突時是下拉
    assert d.table.columnCount() == 4
    assert d.table.cellWidget(0, 3) is not None
    names = [a.objectName() for a in d.build_table_menu().actions() if a.objectName()]
    assert names == ["align.menu.adopt", "align.menu.copy"]
    assert "另存 2 個檔" in d.apply_button.text()
    d.apply()
    out = work / "版本對齊"
    qtbot.waitUntil(lambda: out.is_dir() and len(list(out.iterdir())) == 2, timeout=20_000)
    assert sorted(p.name for p in out.iterdir()) == ["song.translation.lrc", "song_jp.lrc"]
    for p in out.iterdir():
        text = p.read_text(encoding="utf-8")
        assert "[ar:A]" in text and "[ti:Song]" in text and "<00:01.00>あ<00:01.50>い<00:02.00>" in text
    # 原檔不動
    assert (src / "song_jp.lrc").read_text(encoding="utf-8") == BODY


def test_a_failure_halfway_says_what_was_already_written(qtbot, studio, monkeypatch):
    _win, d, src, work = studio
    scan(qtbot, d, src)
    real = align.karastella.write_files

    def stops_after_one(workdir, files, *a, **k):
        real(workdir, files[:1], *a, **k)
        raise align.karastella.SaveFailed("io.write_failed", files[1][0], "x")

    monkeypatch.setattr(align.karastella, "write_files", stops_after_one)
    d.apply()
    out = work / "版本對齊"
    qtbot.waitUntil(lambda: d._applying is None and bool(d.status.text()), timeout=20_000)
    assert len(list(out.iterdir())) == 1
    text = d.status.text()
    assert text.startswith("已另存 1 個檔案至「版本對齊」。") and len(text) > len("已另存 1 個檔案至「版本對齊」。")


def test_move_and_split_groups(qtbot, studio, monkeypatch):
    _win, d, src, _work = studio
    scan(qtbot, d, src)
    song = next(g for g in d.groups if len(g) == 3)
    gi = d.groups.index(song)
    top = d.tree.topLevelItem(gi)
    d.tree.setCurrentItem(top.child(2))
    menu = [a.objectName() for a in d.build_group_menu().actions() if a.objectName()]
    assert menu == ["align.menu.move", "align.menu.split", "align.menu.copyGroups"]
    d.split_current()
    assert sorted(len(g) for g in d.groups) == [1, 1, 2]
    # 移到其他群：選 other 那一群
    last = len(d.groups) - 1
    d.tree.setCurrentItem(d.tree.topLevelItem(last).child(0))
    monkeypatch.setattr(align.AlignDialog, "pick_group", staticmethod(lambda parent, names: next(i for i, n in enumerate(names) if n == "Other")))
    d.move_current()
    assert sorted(len(g) for g in d.groups) == [2, 2]


def test_background_listing_then_scan(qtbot, studio, monkeypatch):
    """讀很久的資料夾在背景列、畫面不等它：取消鈕出來、可以取消；列好接著掃描。"""
    _win, d, src, _work = studio
    monkeypatch.setattr(align.AlignDialog, "pick_folder", lambda self: src)
    go, _real = slow_listing(monkeypatch)
    d.add_folder()
    assert d.listing is not None and d.scanning and not d.add_folder_button.isEnabled()
    assert d.progress.maximum() == 0
    d.cancel_button.click()
    qtbot.waitUntil(lambda: d.listing is None, timeout=20_000)
    assert not d.scanning and d.versions == [] and "已取消" in d.status.text()
    d.add_folder()
    assert d.listing is not None
    go.set()
    qtbot.waitUntil(lambda: d.listing is None and not d.scanning, timeout=20_000)
    assert len(d.versions) == 4 and "4 個檔" in d.status.text()
    # 都掃過了：再加一次不會卡在掃描中
    d.add_folder()
    qtbot.waitUntil(lambda: d.listing is None, timeout=20_000)
    assert not d.scanning and len(d.versions) == 4
