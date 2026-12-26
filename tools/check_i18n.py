"""四語（繁中原文＋日、英、韓）翻譯的完整性檢查（diagnostics §4.1；cargo xtask check 的 i18n 一項）。

1. 原始碼（apps/）：`translate(...)` 的情境與原文都是字串常數，lupdate 才抓得到；選單目錄另要第三個參數（區分註記）
   是字串常數。不用 `tr()`、`self.tr()`（情境會落到空白或類別名稱）。
2. `.ts`：沒有未完成或空白的譯文；要分單複數的，每一形都有。
3. 參數：介面字串的 `{…}` 譯文與原文相同；代碼的句子（`代碼`、`代碼#選句參數=值`）用到的 `{…}` 正好是那個代碼的
   句中參數，短名（`代碼#label`）沒有參數。產品名稱的佔位 `{app}`、`{studio}`、`{lyrics}`（docs/design/branding.md；
   翻譯函式代入）不是參數：代碼的句子比對時不算它們，但每種語言用到的個數要和繁中那一份相同。
4. 助記符：原文有就恰好一個（`&` 後面是英數字；`&&` 是字面的 &），原文沒有就沒有；選單與帶助記符的按鈕，原文有「…」
   譯文也要有（訊息句裡的省略號照各語言習慣）。
5. 選單目錄（karastella_studio.menus；桌面歌詞的 karastella_lyrics.menus 的 L1、L2）：ID 不重複；三語各自在同一層
   （選單列、每個子選單、右鍵專用的那一組）助記符不重複（不分大小寫）；動態子選單的內容由程式填，不在這裡。

6. Studio Rust 版的指令表 `crates/karastella-ui-slint/src/studio_menus_data.rs` 是照選單目錄重新產生的最新版。
7. Rust 版畫面用到的字（`.rs` 的 `tc`、`tf`、`tn` 與各檔的短名、`.slint` 的 `@tr`）都登記在 `src/tr_*.rs`：沒登記的查不到
   翻譯，切成別的語言時會冒出中文。寫在 `match`、陣列裡再交給短名的字看不出情境：正式版有翻譯的原文只要出現在程式裡，
   就要有登記（印到主控台的除外）。沒經過翻譯函式就放到畫面上的字也算錯。
8. 手機版設定頁（`settings_rows_android.rs`）照原文拿掉的說明，在電腦版的設定頁（`settings_ui.rs`）找得到：電腦版改了字、
   這裡沒跟著改時，手機上會留著用不到的說明。
9. 英文的數量：寫成「Files: {0}」，或用分單複數的譯文；「{0} files」、「file(s)」只有一個時不合文法。上限這種一定不只一個的除外。

用法：python -I -B -X utf8 tools/check_i18n.py [根目錄]；有問題時結束碼 1。
"""

import ast
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
TS = ROOT / "apps" / "i18n"
LANGS = {"zh_TW": "繁中", "ja": "日文", "en": "英文", "ko": "韓文"}
PLACEHOLDER = re.compile(r"\{([a-z0-9_]*)\}")
MNEMONIC = re.compile(r"&(?!&)(.)")

problems = []


def problem(text):
    problems.append(text)


def load(path):
    """.ts → {(情境, 原文, 區分註記): (是否完成, [譯文…], 是否分單複數)}"""
    out = {}
    root = ET.parse(path).getroot()
    for ctx in root.iter("context"):
        name = ctx.findtext("name") or ""
        for m in ctx.iter("message"):
            source = m.findtext("source") or ""
            comment = m.findtext("comment")
            tr = m.find("translation")
            numerus = m.get("numerus") == "yes"
            forms = [f.text or "" for f in tr.iter("numerusform")] if numerus else [tr.text or ""]
            done = tr.get("type") not in ("unfinished", "obsolete", "vanished") and all(forms)
            out[(name, source, comment)] = (done, forms, numerus)
    return out


def mnemonics(text):
    return MNEMONIC.findall(text)


