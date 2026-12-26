"""介紹網頁（GitHub Pages）：文字（text.py）＋樣式（site.css）＋程式（site.js）＋字型子集＋畫面圖 → 每種語言三頁。

    python -I -B -X utf8 site/build.py [--out target/site] [--assets <tools/release_assets.py 的輸出>]

- 輸出：最上層的 `index.html` 照瀏覽器的語言轉到 `zh-TW/`、`ja/`、`en/`；每種語言有介紹（index）、安裝說明（install）、
  使用手冊（manual，由 tools/manual/build.py 產生）。圖、字型、樣式放在 `assets/`。網頁不載入任何外部的東西。
- 給了 --assets：下載的連結指到這一次發行的檔案，安裝說明列出每個檔的 SHA-256，檔案大小照實際的寫。
  沒給時是草稿：下載的連結指到發行頁。
- 標題的粗明體要先有字型包（`cargo xtask studio` 會備妥 target/fontpack/）；沒有時停止，`--no-fonts` 才略過。
"""

import argparse
import hashlib
import html
import importlib.util
import io
import json
import re
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = "https://github.com/Karastella/karastella"
BASE = "https://karastella.github.io/karastella/"
MANUAL = {"zh": "zh-TW", "ja": "ja", "en": "en"}
SHOTS = ("ch2-5-done.png", "ch2-4-words.png")
SPARK = '<path d="M5 0 6.4 3.6 10 5 6.4 6.4 5 10 3.6 6.4 0 5 3.6 3.6Z"/>'
# 沒有這次發行的檔案時寫的大小（MB）
SIZES = {"setup": 180, "portable": 300, "apk": 165}


class Stop(Exception):
    pass


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


text = load("site_text", HERE / "text.py")
APK_CERT = load("apk_check", ROOT / "tools" / "apk_check.py").RELEASE_CERT
LANGS = text.LANGS
esc = html.escape


