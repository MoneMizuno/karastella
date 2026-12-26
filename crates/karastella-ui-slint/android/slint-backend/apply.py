"""把本專案的修改套到 Slint 的 Android 後端（i-slint-backend-android-activity），做出建置 Android 版要用的那一份。

    python3 apply.py <輸出資料夾>            找到 cargo 下載的上游原始碼、核對、套用；最後一行印出結果的資料夾
    python3 apply.py --check                 只核對，不寫檔（cargo xtask check 用；升級 Slint 而沒有更新修改時會失敗）
    python3 apply.py --export <改好的資料夾>  從改好的一份重新產生 edits/、整檔與 SHA256SUMS（升級 Slint 時用）

這裡只放本專案自己寫的內容（README.md）：edits/<檔名>.ed 是「行號＋新的行」（格式同 `diff -e`），不含上游的原始碼。
行號要對得上，所以套用之前先核對上游每個檔的 SHA-256；有一項不對就停，不改用沒有修改過的後端。
"""

import argparse
import difflib
import hashlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
CRATE = "i-slint-backend-android-activity"
SUMS = HERE / "SHA256SUMS"
EDITS = HERE / "edits"
# 整個是本專案寫的檔
NEW = ("ime_change.rs", "ime_echo.rs", "two_finger.rs")
HINT = "升級 Slint 之後要重做這份修改，做法見 crates/karastella-ui-slint/android/slint-backend/README.md"


class Fail(Exception):
    pass


def upstream():
    """cargo 下載的上游原始碼在哪裡（版本照 Cargo.lock）：（版本, 資料夾）。"""
    cargo = shutil.which("cargo")
    if not cargo:
        raise Fail("找不到 cargo：請先安裝 Rust，或載入開發環境（tools/env.sh）")
    r = subprocess.run([cargo, "metadata", "--format-version", "1", "--locked"], cwd=ROOT, capture_output=True, check=False)
    if r.returncode:
        raise Fail("cargo metadata 失敗\n" + r.stderr.decode("utf-8", "replace").strip())
    found = [p for p in json.loads(r.stdout.decode("utf-8"))["packages"] if p["name"] == CRATE]
    if len(found) != 1:
        raise Fail(f"Cargo.lock 裡的 {CRATE} 應該剛好一個版本，找到 {len(found)} 個")
    if not (found[0]["source"] or "").startswith("registry+"):
        raise Fail(f"{CRATE} 不是從 crates.io 來的：{found[0]['source']}")
    return found[0]["version"], Path(found[0]["manifest_path"]).parent


def expected():
    """SHA256SUMS：（版本, {檔名: 上游的雜湊}）。"""
    version, sums = None, {}
    for line in SUMS.read_text(encoding="utf-8").splitlines():
        if m := re.fullmatch(r"# (\S+) (\S+)", line):
            if m[1] == CRATE:
                version = m[2]
        elif line.strip():
            want, _, name = line.partition("  ")
            sums[name] = want
    if version is None or not sums:
        raise Fail("SHA256SUMS 看不懂")
    if {f"{n}.ed" for n in sums} != {p.relative_to(EDITS).as_posix() for p in EDITS.rglob("*.ed")}:
        raise Fail("SHA256SUMS 和 edits/ 列的檔不一致")
    return version, sums


def lines_of(data):
    """上游的檔用 CRLF 換行；讀成一行一行，另外回傳換行字元。"""
    text = data.decode("utf-8")
    end = "\r\n" if "\r\n" in text else "\n"
    return text.replace("\r\n", "\n").split("\n"), end


def apply(lines, script):
    """照 `diff -e` 的指令改。指令從檔尾往前排，前面的行號不受影響。"""
    lines, todo, last = list(lines), script.split("\n"), len(lines) + 1
    if todo and not todo[-1]:
        todo.pop()
    at = 0
    while at < len(todo):
        m = re.fullmatch(r"(\d+)(?:,(\d+))?([acd])", todo[at])
        if not m:
            raise Fail(f"第 {at + 1} 行不是編輯指令：{todo[at]}")
        first, end, what = int(m[1]), int(m[2] or m[1]), m[3]
        at += 1
        new = []
        if what != "d":
            stop = todo.index(".", at)
            new, at = todo[at:stop], stop + 1
        if end < first or end >= last:
            raise Fail(f"編輯指令的行號不對：{m[0]}")
        last = first + 1 if what == "a" else first
        if what == "a":
            lines[first:first] = new
        else:
            lines[first - 1 : end] = new
    return lines