def check_sources():
    for path in sorted((ROOT / "apps").rglob("*.py")):
        rel = path.relative_to(ROOT).as_posix()
        if "/tests/" in rel or rel.endswith(("karastella_qt/i18n.py", "karastella_qt/codes_table.py")):
            continue
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=rel)
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call):
                continue
            f = node.func
            name = f.id if isinstance(f, ast.Name) else f.attr if isinstance(f, ast.Attribute) else None
            if name == "tr":
                problem(f"{rel}:{node.lineno}：用 translate(\"情境\", \"原文\")，不用 tr()")
            if name != "translate":
                continue
            literal = [isinstance(a, ast.Constant) and isinstance(a.value, str) for a in node.args[:2]]
            if len(literal) < 2 or not all(literal):
                problem(f"{rel}:{node.lineno}：translate 的情境與原文要是字串常數（lupdate 才抓得到）")
                continue
            if node.args[0].value == "Menu" and not (len(node.args) >= 3 and isinstance(node.args[2], ast.Constant)):
                problem(f"{rel}:{node.lineno}：選單目錄的 translate 要帶指令 ID 當區分註記")


def check_finished(label, msgs):
    for (ctx, source, comment), (done, _forms, _n) in msgs.items():
        if not done:
            where = f"{ctx}／{source}" + (f"（{comment}）" if comment else "")
            problem(f"{label}：還沒翻：{where}")


def check_ui(lang, msgs):
    for (ctx, source, comment), (done, forms, numerus) in msgs.items():
        if not done:
            continue
        where = f"ui_{lang}.ts {ctx}／{source}" + (f"（{comment}）" if comment else "")
        want = sorted(PLACEHOLDER.findall(source))
        src_m = mnemonics(source)
        if lang == "en" and not numerus:
            check_counts(where, source, forms[0])
        for t in forms:
            if sorted(PLACEHOLDER.findall(t)) != want:
                problem(f"{where}：參數和原文不同（譯文「{t}」）")
            got = mnemonics(t)
            if len(src_m) != len(got) or len(got) > 1:
                problem(f"{where}：助記符的個數和原文不同（譯文「{t}」）")
            elif got and not got[0].isascii() or got and not got[0].isalnum():
                problem(f"{where}：助記符要是英數字（譯文「{t}」）")
            # 「…」表示先開對話框（studio-ui §2.1）：只管選單與帶助記符的按鈕，訊息句裡的省略號照各語言習慣
            if (ctx == "Menu" or src_m) and ("…" in source) != ("…" in t):
                problem(f"{where}：「…」要和原文一致（譯文「{t}」）")


COUNTED = re.compile(
    r"\{\d\} +(?!has\b|is\b)(?:[A-Za-z-]+ +){0,3}(?:albums|artists|changes|characters|entries|errors|fields|files|folders|genres|groups|items|kinds|layers"
    r"|lines|matches|notes|paths|places|points|problems|profiles|ranges|readings|sections|settings|shortcuts|songs|spots|stops|taps|times"
    r"|tracks|units|values|versions|warnings)\b|\w\(s\)"
)
# 數字一定大於一的：上限、只列前幾個
MANY = re.compile("最多|上限|只列出前")


def check_counts(where, source, english):
    if COUNTED.search(english) and not MANY.search(source):
        problem(f"{where}：只有一個時不合文法，寫成「名稱: {{0}}」或分單複數（譯文「{english}」）")


BRAND = ("app", "studio", "lyrics")


def app_count(text):
    found = PLACEHOLDER.findall(text)
    return tuple(found.count(b) for b in BRAND)


