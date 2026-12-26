"""`cargo xtask release` 的後半：排出發行資料夾，跑授權閘門與發行內容檢查，寫報告。

    python -I -B tools/release.py --out <發行資料夾> --site <karastella 模組的 site> --bins <cargo 的 release 輸出>
                                  --i18n <.qm 資料夾> --licenses <licenses.json 的資料夾>
                                  --adapters <外掛> --fonts <字型包> --dictionary <辭典> [--portable] [--official]

xtask 先建好 Rust 的部分（兩個啟動程式、CLI、Rust 版桌面歌詞、沒有 testing／spike 功能的 karastella 模組、.qm、授權資料），
這裡只排檔與檢查。

發行資料夾（檔名是官方建置的；自行建置的版本是 Lyric Studio.exe、Desktop Lyrics.exe、Desktop Lyrics (Rust).exe，
內容一樣完整，見 `Names`）：
    Karastella Studio.exe、Karastella Lyrics.exe、Karastella Lyrics (Rust).exe、karastella.exe
    icons\\ Rust 版桌面歌詞的系統匣剪影（它照「執行檔旁的 icons」找；PV-497）
    runtime\\ CPython 3.13 獨立版（雜湊核對；拿掉測試、IDLE、tkinter 等用不到的）＋python313._pth（固定 sys.path）
                 Lib\\site-packages\\ 只放 release/allowlist.txt 列的 PySide6／shiboken6 檔＋karastella 模組
    app\\ karastella_studio、karastella_lyrics、karastella_qt（.py、.qml、內建樣式包）＋release/app/run_*.py
    i18n\\ 本程式的 .qm
    licenses\\ licenses.json（Studio 的「授權與第三方聲明」）
    fonts\\ 明體包、黑體包（tools/fontpack.py 產生；原樣、逐檔核對 SHA-256；授權在 fonts\\licenses\\）。
                 安裝程式照 <發行資料夾>.fonts.iss 分成兩個元件（預設勾、可以不裝）
    dictionary\\ 讀音自動推測的辭典（cargo xtask dict 產生；照 SHA256SUMS 逐檔核對後原樣放進來，清單一起放，
                 程式載入時再核對一次；design/auto-reading §2.6）
    manual\\ 使用手冊（docs/manual；一種語言一個網頁，不需要網路，名稱照這次的建置）
                 sample\\ 手冊第 2 章的示範檔（tools/manual/sample.py 產生的歌詞與旋律，全部自製）
    karastella-portable 只有 --portable（zip 的可攜版）才放

全部 .py 預先編成 .pyc（unchecked-hash：不看修改時間，安裝程式改了時間也照用；執行時 -B 不寫）。
閘門（任一項不過就刪掉產出、結束碼 1）：逐檔核對、GPL／Designer／Virtual Keyboard 拒絕清單、不得出現的東西、
自己的執行檔不得帶建置的時刻與提交編號、
karastella 模組不得有 testing／spike 的名稱、發行內容檢查（含二進位；本機絕對路徑、登入名稱，
以及環境變數 KARASTELLA_SCAN_PATTERNS 指的規則檔）。
報告寫在 <發行資料夾>.report.json（不放進發行資料夾）。
"""

import argparse
import fnmatch
import functools
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# 要下載的來源檔：網址、位置、雜湊（tools/fetch_sources.py 用同一份）
SOURCES = ROOT / "tools" / "sources.json"
DEV_SITE = ROOT / ".toolchain" / "python" / "Lib" / "site-packages"
ALLOWLIST = ROOT / "release" / "allowlist.txt"
APPS = ("karastella_studio", "karastella_lyrics", "karastella_qt")


class Names:
    """官方與非官方建置的名稱（docs/design/branding.md §1、§2；核心 `brand` 的同一張表，`smoke` 用發行物的核心模組核對）。"""

    def __init__(self, official):
        self.official = official
        self.icons = "" if official else os.environ.get("KARASTELLA_ICONS") or ICON_SETS[0]
        if self.icons and self.icons not in ICON_SETS:
            raise Fail(f"KARASTELLA_ICONS 可以是 {'、'.join(ICON_SETS)}，不是 {self.icons}")
        product, self.studio, self.lyrics = ("Karastella", "Karastella Studio", "Karastella Lyrics") if official else ("Lyric Studio", "Lyric Studio", "Desktop Lyrics")
        # 句子裡的佔位：隱私說明放進 licenses\\ 時代入
        self.placeholders = (("{app}", product), ("{studio}", self.studio), ("{lyrics}", self.lyrics))
        self.launchers = {
            "karastella-studio.exe": f"{self.studio}.exe",
            "karastella-lyrics.exe": f"{self.lyrics}.exe",
            # 播放器外掛的安裝輔助程式（安裝程式在需要系統管理員時只提升它）
            "karastella-adapters.exe": "karastella-adapters.exe",
            "karastella.exe": "karastella.exe",
        }
        # Rust 版桌面歌詞（PV-495～497）：不經啟動程式、直接執行；
        # 系統匣剪影照「執行檔旁的 icons\\」找，從 Qt 版的那兩份複製
        self.rust_lyrics = f"{self.lyrics} (Rust).exe"


RUST_LYRICS_BIN = "lyrics-demo.exe"
TRAY_ICONS = ("tray-on-dark.ico", "tray-on-light.ico")
# 圖示：官方建置用正式的（放在 icons\\ 最上層），其他建置用 KARASTELLA_ICONS 指定的一套、沒寫時第一套
# （核心 `brand::ICON_SETS` 同一份名單；試跑時核對執行檔用的是同一套）
ICON_SETS = ("ripple", "bird", "shell", "rings")

# 執行環境裡用不到的（標準函式庫的資料夾、DLLs 的檔名樣式、最上層）
LIB_DROP = {"idlelib", "tkinter", "turtledemo", "ensurepip", "venv", "pydoc_data", "site-packages", "__pycache__", "__phello__"}
LIB_DROP_FILES = {"turtle.py", "__hello__.py"}
DLL_DROP = ("_test*", "_ctypes_test.pyd", "_tkinter.pyd", "tcl*.dll", "tk*.dll", "xxlimited*")
TOP_KEEP = {"python.exe", "python3.dll", "python313.dll", "vcruntime140.dll", "vcruntime140_1.dll", "LICENSE.txt", "DLLs", "Lib"}

# python313._pth：有它時 Python 只用這幾個路徑、不載入 site；相對於 runtime\\
PTH = "Lib\nDLLs\nLib\\site-packages\n..\\app\n"

# 拒絕清單複核（tech-stack §5）：GPL-only 的 Qt 模組、Designer、Virtual Keyboard
GPL_QT = (
    "Charts", "DataVisualization", "Graphs", "GraphsWidgets", "NetworkAuth", "Quick3DPhysics", "Quick3DPhysicsHelpers",
    "QuickTimeline", "QuickTimelineBlendTrees", "VirtualKeyboard", "VirtualKeyboardQml", "VirtualKeyboardSettings",
    "Lottie", "LottieVectorImageGenerator", "Designer", "DesignerComponents", "Quick3DXr", "CanvasPainter",
    "Quick3D", "Quick3DRuntimeRender", "Quick3DUtils", "Quick3DAssetImport", "Quick3DParticles", "WaylandCompositor",
    "HttpServer", "QmlCompiler", "ShaderTools", "QuickEffectMaker",
)
DENY_NAME = [re.compile(p, re.IGNORECASE) for p in (
    r"Qt6(" + "|".join(GPL_QT) + r")\.dll$",
    r"Qt(" + "|".join(GPL_QT) + r")\.pyd$",
    r"designer", r"virtualkeyboard", r"qtvirtualkeyboard",
)]
# 不得出現
FORBIDDEN_PARTS = {"private", "tests", "spikes", "fakeplayer", "歌詞"}
FORBIDDEN_SUFFIX = {".lrc", ".kstproj", ".ktnproj", ".flac", ".m4a", ".mp3", ".wav", ".ogg", ".pdb"}
# karastella 模組不得有 testing／spike 功能匯出的名稱（xtask studio 的冒煙用同樣的名字）
FORBIDDEN_EXPORTS = ("SpikeDoc", "KeyInjector", "DialogDismisser", "KeyPoster")