def patched():
    """核對上游、套上修改：（版本, 上游資料夾, {檔名: 新的內容}）。"""
    version, src = upstream()
    want_version, sums = expected()
    if version != want_version:
        raise Fail(f"Cargo.lock 的 {CRATE} 是 {version}，修改是照 {want_version} 寫的。{HINT}")
    out = {}
    for name, want in sums.items():
        data = (src / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != want:
            raise Fail(f"上游的 {name} 和預期的不同（{src}）。{HINT}")
        lines, end = lines_of(data)
        script = (EDITS / f"{name}.ed").read_text(encoding="utf-8")
        out[name] = end.join(apply(lines, script)).encode("utf-8")
    for name in NEW:
        if (src / name).exists():
            raise Fail(f"上游已經有 {name}。{HINT}")
        out[name] = (HERE / name).read_bytes().replace(b"\r\n", b"\n")
    return version, src, out


def tree(folder):
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}


def build(out):
    version, src, changed = patched()
    dest = out / f"{CRATE}-{version}"
    want = tree(src) | changed
    # 內容相同就不動它：檔案時間沒變，cargo 不必重編
    if not dest.is_dir() or tree(dest) != want:
        if dest.exists():
            if not (dest / "Cargo.toml").is_file():
                raise Fail(f"輸出的位置有別的東西：{dest}")
            shutil.rmtree(dest)
        for name, data in want.items():
            (dest / name).parent.mkdir(parents=True, exist_ok=True)
            (dest / name).write_bytes(data)
    print(dest.as_posix())


def export(folder):
    version, src = upstream()
    sums = [f"# {CRATE} {version}"]
    old, new = tree(src), tree(folder)
    if gone := old.keys() - new.keys():
        raise Fail(f"改好的資料夾少了上游的檔：{sorted(gone)}")
    if extra := new.keys() - old.keys() - set(NEW):
        raise Fail(f"改好的資料夾多了檔（要加的話先列進 NEW）：{sorted(extra)}")
    for p in EDITS.rglob("*.ed"):
        p.unlink()
    for name in sorted(old):
        if old[name] == new[name]:
            continue
        a, _ = lines_of(old[name])
        b, _ = lines_of(new[name])
        script = []
        for tag, i, j, k, m in reversed(difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes()):
            if tag == "equal":
                continue
            if "." in b[k:m]:
                raise Fail(f"{name}：新的行不能只有一個句點")
            where = str(i) if tag == "insert" else str(i + 1) if j == i + 1 else f"{i + 1},{j}"
            script.append(where + {"insert": "a", "delete": "d", "replace": "c"}[tag])
            if tag != "delete":
                script += [*b[k:m], "."]
        path = EDITS / f"{name}.ed"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(("\n".join(script) + "\n").encode("utf-8"))
        sums.append(f"{hashlib.sha256(old[name]).hexdigest()}  {name}")
    for name in NEW:
        (HERE / name).write_bytes(new[name].replace(b"\r\n", b"\n"))
    SUMS.write_bytes(("\n".join(sums) + "\n").encode("utf-8"))
    # 套回去要和改好的那一份相同（換行字元照上游）
    _, _, made = patched()
    for name, data in made.items():
        if data.replace(b"\r\n", b"\n") != new[name].replace(b"\r\n", b"\n"):
            raise Fail(f"產生的修改套回去不一樣：{name}")
    print(f"已更新 {EDITS}、{SUMS.name}（{CRATE} {version}，{len(made)} 個檔）")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    how = ap.add_mutually_exclusive_group(required=True)
    how.add_argument("out", nargs="?", type=Path)
    how.add_argument("--check", action="store_true")
    how.add_argument("--export", type=Path, metavar="資料夾")
    a = ap.parse_args()
    try:
        if a.check:
            version, _, made = patched()
            print(f"Slint 的 Android 後端：{CRATE} {version}，{len(made)} 個檔的修改都套得上")
        elif a.export:
            export(a.export)
        else:
            build(a.out)
    except (Fail, OSError, ValueError) as e:
        print(f"slint-backend：{e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
