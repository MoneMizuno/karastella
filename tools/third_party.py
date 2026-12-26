"""產生「授權與第三方聲明」的資料（design/dialogs §10「授權與第三方聲明」；tech-stack §5）。

`python -I -B tools/third_party.py <輸出資料夾>`：寫 `licenses.json`（Studio 的對話框讀它）。
Android 的安裝檔用同一支（`android/build.sh` 呼叫）：加 `--android <cargo 功能>`，另可給 `--fontpack <明體包資料夾>`、
`--dictionary <辭典資料夾>`（安裝檔真的有附才給）。這時只列安裝檔裡有的：Android 的 Rust 相依、內嵌的第三方內容、
Skia 與它帶的元件（`tools/licenses/skia-components.json`），不列 Python、Qt 與播放器外掛。
`--cargo-config`：建置時給 cargo 的 `--config`，照樣給一份。`--strict`：有哪一項沒有授權全文就以結束碼 1 結束（正式的安裝檔用）。

- Rust：`cargo metadata` 的相依圖（只留建置目標實際編進去的：`--filter-platform`，目標照 rustc 的主機或環境變數
  `KARASTELLA_LICENSE_TARGET`），從 `karastella-py`（Studio 載入的核心模組）出發的一般相依（不含只在建置、測試用的），
  各套件原始碼裡的授權檔（LICENSE*、LICENCE*、COPYING*、NOTICE*）照原文收錄；同一份文字只存一次。套件本身沒附授權檔時，
  依序用同一個原始碼倉庫裡其他套件的授權檔、`tools/licenses/` 的上游原文、Apache-2.0 的標準全文（發行閘門擋下仍沒有全文的）。
- 工作區裡內嵌的第三方內容（vendor 的 Signalsmith、由 Unicode 資料產生的表格）：附各自的授權檔。
- 字型包隨附的字型（尙古、源樣、思源；SIL OFL 1.1）：授權檔取自 `tools/fontpack.py` 的產出 `target/fontpack/`。
- Python 執行環境：可攜 Python 的 LICENSE.txt。
- CPython 獨立版內含的元件（bzip2、Expat、libffi、liblzma、libuuid、mpdecimal、OpenSSL、SQLite、zlib）：授權檔取自同一版
  完整發行檔的 `python/licenses/`，收在 `tools/licenses/cpython/`（換 CPython 的版本時重新取出）。
- 讀音自動推測的辭典資料（design/auto-reading §2.6、§2.7）：IPADIC（NAIST-2003，COPYING 原文）與 JmdictFurigana
  （CC BY-SA 4.0；以 JMdict／EDRDG 為底）。授權文字取自 `cargo xtask dict` 的產出 `target/dictionary/`（發行時先建）；
  還沒建時照樣列出、不附全文。
- Qt for Python（PySide6-Essentials、shiboken6）：wheel 的授權欄位與原始碼取得方式；LGPLv3 與 GPLv3 的全文在
  `tools/licenses/gnu/`（自由軟體基金會的原文，一字不改）。
- Qt 內含的第三方元件（zlib、FreeType、HarfBuzz、libpng、PCRE2 等；清單 `tools/licenses/qt-components.json`）：授權檔與
  著作權取自 qtbase、qtdeclarative 原始碼包的 `qt_attribution.json`，由 `tools/qt_licenses.py` 解在
  `tools/licenses/qt/`（換 Qt 的版本時重新執行）。
- 僅讀取工作區裡的檔（cargo 的快取在 `.toolchain/cargo/`）；只寫指定的輸出資料夾。
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LICENSE_PREFIXES = ("license", "licence", "copying", "notice", "unlicense")
MAX_TEXT = 256 * 1024
QT_SOURCE = "https://download.qt.io/official_releases/QtForPython/"


def read_text(p):
    try:
        data = p.read_bytes()[:MAX_TEXT]
    except OSError:
        return None
    return data.decode("utf-8", "replace")


def build_target():
    """要列的建置目標：環境變數 KARASTELLA_LICENSE_TARGET，沒有時用 rustc 的主機（發行是原生建置）。"""
    import os

    if os.environ.get("KARASTELLA_LICENSE_TARGET"):
        return os.environ["KARASTELLA_LICENSE_TARGET"]
    out = subprocess.run(["rustc", "-vV"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return next(line.split(":", 1)[1].strip() for line in out.splitlines() if line.startswith("host:"))


# 建置時另外給 cargo 的 --config（main 照參數設）：清單要和建置用同一組，換過來源的套件才對得上 Cargo.lock
CARGO_CONFIG = []


def cargo(*args):
    """跑 cargo，回標準輸出；失敗時把 cargo 說的原因印出來。"""
    extra = [x for c in CARGO_CONFIG for x in ("--config", c)]
    r = subprocess.run(["cargo", *extra, *args], check=False, cwd=ROOT, capture_output=True)
    if r.returncode:
        raise SystemExit(f"third_party：cargo {args[0]} 失敗\n{r.stderr.decode('utf-8', 'replace').strip()}")
    return r.stdout.decode("utf-8")


def cargo_metadata(target=None):
    args = ["metadata", "--format-version", "1", "--locked"]
    if target:
        # 只留這個建置目標實際會編進去的相依（其他平台專用的套件不列）
        args += ["--filter-platform", target]
    return json.loads(cargo(*args))


# 隨發行出貨的 Rust 成品：Python 模組（karastella-py）、啟動程式、命令列、Rust 版桌面歌詞（發行建置見 xtask/src/release.rs）。
# 只從 karastella-py 走會漏掉只有 Rust 版桌面歌詞用的套件（Slint 等）
SHIPPED = ("karastella-py", "karastella-launcher", "karastella-cli", "karastella-ui-slint")
# Android 的兩種架構（相依差不多，合起來列）
ANDROID_TARGETS = ("aarch64-linux-android", "armv7-linux-androideabi")


def android_packages(meta, target, features):
    """Android 的安裝檔實際編進去的套件。`cargo metadata` 會把整個工作區的功能合起來算（連只有電腦版用的 winit、wgpu 都算進來），
    所以用 `cargo tree` 照安裝檔的功能挑。"""
    out = cargo("tree", "--locked", "-p", "karastella-ui-slint", "--no-default-features", "--features", features,
                "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}")
    used = {tuple(line.split(" ")[:2]) for line in out.splitlines() if line.strip()}
    members = set(meta["workspace_members"])
    return [p for p in meta["packages"] if p["id"] not in members and (p["name"], "v" + p["version"]) in used]


def rust_packages(meta):
    pkgs = {p["id"]: p for p in meta["packages"]}
    members = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # 從每一個隨發行出貨的 Rust 成品開始走
    starts = [pid for pid, p in pkgs.items() if p["name"] in SHIPPED and pid in members]
    missing = set(SHIPPED) - {pkgs[pid]["name"] for pid in starts}
    if missing:
        raise SystemExit(f"third_party：找不到出貨的套件 {sorted(missing)}")
    seen, stack = set(), list(starts)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            # 一般相依（kind 是 null）；只在建置（build）、測試（dev）用的不隨程式發佈
            if any(k.get("kind") is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    return [pkgs[pid] for pid in sorted(seen, key=lambda x: (pkgs[x]["name"], pkgs[x]["version"])) if pid not in members]


# 套件本身沒有附授權檔時的備用原文（取自上游倉庫，逐字收錄）
FALLBACK_FILES = {
    "lindera": "tools/licenses/lindera-LICENSE.txt",
    "lindera-dictionary": "tools/licenses/lindera-LICENSE.txt",
    # Rust 版桌面歌詞（Slint 的繪製與排版）帶進來的；套件本身沒附授權檔（原文取自各自上游倉庫的 LICENSE）
    "skia-safe": "tools/licenses/rust-skia-LICENSE.txt",
    "skia-bindings": "tools/licenses/rust-skia-LICENSE.txt",
    "taffy": "tools/licenses/taffy-LICENSE.txt",
    "rspolib": "tools/licenses/rspolib-LICENSE.txt",
    "clipboard-win": "tools/licenses/clipboard-win-LICENSE.txt",
}

# 和左邊同一個原始碼倉庫、同一次發佈，但套件的 repository 欄位沒寫或寫成子資料夾，對不上（核對過各套件 .cargo_vcs_info.json
# 的提交編號相同）：授權檔取自右邊那個套件（授權寫法要相同）
SAME_REPOSITORY = {
    "cranelift-assembler-x64": "wasmtime",
    "pulley-interpreter": "wasmtime",
    "pulley-macros": "wasmtime",
    "wasmtime-internal-core": "wasmtime",
}

# 多重授權裡本專案選用的那一個（套件把各授權全文放在 LICENSES/ 資料夾時，只附選用的那份）：
# Slint 是 GPL-3.0／免版稅 2.0／商用 3.0 三選一，本專案用免版稅 2.0（deny.toml 同）
ELECTED = ("LicenseRef-Slint-Royalty-free-2.0",)


def apache_alone(expr):
    """只選 Apache-2.0 就能用嗎（SPDX 寫法；舊的 `/` 當 OR）：`MIT OR Apache-2.0` 可以，
    `Apache-2.0 AND MIT`、`Apache-2.0 WITH LLVM-exception` 不行——還要另一份授權或例外的全文。"""
    tokens = re.findall(r"[()]|[^\s()]+", (expr or "").replace("/", " OR "))

    def any_of(i):
        ok, i = all_of(i)
        while i < len(tokens) and tokens[i].upper() == "OR":
            more, i = all_of(i + 1)
            ok = ok or more
        return ok, i

    def all_of(i):
        ok, i = one(i)
        while i < len(tokens) and tokens[i].upper() == "AND":
            more, i = one(i + 1)
            ok = ok and more
        return ok, i

    def one(i):
        if i >= len(tokens):
            return False, i
        if tokens[i] == "(":
            ok, i = any_of(i + 1)
            return ok, i + 1
        ok = tokens[i] == "Apache-2.0"
        if i + 1 < len(tokens) and tokens[i + 1].upper() == "WITH":
            return False, i + 3
        return ok, i + 1

    return any_of(0)[0]


def fallback_texts(p, meta, add_text):
    """套件本身沒有附授權檔時：①同一個原始碼倉庫裡其他套件附的授權檔（含 SAME_REPOSITORY）；②FALLBACK_FILES 的上游原文；
    ③只選 Apache-2.0 就能用時（`apache_alone`）用它的標準全文（本專案的 LICENSE-APACHE 就是標準全文）。回傳 (texts, note)。"""
    repo = (p.get("repository") or "").rstrip("/")
    same = SAME_REPOSITORY.get(p["name"])
    if repo or same:
        for q in sorted(meta["packages"], key=lambda x: (x["name"], x["version"])):
            of_repo = repo and (q.get("repository") or "").rstrip("/") == repo
            if q["id"] != p["id"] and (of_repo or q["name"] == same) and q.get("license") == p.get("license"):
                ids = []
                for f in license_files(q["manifest_path"]):
                    t = read_text(f)
                    if t:
                        ids.append({"file": f.name, "text": add_text(t)})
                if ids:
                    return ids, f"授權檔取自同一個原始碼倉庫的 {q['name']} {q['version']}"
    if p["name"] in FALLBACK_FILES:
        f = ROOT / FALLBACK_FILES[p["name"]]
        t = read_text(f)
        if t:
            return [{"file": f.name, "text": add_text(t)}], "授權原文取自上游的原始碼倉庫"
    if apache_alone(p.get("license")):
        t = read_text(ROOT / "LICENSE-APACHE")
        if t:
            return [{"file": "LICENSE-APACHE", "text": add_text(t)}], "依 Apache-2.0 授權；附標準全文"
    return [], ""


def license_files(manifest_path):
    folder = Path(manifest_path).parent
    files = []
    for p in sorted(folder.iterdir()):
        if p.is_file() and p.name.lower().startswith(LICENSE_PREFIXES):
            files.append(p)
    # REUSE 的寫法：各授權全文放在 LICENSES/<授權代號>.*；多重授權時只取本專案選用的那份
    lic_dir = folder / "LICENSES"
    # NOTICE 是聲明，不是授權全文：只有它的話還是要看 LICENSES/
    if lic_dir.is_dir() and all(p.name.lower().startswith("notice") for p in files):
        all_ = sorted(p for p in lic_dir.iterdir() if p.is_file())
        chosen = [p for p in all_ if p.stem in ELECTED]
        files.extend(chosen or all_)
    return files


def skia_entries(packages, add_text):
    """Android 的繪圖庫 Skia 與編進去的第三方元件：skia-bindings 沒有附它們的授權檔，照 `tools/licenses/skia-components.json`
    列（只在相依裡有 skia-bindings 時；清單是照某一版核對的，版本不同就停下來重新核對）。"""
    got = {p["version"] for p in packages if p["name"] == "skia-bindings"}
    if not got:
        return []
    spec = json.loads((ROOT / "tools" / "licenses" / "skia-components.json").read_text(encoding="utf-8"))
    if got != {spec["skia-bindings"]}:
        raise SystemExit(f"third_party：skia-bindings 是 {sorted(got)}，清單照 {spec['skia-bindings']} 核對的；請重新核對 tools/licenses/skia-components.json")
    out = []
    for c in spec["components"]:
        files = []
        if c.get("credit"):
            files.append({"file": "NOTICE", "text": add_text(c["credit"])})
        for name in c["files"]:
            t = read_text(ROOT / "tools" / "licenses" / "skia" / name)
            if not t:
                raise SystemExit(f"third_party：讀不到 tools/licenses/skia/{name}")
            files.append({"file": name, "text": add_text(t)})
        out.append({"name": c["name"], "version": c["version"], "license": c["license"], "source": c["source"],
                    "kind": "embedded", "texts": files, "note": "" if c["name"] == "Skia" else "編進 Skia"})
    return out


def desktop_runtime(entries, add_text):
    """電腦版的執行環境：可攜 Python、CPython 內含的元件、Qt 內含的第三方元件。"""
    py_license = ROOT / ".toolchain" / "python" / "LICENSE.txt"
    t = read_text(py_license) if py_license.is_file() else None
    entries.append(
        {
            "name": "Python",
            "version": sys.version.split()[0],
            "license": "PSF-2.0",
            "source": "https://www.python.org/",
            "kind": "python",
            "texts": [{"file": "LICENSE.txt", "text": add_text(t)}] if t else [],
            "note": "",
        }
    )
    # 發行用的 CPython 獨立版（python-build-standalone）內含的元件：授權檔取自同一版完整發行檔的 python/licenses/
    # （只有 Windows 版用到的；_tkinter、Tcl／Tk 不隨發行物散佈）
    cpy = ROOT / "tools" / "licenses" / "cpython"
    for name, lic_file, used_by in (
        ("bzip2", "LICENSE.bzip2.txt", "_bz2"),
        ("Expat", "LICENSE.expat.txt", "pyexpat、_elementtree"),
        ("libffi", "LICENSE.libffi.txt", "_ctypes"),
        ("liblzma（XZ Utils）", "LICENSE.liblzma.txt", "_lzma"),
        ("libuuid", "LICENSE.libuuid.txt", "_uuid"),
        ("mpdecimal", "LICENSE.mpdecimal.txt", "_decimal"),
        ("OpenSSL 3", "LICENSE.openssl-3.txt", "_ssl、_hashlib"),
        ("SQLite", "LICENSE.sqlite.txt", "_sqlite3"),
        ("zlib", "LICENSE.zlib.txt", "Python 核心"),
        ("zlib-ng", "LICENSE.zlib-ng.txt", "Python 核心（依建置設定）"),
    ):
        t = read_text(cpy / lic_file)
        if not t:
            raise SystemExit(f"third_party：讀不到 tools/licenses/cpython/{lic_file}")
        entries.append(
            {
                "name": name,
                "version": "",
                "license": "",
                "source": "https://github.com/astral-sh/python-build-standalone",
                "kind": "python-component",
                "texts": [{"file": lic_file, "text": add_text(t)}],
                "note": f"隨 CPython 執行環境散佈（{used_by}）",
            }
        )
    # 編譯器的執行期程式庫：靜態連結進每個 Rust 執行檔與播放器外掛的安裝輔助程式。全文取自同一版工具鏈附的檔
    # （winpthreads、mingw-w64 是標頭檔開頭的聲明）
    tool = ROOT / "tools" / "licenses" / "toolchain"
    gnu = ROOT / "tools" / "licenses" / "gnu"
    for name, license, source, files, note in (
        ("Rust standard library", "MIT OR Apache-2.0", "https://github.com/rust-lang/rust", (tool / "rust-std-MIT.txt",), "Rust 標準程式庫"),
        ("winpthreads", "MIT AND BSD-3-Clause", "https://www.mingw-w64.org/", (tool / "winpthreads.txt",), "MinGW-w64 的執行緒程式庫"),
        ("MinGW-w64 runtime", "Public domain", "https://www.mingw-w64.org/", (tool / "mingw-w64-runtime.txt",), "C 執行期的啟動碼與匯入程式庫"),
        ("GCC runtime libraries (libgcc, libstdc++)", "GPL-3.0-or-later WITH GCC-exception-3.1", "https://gcc.gnu.org/",
         (tool / "GCC-exception-3.1.txt", gnu / "gpl-3.0.txt"), "依 GCC 執行期程式庫例外條款，連結進來的程式可以用自己的授權"),
    ):
        got = [(f.name, read_text(f)) for f in files]
        if not all(t for _, t in got):
            raise SystemExit(f"third_party：讀不到 tools/licenses 裡 {name} 的授權檔")
        entries.append(
            {
                "name": name,
                "version": "",
                "license": license,
                "source": source,
                "kind": "embedded",
                "texts": [{"file": n, "text": add_text(t)} for n, t in got],
                "note": note,
            }
        )
    # Qt 內含的第三方元件（Windows 版實際編進去的；清單 tools/licenses/qt-components.json）：授權檔與著作權由
    # tools/qt_licenses.py 從原始碼包解出
    qt_spec = json.loads((ROOT / "tools" / "licenses" / "qt-components.json").read_text(encoding="utf-8"))
    qt_dir = ROOT / "tools" / "licenses" / "qt"
    qt_all = json.loads((qt_dir / "components.json").read_text(encoding="utf-8"))
    if qt_all["version"] != qt_spec["version"]:
        raise SystemExit(f"third_party：tools/licenses/qt/ 是 Qt {qt_all['version']} 的，清單是 {qt_spec['version']}；請先執行 tools/qt_licenses.py")
    qt_got = {c["id"]: c for c in qt_all["components"]}
    for c in qt_spec["components"]:
        got = qt_got.get(c["id"], {})
        files = [(Path(rel).name, read_text(qt_dir / rel)) for rel in got.get("files", [])]
        if not files or not all(t for _, t in files):
            raise SystemExit(f"third_party：tools/licenses/qt/ 沒有 {c['id']} 的授權檔；請先執行 tools/qt_licenses.py")
        files = [{"file": name, "text": add_text(t)} for name, t in files]
        if got.get("copyright"):
            files.insert(0, {"file": "COPYRIGHT（qt_attribution.json）", "text": add_text(got["copyright"])})
        entries.append(
            {
                "name": got.get("name", c["id"]),
                "version": got.get("version", ""),
                "license": got.get("license", ""),
                "source": got.get("homepage", "") or QT_SOURCE,
                "kind": "qt-component",
                "texts": files,
                "note": f"編進 {c['module']}（Qt {qt_spec['version']}）",
            }
        )


def site_packages():
    """開發用 Python 的 site-packages：Windows 在 `Lib/`，其他平台在 `lib/python3.x/`。"""
    base = ROOT / ".toolchain" / "python"
    return next(base.glob("lib/python3*/site-packages"), base / "Lib" / "site-packages")


def qt_for_python(entries, add_text):
    """Qt for Python（LGPLv3）。"""
    full = ROOT / "tools" / "licenses" / "gnu"
    gnu = []
    for name in ("lgpl-3.0.txt", "gpl-3.0.txt"):
        f = full / name
        t = read_text(f) if f.is_file() else None
        if t:
            gnu.append({"file": name, "text": add_text(t)})
    for dist in ("pyside6_essentials", "shiboken6"):
        info = next(site_packages().glob(f"{dist}-*.dist-info"), None)
        version, lic = "", ""
        if info is not None:
            for line in (info / "METADATA").read_text(encoding="utf-8", errors="replace").splitlines():
                if line.startswith("Version:"):
                    version = line.split(":", 1)[1].strip()
                elif line.startswith("License:"):
                    lic = line.split(":", 1)[1].strip()
        entries.append(
            {
                "name": "PySide6-Essentials" if dist.startswith("pyside") else "shiboken6",
                "version": version,
                "license": lic,
                "source": QT_SOURCE,
                "kind": "qt",
                "texts": gnu,
                # 本程式照 LGPLv3 使用：以資料夾形式發佈，這些程式庫可以替換（tech-stack §5）
                "note": "lgpl" if gnu else "lgpl_missing",
            }
        )


def main(argv):
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--android", metavar="FEATURES")
    ap.add_argument("--fontpack", type=Path)
    ap.add_argument("--dictionary", type=Path)
    ap.add_argument("--strict", action="store_true")
    ap.add_argument("--cargo-config", action="append", default=[])
    a = ap.parse_args(argv)
    CARGO_CONFIG.extend(a.cargo_config)
    android = a.android is not None
    out_dir = Path(a.out)
    texts = {}
    entries = []

    def add_text(t):
        h = hashlib.sha256(t.encode("utf-8")).hexdigest()[:16]
        texts.setdefault(h, t)
        return h

    # 本程式自己的授權檔（工作區最上層的 LICENSE-MIT、LICENSE-APACHE）與 workspace 的版本
    own = [{"file": f.name, "text": add_text(t)} for f in (ROOT / "LICENSE-MIT", ROOT / "LICENSE-APACHE") if f.is_file() and (t := read_text(f))]
    m = re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.MULTILINE | re.DOTALL)
    entries.append(
        {
            "name": "Karastella",
            "version": m.group(1) if m else "",
            "license": "MIT OR Apache-2.0",
            "source": "",
            "kind": "self",
            "texts": own,
            "note": "本程式（核心、Studio、桌面歌詞）",
        }
    )
    if android:
        metas = [(t, cargo_metadata(t)) for t in ANDROID_TARGETS]
        found = {p["id"]: (p, m) for t, m in metas for p in android_packages(m, t, a.android)}
        packages = sorted(found.values(), key=lambda x: (x[0]["name"], x[0]["version"]))
    else:
        meta = cargo_metadata(build_target())
        packages = [(p, meta) for p in rust_packages(meta)]
    for p, meta in packages:
        ids, note = [], ""
        for f in license_files(p["manifest_path"]):
            t = read_text(f)
            if t:
                ids.append({"file": f.name, "text": add_text(t)})
        if not ids:
            ids, note = fallback_texts(p, meta, add_text)
        entries.append(
            {
                "name": p["name"],
                "version": p["version"],
                "license": p.get("license") or p.get("license_file") or "",
                "source": p.get("repository") or "",
                "kind": "rust",
                "texts": ids,
                "note": note,
            }
        )
    # 工作區裡內嵌、編進核心模組的第三方內容（不是 cargo 套件，上面的相依圖列不到）：
    # vendor 的標頭檔（crates/karastella-stretch/vendor/README.md）與由 Unicode 資料產生的表格
    for name, version, lic, source, rel, note in (
        ("Signalsmith Stretch", "1.4.0", "MIT", "https://github.com/Signalsmith-Audio/signalsmith-stretch",
         "crates/karastella-stretch/vendor/signalsmith-stretch/LICENSE.txt", "變速不變調（編進 karastella-stretch）"),
        ("Signalsmith Linear", "0.6.4", "MIT", "https://github.com/Signalsmith-Audio/linear",
         "crates/karastella-stretch/vendor/signalsmith-linear/LICENSE.txt", "Signalsmith Stretch 使用的 FFT 與 STFT（編進 karastella-stretch）"),
        ("Unicode Character Database", "17.0.0", "Unicode-3.0", "https://www.unicode.org/ucd/",
         "crates/karastella-core/UNICODE-LICENSE", "karastella-core 由 UCD 與 Unihan 產生的字元分類與讀音表"),
    ):
        f = ROOT / rel
        t = read_text(f) if f.is_file() else None
        entries.append(
            {
                "name": name,
                "version": version,
                "license": lic,
                "source": source,
                "kind": "embedded",
                "texts": [{"file": f.name, "text": add_text(t)}] if t else [],
                "note": note,
            }
        )
    if android:
        entries += skia_entries([p for p, _ in packages], add_text)
    else:
        desktop_runtime(entries, add_text)
    # 讀音自動推測的辭典資料（照原樣散佈的第三方資料）
    dic = a.dictionary if android else ROOT / "target" / "dictionary"
    for name, version, lic, source, rel in (
        ("IPADIC", "2.7.0", "NAIST-2003", "https://sourceforge.net/projects/mecab/files/mecab-ipadic/", "ipadic/COPYING"),
        ("JmdictFurigana", "2.3.1", "CC-BY-SA-4.0", "https://github.com/Doublevil/JmdictFurigana", "furigana/NOTICE.txt"),
    ) if dic else ():
        f = dic / rel
        t = read_text(f) if f.is_file() else None
        entries.append(
            {
                "name": name,
                "version": version,
                "license": lic,
                "source": source,
                "kind": "data",
                "texts": [{"file": Path(rel).name, "text": add_text(t)}] if t else [],
                "note": "",
            }
        )
    # 字型包隨附的字型（tools/fontpack.py 的產出 target/fontpack/<包>/licenses/；原樣散佈，SIL OFL 1.1）。
    # 字型包還沒建時照樣列出、不附全文（發行閘門要求附全文）
    fonts = ROOT / "target" / "fontpack"
    for pack, lic_file, name, version, source in (
        ("mincho", "Shanggu-OFL.txt", "Shanggu Serif（尙古明體）", "1.028", "https://github.com/GuiWonder/Shanggu"),
        ("mincho", "GenYo-OFL.txt", "GenYoMin 2（源樣明體）", "2.100", "https://github.com/ButTaiwan/genyo-font"),
        ("mincho", "SourceHanSerif-OFL.txt", "Source Han Serif KR（思源宋體）", "2.003R", "https://github.com/adobe-fonts/source-han-serif"),
        ("gothic", "ShangguSans-OFL.txt", "Shanggu Sans（尙古黑體）", "1.028", "https://github.com/GuiWonder/Shanggu"),
        ("gothic", "GenYoGothic-OFL.txt", "GenYoGothic 2（源樣黑體）", "2.100", "https://github.com/ButTaiwan/genyog-font"),
        ("gothic", "SourceHanSans-OFL.txt", "Source Han Sans KR（思源黑體）", "2.005R", "https://github.com/adobe-fonts/source-han-sans"),
    ):
        # Android 的安裝檔只附明體包，而且可以不附
        if android and (pack != "mincho" or a.fontpack is None):
            continue
        f = (a.fontpack if android else fonts / pack) / "licenses" / lic_file
        t = read_text(f) if f.is_file() else None
        entries.append(
            {
                "name": name,
                "version": version,
                "license": "OFL-1.1",
                "source": source,
                "kind": "font",
                "texts": [{"file": lic_file, "text": add_text(t)}] if t else [],
                "note": "明體包" if pack == "mincho" else "黑體包",
            }
        )
    if not android:
        qt_for_python(entries, add_text)
    out_dir.mkdir(parents=True, exist_ok=True)
    data = {"v": 1, "entries": entries, "texts": texts}
    # 建置產物（target/ 底下）：直接寫
    (out_dir / "licenses.json").write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    print(f"licenses: {len(entries)} 項、{len(texts)} 份不同的授權文字 → {out_dir / 'licenses.json'}")
    bare = [f"{e['name']} {e['version']}".strip() for e in entries if not e["texts"]]
    if bare and a.strict:
        print(f"third_party：這些項目沒有授權全文：{'、'.join(bare)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