def check_codes(lang, msgs, zh=None):
    sys.path.insert(0, str(ROOT / "apps"))
    from karastella_qt.codes_table import CODES

    seen = set()
    for code, (_cat, _sev, args, select, values) in CODES.items():
        want = sorted(a[0] for a in args if a[2])
        keys = [(code, want), (f"{code}#label", [])]
        keys += [(f"{code}#{select}={v}", want) for v in values]
        for key, params in keys:
            seen.add(key)
            entry = msgs.get(("Codes", key, None))
            if entry is None:
                problem(f"codes_{lang}.ts：少了 {key}（跑 cargo xtask i18n）")
                continue
            done, forms, _n = entry
            if not done:
                continue
            for t in forms:
                got = sorted(p for p in PLACEHOLDER.findall(t) if p not in BRAND)
                base = zh.get(("Codes", key, None)) if zh is not None else None
                if base and base[1] and app_count(t) != app_count(base[1][0]):
                    problem(f"codes_{lang}.ts {key}：產品名稱的佔位個數和繁中不同（「{t}」）")
                if got != params:
                    problem(f"codes_{lang}.ts {key}：參數應是 {params or '（沒有）'}，譯文用了 {got}（「{t}」）")
                if "&" in t.replace("&&", ""):
                    problem(f"codes_{lang}.ts {key}：句子不帶助記符")
    for ctx, key, _c in msgs:
        if ctx == "Codes" and key not in seen:
            problem(f"codes_{lang}.ts：{key} 不在代碼表裡（跑 cargo xtask i18n）")


def check_menus(ui):
    sys.path.insert(0, str(ROOT / "apps"))
    from karastella_lyrics import menus as lyrics_menus
    from karastella_studio import menus

    def studio(translate):
        top = menus.catalog(translate)
        return top, [("選單列", list(top)), ("右鍵專用", list(menus.context_only(translate)))]

    def lyrics(translate):
        l1, l2 = lyrics_menus.l1(translate), lyrics_menus.l2(translate)
        return l1, [("L1", [n for n in l1 if n is not None]), ("L2", [n for n in l2 if n is not None])]

    check_catalog(ui, studio, menus.Menu)
    check_catalog(ui, lyrics, menus.Menu)


def check_catalog(ui, make, menu_type):
    ids = []
    for lang in ["zh_TW", *ui]:
        def translate(ctx, text, dis=None, n=-1, lang=lang):
            if lang == "zh_TW":
                return text
            entry = ui[lang].get((ctx, text, dis))
            return entry[1][0] if entry and entry[0] else text

        top, groups = make(translate)
        stack = [n for n in top if isinstance(n, menu_type)]
        while stack:
            m = stack.pop()
            groups.append((m.id, [c for c in m.children if c is not None]))
            stack.extend(c for c in m.children if isinstance(c, menu_type))
        if lang == "zh_TW":
            # L2 是 L1 加一項（同一組指令）：ID 只照 L1 那一份算重複
            ids = [n.id for g, nodes in groups if g != "L2" for n in nodes]
        for group, nodes in groups:
            used = {}
            for n in nodes:
                ms = mnemonics(n.text)
                if len(ms) != 1:
                    problem(f"選單 {LANGS[lang]} {n.id}「{n.text}」：要有恰好一個助記符")
                    continue
                k = ms[0].lower()
                if k in used:
                    problem(f"選單 {LANGS[lang]} {group}：{used[k]} 與 {n.id} 的助記符都是 {ms[0]}")
                used[k] = n.id
    dup = {i for i in ids if ids.count(i) > 1}
    if dup:
        problem(f"選單目錄的 ID 重複：{sorted(dup)}")


def check_generated():
    """Studio Rust 版的指令表（tools/gen_studio_menus.py 產生）和選單目錄一致。"""
    sys.path.insert(0, str(ROOT / "tools"))
    import gen_studio_menus

    out = ROOT / gen_studio_menus.OUT
    if not out.exists() or out.read_text(encoding="utf-8") != gen_studio_menus.render(ROOT):
        problem(f"{gen_studio_menus.OUT.as_posix()} 和選單目錄不一致（跑 tools/gen_studio_menus.py）")


RUST = ROOT / "crates" / "karastella-ui-slint"
TEXT = r'"((?:[^"\\]|\\.)*)"'
# 中日文字，以及全形的標點（「{0}（{1}）」只有標點，在英文、韓文介面也要換成半形）
CJK = re.compile(r"[\u3000-\u9fff\uff00-\uff60]")
# 測試故意查一句沒有登記的字（查不到時照原文顯示）
UNREGISTERED = {("InterludeHint", "自訂的字"), ("BrandTest", "{app}：{0}")}


