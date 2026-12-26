"""Android 安裝檔（APK）放上下載頁之前的核對：只讀位元組，不需要 Android 的工具。

- 讀：`AndroidManifest.xml`（二進位的 XML）、`resources.arsc` 的字串、簽章區塊裡的憑證。
- 核對（`problems`）：套件名稱、版本、不能除錯、顯示正式名稱、兩種處理器都有、不帶建置機器的路徑與建置的日期。
- 簽章：整個檔裡只有一張憑證，而且是正式的那一張（`RELEASE_CERT`）；不帶輪替證明（那裡面有以前的憑證）；
  檔案現在的內容和簽章記的摘要相同（簽好之後沒有再被改過、複製時沒有壞掉）。
"""

import hashlib
import itertools
import re
import struct
import zipfile
import zlib

PACKAGE = "io.github.karastella"
# 正式金鑰的憑證（SHA-256）：公開的安裝檔只用這一把簽，介紹網頁的安裝說明也寫著它
RELEASE_CERT = "8d458f1b785c09430740f148df99f1323a38e6aa79c2a12c92d44b6ad8a635d7"
ABIS = ("arm64-v8a", "armeabi-v7a")
UNOFFICIAL = ("Unofficial build", "非官方建置")
# 系統照這個數字分新舊（較小的裝不上去）：發行序號一路遞增，加在固定的底上（android/build.sh 同）
CODE_BASE = 20_000_000
# 三種簽章（v2 給 Android 9 以前看，v3 是 9 起，v3.1 是 13 起）
V2, V3, V31 = 0x7109871A, 0xF05368C0, 0x1B93AD61
# 簽章裡「輪替證明」那一項
ROTATION = 0x3BA06F8C
# 內容摘要的演算法編號（v2、v3 共用）→ 雜湊；1 MiB 一塊一塊算的那幾種
CHUNKED = {0x0101: "sha256", 0x0102: "sha512", 0x0103: "sha256", 0x0104: "sha512", 0x0201: "sha256", 0x0202: "sha512", 0x0301: "sha256"}
CHUNK = 1 << 20
# 檔案壞掉、被截斷、不支援的壓縮法……讀的時候會丟的
UNREADABLE = (zipfile.BadZipFile, zlib.error, struct.error, OSError, EOFError, LookupError, ValueError, ArithmeticError, RuntimeError, StopIteration)
# 程式庫裡不得有的：建置的人或機器的家目錄（Linux、macOS、Windows）
HOME = re.compile(rb"/(?:home|Users)/[\w.-]+/|[A-Za-z]:[\\/]Users[\\/][\w.-]+")


def _strings(b, at):
    """字串池：（字串清單, 這一塊的長度）。"""
    kind, head, size, count, _styles, flags, start, _s = struct.unpack_from("<HHIIIIII", b, at)
    if kind != 1:
        raise ValueError("不是字串池")

    def length(o, wide):
        if wide:
            n, o = struct.unpack_from("<H", b, o)[0], o + 2
            return ((n & 0x7FFF) << 16 | struct.unpack_from("<H", b, o)[0], o + 2) if n & 0x8000 else (n, o)
        n, o = b[o], o + 1
        return ((n & 0x7F) << 8 | b[o], o + 1) if n & 0x80 else (n, o)

    out = []
    for i in range(count):
        o = at + start + struct.unpack_from("<I", b, at + head + 4 * i)[0]
        if flags & 0x100:
            _chars, o = length(o, False)
            n, o = length(o, False)
            out.append(b[o : o + n].decode("utf-8", "replace"))
        else:
            n, o = length(o, True)
            out.append(b[o : o + 2 * n].decode("utf-16-le", "replace"))
    return out, size


