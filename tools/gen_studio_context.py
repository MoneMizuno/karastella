"""Studio Rust 版的右鍵選單資料（studio-ui §3.2 的 S1～S27）：從 Qt 版建右鍵選單的地方產生
`crates/karastella-ui-slint/src/studio_context_data.rs`，兩邊同一份來源。

- 歌詞表、提示列、傳輸控制列的項目直接讀 `apps/karastella_studio/context_menus.py` 的表（LINE、UNIT…）。
- 其他區的項目在 Qt 版是寫在各模組的 `build_context_menu` 裡（時間軸、屬性、驗證、文字、讀音、翻譯、預覽、狀態列、
  主視窗）：照那些程式抄在下面的 `HAND`，`apps/tests/test_rust_context.py` 用真的主視窗在對應的狀態下建出 Qt 的選單逐項比對，
  Qt 版改了、這裡沒跟上就不過。快速修正的「代碼 → 指令」讀 `apps/karastella_studio/tidy.py` 的 `QUICK_FIX`。
- 只存結構（指令 ID、子選單 ID、分隔線、條件）；文字照指令表（`studio_menus::text_of`、情境 `Menu`）。只在右鍵出現、
  不在指令表的子選單與動作（例：驗證的「快速修正」「複製」）另存情境與繁中原文，照 Qt 的 .ts 翻。
- 條件（`Cond`）：只在某些狀態出現的項目，例：S2 的「停留字元補完 ▸」只在後面接著未編標籤的停留字元時出現。

用法：python -I -B -X utf8 tools/gen_studio_context.py [根目錄]（要 PySide6：讀 context_menus.py 的表時會載入它）
"""

import ast
import importlib.util
import sys
from pathlib import Path

OUT = Path("crates") / "karastella-ui-slint" / "src" / "studio_context_data.rs"

# 條件（studio_context.rs 的 Cond；Always 不寫）
CONDS = {
    "KanaMisaligned": "這一行的假名對不上原文（最上面多「自動對齊假名」）",
    "SegDiffers": "這一行讀進來已切好、和切分規則不同，而且不是假名對不上的行（最上面多「依規則重切本行…」）",
    "Fillable": "後面接著未編標籤的停留字元（S2 的「停留字元補完 ▸」）",
    "AudioMissing": "音檔遺失（「重新定位音訊…」）",
    "LaneSimultaneous": "按在時間軸的同時歌詞列",
    "LaneTranslation": "按在時間軸的翻譯或羅馬字列",
    "LaneTrack": "按在時間軸的同時歌詞、翻譯或羅馬字列，而且那條軌有行（先選到點的位置附近那一行，軌 ▸ 作用在那條軌）",
    "TrackSimultaneous": "翻譯面板選的是同時歌詞軌",
    "TrackTranslation": "翻譯面板選的是翻譯或羅馬字軌",
    "FieldWorkdir": "按在狀態列的工作目錄欄",
    "FieldDevice": "按在狀態列的輸出裝置欄",
    "FieldDiagnostics": "按在狀態列的診斷計數欄",
    "HasQuickFix": "選到的診斷有快速修正（QUICK_FIX 的代碼、讀音時間的兩種、辨識的建議）",
    "Reminder": "選到的診斷是提醒類",
    "Recognize": "選到的是辨識的建議",
}


def when(cond, entry):
    assert cond in CONDS, cond
    return ("when", cond, entry)


def local_menu(mid, ctx, text, items=(), dynamic=False):
    return ("local", mid, ctx, text, tuple(items), dynamic)


def local_action(aid, ctx, text):
    return ("action", aid, ctx, text)


TEXT = "@text"  # 文字輸入元件的內建文字選單（復原、重做、剪下、複製、貼上、刪除、全選）
DOCKS = "@docks"  # 各面板與工具列的顯示開關（Qt 的 createPopupMenu）