def registered():
    """`src/tr_*.rs` 登記的（情境, 原文）；有區分註記的情境寫成「情境|註記」（同 build.rs）。"""
    out = set()
    entry = re.compile(r"\(\s*" + r",\s*".join([TEXT] * 3))
    keys = (RUST / "src" / "tr_keys.rs").read_text(encoding="utf-8")
    out |= {(c + ("|" + note if note else ""), s) for c, note, s in entry.findall(keys)}
    for name in ("tr_extra.rs", "tr_android.rs"):
        own = (RUST / "src" / name).read_text(encoding="utf-8")
        out |= {(c, s) for c, s, _en in entry.findall(own)}
    return out


def rust_calls(text):
    """一個 .rs 檔用到的字：（候選的情境, 原文, 位置）。短名（`fn t(s)`、`let dt = |x| …`）照檔裡的定義找它的情境。"""
    for m in re.finditer(r"crate::t[cfn]\(\s*" + TEXT + r'\s*,\s*(?:""\s*,\s*)?' + TEXT, text):
        yield {m[1]}, m[2], m.start()
    names = {}
    wrap = r"(?:\{\s*)?(?:&?[\w:]+\(\s*)*?&?crate::t[cf]\(\s*" + TEXT
    # 小函式：函式裡哪一句把參數交去查（可以先包一層、存成變數）
    small = r"fn (\w+)\((\w+): &str(?:, \w+: &\[&str\])?\) -> (?:slint::)?(?:Shared)?String \{(.*?)\n\s*\}\n"
    for name, arg, body in re.findall(small, text, re.DOTALL):
        for ctx in re.findall(r"crate::t[cf]\(\s*" + TEXT + r'\s*,\s*(?:""\s*,\s*)?' + arg + r"\b", body):
            names.setdefault(name, set()).add(ctx)
    # 小函式再包一層小函式（`fn plain_t(s: &str) -> String { crate::plain(&t(s)) }`）
    for _ in range(3):
        for name, arg, body in re.findall(small, text, re.DOTALL):
            for of in re.findall(r"\b(\w+)\(" + arg + r"\)", body):
                if of != name:
                    names.setdefault(name, set()).update(names.get(of, ()))
    for name, ctx in re.findall(r"let (\w+) =\s*(?:move )?\|\w+: &str\|\s*" + wrap, text):
        names.setdefault(name, set()).add(ctx)
    # 短名再包一層短名：多跑幾輪，和寫的順序無關
    for _ in range(3):
        for name, of in re.findall(r"let (\w+) = (?:(?:move )?\|\w+: &str\| )?(\w+)(?:\(\w+\)|;)", text):
            names.setdefault(name, set()).update(names.get(of, ()))
        # 閉包把第一個參數交給短名、連同別的東西一起回（`let row = |a: &str, k: String| (th(a), k);`）
        for name, arg, body in re.findall(r"let (\w+) =\s*(?:move )?\|(\w+): &str(?:, \w+: [^|]+)?\|\s*([^;]*);", text):
            for of in re.findall(r"(\w+)\(" + arg + r"\)", body):
                names.setdefault(name, set()).update(names.get(of, ()))
    for name, ctx in names.items():
        if not ctx:
            continue
        for m in re.finditer(r"(?<![\w:.])" + name + r"\(\s*" + TEXT, text):
            yield ctx, m[1], m.start()
        # 陣列裡逐一交給短名（`["行", "來源"].map(|h| SharedString::from(t(h)))`）
        for m in re.finditer(r"\[((?:\s*" + TEXT + r"\s*,?)+)\]\s*(?:\.iter\(\)\s*)?\.map\(\|&?(\w+)\|\s*(?:[\w:]+\()*?" + name + r"\(\3\)", text):
            for one in re.finditer(TEXT, m[1]):
                yield ctx, one[1], m.start()


