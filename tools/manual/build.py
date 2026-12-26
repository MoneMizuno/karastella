"""使用手冊：docs/manual 的 Markdown → 一種語言一個 HTML 檔（圖與樣式都包在裡面，不需要網路）。

用法：python -I -B -X utf8 tools/manual/build.py [語言；預設全部] [--out 資料夾] [--unofficial]
- 章節的順序與分部寫在 docs/manual/manual.json；檔名的章號要和順序相同。
- 只收手冊用到的寫法（GitHub 的網頁也讀得對）：標題、段落、編號與項目清單（可巢狀）、表格、程式碼區塊、
  `> [!NOTE]`／`[!TIP]`／`[!WARNING]` 提示框（下一行整行粗體的話是標題）、單獨一行的圖、粗體、行內程式碼、連結、`<kbd>`。
  認不得的寫法、不存在的圖或章節一律停止，不輸出有問題的網頁。
- 內文寫官方名稱；`--unofficial` 換成非官方建置的名稱（docs/design/branding.md §2），行內程式碼裡的不換。
"""

import argparse
import base64
import html
import json
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "docs" / "manual"
LANGS = ("zh-TW", "en", "ja")
# 非官方建置的名稱（先比長的；講整個產品時用編輯器的名稱，和程式裡的句子相同）
NEUTRAL = (("Karastella｜歌籟史黛菈", "Lyric Studio"), ("Karastella Studio", "Lyric Studio"), ("Karastella Lyrics", "Desktop Lyrics"), ("Karastella", "Lyric Studio"))
CALLOUT = {
    "zh-TW": {"NOTE": "注意", "TIP": "提示", "WARNING": "重要"},
    "ja": {"NOTE": "メモ", "TIP": "ヒント", "WARNING": "重要"},
    "en": {"NOTE": "Note", "TIP": "Tip", "WARNING": "Important"},
    "ko": {"NOTE": "참고", "TIP": "팁", "WARNING": "중요"},
}
UI = {
    "zh-TW": {"toc": "目錄", "search": "搜尋手冊", "none": "沒有符合的內容", "prev": "上一章", "next": "下一章", "fig": "圖", "ch": "第 {0} 章"},
    "ja": {"toc": "目次", "search": "マニュアルを検索", "none": "一致する内容はありません", "prev": "前の章", "next": "次の章", "fig": "図", "ch": "第 {0} 章"},
    "en": {"toc": "Contents", "search": "Search the manual", "none": "No matches", "prev": "Previous", "next": "Next", "fig": "Figure", "ch": "Chapter {0}"},
    "ko": {"toc": "목차", "search": "설명서 검색", "none": "일치하는 내용이 없습니다", "prev": "이전 장", "next": "다음 장", "fig": "그림", "ch": "제 {0} 장"},
}


class Stop(Exception):
    pass


