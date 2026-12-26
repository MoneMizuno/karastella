"""Studio Rust 版的指令表：從 Qt 版的選單目錄
`apps/karastella_studio/menus.py` 產生 `crates/karastella-ui-slint/src/studio_menus_data.rs`，兩邊同一份來源。

- 只搬結構與繁中原文（含助記符）；日、英、韓的譯文照 S-2 仍在 `apps/i18n/ui_*.ts`（情境 `Menu`、區分註記＝指令 ID）。
- `tools/check_i18n.py`（cargo xtask check 的 i18n 一項）呼叫 `render()` 比對：選單目錄改了沒重新產生就不過。

用法：python -I -B -X utf8 tools/gen_studio_menus.py [根目錄]
"""

import importlib.util
import sys
from pathlib import Path

OUT = Path("crates") / "karastella-ui-slint" / "src" / "studio_menus_data.rs"


def _load(root):
    # 直接照檔案載入（不經 karastella_studio 套件的 __init__，那裡會載 PySide6）
    spec = importlib.util.spec_from_file_location("_studio_menus", root / "apps" / "karastella_studio" / "menus.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _s(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def render(root):
    m = _load(Path(root))

    def same(_ctx, text, _dis=None):
        return text

    def node(n, depth):
        pad = "    " * depth
        if n is None:
            return f"{pad}Node::Separator,"
        if isinstance(n, m.Menu):
            kids = "\n".join(node(c, depth + 2) for c in n.children)
            body = f"\n{kids}\n{pad}    " if kids else ""
            return (
                f"{pad}Node::Menu(Menu {{\n"
                f"{pad}    id: {_s(n.id)},\n"
                f"{pad}    text: {_s(n.text)},\n"
                f"{pad}    dynamic: {'true' if n.dynamic else 'false'},\n"
                f"{pad}    children: &[{body}],\n"
                f"{pad}}}),"
            )
        return f"{pad}Node::Item({_s(n.id)}, {_s(n.text)}),"

    def flat(name, doc, items):
        rows = "\n".join(f"    ({_s(i.id)}, {_s(i.text)})," for i in items)
        return f"/// {doc}\n#[rustfmt::skip]\npub const {name}: &[(&str, &str)] = &[\n{rows}\n];\n"

    top = "\n".join(node(n, 1) for n in m.catalog(same))
    return (
        "// tools/gen_studio_menus.py 從 apps/karastella_studio/menus.py 產生；別手改（選單目錄改了就重跑，check 的 i18n 一項會比對）。\n"
        "\n"
        "/// 選單列的八個選單（含還沒做的指令；畫面只放已經做好的，studio-ui §2.2）。\n"
        "#[rustfmt::skip]\n"
        f"pub const MENUBAR: &[Node] = &[\n{top}\n];\n"
        "\n"
        + flat("CONTEXT_ONLY", "只在右鍵選單出現的位置相依指令（studio-ui §3.1）。", m.context_only(same))
        + "\n"
        + flat("KEYBOARD_ONLY", "只有快捷鍵、不放進選單的指令（studio-ui §4.2；不設助記符）。", m.keyboard_only(same))
    )


def main():
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]
    out = root / OUT
    text = render(root)
    if out.exists() and out.read_text(encoding="utf-8") == text:
        print(f"✓ {OUT.as_posix()} 已是最新")
        return 0
    out.write_text(text, encoding="utf-8", newline="\n")
    print(f"✓ 產生 {OUT.as_posix()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