# 字型包（tools/fontpack.py 的輸出；安裝程式的元件名稱）
FONT_PACKS = {"mincho": "fontmincho", "gothic": "fontgothic"}


class Fail(Exception):
    pass


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def read_allowlist():
    out = []
    for raw in ALLOWLIST.read_text(encoding="utf-8").splitlines():
        line = raw.split("#", 1)[0].strip()
        if line:
            out.append(line)
    return out


def copy(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)


def downloaded(source_id):
    """`tools/sources.json` 的那一項：檔案要在、雜湊要相同，不然就停下來。"""
    item = next(i for i in json.loads(SOURCES.read_text(encoding="utf-8"))["sources"] if i["id"] == source_id)
    p = ROOT / item["path"]
    if not p.is_file():
        raise Fail(f"沒有 {item['path']}：請先執行 tools\\bootstrap.ps1 -For {item['for'][-1]}")
    if (got := sha256(p)) != item["sha256"]:
        raise Fail(f"{item['path']} 的雜湊不符：{got} ≠ {item['sha256']}")
    return p


def place_runtime(out, made):
    """CPython 獨立版：核對雜湊、解開、只留用得到的。"""
    cpython = downloaded("cpython")
    runtime = out / "runtime"
    with tarfile.open(cpython, "r:gz") as tar:
        for m in tar.getmembers():
            parts = Path(m.name).parts
            if len(parts) < 2 or parts[0] != "python" or not (m.isfile() or m.isdir()):
                continue
            rel = Path(*parts[1:])
            top = rel.parts[0]
            if top not in TOP_KEEP:
                continue
            if top == "Lib" and len(rel.parts) > 1 and (rel.parts[1] in LIB_DROP or (len(rel.parts) == 2 and rel.parts[1] in LIB_DROP_FILES)):
                continue
            if "__pycache__" in rel.parts:
                continue
            if top == "DLLs" and len(rel.parts) == 2 and any(fnmatch.fnmatch(rel.parts[1], pat) for pat in DLL_DROP):
                continue
            if m.isdir():
                continue
            dst = runtime / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            with tar.extractfile(m) as src, open(dst, "wb") as f:
                shutil.copyfileobj(src, f)
            made.add(dst)
    pth = runtime / "python313._pth"
    pth.write_text(PTH, encoding="utf-8", newline="\r\n")
    made.add(pth)
    return runtime


def place_qt(runtime, made):
    """只複製允許清單裡的 PySide6／shiboken6 檔；清單裡找不到的檔＝失敗（清單過時）。"""
    site = runtime / "Lib" / "site-packages"
    missing = []
    for pattern in read_allowlist():
        hits = sorted(DEV_SITE.glob(pattern))
        hits = [h for h in hits if h.is_file()]
        if not hits:
            missing.append(pattern)
        for h in hits:
            dst = site / h.relative_to(DEV_SITE)
            copy(h, dst)
            made.add(dst)
    if missing:
        raise Fail("允許清單裡找不到：" + "、".join(missing))
    return site


def place_karastella(site_src, site, made):
    """karastella 模組（xtask 用沒有 testing／spike 的設定建的）；dist-info 不放。"""
    src = Path(site_src) / "karastella"
    if not src.is_dir():
        raise Fail(f"找不到 karastella 模組：{src}")
    for p in src.rglob("*"):
        if p.is_file() and "__pycache__" not in p.parts:
            dst = site / "karastella" / p.relative_to(src)
            copy(p, dst)
            made.add(dst)


# 開發用的使用計數器：只在 alpha 的發行物裡放、而且放 channel.txt 讓它作用；beta 以後不放
USAGE_MODULE = Path("karastella_qt") / "usage_dev.py"
CHANNEL_FILE = Path("karastella_qt") / "channel.txt"


def place_apps(out, made, channel="alpha", icons=""):
    """`icons`＝用哪一套圖示（`Names.icons`）；其他套不放進發行物。"""
    app = out / "app"
    for name in APPS:
        src = ROOT / "apps" / name
        for p in src.rglob("*"):
            if p.is_file() and "__pycache__" not in p.parts:
                rel = Path(name) / p.relative_to(src)
                if rel.parts[1] == "icons" and rel.parts[2:-1] != ((icons,) if icons else ()):
                    continue
                if rel in (USAGE_MODULE, CHANNEL_FILE) and (channel != "alpha" or rel == CHANNEL_FILE):
                    continue
                dst = app / rel
                copy(p, dst)
                made.add(dst)
    if channel == "alpha":
        dst = app / CHANNEL_FILE
        dst.write_text("alpha\n", encoding="utf-8")
        made.add(dst)
    for p in sorted((ROOT / "release" / "app").glob("run_*.py")):
        copy(p, app / p.name)
        made.add(app / p.name)
    return app


def place_files(out, bins, i18n, licenses, portable, made, names):
    for src_name, dst_name in names.launchers.items():
        src = Path(bins) / src_name
        if not src.is_file():
            raise Fail(f"找不到 {src}")
        copy(src, out / dst_name)
        made.add(out / dst_name)
    src = Path(bins) / RUST_LYRICS_BIN
    if not src.is_file():
        raise Fail(f"找不到 {src}")
    copy(src, out / names.rust_lyrics)
    made.add(out / names.rust_lyrics)
    for name in TRAY_ICONS:
        icon = ROOT / "apps" / "karastella_qt" / "icons" / names.icons / name
        if not icon.is_file():
            raise Fail(f"找不到 {icon}")
        copy(icon, out / "icons" / name)
        made.add(out / "icons" / name)
    qms = sorted(Path(i18n).glob("karastella_*.qm"))
    if not qms:
        raise Fail(f"{i18n} 裡沒有 .qm")
    for q in qms:
        copy(q, out / "i18n" / q.name)
        made.add(out / "i18n" / q.name)
    place_licenses(out, Path(licenses) / "licenses.json", made, names)
    # 變更紀錄：放在最上層，雙擊就能看
    changelog = ROOT / "release" / "CHANGELOG.md"
    if not changelog.is_file():
        raise Fail(f"找不到 {changelog}")
    copy(changelog, out / "CHANGELOG.txt")
    made.add(out / "CHANGELOG.txt")
    if portable:
        marker = out / "karastella-portable"
        marker.write_bytes(b"")
        made.add(marker)


# GNU 授權全文（自由軟體基金會准許原樣散佈；一字不改放在倉庫裡，建置時不必另外下載）
GNU_TEXTS = ROOT / "tools" / "licenses" / "gnu"

REPLACING_QT = """\
Replacing Qt / Qt for Python (LGPL-3.0)
========================================

Karastella uses Qt and Qt for Python (PySide6-Essentials {pyside} and shiboken6) under the GNU Lesser General Public
License version 3. They are shipped as separate, unmodified files so you can replace them:

  runtime\\Lib\\site-packages\\PySide6\\     Qt libraries (Qt6*.dll), Python modules (Qt*.pyd), plugins\\, qml\\, translations\\
  runtime\\Lib\\site-packages\\shiboken6\\   shiboken6 runtime

To use your own build, replace these folders with a build of the same Qt for Python version (or a compatible one built
for CPython 3.13, 64-bit Windows, limited API / abi3). Nothing in Karastella is statically linked to Qt.
The list of files we ship is release/allowlist.txt in the Karastella source.

Source code of the shipped Qt {pyside} libraries and Qt for Python {pyside}:
{sources}
The full license texts are LGPL-3.0.txt and GPL-3.0.txt in this folder.

----

替換 Qt／Qt for Python（LGPL-3.0）

Karastella 依 LGPLv3 使用 Qt 與 Qt for Python（PySide6-Essentials {pyside}、shiboken6）。這些檔以原樣、分開的檔案放在上面兩個
資料夾裡，可以換成您自行建置的同一版本（或給 64 位元 Windows 的 CPython 3.13、abi3 建的相容版本）；Karastella 沒有靜態連結 Qt。
隨附的 Qt {pyside} 程式庫與 Qt for Python {pyside} 的原始碼：見上方英文段列出的網址。授權全文在這個資料夾的
LGPL-3.0.txt、GPL-3.0.txt。
"""