def manifest(b):
    """二進位的 XML：[(標籤, {屬性: 值})]；參照資源的屬性是資源的編號。"""
    if struct.unpack_from("<H", b)[0] != 3:
        raise ValueError("不是二進位的 XML")
    names, size = _strings(b, 8)
    at, out = 8 + size, []
    while at + 8 <= len(b):
        kind, _head, size = struct.unpack_from("<HHI", b, at)
        if size < 8:
            raise ValueError("區塊長度不對")
        if kind == 0x0102:
            _ns, tag, first, step, count = struct.unpack_from("<IIHHH", b, at + 16)
            attrs = {}
            for i in range(count):
                _ns, name, _raw, _size, _zero, kind_of, value = struct.unpack_from("<IIIHBBI", b, at + 16 + first + i * step)
                attrs[names[name]] = names[value] if kind_of == 3 else bool(value) if kind_of == 0x12 else value
            out.append((names[tag], attrs))
        at += size
    return out


def certificates(raw):
    """簽章裡的每一張憑證（SHA-256，不重複；含輪替證明裡以前的），現在的在最前面；沒有簽章是空的。"""
    return list(dict.fromkeys(hashlib.sha256(c).hexdigest() for c in _certificates(raw)))


def _parts(b):
    """一串「長度＋內容」。"""
    o = 0
    while o + 4 <= len(b):
        n = struct.unpack_from("<I", b, o)[0]
        yield b[o + 4 : o + 4 + n]
        o += 4 + n


def _layout(raw):
    """（簽章區塊的位置, 中央目錄的位置, 結尾的位置）；沒有簽章時 None。"""
    end = raw.rfind(b"PK\x05\x06")
    if end < 0:
        return None
    directory = struct.unpack_from("<I", raw, end + 16)[0]
    if directory < 24 or raw[directory - 16 : directory] != b"APK Sig Block 42":
        return None
    # 區塊開頭另有一個長度（8 位元組），不算在它寫的長度裡
    return directory - struct.unpack_from("<Q", raw, directory - 24)[0] - 8, directory, end


def _digests(raw):
    """簽章裡記的內容摘要：{(演算法編號, 摘要)}。"""
    where = _layout(raw)
    if where is None:
        return set()
    at, directory, _end = where
    at, out = at + 8, set()
    while at < directory - 24:
        size, scheme = struct.unpack_from("<QI", raw, at)
        if scheme in (V2, V3, V31):
            for one in _parts(next(_parts(raw[at + 12 : at + 8 + size]))):
                for d in _parts(next(_parts(next(_parts(one))))):
                    out.add((struct.unpack_from("<I", d)[0], next(_parts(d[4:]))))
        at += 8 + size
    return out


def content_digest(raw, block, directory, end, kind):
    """簽章對全部內容算的摘要：簽章區塊以外的三段（各個檔、中央目錄、結尾），1 MiB 一塊。
    結尾裡寫的中央目錄位置要換成簽章區塊的位置（簽之前就是那個值）。"""
    tail = bytearray(raw[end:])
    struct.pack_into("<I", tail, 16, block)
    view, chunks = memoryview(raw), []
    for part in (view[:block], view[directory:end], memoryview(tail)):
        for i in range(0, len(part), CHUNK):
            piece = part[i : i + CHUNK]
            h = hashlib.new(kind, b"\xa5" + struct.pack("<I", len(piece)))
            h.update(piece)
            chunks.append(h.digest())
    return hashlib.new(kind, b"\x5a" + struct.pack("<I", len(chunks)) + b"".join(chunks)).digest()


def unchanged(raw):
    """檔案現在的內容和簽章記的摘要相同嗎（認得的每一種都要對得上，至少要有一種）。"""
    known = [(CHUNKED[a], d) for a, d in _digests(raw) if a in CHUNKED]
    return bool(known) and all(content_digest(raw, *_layout(raw), kind) == d for kind, d in known)


