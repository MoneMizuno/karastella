"""使用手冊（docs/manual）和程式對得上：
- 粗體的選單路徑要和程式一字不差，後面括號裡的快捷鍵要是那個指令的；
- 引號裡的字要是這個語言的介面用字，或列在 tools/manual/words/（說明為什麼不是）；
- 每個指令都要寫到，或列在 tools/manual/words/skip.txt；
- 快捷鍵那一章由程式產生（有變時設 KARASTELLA_UPDATE_MANUAL=1 再跑一次就會寫進去）；
- 三種語言的結構相同；網頁建得出來（官方與非官方的名稱）。
"""

import html
import json
import os
import re
import sys
from pathlib import Path

import karastella
import pytest
from karastella_studio import menus
from karastella_studio.app import build_main_window
from karastella_studio.segmenting import STUDIO_RULE_DEFAULTS
from PySide6.QtCore import QCoreApplication
from PySide6.QtGui import QKeySequence

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "docs" / "manual"
sys.path.insert(0, str(ROOT / "tools" / "manual"))
import build as manual_build
import sample as manual_sample
import shortcuts as manual_shortcuts

LANGS = {"zh-TW": "zh-Hant-TW", "en": "en", "ja": "ja"}
# 手冊寫官方名稱；程式的句子裡是佔位
NAMES = {"{studio}": "Karastella Studio", "{lyrics}": "Karastella Lyrics", "{app}": "Karastella"}
# 手冊的按鍵寫法 → 程式的名稱（不分語言）
KEYS = {"←": "Left", "→": "Right", "↑": "Up", "↓": "Down", "Delete": "Del", "PageUp": "PgUp", "PageDown": "PgDown", "Page Up": "PgUp", "Page Down": "PgDown", "空白鍵": "Space"}


def named(text):
    for key, name in NAMES.items():
        text = text.replace(key, name)
    return text


def plain(text):
    """介面的字拿掉助記符、結尾的冒號與刪節號。"""
    text = named(html.unescape(text))
    text = re.sub(r"\s*[（(]&.[)）]", "", text)
    text = re.sub(r"^&[^&]  ", "", text).replace("&&", "＆").replace("&", "").replace("＆", "&")
    return text.strip().rstrip("：:….").strip()


def commands(win):
    """[(選單路徑 [各層的字], [快捷鍵…], 指令 ID)…]，照選單的順序；由程式填內容的子選單自己算一項。"""
    out = []

    def label(text):
        return named(re.sub(r"^&[^&]  |\s*\(&.\)", "", text).replace("&&", "＆").replace("&", "").replace("＆", "&"))

    def walk(nodes, path):
        for n in nodes:
            if n is None:
                continue
            here = [*path, label(n.text)]
            if isinstance(n, menus.Menu):
                if n.dynamic and not n.children:
                    out.append((here, [], n.id))
                walk(n.children, here)
                continue
            action = win.commands.action(n.id) if n.id in win.commands.ids() else None
            out.append((here, [k.toString(QKeySequence.SequenceFormat.PortableText) for k in action.shortcuts()] if action else [], n.id))

    walk(menus.catalog(QCoreApplication.translate), [])
    return out


@pytest.fixture
def shown(qtbot, tmp_path, language):
    """某一種語言的主視窗上實際的指令。"""
    from karastella_qt.settings import Settings

    def use(lang):
        language(LANGS[lang])
        win = build_main_window(settings=Settings(tmp_path / f"config-{lang}"))
        qtbot.addWidget(win)
        return commands(win)

    return use


def chapters(lang):
    return sorted((SRC / lang).glob("[0-9][0-9]-*.md"))


def words(name):
    lines = (ROOT / "tools" / "manual" / "words" / name).read_text(encoding="utf-8").splitlines()
    return {ln.split("\t")[0].strip() for ln in lines if ln.strip() and not ln.startswith("#")}


def interface(lang):
    """這個語言的介面上看得到的句子：正式版與桌面歌詞、安裝程式。"""
    out = set()
    tag = "source" if lang == "zh-TW" else "translation"
    for f in (ROOT / "apps" / "i18n").glob("*.ts" if lang == "zh-TW" else f"*_{lang}.ts"):
        for m in re.finditer(rf"<{tag}>(.*?)</{tag}>", f.read_text(encoding="utf-8"), re.DOTALL):
            for part in [m[1], *m[1].split("\n")]:
                if s := plain(part):
                    out.add(s)
    iss = (ROOT / "release" / "installer" / "karastella.iss").read_text(encoding="utf-8-sig")
    out.update(plain(m) for m in re.findall(rf"^{'zhtw' if lang == 'zh-TW' else lang}\.\w+=(.+)$", iss, re.MULTILINE))
    return out


