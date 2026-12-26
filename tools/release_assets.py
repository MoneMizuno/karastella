"""一次發行要放上下載頁的檔案，收成一個資料夾。

    python -I -B -X utf8 tools/release_assets.py <版本，例 0.1.0-alpha.1> [--dist target/karastella-release] [--apk <安裝檔>]

先用 `cargo xtask release --official` 做好同一個序號的可攜版與安裝程式（docs/process/release.md §3）。輸出在 <dist>/assets-<版本>/：
- Karastella-Setup-<版本>.exe：安裝程式，原樣。
- Karastella-portable-<版本>.zip：可攜版。
- Karastella-source-qt-<Qt 版本>.zip：隨附的 Qt 與 Qt for Python 的原始碼與說明（LGPL-3.0；內容已經是壓縮檔，不再壓一次）。
- Karastella-<版本>.apk：Android 的安裝檔，原樣（給了 --apk 才有；核對的項目見 apk_check.py）。
- SHA256SUMS.txt：以上各檔的 SHA-256。

兩個發行資料夾現在的內容都要和過閘門時逐檔相同（在原地打開過一次就會多出設定與記錄，那種不能公開），兩邊也要是同一份。
壓縮檔裡的時間照發行資料夾（tools/release.py 已經換成固定的時間）；壓好之後打開來逐檔核對內容。任何一項不對就刪掉輸出、停止。
"""

import argparse
import datetime as dt
import hashlib
import json
import shutil
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import apk_check

# 下載頁對單一檔案的上限（2 GiB）
LIMIT = 2 * 1024**3


class Fail(Exception):
    pass


def sha256(stream):
    h = hashlib.sha256()
    for block in iter(lambda: stream.read(1 << 20), b""):
        h.update(block)
    return h.hexdigest()


def zip_tree(top, items, dst, stored=False):
    """`items` 是 [(檔案, 在壓縮檔裡的路徑)…]；回傳個數。"""
    method = zipfile.ZIP_STORED if stored else zipfile.ZIP_DEFLATED
    with zipfile.ZipFile(dst, "w", method, compresslevel=None if stored else 9) as z:
        for src, name in items:
            when = dt.datetime.fromtimestamp(src.stat().st_mtime, dt.UTC)
            info = zipfile.ZipInfo(name, max(when, dt.datetime(1980, 1, 1, tzinfo=dt.UTC)).timetuple()[:6])
            info.compress_type = method
            info.external_attr = 0o644 << 16
            with src.open("rb") as f, z.open(info, "w", force_zip64=src.stat().st_size > LIMIT) as out:
                shutil.copyfileobj(f, out, 1 << 20)
    with zipfile.ZipFile(dst) as z:
        if sorted(z.namelist()) != sorted(name for _src, name in items):
            raise Fail(f"{dst.name} 裡的檔案和 {top} 不同")
        for src, name in items:
            with src.open("rb") as a, z.open(name) as b:
                if sha256(a) != sha256(b):
                    raise Fail(f"{dst.name} 裡的 {name} 和原檔不同")
    return len(items)


def program_version(version):
    """這一版的執行檔要寫的版本：0.1.0-alpha.7 → 0.1.0.7。"""
    base, _, pre = version.partition("-")
    return f"{base}.{pre.rsplit('.', 1)[-1] if pre else 0}"


def checked(dist, version, portable):
    """過了閘門的發行資料夾：{相對路徑: 雜湊}。是官方建的、是這一版、現在的內容和過閘門時逐檔相同，才算數。"""
    folder = dist / ("Karastella-portable" if portable else "Karastella")
    report = dist / f"{folder.name}.report.json"
    again = "cargo xtask release --official" + (" --portable" if portable else "")
    if not folder.is_dir() or not report.is_file():
        raise Fail(f"找不到 {folder.name}：先跑 {again}")
    got = json.loads(report.read_text(encoding="utf-8"))
    if not (got.get("official") and bool(got.get("portable")) == portable and got.get("gate") and got.get("sha256")):
        raise Fail(f"{report.name} 不是官方建置的報告，或閘門沒有全過")
    want = program_version(version)
    wrong = {n: v for n, v in got["exe_versions"].items() if str(v) != want}
    if wrong:
        raise Fail(f"{folder.name} 的執行檔不是 {want}：{wrong}")
    now = {}
    for p in sorted(folder.rglob("*")):
        if p.is_file():
            with p.open("rb") as f:
                now[p.relative_to(folder).as_posix()] = sha256(f)
    odd = sorted(n for n in now.keys() | got["sha256"].keys() if now.get(n) != got["sha256"].get(n))
    if odd:
        raise Fail(f"{folder.name} 和過閘門時不同（{len(odd)} 個檔：{'、'.join(odd[:8])}）。重新跑 {again}；要試用時，請先複製到別的資料夾")
    return now


