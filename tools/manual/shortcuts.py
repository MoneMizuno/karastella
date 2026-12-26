"""使用手冊第 18 章「快捷鍵一覽」：由程式實際的選單與快捷鍵產生，不手寫。

apps/tests/test_manual.py 每次都重新產生並和 docs/manual/<語言>/18-shortcuts.md 比對；快捷鍵有變時，
設環境變數 KARASTELLA_UPDATE_MANUAL=1 再跑那個測試，就會把新的內容寫進去。
"""

import re

# 按鍵在手冊裡的寫法（程式給的是不分語言的名稱）
NAMES = {"Left": "←", "Right": "→", "Up": "↑", "Down": "↓", "Del": "Delete", "Ins": "Insert", "Return": "Enter"}
OWN = {
    "zh-TW": {"PgUp": "PageUp", "PgDown": "PageDown", "Space": "空白鍵"},
    "ja": {"PgUp": "PageUp", "PgDown": "PageDown"},
    "en": {"PgUp": "Page Up", "PgDown": "Page Down"},
}
# 鍵盤上的多媒體鍵、功能鍵不列
MEDIA = {"New", "Open", "Close", "Save", "Undo", "Redo", "Cut", "Copy", "Paste", "Find", "Help", "Media Play", "Toggle Media Play/Pause", "Shift+Save"}
TEXT = {
    "zh-TW": {
        "title": "快捷鍵一覽",
        "intro": "快捷鍵可以在**工具 ▸ 鍵盤快捷鍵…**變更。程式中的**說明 ▸ 鍵盤快捷鍵一覽**會顯示目前實際的設定。",
        "head": "| 功能 | 快捷鍵 |",
        "sep": "、",
        "tap": "打點模式中",
        "rows": [
            ("打點", "<kbd>F</kbd>、<kbd>J</kbd>"),
            ("打點並切分", "<kbd>Shift</kbd>+<kbd>F</kbd>、<kbd>Shift</kbd>+<kbd>J</kbd>"),
            ("切換打點對象", "<kbd>1</kbd> 至 <kbd>5</kbd>"),
            ("移動", "<kbd>←</kbd>、<kbd>→</kbd>、<kbd>↑</kbd>、<kbd>↓</kbd>"),
            ("倒退、前進", "<kbd>,</kbd>、<kbd>.</kbd>"),
            ("降低、提高速度", "<kbd>-</kbd>、<kbd>=</kbd>"),
            ("離開打點模式", "<kbd>Esc</kbd>"),
        ],
        "step": "倒退與前進的距離",
        "steptext": "<kbd>,</kbd> 與 <kbd>.</kbd> 搭配不同的按鍵時，移動的距離不同：單獨使用為 3 秒，<kbd>Shift</kbd> 為 1 秒，<kbd>Ctrl</kbd> 為 10 秒，<kbd>Alt</kbd> 為 0.5 秒。可以在**工具 ▸ 選項…**的「編輯」頁變更。",
    },
    "ja": {
        "title": "キーボードショートカット一覧",
        "intro": "ショートカットは**ツール ▸ キーボードショートカット…**で変更できます。プログラムの**ヘルプ ▸ キーボードショートカット一覧**には、現在の設定が表示されます。",
        "head": "| 機能 | キー |",
        "sep": "、",
        "tap": "タップモード中",
        "rows": [
            ("タップ", "<kbd>F</kbd>、<kbd>J</kbd>"),
            ("タップして区切る", "<kbd>Shift</kbd>+<kbd>F</kbd>、<kbd>Shift</kbd>+<kbd>J</kbd>"),
            ("タップ対象の切り替え", "<kbd>1</kbd>～<kbd>5</kbd>"),
            ("移動", "<kbd>←</kbd>、<kbd>→</kbd>、<kbd>↑</kbd>、<kbd>↓</kbd>"),
            ("戻る、進む", "<kbd>,</kbd>、<kbd>.</kbd>"),
            ("速度を下げる、上げる", "<kbd>-</kbd>、<kbd>=</kbd>"),
            ("タップモードの終了", "<kbd>Esc</kbd>"),
        ],
        "step": "戻る・進む距離",
        "steptext": "<kbd>,</kbd> と <kbd>.</kbd> は、一緒に押すキーによって移動する距離が変わります。単独では 3 秒、<kbd>Shift</kbd> で 1 秒、<kbd>Ctrl</kbd> で 10 秒、<kbd>Alt</kbd> で 0.5 秒です。**ツール ▸ オプション…**の「編集」ページで変更できます。",
    },
    "en": {
        "title": "Keyboard Shortcuts",
        "intro": "You can change the shortcuts with **Tools ▸ Keyboard Shortcuts…**. **Help ▸ Keyboard Shortcut Reference** in the program always shows the current settings.",
        "head": "| Command | Shortcut |",
        "sep": ", ",
        "tap": "In tap mode",
        "rows": [
            ("Tap", "<kbd>F</kbd>, <kbd>J</kbd>"),
            ("Tap and split", "<kbd>Shift</kbd>+<kbd>F</kbd>, <kbd>Shift</kbd>+<kbd>J</kbd>"),
            ("Switch the tap target", "<kbd>1</kbd> to <kbd>5</kbd>"),
            ("Move", "<kbd>←</kbd>, <kbd>→</kbd>, <kbd>↑</kbd>, <kbd>↓</kbd>"),
            ("Skip back, skip forward", "<kbd>,</kbd>, <kbd>.</kbd>"),
            ("Lower or raise the speed", "<kbd>-</kbd>, <kbd>=</kbd>"),
            ("Leave tap mode", "<kbd>Esc</kbd>"),
        ],
        "step": "Distance of skip back and skip forward",
        "steptext": "<kbd>,</kbd> and <kbd>.</kbd> move by different amounts depending on the modifier key: 3 seconds on their own, 1 second with <kbd>Shift</kbd>, 10 seconds with <kbd>Ctrl</kbd> and 0.5 seconds with <kbd>Alt</kbd>. You can change these amounts on the “Editing” page of **Tools ▸ Options…**.",
    },
}


def kbd(combo, lang):
    """「Ctrl+Shift+Left」→ 一格一格的 <kbd>。加號本身是一個鍵。"""
    names = {**NAMES, **OWN[lang]}
    parts = [p or "+" for p in re.split(r"\+(?=.)", combo)]
    return "+".join(f"<kbd>{names.get(p, p)}</kbd>" for p in parts)


def chapter(lang, commands):
    """整章的 Markdown。`commands`：[(選單路徑 [各層的字], [快捷鍵…])…]，照選單的順序。"""
    t = TEXT[lang]
    out = [f"# {t['title']}", "", t["intro"]]
    part = None
    for path, shortcuts in commands:
        # Enter 與數字鍵盤的 Enter 寫出來一樣，只留一個
        keys = list(dict.fromkeys(kbd(k, lang) for k in shortcuts if k not in MEDIA))
        if not keys:
            continue
        top, *rest = path
        if top != part:
            part = top
            out += ["", f"## {top}", "", t["head"], "|---|---|"]
        # 選單裡用來按的編號（「1 Text Prep」）不是名稱的一部分
        name = " ▸ ".join(re.sub(r"^\d (?=[A-Z])", "", x) for x in rest)
        out.append(f"| {name.rstrip('…').strip()} | {t['sep'].join(keys)} |")
    out += ["", f"## {t['tap']}", "", t["head"], "|---|---|"] + [f"| {a} | {b} |" for a, b in t["rows"]]
    out += ["", f"## {t['step']}", "", t["steptext"], ""]
    return "\n".join(out)