def android_words(lang):
    """Android 版畫面上的字：{(情境, 原文): 這個語言的字}（tr_extra.rs、tr_android.rs；重複時前一個優先，和程式查字的順序相同）。"""
    out = {}
    one = r'"((?:[^"\\]|\\.)*)"'
    for name in ("tr_extra.rs", "tr_android.rs"):
        text = (ROOT / "crates" / "karastella-ui-slint" / "src" / name).read_text(encoding="utf-8")
        text = re.sub(r"^\s*//.*$", "", text, flags=re.MULTILINE)
        for r in re.findall(rf"\(\s*{one},\s*{one},\s*{one},\s*{one},\s*{one},?\s*\)", text):
            out.setdefault((r[0], r[1]), r[{"zh-TW": 1, "en": 2, "ja": 3}[lang]])
    return out


def android_menus(lang):
    """Android 版頂端選單列的路徑（player.slint）：{「檔案 ▸ 選歌…」…}。"""
    text = (ROOT / "crates" / "karastella-ui-slint" / "ui" / "player.slint").read_text(encoding="utf-8")
    say = android_words(lang)
    tr = r'@tr\("Player" => "([^"]+)"'
    tops = re.findall(tr, re.search(r"for m\[i\] in \[(.*?)\]:", text)[1])
    out = set()
    for i, top in enumerate(tops):
        body = text.split(f"if root.menu-index == {i}: VerticalLayout {{", 1)[1].split("if root.menu-index ==", 1)[0]
        for line in body.splitlines():
            if "PMenuItem {" in line:
                out |= {f"{say['Player', top]} ▸ {say['Player', t]}" for t in re.findall(tr, line)}
            elif out and line.strip() == "}":
                break
    return out


def references(text):
    """粗體的選單路徑與緊接在括號裡的快捷鍵：[(行, 路徑, [快捷鍵…])…]。"""
    pat = r"\*\*([^*]*▸[^*]*)\*\*((?: ?[（(](?:<kbd>[^<]+</kbd>|[+、或,or ／/])+[）)])?)"
    for m in re.finditer(pat, text):
        combos = re.split(r"[、或／]|, | or ", m[2].strip(" （）()"))
        keys = ["+".join(KEYS.get(x, x) for x in re.findall(r"<kbd>([^<]+)</kbd>", c)) for c in combos]
        yield text.count("\n", 0, m.start()) + 1, m[1].strip(), [k for k in keys if k]


def is_known(quoted, known, allowed):
    s = plain(quoted.replace("**", ""))
    if s in known or s in allowed or quoted in allowed:
        return True
    for k in known:
        k = k.lstrip("⚠ ")
        # 訊息開頭的那幾個字，後面接冒號、逗號、括號的細節
        if len(s) >= 3 and k.startswith(s) and k[len(s) : len(s) + 1] and k[len(s)] in "：，。（(:, ":
            return True
        # 帶數字、檔名的樣板：{0} 當成任意字
        if "{" in k and len(k) > 3 and re.fullmatch(re.sub(r"\\\{\w+\\\}", ".+?", re.escape(k)), s):
            return True
    return False


# 手冊寫的是 Windows 版的快捷鍵；macOS 的標準按鍵不同（Linux 的和 Windows 相同）
windows_keys = pytest.mark.skipif(sys.platform == "darwin", reason="手冊寫的是 Windows 版的快捷鍵")


@windows_keys
@pytest.mark.parametrize("lang", list(LANGS))
def test_menu_paths_shortcuts_and_wording_match_the_program(shown, lang):
    rows = shown(lang)
    keys = {}
    for path, shortcuts, _id in rows:
        # Enter 與數字鍵盤的 Enter 寫成同一個
        keys[" ▸ ".join(path)] = [k.replace("Return", "Enter") for k in shortcuts]
    menu_paths = {p.rsplit(" ▸ ", n)[0] for p in keys for n in range(1, p.count(" ▸ ") + 1)}
    known, allowed = interface(lang), words(f"{lang}.txt")
    # Android 那一章照 Android 版的選單與用字
    on_android = {plain(t) for t in android_words(lang).values()}
    quote = r"“([^”]+)”" if lang == "en" else r"「([^」]+)」"
    bad = []
    for f in chapters(lang):
        text = re.sub(r"```.*?```", lambda m: "\n" * m[0].count("\n"), f.read_text(encoding="utf-8"), flags=re.DOTALL)
        android = f.stem == "22-android"
        for line, path, want in references(text):
            if android:
                bad += [] if path in android_menus(lang) else [f"{f.name}:{line} Android 版沒有這個選單：{path}"]
            elif path in keys:
                bad += [f"{f.name}:{line} {path}：手冊寫 {k}，程式是 {keys[path]}" for k in want if k not in keys[path]]
            elif path not in menu_paths:
                bad.append(f"{f.name}:{line} 程式沒有這個選單：{path}")
        for m in re.finditer(quote, text):
            if not is_known(m[1], known | on_android if android else known, allowed):
                bad.append(f"{f.name}:{text.count(chr(10), 0, m.start()) + 1} 不是介面用字：{m[1]}")
    assert bad == []