SOURCE_TXT = """\
Source code / 原始碼
====================

Karastella {version} (MIT OR Apache-2.0): the source code of this version is available from the Karastella source
repository. / 本版本的原始碼可由 Karastella 的原始碼倉庫取得。
Qt {pyside} and Qt for Python {pyside} (LGPL-3.0), the modules shipped in this build:
{sources}
CPython {python} (PSF-2.0): https://www.python.org/
Rust crates: the name, version and license of every crate are listed in THIRD-PARTY-NOTICES.txt; their sources are on
https://crates.io/ (MPL-2.0 crates such as Symphonia: see their crates.io pages for the corresponding source).
"""


# 播放器外掛：xtask 先跑 `cargo xtask adapters fb2k winamp vlc aimp`
# （AIMP：官方使用者授權協議允許外掛以自己的授權散佈）
ADAPTERS = {
    "foobar2000/foo_karastella.fb2k-component": "foo_karastella.fb2k-component",
    "winamp/gen_karastella.dll": "winamp/gen_karastella.dll",
    "winamp/NOTICE.txt": "winamp/NOTICE.txt",
    "vlc/libkarastella_plugin.dll": "vlc/libkarastella_plugin.dll",
    "vlc/NOTICE.txt": "vlc/NOTICE.txt",
    "aimp/aimp_karastella/aimp_karastella.dll": "aimp/aimp_karastella.dll",
    "aimp/aimp_karastella/NOTICE.txt": "aimp/NOTICE.txt",
}


def place_fonts(out, fonts, made):
    """`fonts\\`：明體包、黑體包原樣放進來（平放，程式只掃最上層；授權與清單在 fonts\\licenses\\），每個檔照字型包的
    manifest.json 核對大小與 SHA-256。回傳 {字型包: [發行資料夾裡的相對路徑]}（安裝程式分元件用）。"""
    dst = out / "fonts"
    lic = dst / "licenses"
    parts = {}
    for pack in FONT_PACKS:
        src = Path(fonts) / pack
        man_path = src / "manifest.json"
        if not man_path.is_file():
            raise Fail(f"找不到 {man_path}（先跑 tools/fontpack.py all）")
        man = json.loads(man_path.read_text(encoding="utf-8"))
        if not man.get("files"):
            raise Fail(f"字型包的清單是空的：{man_path}")
        mine = []
        for f in man.get("files", []):
            p = src / f["name"]
            if not p.is_file() or p.stat().st_size != f["bytes"] or sha256(p) != f["sha256"]:
                raise Fail(f"字型包的檔和清單不符：{p}")
            if (dst / f["name"]).exists():
                raise Fail(f"兩個字型包有同名的檔：{f['name']}")
            copy(p, dst / f["name"])
            made.add(dst / f["name"])
            mine.append(f"fonts\\{f['name']}")
        for t in sorted((src / "licenses").glob("*")):
            if not t.is_file():
                continue
            q = lic / t.name
            if q.exists() and q.read_bytes() != t.read_bytes():
                raise Fail(f"兩個字型包的授權檔同名但內容不同：{t.name}")
            if not q.exists():
                copy(t, q)
                made.add(q)
            mine.append(f"fonts\\licenses\\{t.name}")
        copy(man_path, lic / f"manifest-{pack}.json")
        made.add(lic / f"manifest-{pack}.json")
        mine.append(f"fonts\\licenses\\manifest-{pack}.json")
        parts[pack] = mine
    return parts


def place_dictionary(out, src, made):
    """`dictionary\\`：讀音自動推測的辭典（design/auto-reading §2.6）。照 `SHA256SUMS` 逐檔核對後原樣放進來，清單也放
    （程式載入時再核對一次）；清單以外的檔不放。回傳放了幾個檔（不含清單）。"""
    src = Path(src)
    sums = src / "SHA256SUMS"
    if not sums.is_file():
        raise Fail(f"找不到 {sums}（先跑 cargo xtask dict）")
    dst = out / "dictionary"
    n = 0
    for line in sums.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        want, _, rel = line.partition("  ")
        rel = rel.strip()
        parts = Path(rel).parts
        if not rel or Path(rel).is_absolute() or ".." in parts:
            raise Fail(f"辭典的 SHA256SUMS 有不該有的路徑：{rel}")
        p = src / rel
        if not p.is_file() or sha256(p) != want.strip().lower():
            raise Fail(f"辭典的檔和 SHA256SUMS 不符：{p}")
        copy(p, dst / rel)
        made.add(dst / rel)
        n += 1
    if n == 0:
        raise Fail(f"辭典的 SHA256SUMS 是空的：{sums}")
    copy(sums, dst / "SHA256SUMS")
    made.add(dst / "SHA256SUMS")
    return n


def fonts_iss(parts):
    """安裝程式的字型檔清單（Inno Setup 的 [Files] 列）：同一個授權檔兩包都用時兩個元件都掛（解除安裝照最後一個元件）。
    另附 [InstallDelete]：覆蓋安裝時只清字型包自己的檔（照清單逐檔），資料夾空了才拿掉——你自己放進 fonts\\ 的字型不動
    。這份清單要放在 .iss 的 [Files] 段最後（後面接著別的段）。"""
    owner = {}
    for pack, files in parts.items():
        for rel in files:
            owner.setdefault(rel, []).append(FONT_PACKS[pack])
    lines = ["; tools/release.py 產生，不要手改（字型包的元件）"]
    for rel, comps in owner.items():
        sub = rel.rsplit("\\", 1)[0]
        lines.append(
            f'Source: "{{#SourceDir}}\\{rel}"; DestDir: "{{app}}\\{sub}"; Components: {" or ".join(comps)}; Flags: ignoreversion'
        )
    lines.append("")
    lines.append("[InstallDelete]")
    for rel in owner:
        lines.append(f'Type: files; Name: "{{app}}\\{rel}"')
    lines.append('Type: dirifempty; Name: "{app}\\fonts\\licenses"')
    lines.append('Type: dirifempty; Name: "{app}\\fonts"')
    return "\n".join(lines) + "\n"


def place_adapters(out, adapters, made):
    for dst_rel, src_rel in ADAPTERS.items():
        src = Path(adapters) / src_rel
        if not src.is_file():
            raise Fail(f"找不到外掛 {src}（先跑 cargo xtask adapters fb2k winamp vlc aimp）")
        dst = out / "adapters" / dst_rel
        copy(src, dst)
        made.add(dst)