TEST_MOD = re.compile(r"(?:\A|\n)[ \t]*#\[cfg\((?:all\()?test\b[^\n]*\]\n(?:[ \t]*(?:#\[|//)[^\n]*\n)*[ \t]*(?:pub(?:\(crate\))? )?mod \w+ \{")


def without_tests(text):
    """拿掉測試模組（`#[cfg(test)] mod … { … }`；照大括號配對，模組後面的程式照樣查）。只認 `mod`：檔案中間也有
    只給測試用的小函式。行號不變。"""
    text = text.replace("\r\n", "\n")
    pos = 0
    while m := TEST_MOD.search(text, pos):
        # 寫在字串裡的（測試自己的樣本）不是真的模組
        if any(a < m.end() - 1 < b for a, b, _raw in literals(text)):
            pos = m.end()
            continue
        depth, end = 1, m.end()
        for at, what, _raw in tokens(text, m.end()):
            end = at + 1
            depth += {"{": 1, "}": -1}.get(what, 0)
            if depth == 0:
                break
        cut = text[m.start() : end]
        text = text[: m.start()] + "\n" * cut.count("\n") + text[end:]
    return text


def tokens(text, i=0):
    """逐字走一個 .rs 檔：（位置, "{"／"}"／字串結束的下一個位置, 字串的原文或 None）。單獨一個引號的字元（'"'）、
    （可以巢狀的）註解、`r"…"` 用樣式比對會對錯引號，從那裡開始整個檔都錯位、等於沒查。"""
    n = len(text)
    while i < n:
        c = text[i]
        raw = re.match(r'b?r(#*)"', text[i : i + 260]) if c in "br" and not (i and (text[i - 1].isalnum() or text[i - 1] == "_")) else None
        if text.startswith("//", i):
            i = text.find("\n", i) % (n + 1)
        elif text.startswith("/*", i):
            depth, i = 1, i + 2
            while depth and i < n:
                if text.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif text.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
        elif raw:
            start = i + len(raw[0])
            end = text.find('"' + raw[1], start) % (n + 1)
            after = end + 1 + len(raw[1])
            yield i, after, text[start:end]
            i = after
        elif c == '"':
            end = i + 1
            while end < n and text[end] != '"':
                end += 2 if text[end] == "\\" else 1
            yield i, end + 1, text[i + 1 : end]
            i = end + 1
        elif c == "'" and text[i + 1 : i + 2] == "\\":
            i = text.find("'", i + 3) % (n + 1) + 1
        elif c == "'" and text[i + 2 : i + 3] == "'":
            i += 3
        else:
            if c in "{}":
                yield i, c, None
            i += 1


def literals(text):
    """一個 .rs 檔裡的字串：（位置, 結束的下一個位置, 引號裡的原文）。"""
    return ((at, end, raw) for at, end, raw in tokens(text) if raw is not None)


def unescape(s):
    s = re.sub(r"\\\n\s*", "", s)
    return s.replace('\\"', '"').replace("\\n", "\n").replace("\\t", "\t").replace("\\\\", "\\")


# 指定到畫面元件的屬性，或畫面資料的文字欄位
ON_SCREEN = r"(?:\.(?:\w+ =|set_\w+\()|\b(?:title|text|label|caption|summary|note|hint|message|tooltip|placeholder|body|status):)"
# 印到主控台、測試斷言的字不是畫面上的
CONSOLE = re.compile(r"(println!|eprintln!|say!|say\(|assert\w*!|panic!|expect\()\s*\(?[^;]*$")


