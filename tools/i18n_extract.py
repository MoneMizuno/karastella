"""抽出介面字串給 pyside6-lupdate（`cargo xtask i18n` 呼叫）。

pyside6-lupdate 直接掃 Python 原始碼時有兩個問題（實測）：
- `translate(情境, 原文, None, n)` 的 n 只有寫成數字常數時才當成要分單複數；寫成變數時照抓、但不分單複數；
- n 寫成屬性（`obj.k`）、關鍵字（`n=k`）或取值（`s["k"]`）時整句默默漏抓。
所以這裡用 Python 的語法樹找出 `apps/` 底下所有的 `translate(...)`（不含測試與代碼表），寫成一個只給 lupdate 讀的
中介檔：每一句一行，有 n 的一律寫成數字常數 1。情境、原文、區分註記都必須是字串常數（不然 `tools/check_i18n.py`
會擋下）。

用法：python -I -B -X utf8 tools/i18n_extract.py <根目錄> <中介檔>
"""

import ast
import sys
from pathlib import Path


def literal(node):
    return isinstance(node, ast.Constant) and isinstance(node.value, str)


def calls(root):
    """[(情境, 原文, 區分註記或 None, 要不要分單複數)]，照檔名與出現的順序，去掉重複。"""
    out, seen = [], set()
    for path in sorted((root / "apps").rglob("*.py")):
        rel = path.relative_to(root).as_posix()
        if "/tests/" in rel or rel.endswith(("karastella_qt/i18n.py", "karastella_qt/codes_table.py")):
            continue
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=rel)
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call):
                continue
            f = node.func
            name = f.id if isinstance(f, ast.Name) else f.attr if isinstance(f, ast.Attribute) else None
            if name != "translate" or len(node.args) < 2 or not (literal(node.args[0]) and literal(node.args[1])):
                continue
            ctx, text = node.args[0].value, node.args[1].value
            dis = node.args[2].value if len(node.args) >= 3 and literal(node.args[2]) else None
            n_arg = node.args[3] if len(node.args) >= 4 else next((k.value for k in node.keywords if k.arg == "n"), None)
            numerus = n_arg is not None and not (isinstance(n_arg, ast.UnaryOp) or (isinstance(n_arg, ast.Constant) and n_arg.value == -1))
            key = (ctx, text, dis, numerus)
            if key not in seen:
                seen.add(key)
                out.append(key)
    return out


def render(items):
    lines = ['"""給 pyside6-lupdate 讀的中介檔（tools/i18n_extract.py 產生；不要手改、不進版本控制）。"""', "", "", "def _strings(translate):"]
    for ctx, text, dis, numerus in items:
        args = [repr(ctx), repr(text)]
        if dis is not None or numerus:
            args.append(repr(dis) if dis is not None else "None")
        if numerus:
            args.append("1")
        lines.append(f"    translate({', '.join(args)})")
    if not items:
        lines.append("    pass")
    return "\n".join(lines) + "\n"


def main():
    root, out = Path(sys.argv[1]), Path(sys.argv[2])
    text = render(calls(root))
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
