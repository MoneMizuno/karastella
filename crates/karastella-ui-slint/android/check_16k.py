"""檢查 APK 裡的原生函式庫能不能在 16 KB 記憶體頁的 Android 裝置載入。

Android 15 起有 16 KB 頁的裝置；Google Play 要求新 App 與更新支援。64 位元（arm64-v8a、x86_64）的 .so 要：
- 每個 PT_LOAD 區段的 p_align ≥ 16384（NDK r28 起預設如此；換 NDK 或加別的 .so 時可能退回 4 KB）；
- 沒壓縮（STORED）放進 APK 時，資料在 APK 裡的位移是 16384 的倍數（zipalign -P 16）。
32 位元（armeabi-v7a）不受這條規定影響，只列出來。

用法：python3 check_16k.py <apk>   不合格時結束碼 1（android/build.sh 會因此停止）。
"""

import struct
import sys
import zipfile

PAGE = 16384
NEED = ("arm64-v8a", "x86_64")


def load_aligns(data):
    """回傳 ELF 每個 PT_LOAD 的 p_align；不是 ELF 時回傳 None。"""
    if data[:4] != b"\x7fELF":
        return None
    is64 = data[4] == 2
    le = "<" if data[5] == 1 else ">"
    if is64:
        (phoff,) = struct.unpack_from(le + "Q", data, 0x20)
        phentsize, phnum = struct.unpack_from(le + "HH", data, 0x36)
    else:
        (phoff,) = struct.unpack_from(le + "I", data, 0x1C)
        phentsize, phnum = struct.unpack_from(le + "HH", data, 0x2A)
    aligns = []
    for k in range(phnum):
        off = phoff + k * phentsize
        (p_type,) = struct.unpack_from(le + "I", data, off)
        if p_type != 1:  # PT_LOAD
            continue
        if is64:
            (a,) = struct.unpack_from(le + "Q", data, off + 0x30)
        else:
            (a,) = struct.unpack_from(le + "I", data, off + 0x1C)
        aligns.append(a)
    return aligns


def main(path):
    bad = 0
    seen = 0
    with zipfile.ZipFile(path) as apk, open(path, "rb") as raw:
        for info in apk.infolist():
            if not (info.filename.startswith("lib/") and info.filename.endswith(".so")):
                continue
            seen += 1
            parts = info.filename.split("/")
            abi = parts[1] if len(parts) >= 3 else "?"
            need = abi in NEED
            aligns = load_aligns(apk.read(info))
            # 資料在 APK 裡的位移：本地檔頭 30 位元組＋檔名＋額外欄位
            raw.seek(info.header_offset)
            hdr = raw.read(30)
            n, m = struct.unpack_from("<HH", hdr, 26)
            data_off = info.header_offset + 30 + n + m
            stored = info.compress_type == zipfile.ZIP_STORED
            if aligns is None:
                ok = False
                what = "不是 ELF"
            else:
                ok = bool(aligns) and all(a >= PAGE for a in aligns) and (not stored or data_off % PAGE == 0)
                shown = ", ".join(sorted({hex(a) for a in aligns})) or "沒有 PT_LOAD"
                place = f"未壓縮，位移 {data_off}" if stored else "壓縮（安裝時解出）"
                what = f"PT_LOAD 對齊 {shown}；{place}"
            if need:
                mark = "✓" if ok else "✗"
                bad += 0 if ok else 1
            else:
                mark = "·"
                what += "（32 位元，不受 16 KB 規定影響）"
            print(f"{mark} {info.filename}：{what}")
    if seen == 0:
        print("APK 裡沒有原生函式庫", file=sys.stderr)
        return 1
    if bad:
        print(f"16 KB 頁：{bad} 個 64 位元函式庫不符", file=sys.stderr)
        return 1
    print("16 KB 頁：64 位元函式庫全部符合")
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("用法：check_16k.py <apk>")
    sys.exit(main(sys.argv[1]))
