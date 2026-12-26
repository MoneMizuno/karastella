"""Android 安裝檔放上下載頁之前的核對（tools/apk_check.py）：用自己組的小安裝檔，一項一項弄錯。"""

import hashlib
import struct
import sys
import zipfile
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import apk_check

VERSION, SERIAL = "0.1.0-alpha.7", 7


def pool(strings, utf8):
    """字串池（資源檔用 UTF-8、manifest 用 UTF-16，兩種都要讀得懂）。"""
    body, offsets = b"", []
    for s in strings:
        offsets.append(len(body))
        raw = s.encode("utf-8") if utf8 else s.encode("utf-16-le")
        if utf8:
            size = bytes([len(raw)]) if len(raw) < 128 else bytes([0x80 | len(raw) >> 8, len(raw) & 255])
            body += bytes([len(s) & 127]) + size + raw + b"\0"
        else:
            body += struct.pack("<H", len(s)) + raw + b"\0\0"
    body += bytes(-len(body) % 4)
    start = 28 + 4 * len(strings)
    head = struct.pack("<HHIIIIII", 1, 28, start + len(body), len(strings), 0, 0x100 if utf8 else 0, start, 0)
    return head + b"".join(struct.pack("<I", o) for o in offsets) + body


def xml(tags):
    """二進位的 XML：[(標籤, {屬性: 值})]。"""
    names = []

    def at(s):
        if s not in names:
            names.append(s)
        return names.index(s)

    chunks = b""
    for tag, attrs in tags:
        body = b""
        for k, v in attrs.items():
            kind, data = (3, at(v)) if isinstance(v, str) else (0x12, 0xFFFFFFFF * v) if isinstance(v, bool) else (0x10, v)
            body += struct.pack("<IIIHBBI", 0xFFFFFFFF, at(k), 0xFFFFFFFF, 8, 0, kind, data)
        ext = struct.pack("<IIHHHHHH", 0xFFFFFFFF, at(tag), 20, 20, len(attrs), 0, 0, 0) + body
        chunks += struct.pack("<HHIII", 0x0102, 16, 16 + len(ext), 1, 0xFFFFFFFF) + ext
    p = pool(names, False)
    return struct.pack("<HHI", 3, 8, 8 + len(p) + len(chunks)) + p + chunks


@pytest.fixture(autouse=True)
def release_cert(monkeypatch):
    """假的安裝檔用假的憑證：當成正式的那一張。"""
    monkeypatch.setattr(apk_check, "RELEASE_CERT", hashlib.sha256(b"certificate").hexdigest())


def part(b):
    return struct.pack("<I", len(b)) + b


# 內容摘要先占位，`sign` 再換成真的
BLANK = b"\xaa" * 32


def signer(scheme, cert, proof=(), low=0, high=0x7FFFFFFF):
    """一種簽章（憑證、內容摘要與輪替證明；沒有真的簽：核對只看是哪一個憑證、內容有沒有變）。"""
    nodes = b"".join(part(part(part(c) + struct.pack("<I", 0x0103)) + struct.pack("<II", 0x17, 0x0103) + part(b"")) for c in proof)
    attrs = part(struct.pack("<I", 7) + b"other")
    if proof:
        attrs += part(struct.pack("<II", apk_check.ROTATION, 1) + nodes)
    body = part(part(struct.pack("<I", 0x0103) + part(BLANK))) + part(part(cert))
    span = b"" if scheme == apk_check.V2 else struct.pack("<II", low, high)
    signed = body + span + part(attrs)
    return struct.pack("<I", scheme) + part(part(part(signed) + span + part(b"") + part(b"")))


def signed(cert):
    """一般的正式安裝檔：兩種簽章都是同一個憑證。"""
    return [signer(apk_check.V2, cert), signer(apk_check.V3, cert, low=24)]


def sign(path, blocks):
    """在中央目錄前面插入簽章區塊。"""
    raw = path.read_bytes()
    end = raw.rfind(b"PK\x05\x06")
    at = struct.unpack_from("<I", raw, end + 16)[0]
    real = apk_check.content_digest(raw, at, at, end, "sha256")
    pairs = b"".join(struct.pack("<Q", len(b)) + b.replace(BLANK, real) for b in blocks)
    size = struct.pack("<Q", len(pairs) + 24)
    block = size + pairs + size + b"APK Sig Block 42"
    tail = bytearray(raw[at:])
    struct.pack_into("<I", tail, end - at + 16, at + len(block))
    path.write_bytes(raw[:at] + block + bytes(tail))


