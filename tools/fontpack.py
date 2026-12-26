"""明體包、黑體包的產生腳本（docs/design/font-library.md）。PC 的安裝目錄 fonts/ 與
Android 新版的安裝檔都從這裡拿。

- 來源：官方檔（.toolchain/downloads/；網址與雜湊在 tools/sources.json，由 tools/fetch_sources.py 下載），**不改任何字型檔的內容**——原樣取出（TTC、OTF、可變字型都照原檔），
  所以不涉及 SIL OFL 的「修改」與保留字型名稱。思源的韓文用 Adobe 官方的韓文子集（SubsetOTF/KR），不自己切。
- 字重：固定字重的字型附 R400、M500、H900；尙古是可變字型，本身含全部字重。
- 輸出：target/fontpack/<mincho|gothic>/：字型檔、授權檔（licenses/）、manifest.json（檔名、大小、SHA-256、來源）。
- 僅讀取下載資料夾、只寫 target/fontpack/；解 7z 用系統已裝的 7-Zip（PATH 上的 7z 或 KARASTELLA_7Z），沒有時用 Windows 內建的 tar。

用法：.toolchain/python/python.exe -I -B -X utf8 tools/fontpack.py [mincho|gothic|all]
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DL = ROOT / ".toolchain" / "downloads"
OUT = ROOT / "target" / "fontpack"
TABLE = ROOT / "tools" / "sources.json"
# 7-Zip 預設的安裝位置（環境變數 KARASTELLA_7Z 指定的、PATH 上的優先）
SEVENZIP = Path("C:/Program Files/7-Zip/7z.exe")

PACKS = {
    "mincho": {
        "7z": [("fonts/shanggu-1.028/ShangguSerifVF_OTFs.7z", ["ShangguSerifTC-VF.otf", "ShangguSerifSC-VF.otf"], "LICENSE.txt", "Shanggu-OFL.txt")],
        "zip": [
            ("genyo-2.100/GenYoMin2-ttc.zip", ["GenYoMin2-R.ttc", "GenYoMin2-M.ttc", "GenYoMin2-H.ttc"], "SIL_Open_Font_License_1.1.txt", "GenYo-OFL.txt"),
            ("fonts/source-han-serif-2.003R/13_SourceHanSerifKR.zip",
             ["SubsetOTF/KR/SourceHanSerifKR-Regular.otf", "SubsetOTF/KR/SourceHanSerifKR-Medium.otf", "SubsetOTF/KR/SourceHanSerifKR-Heavy.otf"],
             "LICENSE.txt", "SourceHanSerif-OFL.txt"),
        ],
    },
    "gothic": {
        "7z": [("fonts/shanggu-1.028/ShangguSansVF_OTFs.7z", ["ShangguSansTC-VF.otf", "ShangguSansSC-VF.otf"], "LICENSE.txt", "ShangguSans-OFL.txt")],
        "zip": [
            ("genyo-2.100/GenYoGothic2-ttc.zip", ["GenYoGothic2-R.ttc", "GenYoGothic2-M.ttc", "GenYoGothic2-H.ttc"], "SIL_Open_Font_License_1.1.txt", "GenYoGothic-OFL.txt"),
            ("fonts/source-han-sans-2.005R/18_SourceHanSansKR.zip",
             ["SubsetOTF/KR/SourceHanSansKR-Regular.otf", "SubsetOTF/KR/SourceHanSansKR-Medium.otf", "SubsetOTF/KR/SourceHanSansKR-Heavy.otf"],
             "LICENSE.txt", "SourceHanSans-OFL.txt"),
        ],
    },
}


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def source(rel):
    """來源檔（.toolchain/downloads/ 底下的位置）：要在，雜湊要和 tools/sources.json 相同。"""
    path = f".toolchain/downloads/{rel}"
    want = next((i["sha256"] for i in json.loads(TABLE.read_text(encoding="utf-8"))["sources"] if i.get("path") == path), None)
    if want is None:
        raise SystemExit(f"tools/sources.json 沒有 {path}")
    arc = DL / rel
    if not arc.is_file():
        raise SystemExit(f"沒有 {path}：Windows 請執行 tools\\bootstrap.ps1；其他平台請執行 python3 tools/fetch_sources.py --for data")
    if sha256(arc) != want:
        raise SystemExit(f"雜湊不符：{path}")
    return arc


def unpack_7z(arc, names, to):
    """解開 .7z 裡的幾個檔（都在最上層）：有 7-Zip 時用它；沒有時用 Windows 內建的 tar（Windows 11 起認得 .7z）。"""
    z = os.environ.get("KARASTELLA_7Z") or shutil.which("7z") or shutil.which("7zz") or (SEVENZIP if SEVENZIP.is_file() else None)
    if z:
        cmd = [str(z), "e", "-y", f"-o{to}", str(arc), *names]
    else:
        tar = Path(os.environ.get("SystemRoot", "C:/Windows")) / "System32" / "tar.exe" if os.name == "nt" else "bsdtar"
        cmd = [str(tar), "-xf", str(arc), "-C", str(to), *names]
    try:
        ok = subprocess.run(cmd, stdout=subprocess.DEVNULL, check=False).returncode == 0
    except OSError:
        ok = False
    if not ok or not all((to / n).is_file() for n in names):
        other = "" if os.name == "nt" else "或 bsdtar（Ubuntu 的套件是 libarchive-tools）"
        raise SystemExit(f"解不開 {arc.name}：請安裝 7-Zip{other}，也可以用環境變數 KARASTELLA_7Z 指定 7-Zip 的位置")


def build(name):
    spec = PACKS[name]
    dest = OUT / name
    if dest.exists():
        shutil.rmtree(dest)
    (dest / "licenses").mkdir(parents=True)
    files = []
    for kind in ("7z", "zip"):
        for rel, members, lic, lic_as in spec[kind]:
            arc = source(rel)
            if kind == "7z":
                tmp = OUT / "_7z" / arc.stem
                if tmp.exists():
                    shutil.rmtree(tmp)
                tmp.mkdir(parents=True)
                unpack_7z(arc, [*members, lic], tmp)
                for m in members:
                    shutil.copyfile(tmp / m, dest / m)
                    files.append((m, rel))
                shutil.copyfile(tmp / lic, dest / "licenses" / lic_as)
                shutil.rmtree(tmp)
            else:
                with zipfile.ZipFile(arc) as z:
                    for m in members:
                        out = dest / Path(m).name
                        out.write_bytes(z.read(m))
                        files.append((Path(m).name, rel))
                    (dest / "licenses" / lic_as).write_bytes(z.read(lic))
    manifest = {
        "pack": name,
        "note": "字型檔原樣取出，未修改；授權見 licenses/",
        "files": [{"name": n, "bytes": (dest / n).stat().st_size, "sha256": sha256(dest / n), "from": src} for n, src in files],
    }
    total = sum(f["bytes"] for f in manifest["files"])
    manifest["total_bytes"] = total
    (dest / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"{name}：{len(files)} 個字型檔，共 {total / 1048576:.1f} MiB → {dest}")
    for f in manifest["files"]:
        print(f"  {f['name']:40s} {f['bytes'] / 1048576:7.1f} MiB")
    return total


def main():
    which = sys.argv[1] if len(sys.argv) > 1 else "all"
    for n in (["mincho", "gothic"] if which == "all" else [which]):
        build(n)
    tmp = OUT / "_7z"
    if tmp.exists():
        shutil.rmtree(tmp)


if __name__ == "__main__":
    main()