def qt_archives(version):
    """這一版的 Qt 與 Qt for Python 要附的原始碼：{檔名: SHA-256}（tools/sources.json）。"""
    listed = json.loads((ROOT / "tools" / "sources.json").read_text(encoding="utf-8"))["sources"]
    folder = f"/qt-src-{version}/"
    return {x["path"].rpartition("/")[2]: x["sha256"] for x in listed if "distribute" in x["for"] and folder in x.get("path", "")}


def sources(dist, out):
    folders = sorted((dist / "source").glob("qt-*"))
    note = dist / "SOURCE.txt"
    if len(folders) != 1 or not note.is_file():
        raise Fail("找不到隨附程式庫的原始碼（source/qt-<版本>/、SOURCE.txt）：官方建置的最後一步會附上")
    # 授權要求附上的就是這幾個檔：少一個、內容不對都不能公開
    want = qt_archives(folders[0].name.removeprefix("qt-"))
    if not want:
        raise Fail(f"tools/sources.json 沒有 {folders[0].name} 的原始碼")
    for name, digest in sorted(want.items()):
        p = folders[0] / name
        if not p.is_file():
            raise Fail(f"隨附的原始碼少了 {name}")
        with p.open("rb") as f:
            if sha256(f) != digest:
                raise Fail(f"隨附的原始碼 {name} 和官方的不同")
    dst = out / f"Karastella-source-{folders[0].name}.zip"
    items = [(note, note.name), *((p, p.relative_to(dist).as_posix()) for p in sorted(folders[0].iterdir()))]
    zip_tree(dist, items, dst, stored=True)
    return dst


def collect(version, dist, apk=None):
    out = dist / f"assets-{version}"
    if out.exists():
        raise Fail(f"{out} 已經有了")
    setup = dist / f"Karastella-Setup-{version}.exe"
    if not setup.is_file():
        raise Fail(f"找不到 {setup.name}：先跑 cargo xtask release --official")
    installed, portable = checked(dist, version, False), checked(dist, version, True)
    # 可攜標記只在可攜版
    odd = sorted(n for n in installed.keys() | portable.keys() if n != "karastella-portable" and installed.get(n) != portable.get(n))
    if odd:
        raise Fail(f"安裝程式和可攜版不是同一份內容（{len(odd)} 個檔不同：{'、'.join(odd[:8])}）：兩個都重建一次")
    if setup.stat().st_mtime < (dist / "Karastella.report.json").stat().st_mtime:
        raise Fail(f"{setup.name} 比它的發行資料夾舊：重新跑 cargo xtask release --official")
    if apk:
        serial = version.rpartition("-")[2].rpartition(".")[2]
        if "-" not in version or not serial.isdigit():
            raise Fail(f"版本 {version} 沒有發行序號：安裝檔的版本代碼照序號算")
    out.mkdir(parents=True)
    try:
        shutil.copyfile(setup, out / setup.name)
        zipped = out / f"Karastella-portable-{version}.zip"
        folder = dist / "Karastella-portable"
        zip_tree(folder, [(folder / n, f"{folder.name}/{n}") for n in sorted(portable)], zipped)
        files = [out / setup.name, zipped, sources(dist, out)]
        if apk:
            files.append(out / f"Karastella-{version}.apk")
            shutil.copyfile(apk, files[-1])
            # 核對要放上去的那一份，不是來源
            bad, _cert = apk_check.problems(files[-1], version, int(serial))
            if bad:
                raise Fail(f"{apk.name} 不能放上去：" + "；".join(bad))
        lines = []
        for f in files:
            if f.stat().st_size >= LIMIT:
                raise Fail(f"{f.name} 超過下載頁的上限（2 GiB）")
            with f.open("rb") as s:
                lines.append(f"{sha256(s)}  {f.name}\n")
        (out / "SHA256SUMS.txt").write_text("".join(lines), encoding="ascii", newline="\n")
    except BaseException:
        shutil.rmtree(out, ignore_errors=True)
        raise
    return out


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("version")
    ap.add_argument("--dist", default=str(ROOT / "target" / "karastella-release"))
    ap.add_argument("--apk", help="Android 的正式安裝檔（crates/karastella-ui-slint/android/build.sh）")
    a = ap.parse_args(argv)
    try:
        out = collect(a.version, Path(a.dist).resolve(), a.apk and Path(a.apk).resolve())
        if a.apk:
            print("安裝檔的簽章憑證 SHA-256：", apk_check.certificates((out / f"Karastella-{a.version}.apk").read_bytes())[0])
    except Fail as e:
        print(f"✗ {e}", file=sys.stderr)
        return 1
    print((out / "SHA256SUMS.txt").read_text(encoding="ascii"), end="")
    for f in sorted(out.iterdir()):
        print(f"  {f.name}　{f.stat().st_size / 1e6:.1f} MB")
    print(f"✓ 下載頁的檔案在 {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
