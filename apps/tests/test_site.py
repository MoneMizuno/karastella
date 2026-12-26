"""介紹網頁（site/）：三種語言的文字對得起來、連結與檔案都在、不載入外部的東西；發行時的下載連結與雜湊值照實際的檔案。"""

import hashlib
import importlib.util
import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("site_build", ROOT / "site" / "build.py")
site = importlib.util.module_from_spec(spec)
spec.loader.exec_module(site)


@pytest.fixture(scope="module")
def draft(tmp_path_factory):
    out = tmp_path_factory.mktemp("site") / "draft"
    site.build(out, site.Release(), None)
    return out


def words(html):
    """看得見的字（不含程式、樣式與語言切換那一列）。"""
    body = re.sub(r'<(script|style).*?</\1>|<nav class="langs".*?</nav>', " ", html, flags=re.DOTALL)
    return re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", body))


def test_each_language_has_the_same_parts():
    want = site.LANGS["zh"]
    for t in site.LANGS.values():
        assert t.keys() == want.keys()
        assert [b[0] for b in t["doc"]] == [b[0] for b in want["doc"]]
        assert [f[0] for f in t["files"]] == ["setup", "portable", "apk"]
        for a, b in zip(t["doc"], want["doc"], strict=True):
            # 清單的項數、表格的列數也要一樣
            assert [len(x) for x in a[1:] if isinstance(x, list)] == [len(x) for x in b[1:] if isinstance(x, list)]
        assert len(t["foot"]) == 5 and len(t["rows"]) == len(want["rows"])


def test_a_draft_builds_and_links_to_the_release_page(draft):
    pages = sorted(p.relative_to(draft).as_posix() for p in draft.rglob("*.html"))
    assert pages == ["en/index.html", "en/install.html", "en/manual.html", "index.html", "ja/index.html", "ja/install.html", "ja/manual.html", "zh-TW/index.html", "zh-TW/install.html", "zh-TW/manual.html"]
    assert (draft / ".nojekyll").is_file()
    home = (draft / "zh-TW" / "index.html").read_text(encoding="utf-8")
    assert home.count(f'href="{site.REPO}/releases"') == 4
    # 草稿沒有雜湊值那張表
    assert "class=sums" not in (draft / "zh-TW" / "install.html").read_text(encoding="utf-8")
    # 日文頁裡沒有中文介面的字
    assert "安裝說明" not in words((draft / "ja" / "index.html").read_text(encoding="utf-8"))
    assert not re.search(r"[\u3040-\u30ff\u4e00-\u9fff]{4,}", words((draft / "en" / "install.html").read_text(encoding="utf-8")))


def test_nothing_comes_from_outside(draft):
    """只有連到倉庫的連結在外面；樣式、程式、字型、圖都在自己這裡，也沒有會連線的程式。"""
    for p in [*draft.rglob("*.css"), *draft.rglob("*.js")]:
        s = p.read_text(encoding="utf-8")
        assert "://" not in s and "fetch(" not in s and "cookie" not in s, p.name
    outside = {u for p in draft.rglob("*.html") if p.name != "manual.html" for u in re.findall(r'<a [^>]*href="(https?://[^"]+)"', p.read_text(encoding="utf-8"))}
    assert outside and all(u.startswith(site.REPO) for u in outside)


def test_a_release_links_to_its_own_files_and_lists_their_hashes(tmp_path):
    assets = tmp_path / "assets"
    assets.mkdir()
    files = {"Karastella-Setup-0.1.0-alpha.7.exe": 181, "Karastella-portable-0.1.0-alpha.7.zip": 304, "Karastella-source-qt-6.11.2.zip": 1, "Karastella-0.1.0-alpha.7.apk": 173}
    lines = []
    for name, mb in files.items():
        with (assets / name).open("wb") as f:
            f.write(name.encode())
            f.truncate(mb * 1_000_000)
        with (assets / name).open("rb") as f:
            lines.append(f"{hashlib.file_digest(f, 'sha256').hexdigest()}  {name}\n")
    (assets / "SHA256SUMS.txt").write_text("".join(lines), encoding="ascii")
    out = tmp_path / "out"
    site.build(out, site.Release(assets), None)
    home = (out / "en" / "index.html").read_text(encoding="utf-8")
    base = f"{site.REPO}/releases/download/v0.1.0-alpha.7/"
    for name in ("Karastella-Setup-0.1.0-alpha.7.exe", "Karastella-portable-0.1.0-alpha.7.zip", "Karastella-0.1.0-alpha.7.apk"):
        assert f'href="{base}{name}"' in home
    # 大小照實際的檔（取整到 5 MB）
    assert "About 180 MB." in home and "About 305 MB." in home and "About 175 MB." in home
    install = (out / "ja" / "install.html").read_text(encoding="utf-8")
    assert "Get-FileHash .\\Karastella-Setup-0.1.0-alpha.7.exe" in install
    for line in lines:
        sha, name = line.split()
        assert sha in install and name in install
    # 重新產生：只清自己的資料夾
    site.build(out, site.Release(assets), None)
    other = tmp_path / "other"
    other.mkdir()
    with pytest.raises(site.Stop, match="不是這支工具產生的"):
        site.build(other, site.Release(assets), None)


def test_a_release_without_the_android_package_does_not_mention_it(tmp_path):
    """Windows 版先發、Android 版之後才加：下載、需求、安裝、更新、移除都不寫 Android；支援狀態寫成開發中。"""
    assets = tmp_path / "assets"
    assets.mkdir()
    names = ("Karastella-Setup-0.1.0-alpha.7.exe", "Karastella-portable-0.1.0-alpha.7.zip")
    body = b"x" * 1_000_000
    for name in names:
        (assets / name).write_bytes(body)
    (assets / "SHA256SUMS.txt").write_text("".join(f"{hashlib.sha256(body).hexdigest()}  {n}\n" for n in names), encoding="ascii")
    out = tmp_path / "out"
    site.build(out, site.Release(assets), None)
    status = {"zh-TW": "Android、macOS、Linux 開發中", "ja": "Android、macOS、Linux 開発中", "en": "Android, macOS, Linux In development"}
    for code, line in status.items():
        home, install = (words((out / code / n).read_text(encoding="utf-8")) for n in ("index.html", "install.html"))
        assert "Android" not in home and ".apk" not in home, code
        assert install.count("Android") == 1 and line in install and ".apk" not in install, code
    # 有收的時候，同樣的地方都寫
    draft = tmp_path / "draft"
    site.build(draft, site.Release(), None)
    for code in status:
        assert words((draft / code / "install.html").read_text(encoding="utf-8")).count("Android") >= 6, code


def test_a_missing_file_stops_the_build(tmp_path):
    (tmp_path / "SHA256SUMS.txt").write_text("0" * 64 + "  Karastella-Setup-0.1.0-alpha.7.exe\n", encoding="ascii")
    with pytest.raises(site.Stop, match="沒有 Karastella-Setup"):
        site.Release(tmp_path)
    # 收齊之後檔案被換過：網頁上的雜湊會對不起來，也停
    (tmp_path / "Karastella-Setup-0.1.0-alpha.7.exe").write_bytes(b"x")
    with pytest.raises(site.Stop, match="不同"):
        site.Release(tmp_path)
