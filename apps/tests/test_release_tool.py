"""發行資料夾的工具（tools/release.py）：允許清單、發行內容檢查怎麼讀二進位、哪些算第三方檔。

整個建置在 `cargo xtask release` 跑（要幾分鐘）；這裡只測規則本身。"""

import importlib.util
import json
import re
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("release_tool", ROOT / "tools" / "release.py")
release_tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release_tool)
spec = importlib.util.spec_from_file_location("third_party_tool", ROOT / "tools" / "third_party.py")
third_party = importlib.util.module_from_spec(spec)
spec.loader.exec_module(third_party)


@pytest.mark.skipif(sys.platform != "win32", reason="允許清單列的是 Windows 版 PySide6 的檔（第一次發行只有 Windows）")
def test_every_allowlisted_file_exists_in_the_toolchain():
    entries = release_tool.read_allowlist()
    assert entries and all(not e.startswith("#") for e in entries)
    missing = [e for e in entries if not any(p.is_file() for p in release_tool.DEV_SITE.glob(e))]
    assert missing == []


def test_the_apache_text_stands_in_only_when_apache_alone_is_enough():
    ok = third_party.apache_alone
    for expr in ("Apache-2.0", "MIT OR Apache-2.0", "MIT/Apache-2.0", "(MIT AND Zlib) OR Apache-2.0", "Zlib OR (Apache-2.0 OR MIT)"):
        assert ok(expr), expr
    for expr in (None, "", "MIT", "Apache-2.0 AND MIT", "(MIT OR Apache-2.0) AND Unicode-3.0", "Apache-2.0 WITH LLVM-exception"):
        assert not ok(expr), expr


def test_a_notice_is_not_a_license_text(tmp_path):
    (tmp_path / "Cargo.toml").write_text("", encoding="utf-8")
    (tmp_path / "NOTICE").write_text("聲明", encoding="utf-8")
    (tmp_path / "LICENSES").mkdir()
    (tmp_path / "LICENSES" / "MIT.txt").write_text("全文", encoding="utf-8")
    names = [p.name for p in third_party.license_files(tmp_path / "Cargo.toml")]
    assert names == ["NOTICE", "MIT.txt"]
    (tmp_path / "LICENSE").write_text("全文", encoding="utf-8")
    assert sorted(p.name for p in third_party.license_files(tmp_path / "Cargo.toml")) == ["LICENSE", "NOTICE"]


def test_the_allowlist_has_no_gpl_only_module():
    for e in release_tool.read_allowlist():
        assert not any(rx.search(Path(e).name) for rx in release_tool.DENY_NAME), e


def test_binaries_are_scanned_as_printable_runs_not_as_raw_bytes():
    # 機器碼裡偶然出現的三個字母不算；真的字串（4 個以上可印字元）照掃，ASCII 與 UTF-16 都有
    raw = b"\x04ABC\x02" + b"\x00real text ABC here\x00" + "寬字 wide ABC".encode("utf-16-le")
    ascii_text, utf16_text = release_tool.views(Path("x.dll"), raw)
    assert "real text ABC here" in ascii_text and "\x04" not in ascii_text and "ABC\n" not in ascii_text.split("real")[0]
    assert " wide ABC" in utf16_text
    # 文字檔是全文
    assert release_tool.views(Path("a.py"), b"x = 'ABC'\n") == ["x = 'ABC'\n"]


def test_a_login_name_that_is_a_common_word_does_not_stop_a_self_build(tmp_path, monkeypatch):
    monkeypatch.setenv("USERNAME", "builder")
    word, path = tmp_path / "a.exe", tmp_path / "b.exe"
    word.write_bytes(b"\x00a builder pattern\x00")
    # 路徑分開寫：登入名稱剛好也是這個字的人，完整檢查的內容掃描才不會把這一行當成他的資料夾
    path.write_bytes(b"\x00C:\\Users\\" + b"builder" + b"\\x.rs\x00")
    # 自行建置：單獨出現的字不算，使用者資料夾的路徑才算；官方建置兩種都擋
    assert [Path(f).name for f, _ in release_tool.privacy_scan([word, path], official=False)] == ["b.exe"]
    assert [Path(f).name for f, _ in release_tool.privacy_scan([word, path])] == ["a.exe", "b.exe"]