def check_dynamic(have):
    """寫在 `match`、陣列裡再交給短名的字：正式版在這個檔用到的情境裡有這一句時，那個情境要有登記；
    情境看不出來時，任一個情境有登記就好。"""
    known = {}
    for ctx, source, note in load(TS / "ui_en.ts"):
        known.setdefault(source, set()).add(ctx + ("|" + note if note else ""))
    have = {(c, unescape(s)) for c, s in have}
    menus = set()
    for name in ("studio_menus_data.rs", "studio_context_data.rs"):
        menus |= {unescape(s) for s in re.findall(TEXT, (RUST / "src" / name).read_text(encoding="utf-8"))}
    texts = {s for _c, s in have} | menus
    for path in sorted((RUST / "src").glob("*.rs")):
        if path.name.startswith(("tr_", "shots", "blueprint", "demo")):
            continue
        body = without_tests(path.read_text(encoding="utf-8"))
        body = "\n".join("" if x.lstrip().startswith("//") else x for x in body.split("\n"))
        used = set(re.findall(r'\bt[cfn]\(\s*"([^"]+)"', body)) | set(re.findall(r'"([A-Z]\w+)\|', body))
        for at, end, raw in literals(body):
            src = unescape(raw)
            # 直接放到畫面上、沒經過翻譯函式（哪種語言都是中文）：`x.title = "…".into()`、`x.set_title("…".into())`、
            # `title: "…".into()`、`set_title(SharedString::from("…"))`、`set_title(format!("…{}").into())`
            before = body[max(0, at - 100) : at]
            if CJK.search(src) and (
                re.match(r"\s*\.into\(\)", body[end : end + 40]) and re.search(ON_SCREEN + r"\s*$", before)
                or re.search(ON_SCREEN + r"\s*(?:slint::)?SharedString::from\(\s*$", before)
                or re.search(ON_SCREEN + r"\s*format!\(\s*$", before)
            ):
                problem(f"{path.name}:{body.count(chr(10), 0, at) + 1} 沒經過翻譯函式就放到畫面上：「{src[:60]}」")
            # 帶助記符的一定是畫面上的字：哪個情境都沒有登記就是漏了，或和正式版差一個字
            own = re.match(r"([A-Z]\w+)\|(.+)", src, re.DOTALL)  # 寫成「情境|原文」的，照那個情境查
            listed = (own[1], own[2]) in have if own else src in texts or src in known
            if CJK.search(src) and re.search(r"\(&[A-Z0-9]\)", src) and not listed:
                problem(f"{path.name}:{body.count(chr(10), 0, at) + 1} 哪個情境都沒有登記這一句：「{src[:60]}」")
            if not CJK.search(src) or src not in known or CONSOLE.search(body[max(0, at - 200) : at]):
                continue
            here = {c for c in known[src] if c.split("|")[0] in used}
            if src in menus:
                here = {c for c in here if not c.startswith("Menu|")}
            if here and not any((c, src) in have for c in here) or not here and src not in texts:
                problem(f"{path.name}:{body.count(chr(10), 0, at) + 1} 沒登記在 tr_keys.rs：{'／'.join(sorted(here or known[src]))}「{src[:60]}」")


def check_host_labels():
    host = (RUST / "src" / "settings_rows_android.rs").read_text(encoding="utf-8")
    ui = (RUST / "src" / "settings_ui.rs").read_text(encoding="utf-8")
    for s in re.findall(r"drop_label\(&mut v, " + TEXT, host) + re.findall(r"label\s*\.starts_with\(" + TEXT, host):
        if f'"{s}' not in ui:
            problem(f"settings_rows_android.rs 要拿掉的說明在 settings_ui.rs 找不到：「{s[:60]}」")


def check_own_counts():
    """`tr_extra.rs`、`tr_android.rs`（只有 Rust 版用到的字）的英文。"""
    entry = re.compile(r"\(\s*" + r",\s*".join([TEXT] * 3))
    for name in ("tr_extra.rs", "tr_android.rs"):
        for c, s, en in entry.findall((RUST / "src" / name).read_text(encoding="utf-8")):
            check_counts(f"{name} {c}／{s}", s, unescape(en))