# Qt 版寫在各模組 build_context_menu 裡的區（apps/tests/test_rust_context.py 逐項比對）
HAND = {
    # timeline.py Timeline.build_context_menu：時間尺或波形空白處
    "S8": (
        "context.playHere", "context.playheadHere", None,
        "context.loopAHere", "context.loopBHere", "play.loop.clear", None,
        "menu.view.timeline", None,
        when("AudioMissing", "file.relinkAudio"),
    ),
    # 同上：單位方塊（S2 不含文字類的項目）＋ 選取整行
    "S9": (
        "play.selection", "play.toSelection", None,
        "tag.setToPlayhead", "menu.tag.nudge", "tag.setTime", "tag.shift", "tag.clear", None,
        "lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", None,
        "menu.lyric.mark", None,
        when("Fillable", "menu.tag.fill"), None,
        "edit.copy", "edit.copyTimes", "edit.pasteTimes", "edit.selectLine",
    ),
    # 同上：拖曳出的選取範圍
    "S10": (
        "play.selection", "play.loop.selection", None,
        "view.timeline.zoomSelection", None,
        "tag.distribute", "tag.shift", "tag.scale", "tag.clear",
    ),
    # 同上：A-B 循環區
    "S11": ("play.loop.enable", "play.loop.clear", "play.loop.line"),
    # panels.py TimeEdit.build_context_menu：屬性的時間欄位
    "S12": (
        TEXT, None, "tag.setToPlayhead",
        "menu.tag.nudge",
        "tag.clear",
    ),
    # 屬性的其他文字欄位：Qt 內建的文字選單
    "S13": (TEXT,),
    # validation.py Validation.build_context_menu
    "S14": (
        "tools.validate.goto",
        when("HasQuickFix", local_menu("validation.quickFix", "Validation", "快速修正(&Q)", dynamic=True)), None,
        local_action("validation.copy", "Validation", "複製(&C)"), None,
        "menu.tools.validate.filter", None,
        when("Reminder", "tools.validate.dontShow"), None,
        when("Recognize", "tools.validate.skip"),
    ),
    # textpanel.py TextPanel.build_context_menu
    "S15": (TEXT, None, "lyric.applyText", "lyric.discardText", None, "view.whitespace"),
    # panels.py ReadingPanel.build_context_menu
    "S16": (TEXT, None, "menu.lyric.reading"),
    # translation_panel.py TranslationPanel.build_track_menu
    "S17": (
        "menu.lyric.track", None,
        when("TrackSimultaneous", "menu.view.simultaneous"),
        when("TrackTranslation", "menu.view.translation"),
    ),
    # preview.py Preview.build_context_menu
    "S18": ("menu.view.preview", "menu.view.reading", None, "view.preview.look.edit", "play.toggle"),
    # context_menus.py window_menu：選單列、工具列、面板標題列
    "S19": (DOCKS, None, "menu.view.workspace"),
    # 同上：停靠分頁列
    "S20": (DOCKS, None, "menu.view.workspace"),
    # statusbar.py StatusFields.build_context_menu
    "S22": (
        "menu.view.statusFields", None,
        when("FieldWorkdir", "menu.file.workdir"),
        when("FieldDevice", "play.calibrate"),
        when("FieldDevice", "menu.play.device"),
        when("FieldDiagnostics", "view.panel.validation"),
    ),
    # timeline.py Timeline.build_context_menu：列名與列內空白處（讀音、同時歌詞、翻譯列）
    "S24": (
        "context.playHere", "context.playheadHere", None,
        "menu.view.timeline", None,
        when("LaneSimultaneous", "menu.view.simultaneous"),
        when("LaneTranslation", "menu.view.translation"), None,
        when("LaneTrack", "menu.lyric.track"),
    ),
    # tappad.py TapPad.build_context_menu
    "S26": ("tag.tapMode", "menu.tag.target", None, "view.panel.tapPad"),
}

PLACES = {
    "S1": "歌詞表：行（行號或行內空白處）",
    "S2": "歌詞表：單位",
    "S3": "歌詞表：多選（多行或多單位，在範圍裡按）",
    "S4": "歌詞表：讀音列",
    "S5": "歌詞表：翻譯列",
    "S6": "歌詞表：欄位標題",
    "S7": "歌詞表：空白處（沒有行時或表尾）",
    "S8": "時間軸：時間尺或波形空白處",
    "S9": "時間軸：單位方塊",
    "S10": "時間軸：拖曳出的選取範圍",
    "S11": "時間軸：A-B 循環區",
    "S12": "屬性：時間欄位",
    "S13": "屬性：其他文字欄位",
    "S14": "驗證：診斷項目",
    "S15": "文字面板",
    "S16": "讀音面板",
    "S17": "翻譯面板：軌清單項目",
    "S18": "即時預覽",
    "S19": "選單列、工具列、面板標題列",
    "S20": "停靠分頁列",
    "S21": "傳輸控制列：時間顯示、速度",
    "S22": "狀態列",
    "S23": "歌詞表：同時歌詞列（列首或行內空白處）",
    "S24": "時間軸：列名與列內空白處（讀音、同時歌詞、翻譯列）",
    "S25": "歌詞表上方的提示列",
    "S26": "觸控打點鈕：打點區、控制列上的一顆",
    "S27": "快速打點的全螢幕畫面",
}


