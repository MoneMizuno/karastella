"""擴充外掛接進 Studio（extension-and-abi §2）：掃描、外掛格式的偵測與讀檔、停用、執行環境的事件。

用公開的範例外掛（`cargo xtask check` 建到 target/examples/extensions/）。
"""

import json
import time
from pathlib import Path

import karastella
import pytest
from karastella_qt import plugins as loader
from karastella_qt.settings import Settings

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "target" / "examples" / "extensions"
# 範例格式（.exl）：第一行 #EXL，之後每行「分:秒.百分秒|文字」；合成的，不是歌詞
EXL = "#EXL\n00:01.00|one\n00:02.50|two\n"

pytestmark = pytest.mark.skipif(not (EXAMPLES / "example-rust").is_dir(), reason="先跑 cargo xtask check 建範例外掛")


def test_scan_lists_example_plugins():
    p = karastella.Plugins([str(EXAMPLES)])
    ids = {pid: state for pid, _name, state in p.listed()}
    assert ids.get("example-rust") == "ready" and ids.get("example-c") == "ready"
    assert "ext:example-rust:example" in p.read_formats()
    assert json.loads(p.take_diagnostics_json()) == []


def test_sentences_use_the_names_in_the_descriptor(qapp, monkeypatch):
    """診斷的句子寫外掛與格式的名稱（diagnostics §3.3）；沒掃到的照代號。"""
    from karastella_qt import texts

    monkeypatch.setattr(loader, "NAMES", {})
    monkeypatch.setattr(loader, "FORMATS", {})
    assert texts.plugin_name("example-rust") == "example-rust"
    p = karastella.Plugins([str(EXAMPLES)])
    loader.remember_names(p)
    mine = next(d for d in p.details() if d["id"] == "example-rust")
    assert mine["name"] and texts.plugin_name("example-rust") == mine["name"]
    fid, name = mine["formats"][0][:2]
    assert name and texts.format_name(fid) == name


def test_plugins_are_compiled_in_the_background():
    p = karastella.Plugins([str(EXAMPLES)])
    assert {d["state"] for d in p.details()} == {"not_loaded"}
    p.warm_up()
    end = time.monotonic() + 60
    while {d["state"] for d in p.details()} != {"loaded"} and time.monotonic() < end:
        time.sleep(0.02)
    assert {d["state"] for d in p.details()} == {"loaded"}


def test_plugin_format_is_detected_and_read(tmp_path):
    f = tmp_path / "song.exl"
    f.write_text(EXL, encoding="utf-8")
    p = karastella.Plugins([str(EXAMPLES)])
    s = karastella.Session.open(str(f), plugins=p)
    assert s.format.startswith("ext:example-")
    rows = s.rows(0, s.row_count())
    assert [r[7][0][1] for r in rows] == ["one", "two"]
    assert [r[5] for r in rows] == [1000, 2500]
    # 沒有外掛：認不出
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(f))
    assert e.value.args[0] == "unknown"
    # 指定外掛格式
    assert karastella.Session.open(str(f), plugins=p, format="ext:example-c:example").format == "ext:example-c:example"


def test_disabled_plugins_are_not_used(tmp_path):
    cfg = tmp_path / "config"
    s = Settings(cfg)
    assert s.save({"plugins.disabled": ["example-rust", "example-c"]}).ok
    p = karastella.Plugins([str(EXAMPLES)], config_dir=str(cfg))
    assert {state for _i, _n, state in p.listed()} == {"disabled"}
    assert p.read_formats() == []


def test_search_dirs_follow_settings(tmp_path):
    s = Settings(tmp_path / "config")
    prog = tmp_path / "prog"
    assert loader.search_dirs(s, prog) == [prog / "extensions"]
    assert s.save({"plugins.search_paths": ["plug", str(tmp_path / "abs")]}).ok
    assert loader.search_dirs(s, prog, [tmp_path / "x"]) == [prog / "plug", tmp_path / "abs", tmp_path / "x"]
    plugins, problem = loader.load(s, prog, [EXAMPLES], tmp_path / "config")
    assert problem is None and "ext:example-rust:example" in plugins.read_formats()


def test_plugin_extensions_reach_the_filters_and_file_names():
    """能讀的外掛格式：開檔的篩選、加入資料夾收得到；能寫的：預設檔名用它宣告的副檔名。"""
    from karastella_studio.batch import exts
    from karastella_studio.document import lyric_patterns
    from karastella_studio.export import ext_of

    p = karastella.Plugins([str(EXAMPLES)])
    assert "*.exl" in lyric_patterns(p) and "*.exl" not in lyric_patterns(None)
    assert "exl" in exts(p) and "lrc" in exts(p)
    assert ext_of("ext:example-rust:example", p) == "exl"
    assert ext_of("srt", p) == "srt" and ext_of("ext:none:none", p) == "txt"