def check_rust():
    have = registered()
    # 字串表的每一句在翻譯檔都要有（沒有的會照原文顯示中文）
    known = {(ctx + ("|" + note if note else ""), source) for ctx, source, note in load(TS / "ui_en.ts")}
    entry = re.compile(r"\(\s*" + r",\s*".join([TEXT] * 3))
    for c, note, s in entry.findall((RUST / "src" / "tr_keys.rs").read_text(encoding="utf-8")):
        if (c + ("|" + note if note else ""), unescape(s)) not in known:
            problem(f"tr_keys.rs 的這一句在翻譯檔裡沒有（正式版沒有這一句時改登記在 tr_extra.rs）：{c}「{s[:60]}」")
    for path in sorted((RUST / "src").rglob("*.rs")):
        # 出圖與樣稿只畫中文或自帶譯文；登記表自己不查
        if path.name.startswith(("tr_", "shots", "blueprint")):
            continue
        text = path.read_text(encoding="utf-8")
        body = without_tests(text)
        for ctx, src, at in rust_calls(body):
            if CJK.search(src) and not any((c, src) in have for c in ctx):
                problem(f"{path.name}:{text.count(chr(10), 0, at) + 1} 沒登記在 tr_keys.rs：{'／'.join(sorted(ctx))}「{src[:60]}」")
    # 測試查的句子：畫面上改了字、測試沒跟著改時，不必等到建好才知道
    look = re.compile(r"\bt[cf]\(\s*" + TEXT + r'\s*,\s*(?:"([^"]*)"\s*,\s*)?' + TEXT)
    commands = {unescape(s) for s in re.findall(TEXT, (RUST / "src" / "studio_menus_data.rs").read_text(encoding="utf-8"))}
    for path in [*sorted((RUST / "tests").rglob("*.rs")), *sorted((RUST / "src").rglob("*.rs"))]:
        text = path.read_text(encoding="utf-8")
        start = 0 if path.is_relative_to(RUST / "tests") or text.startswith("#[cfg(test)]\n") else text.find("\n#[cfg(test)]\n")
        for m in look.finditer(text, start) if start >= 0 else ():
            ctx, note, src = m.groups()
            if (ctx, src) in UNREGISTERED or not CJK.search(src) or ctx == "Menu" and unescape(src) in commands:
                continue
            if (ctx + ("|" + note if note else ""), src) not in have:
                problem(f"{path.name}:{text.count(chr(10), 0, m.start()) + 1} 測試查的句子不在字串表裡：{ctx}「{src[:60]}」")
    check_dynamic(have)
    check_host_labels()
    check_own_counts()
    call = re.compile(r"@tr\(\s*(?:" + TEXT + r"\s*=>\s*)?" + TEXT)
    for path in sorted((RUST / "ui").glob("*.slint")):
        text = path.read_text(encoding="utf-8")
        for m in call.finditer(text):
            src = m[2].replace("{{", "{").replace("}}", "}")
            if CJK.search(src) and (m[1] or "", src) not in have:
                problem(f"{path.name}:{text.count(chr(10), 0, m.start()) + 1} 沒登記在 tr_keys.rs：{m[1]}「{src[:60]}」")


def main():
    check_sources()
    check_generated()
    check_rust()
    ui = {}
    for lang in ("ja", "en", "ko"):
        path = TS / f"ui_{lang}.ts"
        ui[lang] = load(path)
        check_finished(path.name, ui[lang])
        check_ui(lang, ui[lang])
    zh = load(TS / "codes_zh_TW.ts")
    for lang in LANGS:
        path = TS / f"codes_{lang}.ts"
        msgs = load(path)
        check_finished(path.name, msgs)
        check_codes(lang, msgs, None if lang == "zh_TW" else zh)
    check_menus(ui)
    if problems:
        shown = problems[:200]
        print("\n".join(shown))
        if len(problems) > len(shown):
            print(f"…另外還有 {len(problems) - len(shown)} 項")
        print(f"✗ 翻譯檢查：{len(problems)} 項")
        return 1
    print("✓ 翻譯檢查：四語齊全、參數與助記符一致")
    return 0


if __name__ == "__main__":
    sys.exit(main())