def manual_tool(name):
    """tools/manual/ 的一支工具（模組名稱另取，不和別的 build 混在一起）。"""
    spec = importlib.util.spec_from_file_location(f"manual_{name}", ROOT / "tools" / "manual" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def place_manual(out, made, names):
    """`manual\\`：使用手冊，一種語言一個網頁（內容照這次建置的名稱），與第 2 章的示範檔。"""
    build, sample = manual_tool("build"), manual_tool("sample")
    dst = out / "manual"
    dst.mkdir()
    for lang in build.LANGS:
        try:
            page = build.build(lang, unofficial=not names.official)
        except build.Stop as e:
            raise Fail(f"使用手冊（{lang}）：{e}") from e
        (dst / f"{lang}.html").write_bytes(page.encode("utf-8"))
        made.add(dst / f"{lang}.html")
        made.update(sample.make(lang, dst / "sample"))
    return len(build.LANGS)


def is_sample(out, p):
    """手冊的示範檔：發行資料夾裡唯一可以出現的歌詞與音檔（自製；多出來的檔由逐檔核對擋下）。"""
    return p.parent == out / "manual" / "sample" and p.suffix.lower() in {".lrc", ".wav"}


def place_licenses(out, licenses_json, made, names):
    """`licenses\\`：Studio 讀的 licenses.json，加上人看的純文字——
    本程式的授權、第三方聲明（每個套件的名稱、版本、授權與原文）、LGPL／GPL 全文、替換 Qt 的方法、原始碼取得方式。"""
    if not licenses_json.is_file():
        raise Fail(f"找不到 {licenses_json}")
    lic = out / "licenses"
    copy(licenses_json, lic / "licenses.json")
    made.add(lic / "licenses.json")
    for name in ("LICENSE-MIT", "LICENSE-APACHE"):
        src = ROOT / name
        if not src.is_file():
            raise Fail(f"找不到本程式的授權檔 {src}")
        copy(src, lic / name)
        made.add(lic / name)
    # 隱私說明：四種語言，和 Studio「說明 ▸ 隱私說明」同一份；產品名稱的佔位照這次建置代入
    for src in sorted((ROOT / "apps" / "karastella_qt" / "privacy").glob("privacy.*.txt")):
        dst = lic / ("PRIVACY-" + src.name.split(".")[1] + ".txt")
        text = src.read_bytes().decode("utf-8")
        for placeholder, name in names.placeholders:
            text = text.replace(placeholder, name)
        if re.search(r"\{(?:app|studio|lyrics)\}", text):
            raise Fail(f"{src.name} 有沒代入的產品名稱佔位")
        dst.write_bytes(text.encode("utf-8"))
        made.add(dst)
    for src_name, dst_name in (("lgpl-3.0.txt", "LGPL-3.0.txt"), ("gpl-3.0.txt", "GPL-3.0.txt")):
        copy(GNU_TEXTS / src_name, lic / dst_name)
        made.add(lic / dst_name)
    data = json.loads(licenses_json.read_text(encoding="utf-8"))
    entries, texts = data["entries"], data["texts"]
    pyside = next((e["version"] for e in entries if e["kind"] == "qt" and e["name"].startswith("PySide6")), "")
    python = next((e["version"] for e in entries if e["kind"] == "python"), "")
    me = next((e["version"] for e in entries if e["kind"] == "self"), "")
    if not pyside or not python:
        raise Fail("licenses.json 裡沒有 PySide6 或 Python 的項目")
    # 編進核心模組的內嵌第三方內容（tools/third_party.py 的 embedded）：一定要附授權全文
    embedded = {e["name"]: e for e in entries if e["kind"] == "embedded"}
    for name in ("Signalsmith Stretch", "Signalsmith Linear", "Unicode Character Database"):
        if not embedded.get(name, {}).get("texts"):
            raise Fail(f"licenses.json 裡的 {name} 沒有授權全文")
    # 每個 Rust 套件都要附授權全文（套件沒附時 tools/third_party.py 依序找替代的原文）
    bare = [f"{e['name']} {e['version']}" for e in entries if e["kind"] == "rust" and not e["texts"]]
    if bare:
        raise Fail(f"licenses.json 裡有 {len(bare)} 個 Rust 套件沒有授權全文：{'、'.join(bare[:8])}")
    # CPython 執行環境內含的元件（tools/third_party.py 的 python-component）也要附授權全文
    no_cpy = [e["name"] for e in entries if e["kind"] == "python-component" and not e["texts"]]
    if no_cpy or not any(e["kind"] == "python-component" for e in entries):
        raise Fail(f"licenses.json 裡 CPython 內含元件沒有授權全文（見 docs/process/release.md §0）：{'、'.join(no_cpy)}")
    # Qt 內含的第三方元件（tools/third_party.py 的 qt-component；清單 tools/licenses/qt-components.json）也要附授權全文
    no_qt = [e["name"] for e in entries if e["kind"] == "qt-component" and not e["texts"]]
    if no_qt or not any(e["kind"] == "qt-component" for e in entries):
        raise Fail(f"licenses.json 裡 Qt 內含元件沒有授權全文（先跑 tools/qt_licenses.py；見 docs/process/release.md §0）：{'、'.join(no_qt)}")
    # 字型包隨附的字型（tools/third_party.py 的 font）：發行時一定有字型包，授權全文也要在
    no_font = [e["name"] for e in entries if e["kind"] == "font" and not e["texts"]]
    if no_font or not any(e["kind"] == "font" for e in entries):
        raise Fail(f"licenses.json 裡的字型沒有授權全文（先跑 tools/fontpack.py all）：{'、'.join(no_font)}")
    # 讀音自動推測的辭典資料（tools/third_party.py 的 data：IPADIC、JmdictFurigana）：裝進 dictionary\，授權全文一定要在
    no_data = [e["name"] for e in entries if e["kind"] == "data" and not e["texts"]]
    if no_data or {e["name"] for e in entries if e["kind"] == "data"} < {"IPADIC", "JmdictFurigana"}:
        raise Fail(f"licenses.json 裡辭典資料的授權全文不齊（先跑 cargo xtask dict）：{'、'.join(no_data)}")
    # Rust 版桌面歌詞帶的 Slint：選用的免版稅授權全文要在（只從 Python 模組走相依時曾漏掉）
    slint = next((e for e in entries if e["kind"] == "rust" and e["name"] == "slint"), None)
    if not slint or not any("Royalty-free" in x.get("file", "") for x in slint["texts"]):
        raise Fail("licenses.json 裡沒有 Slint 的免版稅授權全文（tools/third_party.py 要從每個出貨的 Rust 成品走相依）")
    # 執行環境隨附的微軟執行元件（vcruntime140*.dll）：CPython 的授權檔要有微軟可轉散發程式碼的說明
    runtime = out / "runtime"
    if any(runtime.glob("vcruntime140*.dll")):
        cpy = runtime / "LICENSE.txt"
        if not cpy.is_file() or "Microsoft Distributable Code" not in cpy.read_text(encoding="utf-8", errors="replace"):
            raise Fail("runtime\\vcruntime140*.dll 隨附，但 runtime\\LICENSE.txt 沒有微軟可轉散發程式碼的說明")
    lines = [
        "Third-party notices / 第三方聲明",
        "================================",
        "",
        "Karastella includes the following software. Each entry lists its name, version, license and where it comes from;",
        "the full license texts follow (each distinct text once).",
        "",
    ]
    used = {}
    for e in entries:
        ids = [t["text"] for t in e["texts"]]
        lines.append(f"- {e['name']} {e['version']} — {e['license']} — {e['source']}" + (f"  [texts: {', '.join(ids)}]" if ids else ""))
        for i in ids:
            used.setdefault(i, []).append(e["name"])
    lines.append("")
    for i, users in used.items():
        lines += ["", "=" * 78, f"[{i}] used by: {', '.join(users[:12])}{' …' if len(users) > 12 else ''}", "=" * 78, "", texts[i].rstrip()]
    notices = lic / "THIRD-PARTY-NOTICES.txt"
    notices.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\r\n")
    made.add(notices)
    qt = lic / "REPLACING-QT.txt"
    sources = qt_sources(pyside)
    qt.write_text(REPLACING_QT.format(pyside=pyside, sources=sources), encoding="utf-8", newline="\r\n")
    made.add(qt)
    src = lic / "SOURCE.txt"
    src.write_text(SOURCE_TXT.format(version=me, pyside=pyside, python=python, sources=sources), encoding="utf-8", newline="\r\n")
    made.add(src)


# 和 tools/third_party.py 同一個出處
QT_SOURCE = "https://download.qt.io/official_releases/QtForPython/"


def qt_sources(version):
    """隨附的 Qt 模組與 Qt for Python 的原始碼（官方下載站；release/allowlist.txt 只放 qtbase、qtdeclarative、
    qttranslations 的檔與 PySide6、shiboken6）。PySide6 與它帶的 Qt 是同一個版本號。"""
    major_minor = ".".join(version.split(".")[:2])
    base = f"https://download.qt.io/official_releases/qt/{major_minor}/{version}/submodules"
    lines = [f"  {base}/{m}-everywhere-src-{version}.tar.xz" for m in ("qtbase", "qtdeclarative", "qttranslations")]
    lines.append(f"  {QT_SOURCE}pyside6/PySide6-{version}-src/pyside-setup-everywhere-src-{version}.tar.xz")
    return "\n".join(lines)


# 散佈時附的原始碼：tools/sources.json 的代號、對應隨附的哪些檔
QT_SOURCE_ARCHIVES = (
    ("qtbase-src", "Qt6Core, Qt6Gui, Qt6Widgets, Qt6Network, Qt6DBus, Qt6OpenGL (Qt6*.dll) and the plug-ins / 這些 DLL 與 plugins 的外掛"),
    ("qtdeclarative-src", "Qt6Qml, Qt6Quick (Qt6Qml*.dll, Qt6Quick*.dll) and the qml folder / 這些 DLL 與 qml 資料夾"),
    ("qttranslations-src", "translations (*.qm) / 翻譯檔"),
    ("pyside-src", "PySide6 and shiboken6 (*.pyd, pyside6*.dll, shiboken6*.dll, *.py) / Qt for Python 的模組"),
)

SOURCE_BUNDLE_TXT = """\
Source code / 原始碼
====================

The files next to this one are built with Qt {version} and Qt for Python {version}, used under the LGPL-3.0. Their
complete corresponding source code is in source/qt-{version}/ (unmodified; each archive comes with its SHA-256). If you
pass these files on, keep the source code available for as long as you offer them.
同一個資料夾的檔案使用 Qt {version} 與 Qt for Python {version}（LGPL-3.0）。完整的對應原始碼在 source/qt-{version}/（未經修改；
每個壓縮檔附有 SHA-256）。再散佈這些檔案時，請在提供期間內一併保留原始碼。

{archives}
"""


def bundle_sources(dist, version):
    """對外散佈時附的 Qt 與 Qt for Python 原始碼（LGPL-3.0）：`<dist>\\source\\qt-<版本>\\` 的壓縮檔與 `.sha256`，以及最上層的
    `SOURCE.txt`（各壓縮檔對應哪些隨附的檔）。壓縮檔由 `tools\\bootstrap.ps1 -For distribute` 下載；缺檔、雜湊或版本不同就停。"""
    items = {i["id"]: i for i in json.loads(SOURCES.read_text(encoding="utf-8"))["sources"]}
    folder = Path(dist) / "source" / f"qt-{version}"
    lines = []
    for sid, what in QT_SOURCE_ARCHIVES:
        if items[sid]["version"] != version:
            raise Fail(f"隨附的是 Qt {version}，tools/sources.json 的 {sid} 是 {items[sid]['version']}")
        src = downloaded(sid)
        copy(src, folder / src.name)
        (folder / (src.name + ".sha256")).write_text(f"{items[sid]['sha256']}  {src.name}\n", encoding="ascii", newline="\n")
        lines += [f"- {src.name}", f"    {what}"]
    (Path(dist) / "SOURCE.txt").write_text(SOURCE_BUNDLE_TXT.format(version=version, archives="\n".join(lines)), encoding="utf-8", newline="\r\n")
    return folder


def sources_main(argv):
    """`release.py sources --dist <發行資料夾> --licenses <licenses.json>`：只附原始碼（`cargo xtask release` 在最後叫）。"""
    ap = argparse.ArgumentParser(prog="release.py sources")
    ap.add_argument("--dist", required=True)
    ap.add_argument("--licenses", required=True, help="licenses.json 所在的資料夾（隨附的 PySide6 是哪一版）")
    a = ap.parse_args(argv)
    try:
        entries = json.loads((Path(a.licenses) / "licenses.json").read_text(encoding="utf-8"))["entries"]
        version = next(e["version"] for e in entries if e["kind"] == "qt" and e["name"].startswith("PySide6"))
        folder = bundle_sources(a.dist, version)
    except Fail as e:
        print(f"✗ {e}", file=sys.stderr)
        return 1
    print(f"✓ 原始碼附在 {folder}")
    return 0


def precompile(out, made):
    """全部 .py 預先編成 .pyc（unchecked-hash）。用的是發行的那個 Python（同一個版本的位元組碼）。"""
    py = out / "runtime" / "python.exe"
    script = (
        "import compileall, py_compile, sys\n"
        "ok = True\n"
        "for d, shown in zip(sys.argv[1::2], sys.argv[2::2]):\n"
        "    ok &= bool(compileall.compile_dir(d, ddir=shown, quiet=1, invalidation_mode=py_compile.PycInvalidationMode.UNCHECKED_HASH))\n"
        "sys.exit(0 if ok else 1)\n"
    )
    # 位元組碼裡記的檔名用發行資料夾裡的相對寫法（不帶這台電腦的路徑；發行內容檢查會查）
    dirs = [str(out / "app"), str(out / "runtime" / "Lib")]
    pairs = [str(out / "app"), "app", str(out / "runtime" / "Lib"), "runtime\\Lib"]
    # -B：編譯程式自己載入的標準模組不要先寫一份（那份會帶這台電腦的絕對路徑，compileall 又會當它是新的而略過）
    r = subprocess.run([str(py), "-I", "-B", "-c", script, *pairs], check=False, capture_output=True, text=True, env=clean_env())
    if r.returncode != 0:
        raise Fail("預先編譯失敗：" + (r.stdout + r.stderr)[-2000:])
    for d in dirs:
        for p in Path(d).rglob("*.pyc"):
            made.add(p)


def clean_env():
    """跑發行的 Python 時拿掉會左右它的環境變數（和啟動程式一樣）。"""
    return {k: v for k, v in os.environ.items() if not k.upper().startswith(("PYTHON", "QT_", "QML_", "QML2_"))}


def smoke(out, names):
    """用發行的 Python（._pth 固定的路徑）載入全部模組：PySide6 的四個、karastella、兩個程式的主模組；確認匯出名稱與路徑。"""
    py = out / "runtime" / "python.exe"
    probe = (
        "import json, sys\n"
        "import karastella\n"
        "from PySide6 import QtCore, QtGui, QtWidgets, QtQuick, QtQml\n"
        "import karastella_studio.app, karastella_lyrics.app, karastella_qt.release\n"
        "from PySide6.QtCore import QLibraryInfo as L\n"
        "print(json.dumps({'path': sys.path, 'version': karastella.__version__, 'names': sorted(dir(karastella)),"
        " 'official': karastella.brand_official(), 'title': karastella.brand_title('studio', 'en'),"
        " 'icons': karastella.brand_icon_set(),"
        " 'placeholders': [list(p) for p in karastella.brand_placeholders()],"
        " 'executables': {k: karastella.brand_executable(k) for k in ('studio', 'lyrics')},"
        " 'flags': [sys.flags.isolated, sys.flags.no_site],"
        " 'plugins': L.path(L.LibraryPath.PluginsPath), 'qml': L.path(L.LibraryPath.QmlImportsPath),"
        " 'translations': L.path(L.LibraryPath.TranslationsPath)}))\n"
    )
    r = subprocess.run([str(py), "-I", "-B", "-c", probe], check=False, capture_output=True, text=True, env=clean_env(), cwd=str(out))
    if r.returncode != 0:
        raise Fail("發行的 Python 載入失敗：" + r.stderr[-3000:])
    info = json.loads(r.stdout.strip().splitlines()[-1])
    # 品牌（docs/design/branding.md §2）：官方與非官方建置不能混在一起，名稱要和 `Names` 一致
    if info["official"] is not names.official or not info["title"].startswith(names.studio):
        raise Fail(f"品牌不對（要{'官方' if names.official else '非官方'}建置；官方旗標 {info['official']}、名稱「{info['title']}」）")
    if info["icons"] != names.icons:
        raise Fail(f"執行檔用的圖示是「{info['icons'] or '正式的'}」，放進發行物的是「{names.icons or '正式的'}」")
    if [tuple(p) for p in info["placeholders"]] != list(names.placeholders):
        raise Fail(f"Names 和發行物的產品名稱不一致：{info['placeholders']}")
    exes = [info["executables"][k] for k in ("studio", "lyrics")]
    if exes != [names.launchers[f"karastella-{k}.exe"] for k in ("studio", "lyrics")]:
        raise Fail(f"啟動程式的檔名和程式要找的不一致：{exes}")
    bad = [n for n in FORBIDDEN_EXPORTS if n in info["names"]]
    if bad:
        raise Fail("karastella 模組有測試或量測用的名稱：" + "、".join(bad))
    outside = [p for p in info["path"] if not Path(p).resolve().is_relative_to(out.resolve())]
    if outside:
        raise Fail("sys.path 有發行資料夾以外的路徑：" + "、".join(outside))
    for key in ("plugins", "qml", "translations"):
        if not Path(info[key]).resolve().is_relative_to(out.resolve()):
            raise Fail(f"Qt 的 {key} 路徑在發行資料夾以外：{info[key]}")
    qml_smoke(out, py)
    return info


def qml_smoke(out, py):
    """用發行的 Python 與 Qt 把桌面歌詞的 QML 編譯一次（不開視窗）：用到發行資料夾沒帶的 QML 模組
    （release/allowlist.txt 只帶 import QtQuick 用得到的）時，這裡就擋下，不要等到使用者開桌面歌詞才發現
    （製作資訊名牌一度 import QtQuick.Shapes，開發環境有、發行物沒有）。"""
    view = out / "app" / "karastella_qt" / "render" / "LyricsView.qml"
    if not view.is_file():
        raise Fail(f"找不到 {view}")
    probe = (
        "import sys\n"
        "from PySide6.QtCore import QUrl\n"
        "from PySide6.QtGui import QGuiApplication\n"
        "from PySide6.QtQml import QQmlComponent, QQmlEngine\n"
        "app = QGuiApplication([])\n"
        "engine = QQmlEngine()\n"
        "c = QQmlComponent(engine, QUrl.fromLocalFile(sys.argv[1]))\n"
        "if c.status() != QQmlComponent.Status.Ready:\n"
        "    print('; '.join(e.toString() for e in c.errors()))\n"
        "    sys.exit(1)\n"
        "print('ok')\n"
    )
    r = subprocess.run([str(py), "-I", "-B", "-c", probe, str(view)], check=False, capture_output=True, text=True,
                       encoding="utf-8", errors="replace", env=clean_env(), cwd=str(out), timeout=120)
    if r.returncode != 0:
        raise Fail("發行的 Qt 編譯不了桌面歌詞的 QML（缺 QML 模組？）：" + (r.stdout + r.stderr)[-2000:])


def rust_brand(out, names):
    """Rust 版桌面歌詞的品牌（branding §2）：`--brand-info` 印出的官方旗標與名稱都要對。"""
    exe = out / names.rust_lyrics
    r = subprocess.run([str(exe), "--brand-info"], check=False, capture_output=True, text=True, encoding="utf-8",
                       errors="replace", env=clean_env(), cwd=str(out), timeout=60)
    info = dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line)
    if r.returncode != 0 or info.get("official") != str(names.official).lower() or not info.get("title", "").startswith(names.lyrics):
        raise Fail(f"Rust 版桌面歌詞的品牌不對（結束碼 {r.returncode}、輸出「{r.stdout.strip()[:200]}」）")
    return info


