"""下載頁的檔案（tools/release_assets.py）：可攜版的壓縮檔、原始碼、雜湊值；序號不同、沒過閘門時停止。"""

import hashlib
import json
import os
import sys
import zipfile
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import release_assets

VERSION = "0.1.0-alpha.7"


@pytest.fixture
def dist(tmp_path, monkeypatch):
    d = tmp_path / "dist"
    for name in ("Karastella", "Karastella-portable"):
        folder = d / name
        (folder / "manual" / "sample").mkdir(parents=True)
        (folder / "karastella.exe").write_bytes(b"MZ" + bytes(5000))
        (folder / "manual" / "sample" / "星空のうた.lrc").write_bytes("あ\n".encode())
        if name == "Karastella-portable":
            (folder / "karastella-portable").write_bytes(b"")
        for p in folder.rglob("*"):
            os.utime(p, (315532800, 315532800))
        sums = {p.relative_to(folder).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.rglob("*") if p.is_file()}
        report = {"official": True, "portable": name != "Karastella", "gate": {"files": len(sums)}, "sha256": sums, "exe_versions": {"karastella.exe": "0.1.0.7"}}
        (d / f"{name}.report.json").write_text(json.dumps(report), encoding="utf-8")
    (d / f"Karastella-Setup-{VERSION}.exe").write_bytes(b"MZ setup")
    (d / "source" / "qt-6.11.2").mkdir(parents=True)
    (d / "source" / "qt-6.11.2" / "qtbase.tar.xz").write_bytes(b"xz")
    (d / "SOURCE.txt").write_text("source\n", encoding="utf-8")
    monkeypatch.setattr(release_assets, "qt_archives", lambda version: {"qtbase.tar.xz": hashlib.sha256(b"xz").hexdigest()} if version == "6.11.2" else {})
    return d