GOOD = {
    "package": "io.github.karastella",
    "version": VERSION,
    "code": apk_check.CODE_BASE + SERIAL,
    "debug": None,
    "strings": ["Karastella", "Karastella 常亮", "x" * 200],
    "abis": ("arm64-v8a", "armeabi-v7a"),
    "lib": b"\x7fELF /rustc/library/std",
    "year": 1980,
    "sign": signed(b"certificate"),
}


def build(path, **change):
    m = {**GOOD, **change}
    app = {"label": 0x7F010000} | ({"debuggable": m["debug"]} if m["debug"] is not None else {})
    table = pool(m["strings"], True)
    files = {
        "AndroidManifest.xml": xml([("manifest", {"versionCode": m["code"], "versionName": m["version"], "package": m["package"]}), ("application", app)]),
        "resources.arsc": struct.pack("<HHII", 2, 12, 12 + len(table), 1) + table,
        "classes.dex": b"dex",
        **{f"lib/{abi}/libkarastella_ui_slint.so": m["lib"] for abi in m["abis"]},
    }
    with zipfile.ZipFile(path, "w") as z:
        for name, data in files.items():
            z.writestr(zipfile.ZipInfo(name, (m["year"], 1, 1, 0, 0, 0)), data)
    if m["sign"]:
        sign(path, m["sign"])
    return path


def test_a_proper_release_passes_and_names_its_certificate(tmp_path):
    apk = build(tmp_path / "good.apk")
    assert apk_check.problems(apk, VERSION, SERIAL) == ([], hashlib.sha256(b"certificate").hexdigest())
    # 簽章區塊不影響壓縮檔本身
    with zipfile.ZipFile(apk) as z:
        assert z.testzip() is None
    # 明寫不能除錯也可以
    assert apk_check.problems(build(tmp_path / "explicit.apk", debug=False), VERSION, SERIAL)[0] == []


@pytest.mark.parametrize(
    ("change", "why"),
    [
        ({"package": "io.github.karastella.demo"}, "套件名稱"),
        ({"version": "0.1.0"}, "版本寫的是 0.1.0"),
        ({"code": 16777472}, "版本代碼"),
        ({"debug": True}, "可以除錯"),
        ({"strings": ["Lyric Studio (Unofficial build)", "Karastella"]}, "正式名稱"),
        ({"strings": ["Lyric Studio"]}, "正式名稱"),
        ({"abis": ("arm64-v8a",)}, "沒有 armeabi-v7a"),
        # 範例的使用者名稱和前一層拆開寫：內容掃描會找這台電腦的使用者名稱，剛好同名的人才不會被擋下來
        ({"lib": b"/home/" + b"builder/.cargo/registry/src/x"}, "路徑：/home/" + "builder/"),
        ({"lib": b"C:\\" + b"Users\\" + b"someone\\x"}, "路徑"),
        ({"year": 2026}, "日期"),
        ({"sign": []}, "沒有簽章"),
        ({"sign": signed(b"CN=Android Debug")}, "除錯金鑰的憑證"),
        ({"sign": signed(b"another key")}, "不是用正式的金鑰簽的"),
        # 換過金鑰的：舊的還在 v2、在輪替證明裡、或 Android 13 起另有一張
        ({"sign": [signer(apk_check.V2, b"old"), signer(apk_check.V3, b"certificate")]}, "2 張憑證"),
        ({"sign": [signer(apk_check.V3, b"certificate", (b"old", b"certificate"))]}, "2 張憑證"),
        ({"sign": [signer(apk_check.V3, b"certificate"), signer(apk_check.V31, b"newer", low=33)]}, "2 張憑證"),
    ],
)
def test_each_mistake_is_named(tmp_path, change, why):
    bad, _cert = apk_check.problems(build(tmp_path / "bad.apk", **change), VERSION, SERIAL)
    assert len(bad) >= 1 and all(why in b or "路徑" in b for b in bad) and any(why in b for b in bad), bad