def exe_resources(exe):
    """執行檔裡的（圖示個數, 檔案版本）；沒有版本資源時是 None。只在 Windows。"""
    import ctypes

    icons = ctypes.WinDLL("shell32").ExtractIconExW(str(exe), -1, None, None, 0)
    v = ctypes.WinDLL("version")
    size = v.GetFileVersionInfoSizeW(str(exe), None)
    if not size:
        return icons, None
    data = ctypes.create_string_buffer(size)
    fixed, n = ctypes.c_void_p(), ctypes.c_uint()
    if not v.GetFileVersionInfoW(str(exe), 0, size, data) or not v.VerQueryValueW(data, "\\", ctypes.byref(fixed), ctypes.byref(n)):
        return icons, None
    # VS_FIXEDFILEINFO：第 3、4 個 DWORD 是檔案版本
    ms, ls = ctypes.cast(fixed, ctypes.POINTER(ctypes.c_uint32))[2:4]
    return icons, f"{ms >> 16}.{ms & 0xFFFF}.{ls >> 16}.{ls & 0xFFFF}"


def check_resources(out, names):
    """最上層的執行檔都要有版本資源；有視窗的三個要有圖示（沒有時開始功能表、工作列會是空白的圖示）。"""
    if sys.platform != "win32":
        return {}
    found = {p.name: exe_resources(p) for p in sorted(out.glob("*.exe"))}
    bad = [f"{n} 沒有版本資源" for n, (_i, ver) in found.items() if ver is None]
    bad += [f"{n} 沒有圖示" for n in (f"{names.studio}.exe", f"{names.lyrics}.exe", names.rust_lyrics) if not found.get(n, (0, None))[0]]
    versions = {ver for _i, ver in found.values() if ver is not None}
    if len(versions) > 1:
        bad.append("版本不一致：" + "、".join(f"{n} {ver}" for n, (_i, ver) in found.items()))
    if bad:
        raise Fail("執行檔的圖示與版本資源不對（建置時要找得到 windres）：" + "；".join(bad))
    return {n: ver for n, (_i, ver) in found.items()}


