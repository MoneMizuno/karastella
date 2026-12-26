"""Python 產品程式（apps/）的純文字檢查（robustness-and-safety §3）：外部字串不能被當成格式解讀。

- `QMessageBox` 的靜態函式（warning、information、critical、question、about）：改用 `karastella_qt.plain`。
- 自建 `QMessageBox(…)` 的函式裡要有 `setTextFormat`。
- `setToolTip` 的內容是組出來的（`str()`、`.format()`、f 字串）時要經 `plain.tip`。
- `QToolTip.showText` 的內容一律經 `plain.tip`。
- 測試（apps/tests/）不檢查。

用法：python -I -B tools/check_py_text.py [根目錄]；有違規時結束碼 1。
"""

import ast
import sys
from pathlib import Path

STATIC = {"warning", "information", "critical", "question", "about"}


def attr_of(node, owner):
    return isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) and node.value.id == owner


def built(node):
    """組出來的字串：f 字串、`str(…)`、`….format(…)`（條件式與 or 看每一邊）；`plain.tip(…)` 裡面的不看。"""
    if isinstance(node, ast.JoinedStr):
        return True
    if isinstance(node, ast.IfExp):
        return built(node.body) or built(node.orelse)
    if isinstance(node, ast.BoolOp):
        return any(built(v) for v in node.values)
    if isinstance(node, ast.BinOp):
        return built(node.left) or built(node.right)
    if isinstance(node, ast.Call):
        f = node.func
        return (isinstance(f, ast.Name) and f.id == "str") or (isinstance(f, ast.Attribute) and f.attr == "format")
    return False


def check(path):
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    bad = []

    def visit(node, fn):
        if isinstance(node, ast.FunctionDef):
            fn = node
        if isinstance(node, ast.Attribute) and node.attr in STATIC and attr_of(node, "QMessageBox"):
            bad.append((node.lineno, f"QMessageBox.{node.attr}() 會自動判斷文字格式，改用 plain.{node.attr}()"))
        if isinstance(node, ast.Call):
            if isinstance(node.func, ast.Name) and node.func.id == "QMessageBox":
                scope = fn if fn is not None else tree
                if not any(isinstance(n, ast.Attribute) and n.attr == "setTextFormat" for n in ast.walk(scope)):
                    bad.append((node.lineno, "自建的 QMessageBox 沒有指定純文字（setTextFormat）"))
            if isinstance(node.func, ast.Attribute) and node.func.attr == "setToolTip" and node.args and built(node.args[-1]):
                bad.append((node.lineno, "工具提示的內容要經 plain.tip()"))
            if attr_of(node.func, "QToolTip") and node.func.attr == "showText" and len(node.args) >= 2:
                f = node.args[1].func if isinstance(node.args[1], ast.Call) else None
                if not (f is not None and attr_of(f, "plain") and f.attr == "tip"):
                    bad.append((node.lineno, "QToolTip.showText 的內容要經 plain.tip()"))
        for child in ast.iter_child_nodes(node):
            visit(child, fn)

    visit(tree, None)
    return bad


def main():
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
    apps = root / "apps"
    problems = 0
    for p in sorted(apps.rglob("*.py")):
        if p.relative_to(apps).parts[0] == "tests":
            continue
        for line, why in check(p):
            print(f"{p.relative_to(root)}:{line}: {why}")
            problems += 1
    print(f"檢查了 apps/ 的 Python 程式的文字顯示，{problems} 處違規")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