def test_the_files_for_the_download_page(dist):
    out = release_assets.collect(VERSION, dist)
    names = {p.name for p in out.iterdir()}
    assert names == {f"Karastella-Setup-{VERSION}.exe", f"Karastella-portable-{VERSION}.zip", "Karastella-source-qt-6.11.2.zip", "SHA256SUMS.txt"}
    for line in (out / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines():
        digest, name = line.split("  ")
        assert hashlib.sha256((out / name).read_bytes()).hexdigest() == digest
    with zipfile.ZipFile(out / f"Karastella-portable-{VERSION}.zip") as z:
        assert sorted(z.namelist()) == ["Karastella-portable/karastella-portable", "Karastella-portable/karastella.exe", "Karastella-portable/manual/sample/星空のうた.lrc"]
        assert {i.date_time for i in z.infolist()} == {(1980, 1, 1, 0, 0, 0)}
        assert z.read("Karastella-portable/manual/sample/星空のうた.lrc") == "あ\n".encode()
    with zipfile.ZipFile(out / "Karastella-source-qt-6.11.2.zip") as z:
        assert sorted(z.namelist()) == ["SOURCE.txt", "source/qt-6.11.2/qtbase.tar.xz"]
    # 做過的不覆蓋
    with pytest.raises(release_assets.Fail, match="已經有了"):
        release_assets.collect(VERSION, dist)


CHANGES = {
    "serial": "不是 0.1.0.7",
    "base": "不是 0.1.0.7",
    "gate": "閘門沒有全過",
    "source": "原始碼",
    "setup": "找不到 Karastella-Setup",
    "opened": "和過閘門時不同.*settings",
    "changed": "和過閘門時不同.*karastella.exe",
    "missing": "和過閘門時不同.*lrc",
    "other": "不是同一份內容.*karastella.exe",
    "old": "比它的發行資料夾舊",
}


@pytest.mark.parametrize("change", CHANGES)
def test_anything_wrong_stops_and_leaves_nothing_behind(dist, change):
    """少東西、版本不對、原地打開過（多出設定）、被改過、安裝程式和可攜版不是同一份：都停下來、不留半套。"""
    report, folder = dist / "Karastella-portable.report.json", dist / "Karastella-portable"
    data = json.loads(report.read_text(encoding="utf-8"))
    setup = dist / f"Karastella-Setup-{VERSION}.exe"
    if change == "serial":
        data["exe_versions"]["karastella.exe"] = "0.1.0.6"
    elif change == "base":
        data["exe_versions"]["karastella.exe"] = "0.2.0.7"
    elif change == "gate":
        del data["gate"]
    elif change == "source":
        (dist / "SOURCE.txt").unlink()
    elif change == "setup":
        setup.unlink()
    elif change == "opened":
        (folder / "settings").mkdir()
        (folder / "settings" / "karastella.toml").write_text("workdir", encoding="utf-8")
    elif change == "changed":
        (folder / "karastella.exe").write_bytes(b"MZ" + bytes(4999) + b"x")
    elif change == "missing":
        (folder / "manual" / "sample" / "星空のうた.lrc").unlink()
    elif change == "other":
        (folder / "karastella.exe").write_bytes(b"MZ other")
        data["sha256"]["karastella.exe"] = hashlib.sha256(b"MZ other").hexdigest()
    report.write_text(json.dumps(data), encoding="utf-8")
    if change == "old":
        os.utime(setup, (315532800, 315532800))
    with pytest.raises(release_assets.Fail, match=CHANGES[change]):
        release_assets.collect(VERSION, dist)
    assert not list(dist.glob("assets-*"))


def test_program_versions_for_alpha_and_final_releases():
    assert release_assets.program_version("0.1.0-alpha.21") == "0.1.0.21"
    assert release_assets.program_version("1.0.0") == "1.0.0.0"


def test_the_source_archives_are_the_listed_ones(dist, monkeypatch):
    """隨附的原始碼要是清單上的那幾個檔：少了、換過內容、清單沒有這一版，都停下來。"""
    archive = dist / "source" / "qt-6.11.2" / "qtbase.tar.xz"
    archive.write_bytes(b"other")
    with pytest.raises(release_assets.Fail, match="qtbase.tar.xz 和官方的不同"):
        release_assets.collect(VERSION, dist)
    archive.unlink()
    with pytest.raises(release_assets.Fail, match="少了 qtbase.tar.xz"):
        release_assets.collect(VERSION, dist)
    monkeypatch.setattr(release_assets, "qt_archives", lambda _version: {})
    with pytest.raises(release_assets.Fail, match="沒有 qt-6.11.2 的原始碼"):
        release_assets.collect(VERSION, dist)
    assert not list(dist.glob("assets-*"))
    monkeypatch.undo()
    # 真的清單：四個檔，各有雜湊
    real = release_assets.qt_archives("6.11.2")
    assert len(real) == 4 and all(len(v) == 64 for v in real.values())


def test_the_android_package_joins_only_when_it_is_right(dist, monkeypatch):
    """給了 Android 的安裝檔：核對過才收，雜湊值清單也有它；核對不過就停，不留半套。"""
    apk = dist / "karastella-app.apk"
    apk.write_bytes(b"PK apk")
    seen = []
    monkeypatch.setattr(release_assets.apk_check, "problems", lambda path, version, serial: (seen.append((path, version, serial)), (["版本寫的是 0.1.0"], ""))[1])
    with pytest.raises(release_assets.Fail, match="karastella-app.apk 不能放上去：版本寫的是"):
        release_assets.collect(VERSION, dist, apk)
    # 核對的是要放上去的那一份
    assert seen == [(dist / f"assets-{VERSION}" / f"Karastella-{VERSION}.apk", VERSION, 7)] and not list(dist.glob("assets-*"))
    monkeypatch.setattr(release_assets.apk_check, "problems", lambda *_a: ([], "cert"))
    out = release_assets.collect(VERSION, dist, apk)
    name = f"Karastella-{VERSION}.apk"
    assert (out / name).read_bytes() == b"PK apk"
    assert f"{hashlib.sha256(b'PK apk').hexdigest()}  {name}\n" in (out / "SHA256SUMS.txt").read_text(encoding="ascii")


def test_the_android_package_needs_a_serial(dist):
    """正式版（1.0.0）還沒有序號的寫法：先停下來，不用 0 當版本代碼（之後會裝不上去）。"""
    for name in ("Karastella", "Karastella-portable"):
        report = dist / f"{name}.report.json"
        report.write_text(report.read_text(encoding="utf-8").replace("0.1.0.7", "1.0.0.0"), encoding="utf-8")
    (dist / f"Karastella-Setup-{VERSION}.exe").rename(dist / "Karastella-Setup-1.0.0.exe")
    os.utime(dist / "Karastella-Setup-1.0.0.exe")
    with pytest.raises(release_assets.Fail, match="沒有發行序號"):
        release_assets.collect("1.0.0", dist, dist / "x.apk")