def test_every_certificate_is_listed_the_current_one_first(tmp_path):
    blocks = [signer(apk_check.V2, b"old"), signer(apk_check.V3, b"new", (b"older", b"old", b"new"))]
    raw = build(tmp_path / "a.apk", sign=blocks).read_bytes()
    assert apk_check.certificates(raw) == [hashlib.sha256(c).hexdigest() for c in (b"new", b"old", b"older")]
    assert apk_check.certificates(build(tmp_path / "b.apk", sign=[]).read_bytes()) == []
    # 每一種都看得到除錯的憑證
    bad, _cert = apk_check.problems(build(tmp_path / "c.apk", sign=[signer(apk_check.V3, b"certificate", (b"CN=Android Debug", b"certificate"))]), VERSION, SERIAL)
    assert len(bad) == 2 and "2 張" in bad[0] and "除錯" in bad[1]


def test_a_broken_file_is_a_reason_not_a_crash(tmp_path):
    whole = build(tmp_path / "good.apk").read_bytes()
    empty = tmp_path / "empty.apk"
    zipfile.ZipFile(empty, "w").close()
    text = tmp_path / "text.apk"
    with zipfile.ZipFile(text, "w") as z:
        z.writestr("AndroidManifest.xml", "<manifest/>")
    files = [empty, text, tmp_path / "missing.apk"]
    for name, data in {"nothing": b"", "junk": b"hello", "cut": whole[: len(whole) // 2]}.items():
        files.append(tmp_path / f"{name}.apk")
        files[-1].write_bytes(data)
    for f in files:
        bad, cert = apk_check.problems(f, VERSION, SERIAL)
        assert len(bad) == 1 and "不是完整的安裝檔" in bad[0] and cert == "", f.name
    # 簽章區塊壞掉、manifest 被截斷：每一個位置切一刀都說得出原因
    good = zipfile.ZipFile(tmp_path / "good.apk").read("AndroidManifest.xml")
    for n in range(0, len(good), 7):
        with zipfile.ZipFile(tmp_path / "part.apk", "w") as z:
            z.writestr("AndroidManifest.xml", good[:n])
            z.writestr("resources.arsc", b"")
        assert apk_check.problems(tmp_path / "part.apk", VERSION, SERIAL)[0]


def test_damaged_content_is_noticed(tmp_path):
    """內容改壞一個位元組（檢查碼對不上）：說得出是哪一個檔。"""
    apk = build(tmp_path / "bad.apk", lib=b"\x7fELF " + b"x" * 400)
    raw = bytearray(apk.read_bytes())
    raw[raw.index(b"x" * 400) + 200] ^= 1
    apk.write_bytes(bytes(raw))
    bad, _cert = apk_check.problems(apk, VERSION, SERIAL)
    assert len(bad) == 1 and "檢查碼不符" in bad[0] and "libkarastella" in bad[0]


def test_a_file_changed_after_signing_is_refused(tmp_path):
    """簽好之後改了一個位元組：壓縮檔的檢查碼看不出來的地方（中央目錄裡的屬性）也抓得到。"""
    apk = build(tmp_path / "touched.apk")
    raw = bytearray(apk.read_bytes())
    _block, directory, _end = apk_check._layout(bytes(raw))
    raw[directory + 38] ^= 1
    apk.write_bytes(bytes(raw))
    with zipfile.ZipFile(apk) as z:
        assert z.testzip() is None
    assert apk_check.problems(apk, VERSION, SERIAL)[0] == ["內容和簽章記的摘要不同（簽好之後改過，或檔案壞了）"]


def test_the_digest_covers_every_chunk(tmp_path):
    """超過 1 MiB 的檔分塊算：每一塊都要算進去。"""
    apk = build(tmp_path / "big.apk", lib=b"\x7fELF" + bytes(3 * apk_check.CHUNK))
    assert apk_check.problems(apk, VERSION, SERIAL)[0] == []
    raw = bytearray(apk.read_bytes())
    raw[2 * apk_check.CHUNK] ^= 1
    assert not apk_check.unchanged(bytes(raw))
