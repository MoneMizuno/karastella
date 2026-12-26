"""建置工具：來源檔的下載（tools/fetch_sources.py）、對 Slint Android 後端的修改（android/slint-backend/apply.py）。不連網。"""

import hashlib
import http.client
import importlib.util
import io
import zipfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]


def module(rel):
    spec = importlib.util.spec_from_file_location(Path(rel).stem, ROOT / rel)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


fetch = module("tools/fetch_sources.py")
backend = module("crates/karastella-ui-slint/android/slint-backend/apply.py")


def item(data=b"abc", **more):
    return {
        "id": "x", "name": "測試", "version": "1", "for": ["check"], "license": "MIT", "url": "https://example.invalid/x",
        "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data), "path": ".toolchain/downloads/x.zip",
    } | more


def serve(data):
    return lambda url, timeout: io.BytesIO(data)


def refuse(url, timeout):
    raise AssertionError("不該連網")


def test_table_is_complete():
    items = fetch.load()
    assert len({i["id"] for i in items}) == len(items)
    for i in items:
        assert i["name"] and i["version"] and i["for"] and i["license"], i["id"]
        if "path" in i:
            fetch.place(ROOT, i["path"])
            assert len(i["sha256"]) == 64 and i["bytes"] > 0, i["id"]
        if "manual" not in i:
            assert i["url"].startswith("https://") and "path" in i, i["id"]


def test_download_then_keep(tmp_path):
    assert fetch.run([item()], tmp_path, True, serve(b"abc")) == 0
    assert (tmp_path / ".toolchain/downloads/x.zip").read_bytes() == b"abc"
    # 已經有的不再下載
    assert fetch.run([item()], tmp_path, True, refuse) == 0


@pytest.mark.parametrize("bad", [b"abd", b"ab", b"abcd"])
def test_wrong_content_is_not_kept(tmp_path, bad):
    with pytest.raises(fetch.Fail):
        fetch.run([item()], tmp_path, True, serve(bad))
    assert list((tmp_path / ".toolchain/downloads").iterdir()) == []


def test_a_short_or_broken_transfer_says_so(tmp_path):
    with pytest.raises(fetch.Fail, match="沒有下載完"):
        fetch.run([item()], tmp_path, True, serve(b"ab"))

    class Cut(io.BytesIO):
        def read(self, n=-1):
            raise http.client.IncompleteRead(b"a", 2)

    with pytest.raises(fetch.Fail, match="下載失敗"):
        fetch.run([item()], tmp_path, True, lambda url, timeout: Cut())
    assert list((tmp_path / ".toolchain/downloads").iterdir()) == []


def test_existing_file_with_other_content_is_left_alone(tmp_path):
    p = tmp_path / ".toolchain/downloads/x.zip"
    p.parent.mkdir(parents=True)
    p.write_bytes(b"mine")
    with pytest.raises(fetch.Fail):
        fetch.run([item()], tmp_path, True, refuse)
    assert p.read_bytes() == b"mine"


def test_list_does_not_connect_and_counts(tmp_path, capsys):
    hand = {k: v for k, v in item(id="y", manual="到官方網站取得").items() if k not in ("url", "sha256", "bytes", "path")}
    assert fetch.run([item(), hand], tmp_path, False, refuse) == 1
    out = capsys.readouterr().out
    assert "https://example.invalid/x" in out and "到官方網站取得" in out
    # 寫了放好之後應該有什麼的，照它判斷缺不缺
    known = hand | {"present": ".toolchain/sdk/y"}
    assert fetch.run([known], tmp_path, False, refuse) == 1
    (tmp_path / ".toolchain/sdk/y").mkdir(parents=True)
    assert fetch.run([known], tmp_path, False, refuse) == 0
    assert "到官方網站取得" not in capsys.readouterr().out.splitlines()[-1]


@pytest.mark.parametrize("rel", ["a/b", "../x", ".toolchain", ".toolchain/../x", ".toolchain/C:/x", ".toolchain\\x", "/x"])
def test_only_inside_toolchain(rel, tmp_path):
    with pytest.raises(fetch.Fail):
        fetch.place(tmp_path, rel)


def test_unpack_once(tmp_path):
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        z.writestr("tool-1/bin/a", "1")
    i = item(b.getvalue(), unpack={"to": ".toolchain/tool", "top": "tool-1"})
    fetch.run([i], tmp_path, True, serve(b.getvalue()))
    a = tmp_path / ".toolchain/tool/bin/a"
    assert a.read_text() == "1"
    a.write_text("2")
    fetch.run([i], tmp_path, True, refuse)
    assert a.read_text() == "2"
    assert sorted(p.name for p in (tmp_path / ".toolchain").iterdir()) == ["downloads", "tool"]


def test_a_newer_version_does_not_silently_keep_the_old_folder(tmp_path):
    def packed(text):
        b = io.BytesIO()
        with zipfile.ZipFile(b, "w") as z:
            z.writestr("tool-1/a", text)
        return b.getvalue()

    old, new = packed("1"), packed("2")
    how = {"to": ".toolchain/tool", "top": "tool-1"}
    fetch.run([item(old, unpack=how)], tmp_path, True, serve(old))
    newer = item(new, unpack=how, version="2", path=".toolchain/downloads/x-2.zip")
    with pytest.raises(fetch.Fail, match="還是舊的"):
        fetch.run([newer], tmp_path, True, serve(new))
    assert (tmp_path / ".toolchain/tool/a").read_text() == "1"
    # 自己放的（沒有記來源）照用
    (tmp_path / ".toolchain/tool" / fetch.STAMP).unlink()
    fetch.run([newer], tmp_path, True, refuse)


def test_unknown_kind():
    with pytest.raises(fetch.Fail):
        fetch.pick([item()], ["nothing"])
    assert fetch.pick([item()], ["all"]) == fetch.pick([item()], ["check"]) != []


def test_edit_script():
    old = ["a", "b", "c", "d"]
    assert backend.apply(old, "4a\ne\n.\n2,3c\nX\n.\n0a\ntop\n.\n") == ["top", "a", "X", "d", "e"]
    assert backend.apply(old, "2d\n") == ["a", "c", "d"]
    assert backend.apply(old, "2c\n\n.\n1a\nn\n.\n") == ["a", "n", "", "c", "d"]


@pytest.mark.parametrize("bad", ["x\n", "5d\n", "3,2d\n", "2d\n2d\n", "1d\n3d\n"])
def test_edit_script_out_of_place(bad):
    with pytest.raises(backend.Fail):
        backend.apply(["a", "b", "c", "d"], bad)