# 乾淨資料夾的試跑：明體包的這三套一定要從程式資料夾的 fonts\ 註冊得到（系統裝了也不算）
RUST_CLEAN_FONTS = ("GenYoMin2 PJP", "Shanggu Serif TC VF", "Source Han Serif KR")


def rust_clean_run(out, work, names):
    """Rust 版桌面歌詞在乾淨資料夾的試跑（沒有 settings\\、只有程式附的字型）：設定資料夾要自己建立，
    程式附的明體包要註冊得到。開發機系統裝了同樣的字型、設定資料夾也早就有，看不出這兩種錯，所以另外跑一次。
    `work` 是試跑用的暫存資料夾（不在發行資料夾裡；跑完刪掉）。"""
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    try:
        shutil.copy2(out / names.rust_lyrics, work / names.rust_lyrics)
        for d in ("fonts", "icons"):
            if (out / d).is_dir():
                shutil.copytree(out / d, work / d)
        for m in out.glob("karastella-portable"):
            shutil.copy2(m, work / m.name)
        (work / "karastella-portable").touch(exist_ok=True)
        pipe = rf"\\.\pipe\karastella-release-clean-{os.getpid()}"
        r = subprocess.run([str(work / names.rust_lyrics), "--players", "--overlay", "--pipe", pipe, "--seconds", "3"],
                           check=False, capture_output=True, text=True, encoding="utf-8", errors="replace",
                           env=clean_env(), cwd=str(work), timeout=120)
        made_settings = (work / "settings").is_dir()
        line = next((x for x in r.stdout.splitlines() if x.startswith("註冊的字型：")), "")
        got = set(line.removeprefix("註冊的字型：").split("、")) if line else set()
        missing = [f for f in RUST_CLEAN_FONTS if f not in got]
        if r.returncode != 0 or not made_settings or missing:
            raise Fail(
                f"Rust 版桌面歌詞在乾淨資料夾試跑不通過（結束碼 {r.returncode}、建立設定資料夾 {made_settings}、"
                f"沒註冊到的字型 {missing}；輸出「{r.stdout.strip()[:300]}」）"
            )
        return {"settings_created": True, "fonts": sorted(got)}
    finally:
        shutil.rmtree(work, ignore_errors=True)