class Release:
    """這一次發行的檔案（tools/release_assets.py 收好的資料夾）；沒有時每一項都用預設。"""

    def __init__(self, folder=None):
        self.version, self.sums, self.files = None, [], {}
        if folder is None:
            return
        self.sums = [line.split("  ", 1) for line in (folder / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines() if line]
        for sha, name in self.sums:
            if not (folder / name).is_file():
                raise Stop(f"{folder} 裡沒有 {name}")
            with (folder / name).open("rb") as f:
                if hashlib.file_digest(f, "sha256").hexdigest() != sha:
                    raise Stop(f"{name} 和 SHA256SUMS.txt 寫的不同")
            for kind, pattern in (("setup", r"Karastella-Setup-(.+)\.exe"), ("portable", r"Karastella-portable-(.+)\.zip"), ("apk", r"Karastella-(\d.+)\.apk")):
                if m := re.fullmatch(pattern, name):
                    self.files[kind] = (name, (folder / name).stat().st_size)
                    self.version = m[1]
        if "setup" not in self.files or "portable" not in self.files:
            raise Stop(f"{folder} 裡沒有安裝程式或可攜版")

    def href(self, kind):
        if kind not in self.files:
            return f"{REPO}/releases"
        return f"{REPO}/releases/download/v{self.version}/{self.files[kind][0]}"

    def has_apk(self):
        """草稿照有的樣子出；正式的看這一次有沒有收 Android 的安裝檔。"""
        return not self.files or "apk" in self.files

    def told(self, x):
        """整份文字照這一次發行填好：第一格因此變成空的列、只給 Android 的段落與下載都拿掉。"""
        if isinstance(x, str):
            return self.fill(x)
        if isinstance(x, dict):
            return {k: self.told(v) for k, v in x.items()}
        if not isinstance(x, (list, tuple)):
            return x
        out = []
        for i in x:
            v = self.told(i)
            if isinstance(i, (list, tuple)) and i and isinstance(i[0], str) and not self.has_apk() and (i[0] == "apk" or i[0].endswith(".apk") or not v[0]):
                continue
            out.append(v)
        return type(x)(out)

    def fill(self, s):
        """文字裡的佔位：大小（取整到 5 MB）、安裝程式的檔名、有沒有 Android 版才寫的字。"""
        s = re.sub(r"\{(apk|only):([^{}]*)\}", lambda m: m[2] if (m[1] == "apk") == self.has_apk() else "", s)
        for kind, default in SIZES.items():
            mb = 5 * round(self.files[kind][1] / 5e6) if kind in self.files else default
            s = s.replace(f"{{{kind}_mb}}", str(mb))
        s = s.replace("{apk_cert}", APK_CERT)
        return s.replace("{setup}", self.files["setup"][0] if self.files else "Karastella-Setup-0.1.0-alpha.1.exe")


def icon(uid):
    """軟體圖示；同一頁有好幾個，漸層的名稱要各自不同。"""
    svg = re.sub(r"<!--.*?-->", "", (ROOT / "assets/icons/studio.svg").read_text(encoding="utf-8"), flags=re.DOTALL).replace("<svg ", '<svg aria-hidden="true" ', 1)
    return re.sub(r"url\(#(\w+)\)", rf"url(#{uid}-\1)", re.sub(r'id="(\w+)"', rf'id="{uid}-\1"', svg))


def plain(s):
    return re.sub(r"<[^>]+>", "", s)


def ktv(cls, line, extra, label):
    data = esc(json.dumps(line, ensure_ascii=False, separators=(",", ":")))
    return f"<div class=\"{('ktv ' + cls).strip()}\" data-ktv='{data}' {extra} role=\"img\" aria-label=\"{esc(label)}\"></div>"


def under(**kv):
    """歌詞下面的那一列：下一句或翻譯（沒有的不寫）。"""
    return " ".join(f'data-{k}="{esc(v)}"' for k, v in kv.items() if v)


def table(head, body, cls=""):
    cells = "".join("<tr>" + "".join(f'<td data-l="{h}">{c}</td>' for h, c in zip(head, r, strict=True)) + "</tr>" for r in body)
    return f'<div class="table"><table{cls and f" class={cls}"}><thead><tr>' + "".join(f"<th>{h}</th>" for h in head) + f"</tr></thead><tbody>{cells}</tbody></table></div>"


def doc(blocks, t, release):
    """安裝說明的內容；`sums` 是這一次發行的雜湊值（草稿沒有，整塊略過）。"""
    out = []
    for kind, *a in blocks:
        kind = kind.removesuffix(".apk")
        if kind == "meta":
            out.append(f'<p class="meta">{a[0]}</p>')
        elif kind == "pre":
            out.append(f'<pre tabindex="0"><code>{esc(a[0])}</code></pre>')
        elif kind == "sums":
            if release.sums:
                out.append(table(a[0], [[esc(name), f"<code>{sha}</code>"] for sha, name in release.sums], "sums"))
        elif kind in ("ol", "ul"):
            out.append(f"<{kind}>" + "".join(f"<li>{x}</li>" for x in a[0]) + f"</{kind}>")
        elif kind == "table":
            out.append(table(*a))
        else:
            out.append(f"<{kind}>{a[0]}</{kind}>")
    return "\n    ".join(out)


def bodies(code, t, at, shot, release, uid=""):
    """（介紹, 安裝說明, 頁尾）的 HTML。`at(哪裡, 目前在哪一頁)`＝連結；`shot(檔名)`＝畫面圖的位址；`uid`＝同一個檔放好幾種語言時分開 id。"""
    t = release.told(t)

    def top(part, links):
        nav = "".join(f'<a href="{at(where, part)}">{t[key]}</a>' for where, key in links)
        langs = "".join(f'<a href="{at("lang:" + c, part)}" lang="{o["lang"]}" hreflang="{o["lang"]}"{" aria-current=page" if c == code else ""}>{o["name"]}</a>' for c, o in LANGS.items())
        return f"""<header class="top">
    <a class="brand" href="{at('top', part)}">{icon(f'{code}-{part}')}<span>Karastella</span></a>
    <nav aria-label="{t['nav_label']}">{nav}</nav>
    <nav class="langs" aria-label="{t['lang_label']}">{langs}</nav>
  </header>"""

    here = "home"
    link = f'<a href="{at("install", here)}">{t["install"]}</a>'
    times = (("00:01.50", "00:01.90"), ("00:02.30", "00:02.70"))
    pre = "\n".join(" ".join(f"<i>&lt;{when}&gt;</i><b>{esc(w)}</b>" for when, w in zip(ts, words, strict=True)) for ts, words in zip(times, t["pre"], strict=True))
    rows = [[esc(n), f'<span class="{"yes" if ok else "no"}">{t["yes"] if ok else t["no"]}</span>', esc(use)] for n, ok, use in t["rows"]]
    files = "".join(f'<div class="file"><h3>{esc(n)}</h3><p>{esc(d)}</p><a class="btn" href="{at("file:" + kind, here)}">{t["get"]}</a></div>' for kind, n, d in t["files"])
    home = f"""<div class="night"><div class="wrap">
  {top(here, (('edit', 'nav_edit'), ('desktop', 'nav_desktop'), ('formats', 'nav_formats'), ('get', 'nav_get'), ('manual', 'nav_manual'), ('source', 'nav_source')))}
  <main>
    <div class="hero">
      <h1 data-sing="{esc(t['sing'])}" data-keep="{t['keep']}">{esc(t['sing'].replace('｜', ''))}</h1>
      <p>{esc(t['lead'])}</p>
      <div class="cta"><a class="btn" href="{at('file:setup', here)}">{t['cta']} <small>{t['cta_size']}</small></a><a href="{at('get', here)}">{t['other']}</a></div>
      <p class="note">{esc(t['note'])}</p>
    </div>
    <figure class="scene">
      <svg class="sparkle" style="left:-14px;top:-26px" width="30" height="30" viewBox="0 0 10 10" aria-hidden="true">{SPARK}</svg>
      <svg class="sparkle" style="right:6%;top:-40px" width="20" height="20" viewBox="0 0 10 10" aria-hidden="true">{SPARK}</svg>
      <img class="shot" src="{shot(SHOTS[0])}" width="1280" height="800" alt="{esc(t['shot_done'])}">
      {ktv(t['hero_class'], t['hero_ktv'], under(next=t["hero_next"], tr=t["hero_tr"]), t['hero_label'])}
    </figure>
    <section id="{uid}edit" class="two">
      <div class="text"><h2>{t['edit_h']}</h2><p>{esc(t['edit_p'])}</p><ul>{''.join(f'<li>{esc(x)}</li>' for x in t['edit_li'])}</ul></div>
      <img class="shot" src="{shot(SHOTS[1])}" width="1280" height="800" loading="lazy" alt="{esc(t['shot_words'])}">
    </section>
    <section id="{uid}desktop" class="two flip">
      <div class="text"><h2>{t['desktop_h']}</h2><p>{esc(t['desktop_p'])}</p><div class="players"><span>foobar2000</span><span>AIMP</span><span>Winamp</span><span>VLC</span></div></div>
      <div class="stage">{ktv(t['stage_class'], t['stage_ktv'], under(tr=t["stage_tr"]), t['stage_label'])}</div>
    </section>
    <section id="{uid}formats" class="two">
      <div class="text"><h2>{t['formats_h']}</h2><p>{esc(t['formats_p'])}</p><pre tabindex="0" aria-label="{esc(t['pre_label'])}"><i>[00:01.50]</i>
{pre}</pre></div>
      {table(t['th'], rows, 'stack')}
    </section>
    <section class="quiet"><h2>{t['quiet_h']}</h2><p>{esc(t['quiet_p'])}</p></section>
  </main>
</div></div>
<div class="get" id="{uid}get"><div class="wrap">
  <h2>{t['get_h']}</h2>
  <div class="files">{files}</div>
  <div class="before"><h3>{t['before_h']}</h3><p>{esc(t['before_p']).replace('{link}', link)}</p></div>
</div></div>"""
    install = f"""<div class="paper"><div class="wrap">
  {top('install', (('top', 'nav_home'), ('get', 'nav_get'), ('manual', 'nav_manual'), ('source', 'nav_source')))}
  <main class="doc">
    <h1>{t['install'][0].upper() + t['install'][1:]}</h1>
    {doc(t['doc'], t, release)}
  </main>
</div></div>"""

    def foot(part):
        links = "".join(f'<a href="{at(where, part)}">{label}</a>' for where, label in zip(("source", "manual", "privacy", "notices", "changelog"), t["foot"], strict=True))
        return f'<footer><div class="wrap"><p>{t["license"]}</p>{links}</div></footer>'

    return home, install, foot


# ---- 字型：標題、歌詞與品牌用到的字 ----
def used(t):
    lines = [t["hero_next"], t["hero_tr"], t["stage_tr"], t["sing"], t["install"], t["install"].upper()]
    lines += [t[k] for k in t if k.endswith("_h") and k != "before_h"] + [b[1] for b in t["doc"] if b[0].startswith("h2")]
    cells = [w for line in (t["hero_ktv"], t["stage_ktv"]) for unit in line for w in unit if isinstance(w, str)] + [w for row in t["pre"] for w in row]
    return set("Karastella " + "".join(plain(x) for x in lines + cells))


def fonts(pack):
    """（中文與英文的粗明體, 日文的粗明體）的 woff：只留用到的字。"""
    from fontTools import subset
    from fontTools.ttLib import TTCollection, TTFont
    from fontTools.varLib import instancer

    def cut(font, chars):
        s = subset.Subsetter(subset.Options(flavor="woff", layout_features=["*"], notdef_outline=True, name_IDs=[0, 1, 2, 13, 14]))
        s.populate(unicodes={ord(c) for c in chars if ord(c) > 31})
        s.subset(font)
        if "fvar" in font:
            font = instancer.instantiateVariableFont(font, {"wght": 900})
        font.flavor = "woff"
        out = io.BytesIO()
        font.save(out)
        return out.getvalue()

    sung = {c for t in LANGS.values() for k in ("hero", "stage") if t[f"{k}_class"] == "jp" for u in t[f"{k}_ktv"] for w in u if isinstance(w, str) for c in w}
    faces = TTCollection(pack / "GenYoMin2-H.ttc", lazy=True).fonts
    japanese = next(f for f in faces if "JP" in f["name"].getDebugName(1) or "PJP" in (f["name"].getDebugName(6) or ""))
    return cut(TTFont(pack / "ShangguSerifTC-VF.otf", lazy=True), used(LANGS["zh"]) | used(LANGS["en"])), cut(japanese, used(LANGS["ja"]) | sung)


FACES = ("Karastella Serif", "Karastella Mincho")


def face(name, src):
    return f'@font-face{{font-family:"{name}";src:url({src}) format("woff");font-weight:900;font-display:swap}}\n'


def page(code, t, title, path, body):
    """一個網頁：各語言的對照與搜尋引擎、社群網站要的資料都寫好。"""
    others = "".join(f'<link rel="alternate" hreflang="{o["lang"]}" href="{BASE}{MANUAL[c]}/{path}">' for c, o in LANGS.items())
    return f"""<!DOCTYPE html>
<html lang="{t['lang']}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)}</title>
<meta name="description" content="{esc(t['lead'])}">
<link rel="canonical" href="{BASE}{MANUAL[code]}/{path}">{others}<link rel="alternate" hreflang="x-default" href="{BASE}">
<meta property="og:type" content="website"><meta property="og:title" content="{esc(title)}"><meta property="og:description" content="{esc(t['lead'])}">
<meta property="og:url" content="{BASE}{MANUAL[code]}/{path}"><meta property="og:image" content="{BASE}assets/{code}-{SHOTS[0]}">
<link rel="icon" href="../assets/icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="../assets/site.css">
</head>
<body>
{body}
<script src="../assets/site.js"></script>
</body>
</html>
"""


def links(code, release):
    """每種語言一個資料夾時的連結。"""
    fixed = {
        "source": REPO, "manual": "manual.html", "privacy": "manual.html#ch-21", "notices": f"{REPO}#" + ("授權" if code == "zh" else "license"),
        "changelog": f"{REPO}/blob/master/release/CHANGELOG.md",
    }

    def at(where, part):
        kind, _, rest = where.partition(":")
        if kind == "lang":
            return f"../{MANUAL[rest]}/" + ("install.html" if part == "install" else "")
        if kind == "file":
            return release.href(rest)
        if where in fixed:
            return fixed[where]
        if where == "install":
            return "install.html"
        return ("" if part == "home" else "./") + ("#" + where if where != "top" else "" if part != "home" else "./")

    return at


CHOOSE = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Karastella</title>
<link rel="icon" href="assets/icon.svg" type="image/svg+xml">
<script>
const want = (navigator.languages || [navigator.language || '']).map(l => l.slice(0, 2).toLowerCase()), have = %s;
location.replace((have[want.find(l => have[l])] || have.en) + '/' + location.hash);
</script>
<style>body{margin:0;min-height:100vh;display:grid;place-content:center;gap:14px;background:#0f1230;color:#fff4d6;font:20px/1.8 system-ui,sans-serif;text-align:center}a{color:inherit}</style>
</head>
<body><strong>Karastella</strong>%s</body>
</html>
"""


def build(out, release, pack):
    manual = load("manual_build", ROOT / "tools" / "manual" / "build.py")
    if out.exists():
        # 只清自己產生過的資料夾。放網頁的 git 資料夾也有 .nojekyll：整個刪掉會連版本紀錄一起不見
        if not (out / ".nojekyll").is_file() or (out / ".git").exists():
            raise Stop(f"{out} 不是這支工具產生的資料夾")
        shutil.rmtree(out)
    assets = out / "assets"
    assets.mkdir(parents=True)
    # 有這個檔，GitHub Pages 就照原樣放、不經過 Jekyll
    (out / ".nojekyll").write_bytes(b"")
    css = (HERE / "site.css").read_text(encoding="utf-8")
    if pack:
        for name, data in zip(FACES, fonts(pack), strict=True):
            file = name.lower().replace(" ", "-") + ".woff"
            (assets / file).write_bytes(data)
            css = face(name, file) + css
    (assets / "site.css").write_text(css, encoding="utf-8", newline="\n")
    shutil.copyfile(HERE / "site.js", assets / "site.js")
    shutil.copyfile(ROOT / "assets/icons/studio.svg", assets / "icon.svg")
    for code, t in LANGS.items():
        folder = out / MANUAL[code]
        folder.mkdir()
        for name in SHOTS:
            shutil.copyfile(ROOT / "docs/manual/images" / MANUAL[code] / name, assets / f"{code}-{name}")
        home, install, foot = bodies(code, t, links(code, release), lambda name, c=code: f"../assets/{c}-{name}", release)
        heading = t["install"][0].upper() + t["install"][1:]
        for path, title, body, part in (("", t["title"], home, "home"), ("install.html", f"{heading} — Karastella", install, "install")):
            (folder / (path or "index.html")).write_text(page(code, t, title, path, body + "\n" + foot(part)), encoding="utf-8", newline="\n")
        (folder / "manual.html").write_text(manual.build(MANUAL[code]), encoding="utf-8", newline="\n")
    names = "".join(f'<a href="{MANUAL[c]}/" lang="{t["lang"]}">{t["name"]}</a>' for c, t in LANGS.items())
    (out / "index.html").write_text(CHOOSE % (json.dumps(MANUAL), names), encoding="utf-8", newline="\n")
    check(out)
    return sum(1 for p in out.rglob("*") if p.is_file())


def check(out):
    """產生完核對：標籤成對、自己的連結都指得到、不載入外部的東西、沒有沒換掉的佔位。"""
    ids = {}
    pages = sorted(out.rglob("*.html"))
    for p in pages:
        s = p.read_text(encoding="utf-8")
        ids[p] = set(re.findall(r'\sid="([^"]+)"', s))
        name = p.relative_to(out).as_posix()
        for tag in ("div", "section", "ul", "ol", "li", "table", "tr", "td", "nav", "a", "h1", "h2", "h3", "p", "figure"):
            opened, closed = len(re.findall(rf"<{tag}[\s>]", s)), s.count(f"</{tag}>")
            if opened != closed:
                raise Stop(f"{name}：<{tag}> {opened} 個、</{tag}> {closed} 個")
        if hole := re.search(r"\{(?:setup|portable|apk|only|link)\w*[:}]", s):
            raise Stop(f"{name}：沒有換掉的佔位 {hole[0]}")
    for p in pages:
        s = p.read_text(encoding="utf-8")
        name = p.relative_to(out).as_posix()
        for src in re.findall(r'<(?:script|img|iframe|source)[^>]*\ssrc="([^"]+)"', s) + re.findall(r'<link rel="(?:stylesheet|icon)" href="([^"]+)"', s):
            if src.startswith("data:"):
                continue
            if "://" in src or not (p.parent / src).resolve().is_file():
                raise Stop(f"{name}：載入不到或在外面的 {src[:120]}")
        for href in re.findall(r'<a [^>]*href="([^"]+)"', s):
            if "://" in href:
                continue
            file, _, part = html.unescape(href).partition("#")
            target = (p.parent / file).resolve() if file else p
            if target.is_dir():
                target /= "index.html"
            if target not in ids or (part and part not in ids[target]):
                raise Stop(f"{name}：指不到的連結 {href}")


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "target" / "site"))
    ap.add_argument("--assets", help="tools/release_assets.py 的輸出資料夾")
    ap.add_argument("--no-fonts", action="store_true")
    a = ap.parse_args(argv)
    pack = None if a.no_fonts else ROOT / "target" / "fontpack" / "mincho"
    try:
        if pack and not (pack / "manifest.json").is_file():
            raise Stop("沒有字型包：先跑 cargo xtask studio，或加 --no-fonts")
        n = build(Path(a.out).resolve(), Release(a.assets and Path(a.assets).resolve()), pack)
    except Stop as e:
        print(f"✗ {e}", file=sys.stderr)
        return 1
    print(f"✓ {n} 個檔：{Path(a.out).resolve()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