class Page:
    """一章：把 Markdown 變成 HTML，順便記下標題（目錄與搜尋用）與圖的編號。"""

    def __init__(self, path, lang, number, rename):
        self.path, self.lang, self.number, self.rename = path, lang, number, rename
        self.figures = 0
        self.heads = []
        self.title = ""
        self.lines = path.read_text(encoding="utf-8").replace("\r\n", "\n").split("\n")

    def stop(self, i, why):
        raise Stop(f"{self.path.name}:{i + 1}：{why}")

    # ---- 行內 ----
    def inline(self, s):
        out, i = [], 0
        while i < len(s):
            if s[i] == "`":
                j = s.index("`", i + 1)
                out.append(f"<code>{html.escape(s[i + 1:j], quote=False)}</code>")
                i = j + 1
            elif s.startswith("**", i):
                j = s.index("**", i + 2)
                body = s[i + 2 : j]
                cls = ' class="menu"' if "▸" in body else ""
                out.append(f"<b{cls}>{self.inline(body)}</b>")
                i = j + 2
            elif s.startswith("<kbd>", i):
                j = s.index("</kbd>", i)
                out.append(f"<kbd>{html.escape(s[i + 5:j], quote=False)}</kbd>")
                i = j + 6
            elif s[i] == "[" and (m := re.match(r"\[([^\]]+)\]\(([^)\s]+)\)", s[i:])):
                href = m[2]
                if m2 := re.match(r"(\d\d)-[\w-]+\.md(?:#(.+))?$", href):
                    if not (self.path.parent / href.split("#")[0]).is_file():
                        raise Stop(f"{self.path.name}：連到不存在的章：{href}")
                    href = f"#@{m2[1]}:{m2[2]}" if m2[2] else f"#ch-{m2[1]}"
                elif href.startswith("#"):
                    href = f"#@{self.number:02}:{href[1:]}"
                elif not href.startswith("https://"):
                    raise Stop(f"{self.path.name}：連結只能連到本手冊的章節或 https：{href}")
                out.append(f'<a href="{html.escape(href)}">{self.inline(m[1])}</a>')
                i += m.end()
            elif m := re.match(r"\{[a-z]+\}", s[i:]):
                raise Stop(f"{self.path.name}：名稱的佔位要寫成真的名稱：{m[0]}")
            elif s[i] == "<":
                raise Stop(f"{self.path.name}：不收這種 HTML：{s[i:i + 30]}")
            else:
                # 一段普通的字：到下一個可能是標記的字元為止
                j = i + 1
                while j < len(s) and s[j] not in "`*<[{":
                    j += 1
                out.append(html.escape(self.rename(s[i:j]), quote=False))
                i = j
        return "".join(out)

    def slug(self, text):
        base = re.sub(r"[^\w一-鿿぀-ヿ가-힣-]+", "-", re.sub(r"<[^>]+>|[`*]", "", text)).strip("-").lower()
        s = f"c{self.number:02}-{base}"
        n = sum(1 for h in self.heads if h[1] == s or h[1].startswith(s + "~"))
        return f"{s}~{n + 1}" if n else s

    def figure(self, i, m):
        self.figures += 1
        alt, name, cap = m[1], m[2], m[3] or ""
        no = f"{self.number}-{self.figures}"
        p = (self.path.parent / name).resolve()
        if not p.is_file():
            self.stop(i, f"圖不在：{name}")
        data = p.read_bytes()
        w, h = struct.unpack(">II", data[16:24])
        alt = html.escape(self.rename(alt))
        pic = f'<img src="data:image/png;base64,{base64.b64encode(data).decode()}" alt="{alt}" width="{w}" height="{h}" loading="lazy">'
        return f'<figure id="fig-{no}">{pic}<figcaption><b>{UI[self.lang]["fig"]} {no}</b>　{self.inline(cap)}</figcaption></figure>'

    # ---- 區塊 ----
    def blocks(self, lo, hi, indent=0):
        out, i = [], lo
        L = self.lines
        pad = " " * indent

        def text(k):
            s = L[k]
            if s.strip() and not s.startswith(pad):
                self.stop(k, "縮排不對")
            return s[indent:]

        while i < hi:
            s = text(i) if L[i].strip() else ""
            if not s.strip():
                i += 1
                continue
            if m := re.match(r"(#{1,3}) (.+)$", s):
                n, t = len(m[1]), m[2].strip()
                if n == 1:
                    self.title = self.rename(t)
                    out.append(f"<h1>{self.inline(t)}</h1>")
                else:
                    sid = self.slug(t)
                    self.heads.append((n, sid, self.rename(re.sub(r"<[^>]+>|[`*]", "", t))))
                    out.append(f'<h{n} id="{sid}">{self.inline(t)}</h{n}>')
                i += 1
            elif s.startswith("```"):
                j = i + 1
                while j < hi and not text(j).startswith("```"):
                    j += 1
                if j >= hi:
                    self.stop(i, "程式碼區塊沒有結尾")
                body = "\n".join(L[k][indent:] for k in range(i + 1, j))
                out.append(f"<pre>{html.escape(body, quote=False)}</pre>")
                i = j + 1
            elif m := re.match(r'!\[([^\]]*)\]\(([^)\s]+)(?: "([^"]*)")?\)$', s.strip()):
                out.append(self.figure(i, m))
                i += 1
            elif s.startswith("> "):
                j = i
                while j < hi and L[j].strip() and text(j).startswith(">"):
                    j += 1
                m = re.match(r"> \[!(NOTE|TIP|WARNING)\]$", s)
                if not m:
                    self.stop(i, "引用只用來做提示框：> [!NOTE]、[!TIP]、[!WARNING]")
                inner = [re.sub(r"^> ?", "", text(k)) for k in range(i + 1, j)]
                head = CALLOUT[self.lang][m[1]]
                if inner and (b := re.match(r"\*\*([^*]+)\*\*$", inner[0])):
                    head, inner = b[1], inner[1:]
                sub = Page.__new__(Page)
                sub.__dict__.update(self.__dict__)
                sub.lines = inner
                body = sub.blocks(0, len(inner))
                self.figures = sub.figures
                out.append(f'<div class="note {m[1].lower()}"><b>{self.inline(head)}</b>{body}</div>')
                i = j
            elif s.startswith("|"):
                j = i
                while j < hi and L[j].strip() and text(j).startswith("|"):
                    j += 1
                rows = [[c.strip() for c in re.split(r"(?<!\\)\|", text(k).strip().strip("|"))] for k in range(i, j)]
                if len(rows) < 3 or not all(re.match(r":?-+:?$", c) for c in rows[1]):
                    self.stop(i, "表格少了標題列或分隔列")
                if any(len(r) != len(rows[0]) for r in rows):
                    self.stop(i, "表格每一列的欄數不同")
                cell = lambda t, c: f"<{t}>{self.inline(c.replace(chr(92) + '|', '|'))}</{t}>"
                out.append(
                    '<div class="table"><table><thead><tr>' + "".join(cell("th", c) for c in rows[0]) + "</tr></thead><tbody>"
                    + "".join("<tr>" + "".join(cell("td", c) for c in r) + "</tr>" for r in rows[2:]) + "</tbody></table></div>"
                )
                i = j
            elif m := re.match(r"(\d+\.|-) ", s):
                kind = "ul" if m[1] == "-" else "ol"
                items = []
                while i < hi:
                    s = text(i) if L[i].strip() else ""
                    m = re.match(r"(\d+\.|-) ", s)
                    if not m or (m[1] == "-") != (kind == "ul"):
                        break
                    step = m.end()
                    j = i + 1
                    # 這一項的內容：後面縮排更深的行，與夾在中間的空行
                    while j < hi and (not L[j].strip() or L[j].startswith(pad + " " * step)):
                        j += 1
                    while j > i + 1 and not L[j - 1].strip():
                        j -= 1
                    first = self.inline(s[step:])
                    rest = self.blocks(i + 1, j, indent + step) if j > i + 1 else ""
                    items.append(f"<li>{first}{rest}</li>")
                    i = j
                    k = i
                    while k < hi and not L[k].strip():
                        k += 1
                    nxt = re.match(r"(\d+\.|-) ", text(k)) if k < hi and L[k].startswith(pad) else None
                    if nxt and (nxt[1] == "-") == (kind == "ul"):
                        i = k
                    else:
                        break
                out.append(f"<{kind}>{''.join(items)}</{kind}>")
            else:
                j = i
                part = []
                while j < hi and L[j].strip() and not re.match(r"(#{1,3} |```|> |\||\d+\. |- |!\[)", text(j)):
                    part.append(text(j).strip())
                    j += 1
                if not part:
                    self.stop(i, f"認不得的寫法：{s[:40]}")
                out.append(f"<p>{self.inline(' '.join(part) if self.lang == 'en' else ''.join(part))}</p>")
                i = j
        return "".join(out)

    def render(self):
        body = self.blocks(0, len(self.lines))
        if not self.title:
            raise Stop(f"{self.path.name}：沒有標題（# 開頭的那一行）")
        return body