def _certificates(raw):
    """簽章區塊裡全部的憑證：各種簽章的（較新的在前），接著是輪替證明裡的。"""
    where = _layout(raw)
    if where is None:
        return []
    directory = where[1]
    at, found, proof = where[0] + 8, [], []
    while at < directory - 24:
        size, scheme = struct.unpack_from("<QI", raw, at)
        if scheme in (V2, V3, V31):
            for one in _parts(next(_parts(raw[at + 12 : at + 8 + size]))):
                signed = next(_parts(one))
                digests, certs = itertools.islice(_parts(signed), 2)
                found.append((scheme != V2, list(_parts(certs))))
                # v3 起在憑證後面另有適用的版本（兩個數字）
                o = 8 + len(digests) + len(certs) + (0 if scheme == V2 else 8)
                for extra in _parts(next(_parts(signed[o:]), b"")):
                    if len(extra) >= 8 and struct.unpack_from("<I", extra)[0] == ROTATION:
                        # 版本，之後一個一個：（簽過的內容（憑證…）, 旗標…, 前一把的簽章）
                        proof += [next(_parts(next(_parts(node)))) for node in _parts(extra[8:])]
        at += 8 + size
    found.sort(key=lambda x: not x[0])
    return [c for _new, chain in found for c in chain] + proof


def problems(path, version, serial):
    """（不能放上去的原因清單, 憑證的 SHA-256）。`version`＝顯示用的版本，例如 0.1.0-alpha.7；`serial`＝發行序號。
    讀不懂的檔也是原因之一：不管哪一種例外都收下來說明，不讓它中斷收檔。
    憑證用的是不是那一把私鑰，由 Android SDK 的 `apksigner verify` 驗（docs/process/release.md §3）。"""
    try:
        return _problems(path, version, serial)
    except UNREADABLE as e:
        return [f"不是完整的安裝檔（{type(e).__name__}：{e}）"], ""


def _problems(path, version, serial):
    bad = []
    with zipfile.ZipFile(path) as z:
        if broken := z.testzip():
            return [f"{broken} 的內容和檢查碼不符"], ""
        names = z.namelist()
        tags = manifest(z.read("AndroidManifest.xml"))
        top = next((a for t, a in tags if t == "manifest"), {})
        app = next((a for t, a in tags if t == "application"), {})
        if top.get("package") != PACKAGE:
            bad.append(f"套件名稱是 {top.get('package')}，不是 {PACKAGE}")
        if top.get("versionName") != version:
            bad.append(f"版本寫的是 {top.get('versionName')}，不是 {version}")
        if top.get("versionCode") != CODE_BASE + serial:
            bad.append(f"版本代碼是 {top.get('versionCode')}，不是 {CODE_BASE + serial}")
        if app.get("debuggable"):
            bad.append("是可以除錯的版本")
        strings = _strings(z.read("resources.arsc"), 12)[0]
        if "Karastella" not in strings or any(u in s for s in strings for u in UNOFFICIAL):
            bad.append("顯示的不是正式名稱")
        for abi in ABIS:
            if not any(n.startswith(f"lib/{abi}/") for n in names):
                bad.append(f"沒有 {abi} 的程式庫")
        for n in names:
            if n.endswith((".so", ".dex")) and (hit := HOME.search(z.read(n))):
                bad.append(f"{n} 帶著建置機器的路徑：{hit[0].decode('ascii', 'replace')}")
        # 1980 年以外的時間就是建置或改檔的日期
        dated = [i.filename for i in z.infolist() if i.date_time[0] != 1980]
        if dated:
            bad.append(f"有 {len(dated)} 個檔寫著日期（例如 {dated[0]}）")
    raw = path.read_bytes()
    certs = _certificates(raw)
    if not certs:
        return [*bad, "沒有簽章"], ""
    if not unchanged(raw):
        bad.append("內容和簽章記的摘要不同（簽好之後改過，或檔案壞了）")
    if len(set(certs)) != 1:
        bad.append(f"帶著 {len(set(certs))} 張憑證，應該只有正式的那一張（不帶輪替證明）")
    now = hashlib.sha256(certs[0]).hexdigest()
    # 除錯用的金鑰每台電腦各自產生，憑證的名稱固定是這個
    if any(b"Android Debug" in c for c in certs):
        bad.append("帶著除錯金鑰的憑證")
    elif now != RELEASE_CERT:
        bad.append(f"不是用正式的金鑰簽的（憑證的 SHA-256 是 {now}）")
    return bad, now