def test_only_copied_runtime_files_count_as_third_party(tmp_path):
    out = tmp_path / "Kotonoha"
    assert release_tool.is_third_party(out, out / "runtime" / "Lib" / "site-packages" / "PySide6" / "Qt6Gui.dll")
    assert release_tool.is_third_party(out, out / "runtime" / "DLLs" / "unicodedata.pyd")
    assert not release_tool.is_third_party(out, out / "runtime" / "Lib" / "site-packages" / "karastella" / "karastella.pyd")
    assert not release_tool.is_third_party(out, out / "app" / "karastella_qt" / "release.py")
    assert not release_tool.is_third_party(out, out / "Karastella Studio.exe")


def test_the_path_file_pins_only_folders_inside_the_runtime():
    lines = release_tool.PTH.splitlines()
    assert lines == ["Lib", "DLLs", "Lib\\site-packages", "..\\app"]
    assert not any(":" in line or line.startswith("\\") for line in lines)


def test_archives_are_scanned_member_by_member():
    import io
    import zipfile

    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("x64/foo.dll", b"\x00\x01built by someone here\x00" * 50)
        z.writestr("readme.txt", "plain words")
    got = "\n".join(release_tool.views(Path("foo.fb2k-component"), buf.getvalue()))
    # 壓縮過的位元組裡看不到這些字；逐個成員解開才看得到
    assert "built by someone here" in got and "plain words" in got and "x64/foo.dll" in got


def _pack(root, name, files, licenses):
    """假的字型包（tools/fontpack.py 的輸出格式：檔、licenses/、manifest.json）。"""
    import hashlib
    import json

    d = root / name
    (d / "licenses").mkdir(parents=True)
    man = {"pack": name, "files": []}
    for fname, data in files.items():
        (d / fname).write_bytes(data)
        man["files"].append({"name": fname, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()})
    for lname, data in licenses.items():
        (d / "licenses" / lname).write_bytes(data)
    (d / "manifest.json").write_text(json.dumps(man), encoding="utf-8")
    return d


def test_font_packs_are_verified_and_split_into_installer_components(tmp_path):
    """字型包：發行資料夾的 fonts\\ 平放兩包、逐檔核對雜湊；兩包共用的授權檔只放一份、兩個元件都掛；
    安裝程式的檔案清單照元件分；fonts\\ 底下算第三方檔（發行內容檢查只掃本機路徑）。"""
    src = tmp_path / "fontpack"
    _pack(src, "mincho", {"SerifA.otf": b"serif-a"}, {"OFL.txt": b"same", "SerifOnly.txt": b"m"})
    _pack(src, "gothic", {"SansA.otf": b"sans-a"}, {"OFL.txt": b"same"})
    out = tmp_path / "Kotonoha"
    made = set()
    parts = release_tool.place_fonts(out, src, made)
    assert (out / "fonts" / "SerifA.otf").read_bytes() == b"serif-a"
    assert (out / "fonts" / "SansA.otf").is_file()
    assert (out / "fonts" / "licenses" / "OFL.txt").is_file()
    assert (out / "fonts" / "licenses" / "manifest-mincho.json").is_file()
    assert all(p in made for p in out.rglob("*") if p.is_file())
    iss = release_tool.fonts_iss(parts)
    bs = chr(92)
    assert f'Source: "{{#SourceDir}}{bs}fonts{bs}SerifA.otf"; DestDir: "{{app}}{bs}fonts"; Components: fontmincho;' in iss
    assert f"fonts{bs}SansA.otf" in iss and "Components: fontgothic;" in iss
    assert "Components: fontmincho or fontgothic;" in iss  # 共用的 OFL.txt
    # 覆蓋安裝只清字型包自己的檔（自己放進 fonts\\ 的字型不動）
    assert f'Type: files; Name: "{{app}}{bs}fonts{bs}SerifA.otf"' in iss
    assert f'Type: dirifempty; Name: "{{app}}{bs}fonts"' in iss
    assert "filesandordirs" not in iss
    assert release_tool.is_third_party(out, out / "fonts" / "SerifA.otf")