CSS = (Path(__file__).resolve().parent / "manual.css").read_text(encoding="utf-8")
JS = (Path(__file__).resolve().parent / "manual.js").read_text(encoding="utf-8")


def anchor(text):
    """GitHub 網頁上標題的錨點。"""
    return re.sub(r"[^\w\- ]", "", text.strip().lower()).replace(" ", "-")


def build(lang, unofficial=False):
    def rename(t):
        for a, b in NEUTRAL if unofficial else ():
            t = t.replace(a, b)
        return t

    book = json.loads((SRC / "manual.json").read_text(encoding="utf-8"))
    ui = UI[lang]
    toc, chapters, anchors = [], [], {}
    n = 0
    for part in book["parts"]:
        toc.append(f'<p>{html.escape(part["title"][lang])}</p><ol>')
        for stem in part["chapters"]:
            n += 1
            if int(stem[:2]) != n:
                raise Stop(f"manual.json：第 {n} 章的檔名是 {stem}")
            page = Page(SRC / lang / f"{stem}.md", lang, n, rename)
            body = page.render()
            for _lv, sid, t in page.heads:
                anchors.setdefault(f"{n:02}:{anchor(t)}", sid)
            subs = "".join(f'<li><a href="#{sid}">{html.escape(t)}</a></li>' for lv, sid, t in page.heads if lv == 2)
            toc.append(f'<li><a href="#ch-{n:02}" data-ch="{n:02}"><span>{n}</span>{html.escape(page.title)}</a><ol>{subs}</ol></li>')
            chapters.append((n, page.title, body))
        toc.append("</ol>")
    listed = {stem for part in book["parts"] for stem in part["chapters"]}
    if extra := sorted(p.name for p in (SRC / lang).glob("*.md") if p.stem not in listed):
        raise Stop(f"沒有列在 manual.json 的章：{'、'.join(extra)}")
    secs = []
    for k, (n, title, body) in enumerate(chapters):
        prev = f'<a href="#ch-{chapters[k - 1][0]:02}">← {html.escape(chapters[k - 1][1])}</a>' if k else "<span></span>"
        nxt = f'<a href="#ch-{chapters[k + 1][0]:02}">{html.escape(chapters[k + 1][1])} →</a>' if k + 1 < len(chapters) else "<span></span>"
        secs.append(f'<section class="chapter" id="ch-{n:02}"><p class="no">{ui["ch"].format(n)}</p>{body}<nav class="turn">{prev}{nxt}</nav></section>')
    title = rename(book["title"][lang])
    page = f"""<!doctype html>
<html lang="{'zh-Hant-TW' if lang == 'zh-TW' else lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(title)}</title>
<style>{CSS}</style>
</head>
<body>
<header class="top"><strong>{html.escape(title)}</strong><span>{html.escape(book['note'][lang])}</span></header>
<div class="shell">
<nav class="toc" aria-label="{ui['toc']}"><details open><summary>{ui['toc']}</summary>
<input type="search" id="q" placeholder="{ui['search']}" aria-label="{ui['search']}"><ul id="hits" hidden data-none="{ui['none']}"></ul>
<div id="tree">{''.join(toc)}</div></details></nav>
<main>{''.join(secs)}</main>
</div>
<script>{JS}</script>
</body>
</html>
"""
    # 頁內的錨點（#@章:標題）換成這一頁的編號
    def resolve(m):
        if (key := html.unescape(m[1])) not in anchors:
            raise Stop(f"沒有這個標題：{key}")
        return f'href="#{anchors[key]}"'

    page = re.sub(r'href="#@([^"]+)"', resolve, page)
    for t in ("ol", "ul", "li", "p", "div", "figure", "table", "tr", "td", "section", "nav", "b", "kbd", "code"):
        a, b = len(re.findall(rf"<{t}[ >]", page)), page.count(f"</{t}>")
        if a != b:
            raise Stop(f"標籤不成對：<{t}> {a}、</{t}> {b}")
    # 內部連結都要指得到
    ids = set(re.findall(r' id="([^"]+)"', page))
    for h in re.findall(r'href="#([^"]+)"', page):
        if html.unescape(h) not in ids:
            raise Stop(f"內部連結指不到：#{h}")
    return page


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("lang", nargs="*", choices=[*LANGS, []], default=[])
    ap.add_argument("--out", default=str(ROOT / "target" / "manual"))
    ap.add_argument("--unofficial", action="store_true")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    for lang in a.lang or LANGS:
        try:
            page = build(lang, a.unofficial)
        except Stop as e:
            sys.exit(f"停：{e}")
        p = out / f"{lang}.html"
        p.write_text(page, encoding="utf-8", newline="\n")
        print(f"{p}　{p.stat().st_size / 1024:.0f} KB")


if __name__ == "__main__":
    main()