def test_every_command_is_covered(shown):
    """繁體中文版查一次就好：三種語言的結構相同（下一個測試）。"""
    rows = shown("zh-TW")
    seen = set()
    for f in chapters("zh-TW"):
        seen |= {path for _line, path, _keys in references(f.read_text(encoding="utf-8"))}
    skipped = words("skip.txt")
    left = []
    for path, shortcuts, cid in rows:
        full = " ▸ ".join(path)
        parents = {" ▸ ".join(path[:n]) for n in range(2, len(path) + 1)}
        # 有快捷鍵的都列在快捷鍵那一章
        if not shortcuts and not parents & (seen | skipped):
            left.append((full, cid))
    assert left == []
    paths = {" ▸ ".join(p[:n]) for p, _k, _c in rows for n in range(1, len(p) + 1)}
    assert sorted(s for s in skipped if s not in paths) == []


@windows_keys
@pytest.mark.parametrize("lang", list(LANGS))
def test_the_shortcut_chapter_is_generated(shown, lang):
    text = manual_shortcuts.chapter(lang, [(path, keys) for path, keys, _id in shown(lang)])
    f = SRC / lang / "18-shortcuts.md"
    if os.environ.get("KARASTELLA_UPDATE_MANUAL"):
        with f.open("w", encoding="utf-8", newline="\n") as out:
            out.write(text)
    assert f.read_text(encoding="utf-8") == text


def outline(path):
    """一章的骨架：標題的層級、清單、表格的欄列數、圖、提示框、程式碼區塊。"""
    out, code = [], False
    for ln in path.read_text(encoding="utf-8").splitlines():
        if ln.startswith("```") or ln.strip().startswith("```"):
            code = not code
            out.append("code" if code else "end")
        elif code:
            continue
        elif m := re.match(r"(#{1,3}) |!\[[^\]]*\]\(\.\./images/[\w-]+/([\w-]+\.png)|> \[!(\w+)\]", ln):
            out.append(m[1] or m[2] or m[3])
        elif ln.startswith("|"):
            cells = re.split(r"(?<!\\)[|]", ln)
            out.append(f"|{len(cells)}")
        elif re.match(r"\s*\d+\. ", ln):
            out.append("1.")
        elif re.match(r"\s*- ", ln):
            out.append("-")
    return out


def test_nothing_is_left_to_check():
    """草稿的記號不留在手冊裡。"""
    left = [f"{lang}/{f.name}" for lang in LANGS for f in chapters(lang) if re.search(r"待核對|待補|TODO|FIXME", f.read_text(encoding="utf-8"))]
    assert left == []


def test_the_three_languages_have_the_same_structure():
    base = {f.name: outline(f) for f in chapters("zh-TW")}
    for lang in ("en", "ja"):
        other = {f.name: outline(f) for f in chapters(lang)}
        assert other.keys() == base.keys()
        for name, want in base.items():
            assert other[name] == want, (lang, name)
    images = [{p.name for p in (SRC / "images" / lang).glob("*.png")} for lang in LANGS]
    assert images[0] == images[1] == images[2]


@pytest.mark.parametrize("unofficial", [False, True])
def test_the_pages_build(unofficial):
    for lang in LANGS:
        page = manual_build.build(lang, unofficial)
        assert page.count('<section class="chapter"') == len(chapters(lang)) == 22
        assert "http" not in re.sub(r'href="https://[^"]*"', "", re.sub(r'src="data:[^"]*"', "", page)), "手冊不連網"
        text = re.sub(r"<(code|pre)>.*?</\1>", "", page, flags=re.DOTALL)
        assert ("Karastella" in text) != unofficial


def test_the_sample_files(tmp_path):
    """示範檔：一句八行、旋律約 37 秒；一個音對應一個單位（和程式的預設切分相同，在各語言的打點示範用得到）。"""
    import wave

    for lang in LANGS:
        wav, lrc = manual_sample.make(lang, tmp_path / lang)
        with wave.open(str(wav), "rb") as w:
            assert 35 < w.getnframes() / w.getframerate() < 40
        lines = lrc.read_text(encoding="utf-8").splitlines()
        assert len(lines) == 8 and not any("[" in ln for ln in lines)
        first = (SRC / lang / "02-first-song.md").read_text(encoding="utf-8")
        assert wav.name in first and lrc.name in first
        # 最後列出的匯出結果：第一句照旋律打好的樣子
        marks, units = manual_sample.onsets(lang)[0], manual_sample.WORDS[lang][0]
        text = (" " if lang == "en" else "").join(f"<00:{t:05.2f}>{u}" for t, u in zip(marks, units, strict=False))
        assert f"\n[00:{marks[0]:05.2f}]{text}<00:{marks[-1]:05.2f}>\n" in first
        # 一個音對應一個單位：單位就是手冊第 2 章「依規則重切全曲」會切出來的
        s = karastella.Session.open(str(lrc))
        s.seg_commit(s.seg_plan("reseg_all", rules=dict(STUDIO_RULE_DEFAULTS))["revision"])
        got = [[w["text"].strip() for w in line["words"]] for line in json.loads(s._ir_json())["tracks"][0]["lines"]]
        assert got == manual_sample.WORDS[lang]