def test_a_font_that_does_not_match_its_manifest_stops_the_release(tmp_path):
    src = tmp_path / "fontpack"
    _pack(src, "mincho", {"SerifA.otf": b"serif-a"}, {})
    _pack(src, "gothic", {"SansA.otf": b"sans-a"}, {})
    (src / "gothic" / "SansA.otf").write_bytes(b"tampered")
    with pytest.raises(release_tool.Fail):
        release_tool.place_fonts(tmp_path / "Kotonoha", src, set())


def _dictionary(root, files):
    import hashlib

    lines = []
    for rel, data in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        lines.append(f"{hashlib.sha256(data).hexdigest()}  {rel}")
    (root / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")


def test_dictionary_is_copied_as_listed_and_counts_as_third_party(tmp_path):
    src = tmp_path / "dictionary"
    _dictionary(src, {"ipadic/dict.words": b"words", "ipadic/COPYING": b"license", "furigana/NOTICE.txt": b"notice"})
    (src / "stray.txt").write_bytes(b"not listed")
    out = tmp_path / "Kotonoha"
    made = set()
    assert release_tool.place_dictionary(out, src, made) == 3
    assert (out / "dictionary" / "ipadic" / "dict.words").read_bytes() == b"words"
    assert (out / "dictionary" / "SHA256SUMS").is_file()
    # 清單以外的檔不放
    assert not (out / "dictionary" / "stray.txt").exists()
    assert out / "dictionary" / "furigana" / "NOTICE.txt" in made
    assert release_tool.is_third_party(out, out / "dictionary" / "ipadic" / "dict.words")


@pytest.mark.parametrize("official", [True, False])
def test_the_manual_and_its_samples_are_the_only_lyrics_and_audio(tmp_path, official):
    """`manual\\`：三種語言的網頁（名稱照建置）與示範檔；示範檔以外的歌詞、音檔照樣擋下。"""
    out = tmp_path / "Release"
    out.mkdir()
    made = set()
    names = release_tool.Names(official)
    assert release_tool.place_manual(out, made, names) == 3
    assert {p.name for p in (out / "manual").glob("*.html")} == {"zh-TW.html", "en.html", "ja.html"}
    assert len(list((out / "manual" / "sample").iterdir())) == 6
    text = (out / "manual" / "en.html").read_text(encoding="utf-8")
    assert (names.studio in text) and ("Karastella Studio" in text) == official
    assert release_tool.gate(out, made, official=False)["files"] == 9
    # 別的地方的歌詞檔、示範檔資料夾裡多出來的檔都不行
    stray = out / "manual" / "song.lrc"
    stray.write_text("x", encoding="utf-8")
    with pytest.raises(release_tool.Fail, match="不得出現"):
        release_tool.gate(out, made | {stray}, official=False)
    stray.unlink()
    (out / "manual" / "sample" / "extra.wav").write_bytes(b"x")
    with pytest.raises(release_tool.Fail, match="不是這次排進去的"):
        release_tool.gate(out, made, official=False)


def test_a_dictionary_that_does_not_match_its_list_stops_the_release(tmp_path):
    src = tmp_path / "dictionary"
    _dictionary(src, {"ipadic/dict.words": b"words"})
    (src / "ipadic" / "dict.words").write_bytes(b"tampered")
    with pytest.raises(release_tool.Fail):
        release_tool.place_dictionary(tmp_path / "Kotonoha", src, set())
    # 清單裡有跑出去的路徑也擋
    bad = tmp_path / "bad"
    bad.mkdir()
    (bad / "SHA256SUMS").write_text("0" * 64 + "  ../outside.txt\n", encoding="utf-8")
    with pytest.raises(release_tool.Fail):
        release_tool.place_dictionary(tmp_path / "Kotonoha2", bad, set())
    with pytest.raises(release_tool.Fail):
        release_tool.place_dictionary(tmp_path / "Kotonoha3", tmp_path / "none", set())


def test_the_rust_lyrics_must_report_the_official_brand(tmp_path, monkeypatch):
    """Rust 版桌面歌詞的品牌核對：`--brand-info` 要印出官方旗標與正式名稱，否則擋下。"""
    calls = []

    def answer(stdout, code=0):
        def run(args, **_kw):
            calls.append(args)
            return subprocess.CompletedProcess(args, code, stdout=stdout, stderr="")

        return run

    monkeypatch.setattr(release_tool.subprocess, "run", answer("official=true\ntitle=Karastella Lyrics\n"))
    names = release_tool.Names(official=True)
    assert release_tool.rust_brand(tmp_path, names)["title"] == "Karastella Lyrics"
    assert calls[-1][1] == "--brand-info"
    for stdout, code in (
        ("official=false\ntitle=Desktop Lyrics (Unofficial build)\n", 0),
        ("official=true\ntitle=Desktop Lyrics\n", 0),
        ("", 0),
        ("official=true\ntitle=Karastella Lyrics\n", 1),
    ):
        monkeypatch.setattr(release_tool.subprocess, "run", answer(stdout, code))
        with pytest.raises(release_tool.Fail):
            release_tool.rust_brand(tmp_path, names)
    # 自行建置的版本：要的是非官方建置，混進官方的也擋下
    own = release_tool.Names(official=False)
    monkeypatch.setattr(release_tool.subprocess, "run", answer("official=false\ntitle=Desktop Lyrics (Unofficial build)\n"))
    assert release_tool.rust_brand(tmp_path, own)["official"] == "false"
    assert Path(calls[-1][0]).name == "Desktop Lyrics (Rust).exe"
    monkeypatch.setattr(release_tool.subprocess, "run", answer("official=true\ntitle=Karastella Lyrics\n"))
    with pytest.raises(release_tool.Fail):
        release_tool.rust_brand(tmp_path, own)


def test_names_match_the_core():
    """發行資料夾的名稱和核心 `brand` 同一張表（測試用的核心是非官方建置）。"""
    import karastella

    own = release_tool.Names(official=False)
    assert list(own.placeholders) == [tuple(p) for p in karastella.brand_placeholders()]
    for app in ("studio", "lyrics"):
        assert own.launchers[f"karastella-{app}.exe"] == karastella.brand_executable(app)
    # 兩種建置放的檔一樣多，只有名稱不同
    assert own.launchers.keys() == release_tool.Names(official=True).launchers.keys()


def test_the_rust_lyrics_must_start_cleanly_in_an_empty_folder(tmp_path, monkeypatch):
    """乾淨資料夾的試跑：要自己建立設定資料夾、程式附的明體包要註冊得到；任一項沒做到就擋下，暫存資料夾跑完刪掉。"""
    out = tmp_path / "out"
    (out / "fonts").mkdir(parents=True)
    names = release_tool.Names(official=True)
    (out / names.rust_lyrics).write_bytes(b"exe")
    work = tmp_path / "clean"
    good = "註冊的字型：" + "、".join(release_tool.RUST_CLEAN_FONTS) + "\n啟動：透明 KTV\n"

    def answer(stdout, code=0, make_settings=True):
        def run(args, **kw):
            if make_settings:
                (Path(kw["cwd"]) / "settings").mkdir()
            return subprocess.CompletedProcess(args, code, stdout=stdout, stderr="")

        return run

    monkeypatch.setattr(release_tool.subprocess, "run", answer(good))
    assert release_tool.rust_clean_run(out, work, names)["settings_created"]
    assert not work.exists()
    for stdout, code, made in (
        (good, 0, False),
        ("註冊的字型：GenYoMin2 PJP\n", 0, True),
        ("", 0, True),
        (good, 1, True),
    ):
        monkeypatch.setattr(release_tool.subprocess, "run", answer(stdout, code, made))
        with pytest.raises(release_tool.Fail):
            release_tool.rust_clean_run(out, work, names)
        assert not work.exists()


def test_known_command_ids_are_cut_off_from_the_next_literal():
    """二進位裡已知的指令 ID 和下一個字面值相連時，不會接成一串去比名單（假字代替名單上的詞）；別處照樣抓得到。"""
    import re

    rx = re.compile("automenu", re.IGNORECASE)
    joined = b"\x00\x01lyrics.source:autoMenuPanel\x00" + "lyrics.source:autoMenuX".encode("utf-16-le") + b"\x00\x00"
    views = release_tool.views(Path("x.exe"), joined)
    assert not any(rx.search(v) for v in views)
    assert any("MenuPanel" in v for v in views)
    assert any(rx.search(v) for v in release_tool.views(Path("x.exe"), b"\x00plain AutoMenu text\x00"))


def test_third_party_phrases_from_the_allow_file_are_cut_out(tmp_path, monkeypatch):
    """KARASTELLA_SCAN_ALLOW 的確切片語在掃二進位前換掉（第三方程式碼裡和名單同字母的字）；別處照樣抓得到（假字代替）。"""
    import re

    allow = tmp_path / "allow.txt"
    allow.write_text("# 註解\nInvalid ZQX curve\n(?<![\\x20-\\x7e]) ZQX(?![\\x20-\\x7e])\n", encoding="utf-8")
    monkeypatch.setenv("KARASTELLA_SCAN_ALLOW", str(allow))
    release_tool.scan_allow.cache_clear()
    try:
        rx = re.compile(r"(?<![A-Za-z0-9])ZQX(?![A-Za-z0-9])", re.IGNORECASE)
        cut = release_tool.views(Path("x.exe"), b"\x01Invalid ZQX curve\x02\x03 ZQX\x04")
        assert not any(rx.search(v) for v in cut)
        kept = release_tool.views(Path("x.exe"), b"\x01Unsupported ZQX format\x02")
        assert any(rx.search(v) for v in kept)
    finally:
        monkeypatch.delenv("KARASTELLA_SCAN_ALLOW")
        release_tool.scan_allow.cache_clear()


def test_the_welcome_page_knows_where_the_component_is():
    """桌面歌詞的歡迎畫面照這個位置找 foobar2000 的外掛檔：發行版換了排法時這裡會沒過。"""
    from karastella_lyrics import welcome

    assert f"{welcome.PLUGIN_DIRS['fb2k']}/{welcome.PLUGIN_FILES['fb2k']}" in release_tool.ADAPTERS


def fake_pe(path, stamp, extra=b"", repro=False):
    """只有標頭的執行檔：連結時刻是 `stamp`；`repro`＝除錯目錄寫著那一格是內容的雜湊（/Brepro）。"""
    head = b"MZ" + b"\0" * 0x3A + (0x40).to_bytes(4, "little")
    coff = b"PE\0\0" + b"\x64\x86" + (1).to_bytes(2, "little") + int(stamp).to_bytes(4, "little") + bytes(8) + (240).to_bytes(2, "little") + b"\x22\0"
    optional = bytearray(240)
    optional[:2] = b"\x0b\x02"
    optional[112 + 48 : 112 + 56] = (0x1000).to_bytes(4, "little") + (28).to_bytes(4, "little")
    section = b".rdata\0\0" + (0x200).to_bytes(4, "little") + (0x1000).to_bytes(4, "little") + (0x200).to_bytes(4, "little") + (0x200).to_bytes(4, "little") + bytes(16)
    data = head + coff + bytes(optional) + section
    debug = bytes(12) + (16 if repro else 2).to_bytes(4, "little") + bytes(12)
    path.write_bytes(data + bytes(0x200 - len(data)) + debug + bytes(0x200 - len(debug)) + extra)


def test_programs_that_tell_when_they_were_built_stop_the_release(tmp_path):
    """自己的執行檔（外掛套件裡面的也算）不得帶建置的時刻或提交編號；固定的 0、雜湊當成的時間、第三方的檔不擋。"""
    import time
    import zipfile

    now = time.time()
    fake_pe(tmp_path / "ok.exe", 0)
    fake_pe(tmp_path / "hashed.dll", now - 600, repro=True)
    fake_pe(tmp_path / "future.dll", 0xF0000000)
    third = tmp_path / "runtime" / "python.exe"
    third.parent.mkdir()
    fake_pe(third, now, b"49.0.6-0123456789")
    files = [p for p in tmp_path.rglob("*") if p.is_file()]
    assert release_tool.check_build_traces(tmp_path, files) == 3
    # 三天前建的一樣擋：建置資料夾會留著舊的產物
    for name, age in (("dated.exe", 600), ("older.exe", 3 * 86400)):
        fake_pe(tmp_path / name, now - age)
        with pytest.raises(release_tool.Fail, match=f"建置的時刻：{name}"):
            release_tool.check_build_traces(tmp_path, [*files, tmp_path / name])
    # 不管是哪一個提交；執行檔裡的字串一個接一個，後面緊接著別的字也認得出來。不到九位十六進位的不算
    for after in (b"\x00", b"CompiledCode"):
        fake_pe(tmp_path / "named.exe", 0, b"\x0049.0.6-0a1b2c3d4" + after)
        with pytest.raises(release_tool.Fail, match="提交編號：named.exe"):
            release_tool.check_build_traces(tmp_path, [*files, tmp_path / "named.exe"])
    fake_pe(tmp_path / "plain.exe", 0, b"1.2.3-0a1b2c3d 1.2.3-alpha.1 0.1.0-0a1b2c3")
    assert release_tool.check_build_traces(tmp_path, [*files, tmp_path / "plain.exe"]) == 4
    # foobar2000 的外掛是壓縮檔，裡面的程式一樣看
    pack = tmp_path / "foo.fb2k-component"
    with zipfile.ZipFile(pack, "w") as z:
        z.write(tmp_path / "ok.exe", "x64/foo.dll")
    assert release_tool.check_build_traces(tmp_path, [*files, pack]) == 4
    with zipfile.ZipFile(pack, "w") as z:
        z.write(tmp_path / "dated.exe", "x64/foo.dll")
    with pytest.raises(release_tool.Fail, match="foo.fb2k-component 裡的 x64/foo.dll"):
        release_tool.check_build_traces(tmp_path, [*files, pack])


def test_the_listing_covers_every_file(tmp_path):
    (tmp_path / "a").mkdir()
    (tmp_path / "a" / "b.txt").write_bytes(b"abc")
    assert release_tool.listing(tmp_path) == {"a/b.txt": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}


def test_an_update_replaces_every_program_folder():
    """覆蓋安裝先清掉程式自己的資料夾，舊版留下的檔才不會混進新版。字型照勾選的另外清；settings 是使用者的，不得清。"""
    script = (ROOT / "release" / "installer" / "karastella.iss").read_text(encoding="utf-8-sig")
    cleared = set(re.findall(r'^Type: filesandordirs; Name: "\{app\}\\(\w+)"', script, re.M))
    assert cleared == {"runtime", "app", "i18n", "adapters", "licenses", "manual", "dictionary", "icons"}


def test_every_file_gets_the_same_time(tmp_path, monkeypatch):
    (tmp_path / "a" / "b").mkdir(parents=True)
    (tmp_path / "a" / "b" / "x.txt").write_text("x", encoding="utf-8")
    monkeypatch.delenv("SOURCE_DATE_EPOCH", raising=False)
    assert release_tool.neutral_times(tmp_path) == 315532800
    assert {p.stat().st_mtime for p in [tmp_path, *tmp_path.rglob("*")]} == {315532800}
    monkeypatch.setenv("SOURCE_DATE_EPOCH", "1700000000")
    assert release_tool.neutral_times(tmp_path) == 1700000000


@pytest.mark.skipif(sys.platform != "win32", reason="只有 Windows 的執行檔有這些資源")
def test_programs_without_an_icon_or_a_version_stop_the_release(tmp_path, monkeypatch):
    names = release_tool.Names(True)
    icons, version = release_tool.exe_resources(Path(sys.executable))
    assert icons >= 1 and version.startswith("3.")
    wanted = (f"{names.studio}.exe", f"{names.lyrics}.exe", names.rust_lyrics, "karastella.exe")
    for n in wanted:
        (tmp_path / n).write_bytes(b"MZ")
    good = {n: (0 if n == "karastella.exe" else 1, "0.1.0.7") for n in wanted}
    monkeypatch.setattr(release_tool, "exe_resources", lambda p: seen[p.name])
    seen = dict(good)
    assert release_tool.check_resources(tmp_path, names) == dict.fromkeys(sorted(wanted), "0.1.0.7")
    for name, value, word in ((names.rust_lyrics, (0, "0.1.0.7"), "圖示"), ("karastella.exe", (0, None), "版本資源"), ("karastella.exe", (0, "0.1.0.0"), "不一致")):
        seen = {**good, name: value}
        with pytest.raises(release_tool.Fail, match=word):
            release_tool.check_resources(tmp_path, names)


def test_the_qt_source_code_is_bundled_with_its_hashes(tmp_path, monkeypatch):
    """散佈時附的原始碼：每個壓縮檔照 sources.json 核對後複製、各附雜湊，最上層的 SOURCE.txt 逐一列出；版本不同或缺檔就停。"""
    files = tmp_path / "downloads"
    files.mkdir()
    items = []
    for sid, _what in release_tool.QT_SOURCE_ARCHIVES:
        f = files / f"{sid}.tar.xz"
        f.write_bytes(sid.encode() * 40)
        items.append({"id": sid, "version": "6.0.0", "for": ["distribute"], "path": f.relative_to(tmp_path).as_posix(), "sha256": release_tool.sha256(f)})
    sources = tmp_path / "sources.json"
    sources.write_text(json.dumps({"sources": items}), encoding="utf-8")
    monkeypatch.setattr(release_tool, "ROOT", tmp_path)
    monkeypatch.setattr(release_tool, "SOURCES", sources)
    dist = tmp_path / "dist"
    lic = tmp_path / "lic"
    lic.mkdir()
    (lic / "licenses.json").write_text(json.dumps({"entries": [{"kind": "qt", "name": "PySide6_Essentials", "version": "6.0.0"}]}), encoding="utf-8")
    assert release_tool.main(["sources", "--dist", str(dist), "--licenses", str(lic)]) == 0
    folder = dist / "source" / "qt-6.0.0"
    text = (dist / "SOURCE.txt").read_text(encoding="utf-8")
    for it in items:
        name = it["path"].rsplit("/", 1)[1]
        assert release_tool.sha256(folder / name) == it["sha256"]
        assert (folder / f"{name}.sha256").read_text(encoding="ascii") == f"{it['sha256']}  {name}\n"
        assert f"- {name}" in text
    with pytest.raises(release_tool.Fail, match="6.0.1"):
        release_tool.bundle_sources(dist, "6.0.1")
    (files / "pyside-src.tar.xz").unlink()
    with pytest.raises(release_tool.Fail, match="bootstrap.ps1"):
        release_tool.bundle_sources(dist, "6.0.0")
