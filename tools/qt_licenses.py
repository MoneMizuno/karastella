"""Qt 內含的第三方元件：從 qtbase、qtdeclarative 的原始碼包解出授權檔（docs/process/release.md §0；tools/third_party.py 收錄）。

- 清單在 `tools/licenses/qt-components.json`（Windows 版發行物實際編進去的元件與所屬模組）。
- 每一項照原始碼包裡的 `qt_attribution.json` 取名稱、版本、授權、著作權與授權檔；沒有指定授權檔的，取同一包
  `LICENSES/` 裡的 SPDX 全文（授權式子裡的每一個授權各一份）。
- 原始碼包先照 `tools/sources.json` 核對。只讀原始碼包、只寫 `tools/licenses/qt/`（`<Id>/<授權檔>`、`components.json`）；不刪檔。
- 產出隨倉庫提交，建置時不必執行；換 Qt 的版本時才重新執行一次。

用法：python -I -B -X utf8 tools/qt_licenses.py [根目錄]；清單裡有任何一項找不到或沒有授權全文時結束碼 1。
"""

import hashlib
import json
import posixpath
import re
import sys
import tarfile
from pathlib import Path

OPERATORS = {"AND", "OR", "WITH"}


def verify(path, root):
    """照 `tools/sources.json` 的雜湊核對；清單裡沒有、檔案不在或不符就停。"""
    rel = path.relative_to(root).as_posix()
    want = next((i["sha256"] for i in json.loads((root / "tools" / "sources.json").read_text(encoding="utf-8"))["sources"] if i.get("path") == rel), None)
    if want is None or not path.is_file():
        sys.exit(f"沒有 {rel}：請先執行 tools/fetch_sources.py --for distribute")
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    if h.hexdigest() != want:
        sys.exit(f"{path.name} 的 SHA-256 不符")


def wanted_file(rel):
    """只留得到的小檔：qt_attribution.json、授權檔、LICENSES/ 的 SPDX 全文。"""
    base = rel.rsplit("/", 1)[-1].upper()
    return rel.endswith("qt_attribution.json") or rel.startswith("LICENSES/") or "LICEN" in base or "COPYING" in base


def scan(tar_path):
    """一次讀完原始碼包（tar.xz 只能從頭讀）：{相對路徑: 位元組}，只留 `wanted_file` 的。"""
    files = {}
    with tarfile.open(tar_path, "r:xz") as t:
        for m in t:
            if not m.isfile() or "/" not in m.name:
                continue
            rel = m.name.split("/", 1)[1]
            if wanted_file(rel) and m.size < 1 << 20:
                files[rel] = t.extractfile(m).read()
    return files


def attributions(files):
    """{Id: (qt_attribution.json 所在的資料夾, 條目)}。"""
    out = {}
    for rel, raw in files.items():
        if not rel.endswith("qt_attribution.json"):
            continue
        data = json.loads(raw.decode("utf-8"), strict=False)
        for e in data if isinstance(data, list) else [data]:
            out[e.get("Id", "")] = (posixpath.dirname(rel), e)
    return out


def text_of(value):
    return "\n".join(value) if isinstance(value, list) else (value or "")


def main(root):
    spec = json.loads((root / "tools" / "licenses" / "qt-components.json").read_text(encoding="utf-8"))
    version = spec["version"]
    src_dir, out_dir = root / ".toolchain" / "downloads" / f"qt-src-{version}", root / "tools" / "licenses" / "qt"
    found, problems, count = [], [], 0
    cache = {}
    for c in spec["components"]:
        pkg = c["pkg"]
        if pkg not in cache:
            tar_path = src_dir / f"{pkg}-everywhere-src-{version}.tar.xz"
            verify(tar_path, root)
            files = scan(tar_path)
            cache[pkg] = (files, attributions(files))
        files, attrs = cache[pkg]
        if c["id"] not in attrs:
            problems.append(f"{pkg} 沒有 Id 為 {c['id']} 的 qt_attribution.json 條目")
            continue
        folder, e = attrs[c["id"]]
        lic = e.get("LicenseId", "") or e.get("License", "")
        named = e.get("LicenseFiles") or e.get("LicenseFile") or []
        named = [named] if isinstance(named, str) else list(named)
        paths = [posixpath.normpath(posixpath.join(folder, n)) for n in named if n]
        if not paths:
            paths = [f"LICENSES/{tok}.txt" for tok in re.findall(r"[A-Za-z0-9.+-]+", lic) if tok not in OPERATORS]
        written = []
        for p in paths:
            raw = files.get(p)
            if raw is None:
                problems.append(f"{c['id']}：原始碼包裡沒有 {p}")
                continue
            rel = f"{c['id']}/{p.rsplit('/', 1)[-1]}"
            dst = out_dir / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(raw.replace(b"\r\n", b"\n"))
            count += 1
            written.append(rel)
        if not written:
            problems.append(f"{c['id']}：沒有任何授權全文")
        found.append({
            "id": c["id"],
            "name": e.get("Name", c["id"]),
            "version": e.get("Version", ""),
            "license": lic,
            "module": c["module"],
            "copyright": text_of(e.get("Copyright", "")),
            "homepage": e.get("Homepage", "") or e.get("DownloadLocation", ""),
            "files": written,
        })
    out_dir.mkdir(parents=True, exist_ok=True)
    out = {"version": version, "components": found}
    (out_dir / "components.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"Qt 內含元件：{len(found)} 項、授權檔 {count} 份 → {out_dir}")
    for p in problems:
        print("  ✗", p)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]))
