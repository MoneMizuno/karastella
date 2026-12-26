"""檢查 APK 裡的原生函式庫有沒有留下載入時才會發現的 libc++ 缺口。

我們的 .so 靜態連 NDK 的 libc++（`c++_static`），APK 不附 `libc++_shared.so`，系統的 libc++ 也不開放給 App；
所以只要動態符號表裡有未定義的 `std::__ndk1::…`（mangled 名稱含 `__ndk1`），平板一載入就 `UnsatisfiedLinkError`。
連結器不會擋（Rust 的 cdylib 允許未定義符號），只能在建好之後讀符號表抓。
實際的例子：skia-bindings 0.157.0 的預編檔用 NDK r30 編，要 `std::__ndk1::__hash_memory`，NDK r28c 沒有（換成 r30 解決）。

用法：python3 check_symbols.py <apk>   有缺口時結束碼 1（android/build.sh 會因此停止）。
"""

import struct
import sys
import zipfile

LIBCXX_SHARED = "libc++_shared.so"


def undefined_dynamic(data):
    """回傳 (ELF 的 NEEDED 清單, 未定義的動態符號名稱)；不是 ELF 時回傳 None。"""
    if data[:4] != b"\x7fELF":
        return None
    is64 = data[4] == 2
    le = "<" if data[5] == 1 else ">"
    if is64:
        (shoff,) = struct.unpack_from(le + "Q", data, 0x28)
        shentsize, shnum, shstrndx = struct.unpack_from(le + "HHH", data, 0x3A)
        sh_fmt, sym_fmt, sym_size, dyn_fmt, dyn_size = le + "IIQQQQIIQQ", le + "IBBHQQ", 24, le + "qQ", 16
    else:
        (shoff,) = struct.unpack_from(le + "I", data, 0x20)
        shentsize, shnum, shstrndx = struct.unpack_from(le + "HHH", data, 0x2E)
        sh_fmt, sym_fmt, sym_size, dyn_fmt, dyn_size = le + "IIIIIIIIII", le + "IIIBBH", 16, le + "iI", 8
    secs = [struct.unpack_from(sh_fmt, data, shoff + i * shentsize) for i in range(shnum)]
    # 欄位：name, type, flags, addr, offset, size, link, info, align, entsize
    def cstr(sec, o):
        start = sec[4] + o
        return data[start: data.index(b"\0", start)].decode("utf-8", "replace")

    by_name = {cstr(secs[shstrndx], s[0]): s for s in secs}
    dynsym, dynstr, dynamic = by_name.get(".dynsym"), by_name.get(".dynstr"), by_name.get(".dynamic")
    if dynsym is None or dynstr is None:
        return [], []
    needed = []
    if dynamic is not None:
        for k in range(dynamic[5] // dyn_size):
            tag, val = struct.unpack_from(dyn_fmt, data, dynamic[4] + k * dyn_size)
            if tag == 0:
                break
            if tag == 1:  # DT_NEEDED
                needed.append(cstr(dynstr, val))
    undef = []
    for k in range(dynsym[5] // sym_size):
        fields = struct.unpack_from(sym_fmt, data, dynsym[4] + k * sym_size)
        st_name, st_shndx = fields[0], fields[3] if is64 else fields[5]
        if st_shndx == 0 and st_name:
            undef.append(cstr(dynstr, st_name))
    return needed, undef


def main(path):
    bad = 0
    seen = 0
    with zipfile.ZipFile(path) as apk:
        names = apk.namelist()
        for name in names:
            if not (name.startswith("lib/") and name.endswith(".so")):
                continue
            abi_dir = name.rsplit("/", 1)[0]
            if name.endswith("/" + LIBCXX_SHARED):
                continue
            seen += 1
            got = undefined_dynamic(apk.read(name))
            if got is None:
                print(f"✗ {name}：不是 ELF")
                bad += 1
                continue
            needed, undef = got
            ships_shared = f"{abi_dir}/{LIBCXX_SHARED}" in names and LIBCXX_SHARED in needed
            missing = sorted(s for s in undef if "__ndk1" in s)
            if missing and not ships_shared:
                bad += 1
                print(f"✗ {name}：{len(missing)} 個 libc++ 符號沒有解決（APK 沒附 {LIBCXX_SHARED}）")
                for s in missing[:20]:
                    print(f"    {s}")
            else:
                print(f"✓ {name}：沒有未解決的 libc++ 符號（其他未定義的動態符號 {len(undef)} 個，這裡不檢查）")
    if seen == 0:
        print("APK 裡沒有原生函式庫", file=sys.stderr)
        return 1
    if bad:
        print(f"libc++ 符號：{bad} 個函式庫有缺口，平板上會載入失敗", file=sys.stderr)
        return 1
    print("libc++ 符號：全部解決")
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("用法：check_symbols.py <apk>")
    sys.exit(main(sys.argv[1]))
