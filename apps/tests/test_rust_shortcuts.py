"""Rust 版 Studio 的快捷鍵表跟 Qt 版同一份來源：從真的主視窗讀每個指令的快捷鍵與範圍
（範圍是各模組在執行時用 `registry.surface` 指定的，原始碼靜態讀不準），寫成 `crates/karastella-ui-slint/src/studio_shortcuts_data.rs`。

平常比對那個檔有沒有過期；改了 Qt 版的快捷鍵或範圍時，設 `KARASTELLA_BLESS_RUST=1` 跑這個測試重新產生（Windows 上跑：
標準按鍵照這個平台的值，例如「關閉」是 Ctrl+F4、Ctrl+W）。
"""

import json
import os
import sys
from pathlib import Path

import pytest
from karastella_studio import shortcuts
from karastella_studio.app import build_main_window
from PySide6.QtGui import QActionGroup, QKeySequence

OUT = Path(__file__).resolve().parents[2] / "crates" / "karastella-ui-slint" / "src" / "studio_shortcuts_data.rs"
SCOPE = {shortcuts.GLOBAL: "Global", shortcuts.SURFACE: "Surface", shortcuts.TEXT: "Text"}

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="標準按鍵照 Windows 的值產生")


def rust_str(s):
    return json.dumps(s, ensure_ascii=False)


def render(win):
    reg = win.commands
    rows = []
    for cid in sorted(reg.ids()):
        keys = [k.toString(QKeySequence.SequenceFormat.PortableText) for k in reg.action(cid).shortcuts() if not k.isEmpty()]
        if keys:
            rows.append(f"    ({rust_str(cid)}, Scope::{SCOPE[shortcuts.scope_of(reg, cid)]}, &[{', '.join(rust_str(k) for k in keys)}]),")
    # 可以勾選的、互斥的群組（QActionGroup；Exclusive＝一定有一個勾著，ExclusiveOptional＝可以都不勾）
    checkable = sorted(cid for cid in reg.ids() if reg.action(cid).isCheckable())
    groups = {}
    for cid in reg.ids():
        g = reg.action(cid).actionGroup()
        if g is not None and g.exclusionPolicy() != QActionGroup.ExclusionPolicy.None_:
            groups.setdefault(id(g), (g.exclusionPolicy() == QActionGroup.ExclusionPolicy.ExclusiveOptional, set()))[1].add(cid)
    exclusive = sorted((optional, sorted(ids)) for optional, ids in groups.values())
    return (
        "// 由 apps/tests/test_rust_shortcuts.py 從 Qt 版的主視窗產生（標準按鍵照 Windows 的值）；不要手改。\n"
        "// 重新產生：設 KARASTELLA_BLESS_RUST=1 跑那個測試。\n"
        "\n"
        "/// （指令 ID, 範圍, Qt 的可攜寫法，第一組是選單上顯示的）\n"
        "#[rustfmt::skip]\n"
        "pub const SHORTCUTS: &[(&str, Scope, &[&str])] = &[\n" + "\n".join(rows) + "\n];\n"
        "\n"
        "/// 可以勾選的指令（Qt 版 `Command(checkable=True)`）\n"
        "#[rustfmt::skip]\n"
        "pub const CHECKABLE: &[&str] = &[\n" + "\n".join(f"    {rust_str(c)}," for c in checkable) + "\n];\n"
        "\n"
        "/// 互斥的一組（Qt 版的 QActionGroup）：（可以都不勾, 指令 ID）\n"
        "#[rustfmt::skip]\n"
        "pub const EXCLUSIVE: &[(bool, &[&str])] = &[\n"
        + "\n".join(f"    ({'true' if o else 'false'}, &[{', '.join(rust_str(c) for c in ids)}])," for o, ids in exclusive)
        + "\n];\n"
    )


def test_rust_shortcut_table_is_fresh(qtbot, language):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    text = render(win)
    if os.environ.get("KARASTELLA_BLESS_RUST") == "1":
        OUT.write_text(text, encoding="utf-8", newline="\n")
    assert OUT.is_file(), f"還沒有 {OUT.name}：設 KARASTELLA_BLESS_RUST=1 跑這個測試產生"
    assert OUT.read_text(encoding="utf-8") == text, f"{OUT.name} 過期了：設 KARASTELLA_BLESS_RUST=1 跑這個測試重新產生"
