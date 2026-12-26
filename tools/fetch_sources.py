"""取得建置要用的來源檔（字型、辭典、工具）：清單在 tools/sources.json，下載後核對 SHA-256。
（Windows 上由 tools/bootstrap.ps1 呼叫；自己執行時用 .toolchain\\python\\python.exe）

    python3 -I -B tools/fetch_sources.py --list [--for 類別]    只看缺哪些，不連網；有缺就以結束碼 1 結束
    python3 -I -B tools/fetch_sources.py --for android          下載某一類（可以給好幾個 --for）
    python3 -I -B tools/fetch_sources.py --for all              全部

- 只寫工作區的 .toolchain/。已經在而且雜湊相同的不重抓；雜湊不同的停下來說明，不覆蓋原本的檔。
- 解開的資料夾記著它是從哪一份來的；清單換了版本時停下來說明，不自動刪掉舊的。
- 有的來源要先同意對方的條款、或不能直接下載，清單裡寫的是取得方式（manual），這支只列出來；內容請自行核對清單上的 SHA-256。

sources.json 的每一項：
  id、name、version   名稱與版本
  for                 用在哪裡（類別，一個以上）
  license             授權
  url、sha256、bytes  官方網址、雜湊、大小
  path                放在哪裡（.toolchain/ 底下）
  unpack              選用：{"to": 解開到哪個資料夾, "top": 壓縮檔裡最上層資料夾的名稱（沒有就省略）}
  manual              選用：取得方式的說明；有這一項時不自動下載，可以沒有 url、sha256、bytes、path
  present             選用（和 manual 一起）：放好之後應該有的檔或資料夾，--list 照它判斷還缺不缺
"""

import argparse
import hashlib
import http.client
import json
import os
import shutil
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TABLE = Path(__file__).resolve().with_name("sources.json")
# 解開的資料夾裡記來源雜湊的檔
STAMP = ".source-sha256"


class Fail(Exception):
    pass


def load(table=TABLE):
    return json.loads(table.read_text(encoding="utf-8"))["sources"]


def place(root, rel):
    """清單裡的位置：只准在 .toolchain/ 底下。"""
    parts = rel.split("/")
    if parts[0] != ".toolchain" or len(parts) < 2 or any(p in ("", ".", "..") or "\\" in p or ":" in p for p in parts):
        raise Fail(f"清單裡的位置不對：{rel}")
    return root.joinpath(*parts)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        while b := f.read(1 << 20):
            h.update(b)
    return h.hexdigest()


def pick(items, kinds):
    known = {k for i in items for k in i["for"]}
    if bad := [k for k in kinds if k != "all" and k not in known]:
        raise Fail(f"沒有這個類別：{'、'.join(bad)}（有 {'、'.join(sorted(known))}、all）")
    return [i for i in items if "all" in kinds or set(kinds) & set(i["for"])]


def state(item, root):
    """ok、missing、wrong（雜湊不同）、manual（要自己取得，而且查不出來有沒有）。"""
    if "present" in item:
        return "ok" if place(root, item["present"]).exists() else "missing"
    if "path" not in item:
        return "manual"
    p = place(root, item["path"])
    if not p.is_file():
        return "missing"
    return "ok" if digest(p) == item["sha256"] else "wrong"


def mib(n):
    return f"{n / 1048576:.1f} MiB"


def download(item, root, get=urllib.request.urlopen):
    if not item["url"].startswith("https://"):
        raise Fail(f"{item['name']}：網址要是 https")
    p = place(root, item["path"])
    p.parent.mkdir(parents=True, exist_ok=True)
    part = p.with_name(p.name + ".part")
    try:
        got = 0
        with get(item["url"], timeout=60) as r, part.open("wb") as f:
            while b := r.read(1 << 20):
                got += len(b)
                if got > item["bytes"]:
                    raise Fail(f"{item['name']}：下載到的比預期的 {mib(item['bytes'])} 大")
                f.write(b)
        if got < item["bytes"]:
            raise Fail(f"{item['name']}：沒有下載完（{mib(got)}／{mib(item['bytes'])}），請再執行一次")
        if (have := digest(part)) != item["sha256"]:
            raise Fail(f"{item['name']}：SHA-256 不對（{have}，應該是 {item['sha256']}）；下載到的檔已刪除")
        os.replace(part, p)
    except (OSError, http.client.HTTPException) as e:
        raise Fail(f"{item['name']}：下載失敗（{e or type(e).__name__}）；網址 {item['url']}") from e
    finally:
        part.unlink(missing_ok=True)


def unpack(item, root):
    """解開到 unpack.to；已經有那個資料夾就不動，但記著的來源和清單不同時停下來說明。"""
    how = item.get("unpack")
    if not how:
        return
    to = place(root, how["to"])
    if to.exists():
        stamp = to / STAMP
        if stamp.is_file() and stamp.read_text(encoding="ascii", errors="replace").strip() != item["sha256"]:
            raise Fail(f"{item['name']} 換成 {item['version']} 了，{how['to']} 還是舊的：請刪除這個資料夾，再執行一次")
        return
    # 暫時的資料夾名稱要短：Windows 沒有開啟長路徑支援時，一條路徑最長 259 個字元
    arc, tmp = place(root, item["path"]), to.with_name("~part")
    if tmp.exists():
        shutil.rmtree(tmp)
    tmp.mkdir(parents=True)
    try:
        if arc.name.endswith(".zip"):
            with zipfile.ZipFile(arc) as z:
                z.extractall(tmp)
        else:
            with tarfile.open(arc) as t:
                t.extractall(tmp, filter="data")
        src = tmp / how["top"] if "top" in how else tmp
        if not src.is_dir():
            raise Fail(f"{item['name']}：壓縮檔裡沒有 {how['top']}")
        (src / STAMP).write_text(item["sha256"] + "\n", encoding="ascii")
        os.replace(src, to)
    except (OSError, tarfile.TarError, zipfile.BadZipFile) as e:
        hint = "；原始碼的路徑太長時也會這樣，請移到較短的位置" if os.name == "nt" else ""
        raise Fail(f"{item['name']}：解不開（{e}）{hint}") from e
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def run(items, root, fetch, get=urllib.request.urlopen):
    left = 0
    for item in items:
        what, name = state(item, root), f"{item['name']} {item['version']}"
        if what == "wrong":
            raise Fail(f"{name}：{item['path']} 的 SHA-256 不是 {item['sha256']}；請確認那個檔，移開之後再執行一次")
        if what == "ok":
            print(f"已有　{name}")
        elif "manual" in item:
            left += what == "missing"
            print(f"自行取得　{name}：{item['manual']}")
            continue
        elif not fetch:
            left += 1
            print(f"缺少　{name}（{mib(item['bytes'])}，{item['license']}）\n　　　{item['url']}\n　　　→ {item['path']}")
        else:
            print(f"下載　{name}（{mib(item['bytes'])}）", flush=True)
            download(item, root, get)
        if fetch:
            unpack(item, root)
    return left


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--for", dest="kinds", action="append", metavar="類別")
    ap.add_argument("--list", action="store_true", help="只看缺哪些，不下載")
    a = ap.parse_args()
    if not a.list and not a.kinds:
        ap.error("要下載時請用 --for 指定類別；只看清單用 --list")
    try:
        left = run(pick(load(), a.kinds or ["all"]), ROOT, not a.list)
    except Fail as e:
        print(f"fetch_sources：{e}", file=sys.stderr)
        return 1
    return 1 if a.list and left else 0


if __name__ == "__main__":
    sys.exit(main())
