"""Python 產品程式（apps/）的寫檔檢查（sandbox-paths §7）：補 ruff 認不出型別的部分。

- `open()`：寫入模式（含 w、a、x、+）違規；模式不是字串常數時一律視為違規。
- 物件方法 `write_text`、`write_bytes`、`touch`、`mkdir`、`unlink`、`rmdir`、`rename`、`symlink_to`、`hardlink_to`、
  `save`（QImage、QPixmap 的存檔；沒有參數的 `save()` 是 QPainter 存畫筆狀態，不算）：看不出型別，一律違規；真的需要時改經核心。
- 測試（apps/tests/）與設定模組本身不檢查。

用法：python -I -B tools/check_py_writes.py [根目錄]；有違規時結束碼 1。
"""

import ast
import sys
from pathlib import Path

METHODS = {"write_text", "write_bytes", "touch", "mkdir", "unlink", "rmdir", "rename", "symlink_to", "hardlink_to", "save"}
SKIP_DIRS = {"tests"}
SKIP_FILES = {("karastella_qt", "settings.py")}


def write_mode(call):
    mode = None
    if len(call.args) >= 2:
        mode = call.args[1]
    for kw in call.keywords:
        if kw.arg == "mode":
            mode = kw.value
    if mode is None:
        return False
    if isinstance(mode, ast.Constant) and isinstance(mode.value, str):
        return any(c in mode.value for c in "wax+")
    return True


def check(path):
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    bad = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call):
            continue
        f = node.func
        if isinstance(f, ast.Name) and f.id == "open" and write_mode(node):
            bad.append((node.lineno, "open() 的寫入模式（或模式不是常數）"))
        elif isinstance(f, ast.Attribute) and f.attr in METHODS:
            # 自己的設定物件的 save（settings.save 等）以外的 .save 都算
            owner = f.value
            # 自己的物件的 save：設定模組（settings.save）與 karastella.Session.save（經核心的沙箱閘門寫工作目錄）
            owner_name = owner.id if isinstance(owner, ast.Name) else owner.attr if isinstance(owner, ast.Attribute) else None
            if f.attr == "save" and owner_name in {"settings", "self", "s", "session"}:
                continue
            # 沒有參數的 save()（QPainter.save 存的是畫筆狀態）不寫檔；QImage、QPixmap 的存檔一定帶路徑
            if f.attr == "save" and not node.args and not node.keywords:
                continue
            bad.append((node.lineno, f".{f.attr}() 會直接寫檔"))
    return bad


def main():
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
    apps = root / "apps"
    problems = 0
    for p in sorted(apps.rglob("*.py")):
        rel = p.relative_to(apps).parts
        if rel[0] in SKIP_DIRS or tuple(rel[-2:]) in SKIP_FILES:
            continue
        for line, why in check(p):
            print(f"{p.relative_to(root)}:{line}: {why}（寫檔經核心的沙箱閘門，sandbox-paths §7）")
            problems += 1
    print(f"檢查了 apps/ 的 Python 程式，{problems} 處違規")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