def _load(root, name):
    spec = importlib.util.spec_from_file_location(f"_studio_{name}", root / "apps" / "karastella_studio" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def quick_fix(root):
    """tidy.py 的 QUICK_FIX（字面的 dict；不載入那個模組）。"""
    tree = ast.parse((root / "apps" / "karastella_studio" / "tidy.py").read_text(encoding="utf-8"))
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "QUICK_FIX" for t in node.targets):
            return ast.literal_eval(node.value)
    raise SystemExit("tidy.py 裡找不到 QUICK_FIX")


def areas(root):
    """{編號: 項目的序列}（S1～S27）。"""
    cm = _load(Path(root), "context_menus")

    def table(items, fill_when=None, relink_when=None):
        out = []
        for x in items:
            if fill_when and x == "menu.tag.fill":
                out.append(when(fill_when, x))
            elif relink_when and x == "file.relinkAudio":
                out.append(when(relink_when, x))
            else:
                out.append(x)
        return tuple(out)

    # 行頭與單位：假名對不上的行最上面多「自動對齊假名」，否則和切分規則不同的行多「依規則重切本行…」（context_menus.install）
    prefix = (when("KanaMisaligned", "lyric.reading.autoAlign"), when("SegDiffers", "lyric.seg.resegLine"), None)
    out = {
        "S1": prefix + table(cm.LINE),
        "S2": prefix + table(cm.UNIT, fill_when="Fillable"),
        "S3": table(cm.MULTI),
        "S4": table(cm.READING),
        "S5": table(cm.TRANSLATION),
        "S6": table(cm.HEADER),
        "S7": table(cm.EMPTY, relink_when="AudioMissing"),
        "S21": table(cm.TRANSPORT),
        "S23": table(cm.SIMULTANEOUS),
        "S25": table(cm.PROMPT),
        "S27": table(cm.QUICK),
    }
    out.update(HAND)
    order = sorted(out, key=lambda k: int(k[1:]))
    assert order == [f"S{i}" for i in range(1, 28)], order
    return {k: out[k] for k in order}


def _s(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _item(x):
    if x is None:
        return "Item::Separator"
    if x == TEXT:
        return "Item::TextStandard"
    if x == DOCKS:
        return "Item::DockToggles"
    if isinstance(x, str):
        return f"Item::Sub({_s(x)})" if x.startswith("menu.") else f"Item::Cmd({_s(x)})"
    if x[0] == "local":
        _k, mid, ctx, text, items, dynamic = x
        kids = ", ".join(_s(i) for i in items)
        return (
            f"Item::Local(LocalMenu {{ id: {_s(mid)}, ctx: {_s(ctx)}, text: {_s(text)}, "
            f"items: &[{kids}], dynamic: {'true' if dynamic else 'false'} }})"
        )
    if x[0] == "action":
        _k, aid, ctx, text = x
        return f"Item::Action(LocalAction {{ id: {_s(aid)}, ctx: {_s(ctx)}, text: {_s(text)} }})"
    raise ValueError(x)


def _entry(x):
    if isinstance(x, tuple) and x and x[0] == "when":
        return f"Entry(Cond::{x[1]}, {_item(x[2])}),"
    return f"Entry(Cond::Always, {_item(x)}),"


def render(root):
    root = Path(root)
    blocks = []
    for sid, items in areas(root).items():
        rows = "\n".join(f"            {_entry(x)}" for x in items)
        blocks.append(f"    Area {{\n        id: {_s(sid)},\n        place: {_s(PLACES[sid])},\n        entries: &[\n{rows}\n        ],\n    }},")
    fixes = "\n".join(f"    ({_s(code)}, {_s(cid)})," for code, cid in quick_fix(root).items())
    return (
        "// tools/gen_studio_context.py 從 Qt 版建右鍵選單的地方產生；別手改（Qt 版改了就重跑，apps/tests/test_rust_context.py 會比對）。\n"
        "\n"
        "/// 右鍵選單的每一區（studio-ui §3.2 的 S1～S27），照 Qt 版的順序與分隔線；條件見 `Cond`。\n"
        "#[rustfmt::skip]\n"
        "pub const AREAS: &[Area] = &[\n" + "\n".join(blocks) + "\n];\n"
        "\n"
        "/// 驗證的快速修正：（診斷代碼, 指令 ID）（Qt 版 tidy.py 的 QUICK_FIX）。讀音時間的兩種與辨識的建議另外處理（S14）。\n"
        "#[rustfmt::skip]\n"
        "pub const QUICK_FIX: &[(&str, &str)] = &[\n" + fixes + "\n];\n"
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