PROGRAMS = (".exe", ".dll", ".pyd")
# 版本號後面接提交編號：外掛執行環境的編譯器在建置時把目前倉庫的提交寫進自己的版本字串。照樣式找，不管是哪一個提交
# （建置資料夾會留著以前的產物，只比現在的提交會漏掉）；字串在執行檔裡一個接一個，後面接什麼都算
COMMIT_IN_VERSION = re.compile(rb"\d+\.\d+\.\d+-[0-9a-f]{9}")
# 除錯目錄的一種：標頭的時間是內容的雜湊（微軟的連結程式加 /Brepro）
REPRO = 16


def pe_time(data):
    """執行檔標頭裡寫的連結時刻（TimeDateStamp）；不是執行檔、或那一格其實是內容的雜湊時 None。"""
    if data[:2] != b"MZ" or len(data) < 0x40:
        return None
    at = struct.unpack_from("<I", data, 0x3C)[0]
    if data[at : at + 4] != b"PE\0\0":
        return None
    sections, stamp, optional = struct.unpack_from("<H", data, at + 6)[0], struct.unpack_from("<I", data, at + 8)[0], struct.unpack_from("<H", data, at + 20)[0]
    head = at + 24
    if optional >= 2:
        # 資料目錄的第 7 格（除錯）：照節區表換成檔案裡的位置，看有沒有 REPRO 那一項
        slot = head + (112 if data[head : head + 2] == b"\x0b\x02" else 96) + 6 * 8
        rva, size = struct.unpack_from("<II", data, slot) if slot + 8 <= head + optional else (0, 0)
        for i in range(sections):
            _vsize, base, raw, where = struct.unpack_from("<IIII", data, head + optional + 40 * i + 8)
            if rva and base <= rva < base + raw:
                table = where + rva - base
                if any(struct.unpack_from("<I", data, table + 28 * k + 12)[0] == REPRO for k in range(size // 28)):
                    return None
    return stamp


def check_build_traces(out, files):
    """自己建的執行檔（foobar2000 外掛套件裡的也算）不得帶建置的時刻，也不得帶提交編號。"""
    own = [p for p in files if not is_third_party(out, p)]
    programs = [(p.name, p.read_bytes()) for p in own if p.suffix.lower() in PROGRAMS]
    for p in own:
        if p.suffix.lower() == ".fb2k-component":
            with zipfile.ZipFile(p) as z:
                programs += [(f"{p.name} 裡的 {n}", z.read(n)) for n in z.namelist() if n.lower().endswith(PROGRAMS)]
    # 2020 年以後、不晚於現在的，就是真的時刻（固定的 0、雜湊當成的值不算）
    dated = [n for n, data in programs if (t := pe_time(data)) is not None and 1577836800 < t < time.time() + 2 * 86400]
    if dated:
        raise Fail("執行檔的標頭寫著建置的時刻：" + "、".join(dated))
    named = [n for n, data in programs if COMMIT_IN_VERSION.search(data)]
    if named:
        raise Fail("執行檔裡有提交編號：" + "、".join(named))
    return len(programs)


def listing(out):
    """發行資料夾裡每個檔的 SHA-256（{相對路徑: 雜湊}）：之後收下載頁的檔案時逐檔核對，過閘門之後多出來、被改過的都查得到。"""
    return {p.relative_to(out).as_posix(): sha256(p) for p in sorted(out.rglob("*")) if p.is_file()}


def neutral_times(out):
    """每個檔、每個資料夾的修改時間換成同一個（環境變數 SOURCE_DATE_EPOCH；沒設時是 1980-01-01）：
    同樣的內容做出同樣的發行物，安裝程式與壓縮檔也跟著。"""
    stamp = int(os.environ.get("SOURCE_DATE_EPOCH") or 315532800)
    for p in sorted(out.rglob("*"), reverse=True):
        os.utime(p, (stamp, stamp))
    os.utime(out, (stamp, stamp))
    return stamp


def gate(out, made, channel="alpha", official=True):
    """發行物的閘門：回傳報告的一節；有問題丟 Fail。"""
    files = sorted(p for p in out.rglob("*") if p.is_file())
    if channel != "alpha" and any((out / "app" / x).exists() for x in (USAGE_MODULE, CHANNEL_FILE)):
        raise Fail("alpha 以外的發行物不得有開發用的使用計數器")
    extra = [str(p.relative_to(out)) for p in files if p not in made]
    if extra:
        raise Fail("發行資料夾裡有不是這次排進去的檔：" + "、".join(extra[:20]))
    denied = [str(p.relative_to(out)) for p in files if any(rx.search(p.name) for rx in DENY_NAME)]
    if denied:
        raise Fail("拒絕清單裡的檔：" + "、".join(denied))
    forbidden = [
        str(p.relative_to(out)) for p in files
        if FORBIDDEN_PARTS & {x.lower() for x in p.relative_to(out).parts} or (p.suffix.lower() in FORBIDDEN_SUFFIX and not is_sample(out, p))
    ]
    if forbidden:
        raise Fail("不得出現的東西：" + "、".join(forbidden[:20]))
    hits = privacy_scan(files, out, official)
    if hits:
        raise Fail("發行內容檢查命中：" + "、".join(f"{f}（{why}）" for f, why in hits[:20]))
    third = sum(1 for p in files if is_third_party(out, p))
    own_programs = check_build_traces(out, files)
    return {
        "own_programs": own_programs,
        "files": len(files),
        "bytes": sum(p.stat().st_size for p in files),
        "privacy": {
            "own_files_full_list": len(files) - third,
            "third_party_files_local_paths_only": third,
            "patterns_full": len(privacy_patterns(official=official)),
            "patterns_local": len(privacy_patterns(local_only=True, official=official)),
        },
    }


def privacy_patterns(local_only=False, official=True):
    """KARASTELLA_SCAN_PATTERNS 指的規則檔（每行一條不分大小寫的正規表示式；沒設就只有下面兩種）
    ＋這台電腦的絕對路徑與使用者名稱。`local_only`：只要後者（原樣照搬的第三方檔用，見 is_third_party）。"""
    pats = []
    extra = os.environ.get("KARASTELLA_SCAN_PATTERNS")
    if extra and not Path(extra).is_file():
        raise Fail(f"找不到 KARASTELLA_SCAN_PATTERNS 指的規則檔 {extra}")
    if extra and not local_only:
        for raw in Path(extra).read_text(encoding="utf-8").splitlines():
            line = raw.strip()
            if line and not line.startswith("#"):
                pats.append(line)
    for p in {str(ROOT), str(Path.home())}:
        # 後面接著別的字時不算：登入名稱剛好是另一個名稱的開頭時不會誤判
        pats.append(re.escape(p) + r"(?!\w)")
        pats.append(re.escape(p.replace("\\", "/")) + r"(?!\w)")
    user = os.environ.get("USERNAME")
    if user:
        # 使用者資料夾裡的那一層
        pats.append(r"(?:users|home)[\\/]+" + re.escape(user) + r"(?!\w)")
        if official and len(user) >= 4:
            # 官方建置連單獨出現的名稱也擋。自行建置不擋：登入名稱可能就是常見的單字（例如 builder），程式庫裡本來就有
            pats.append(r"\b" + re.escape(user) + r"\b")
    return pats


TEXT_SUFFIX = {".py", ".qml", ".toml", ".json", ".txt", ".pth", ".cfg", ".conf", ".pyi", ".qmltypes", ".html", ".lrc", ""}
# 網頁裡內嵌的圖：編碼後的字母不是文字，不掃（圖的原檔在 docs/manual/images/）
DATA_URI = re.compile(rb"data:image/png;base64,[A-Za-z0-9+/=]+")
ZIP_SUFFIX = {".zip", ".fb2k-component"}
ASCII_RUN = re.compile(rb"[\x20-\x7e]{4,}")
UTF16_RUN = re.compile(rb"(?:[\x20-\x7e]\x00){4,}")
# 程式自己的指令 ID：在二進位的字串資料裡會和下一個字面值相連（中間沒有分隔字元），兩段接起來可能湊出名單上的詞
# （例：Rust 版桌面歌詞裡 `lyrics.source:auto` 後面緊接 Slint 元件名稱）。掃描前把這些已知的 ID 換成
# 分隔字元，和下一段斷開；真的寫出名單上的字照樣會擋
BINARY_SEPARATE = (b"lyrics.source:auto",)


@functools.cache
def scan_allow():
    """KARASTELLA_SCAN_ALLOW 指的規則檔（每行一條位元組的正規表示式，大小寫照寫）：靜態連結進來的第三方程式碼裡、
    和名單同字母的確切片語。掃描二進位前先換成分隔字元，其他地方照樣擋。沒設就沒有。"""
    extra = os.environ.get("KARASTELLA_SCAN_ALLOW")
    if not extra:
        return ()
    if not Path(extra).is_file():
        raise Fail(f"找不到 KARASTELLA_SCAN_ALLOW 指的規則檔 {extra}")
    rules = []
    for raw in Path(extra).read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line and not line.startswith("#"):
            rules.append(re.compile(line.encode("utf-8")))
    return tuple(rules)


def views(p, data):
    """要掃的文字：文字檔是全文（UTF-8）；二進位檔照 `strings` 的做法，只取連續 4 個以上可印字元的串（ASCII 與
    UTF-16LE 各一份）——整個檔當成 Latin-1 掃，名單裡的短詞會在機器碼的亂碼裡偶然湊出來（第一次建置）。"""
    if p.suffix.lower() == ".html":
        data = DATA_URI.sub(b"", data)
    if p.suffix.lower() in TEXT_SUFFIX or p.name == "qmldir":
        return [data.decode("utf-8", "replace")]
    if p.suffix.lower() in ZIP_SUFFIX:
        # 壓縮檔（foobar2000 的元件）：逐個成員解開來掃，不看壓縮過的位元組
        out = []
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            for name in z.namelist():
                out.append(name)
                out += views(Path(name), z.read(name))
        return out
    for token in BINARY_SEPARATE:
        data = data.replace(token, b"\x00").replace(token.decode("ascii").encode("utf-16-le"), b"\x00\x00")
    for rx in scan_allow():
        data = rx.sub(b"\x00", data)
    ascii_text = "\n".join(m.group().decode("ascii") for m in ASCII_RUN.finditer(data))
    utf16_text = "\n".join(m.group().decode("utf-16-le") for m in UTF16_RUN.finditer(data))
    return [ascii_text, utf16_text]


def is_third_party(out, p):
    """原樣照搬的第三方檔：runtime\\ 底下（CPython 獨立版：雜湊核對；PySide6／shiboken6：pip 裝的 wheel），
    但不含我們自己建的 karastella 模組。這些檔只掃本機路徑與使用者名稱——規則檔是擋我們自己寫出的字樣，
    第三方檔裡碰巧同字母的縮寫不是我們寫的。"""
    rel = p.relative_to(out).parts
    # 字型包、辭典：原樣取出、逐檔核對過雜湊的第三方檔（place_fonts、place_dictionary）
    if rel[0] in ("fonts", "dictionary"):
        return True
    return rel[0] == "runtime" and "karastella" not in rel


def privacy_scan(files, out=None, official=True):
    """含二進位（見 views）。自己的檔用整份名單，第三方檔只用本機路徑（見 is_third_party）。"""
    full = [re.compile(p, re.IGNORECASE) for p in privacy_patterns(official=official)]
    local = [re.compile(p, re.IGNORECASE) for p in privacy_patterns(local_only=True, official=official)]
    hits = []
    for p in files:
        vs = views(p, p.read_bytes())
        rxs = local if out is not None and is_third_party(out, p) else full
        for rx in rxs:
            if any(rx.search(v) for v in vs):
                hits.append((str(p), rx.pattern))
                break
    return hits


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["sources"]:
        return sources_main(argv[1:])
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--site", required=True)
    ap.add_argument("--bins", required=True)
    ap.add_argument("--i18n", required=True)
    ap.add_argument("--licenses", required=True)
    ap.add_argument("--adapters", required=True)
    ap.add_argument("--fonts", required=True, help="tools/fontpack.py 的輸出（target/fontpack）")
    ap.add_argument("--dictionary", required=True, help="cargo xtask dict 的輸出（target/dictionary）")
    ap.add_argument("--portable", action="store_true")
    ap.add_argument("--official", action="store_true", help="官方建置：顯示正式名稱（docs/design/branding.md §2）")
    ap.add_argument("--channel", default="alpha", choices=("alpha", "beta", "rc", "stable"))
    a = ap.parse_args(argv)
    if a.official and not os.environ.get("KARASTELLA_SCAN_PATTERNS"):
        print("✗ 官方建置要以 KARASTELLA_SCAN_PATTERNS 指定掃描規則檔（docs/process/release.md §0）", file=sys.stderr)
        return 2
    out = Path(a.out).resolve()
    target = (ROOT / "target").resolve()
    if not out.is_relative_to(target):
        print(f"✗ 發行資料夾要在 {target} 底下：{out}", file=sys.stderr)
        return 2
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    made = set()
    names = Names(a.official)
    report = {"out": str(out.relative_to(ROOT)), "portable": a.portable, "official": a.official}
    try:
        runtime = place_runtime(out, made)
        site = place_qt(runtime, made)
        place_karastella(a.site, site, made)
        place_apps(out, made, a.channel, names.icons)
        place_files(out, a.bins, a.i18n, a.licenses, a.portable, made, names)
        place_adapters(out, a.adapters, made)
        font_parts = place_fonts(out, a.fonts, made)
        report["dictionary"] = place_dictionary(out, a.dictionary, made)
        report["manual"] = place_manual(out, made, names)
        precompile(out, made)
        report["smoke"] = smoke(out, names)
        report["rust_lyrics"] = rust_brand(out, names)
        report["exe_versions"] = check_resources(out, names)
        report["rust_lyrics_clean"] = rust_clean_run(out, out.parent / (out.name + ".clean-run"), names)
        report["gate"] = gate(out, made, a.channel, a.official)
        report["sha256"] = listing(out)
        report["file_time"] = neutral_times(out)
        report["channel"] = a.channel
    except Fail as e:
        shutil.rmtree(out, ignore_errors=True)
        print(f"✗ {e}", file=sys.stderr)
        return 1
    # 安裝程式的字型元件清單（不放進發行資料夾）
    out.with_name(out.name + ".fonts.iss").write_text(fonts_iss(font_parts), encoding="utf-8-sig")
    report["fonts"] = {k: len(v) for k, v in font_parts.items()}
    report_path = out.with_name(out.name + ".report.json")
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    g = report["gate"]
    print(f"✓ 發行資料夾 {out.relative_to(ROOT)}：{g['files']} 個檔、{g['bytes'] / 1e6:.1f} MB；閘門全過（報告 {report_path.relative_to(ROOT)}）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
