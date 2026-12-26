"""Rust 版 Studio 的右鍵選單資料（`crates/karastella-ui-slint/src/studio_context_data.rs`，tools/gen_studio_context.py 產生）
跟 Qt 版同一份來源：

- 產生檔沒過期（Qt 版改了右鍵選單的表，沒重跑工具就不過；重跑：`python -I -B -X utf8 tools/gen_studio_context.py`）。
- 工具裡照抄的那幾區（時間軸、屬性、驗證、文字、讀音、翻譯、預覽、主視窗、狀態列）：用真的主視窗在對應的狀態下建出 Qt 的
  右鍵選單，和資料照同樣的條件算出來的項目逐項比對（分隔線照選單列的規則收斂）。選單只建出來看項目，不叫出來。
- 每一區至少一項；指令 ID 都在 Qt 的指令表裡、子選單 ID 都是選單列的子選單。

文件是合成的句子（不是歌詞）。
"""

import importlib.util
from pathlib import Path

import pytest
from karastella_studio.app import build_main_window
from PySide6.QtCore import QPoint, QPointF, Qt
from PySide6.QtWidgets import QDockWidget, QToolBar

ROOT = Path(__file__).resolve().parents[2]


def gen():
    spec = importlib.util.spec_from_file_location("_gen_studio_context", ROOT / "tools" / "gen_studio_context.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


G = gen()

# 四組同時開始的行（主＋翻譯，開檔時分出翻譯軌）；第 2 行第 3 個單位比第 2 個早（驗證有「標籤逆序」，有快速修正）
LRC = (
    "[00:01.00]<00:01.00>海<00:01.50>を<00:02.00>見<00:02.50>る<00:02.80>\n"
    "[00:01.00]看見大海\n"
    "[00:04.00]<00:04.00>山<00:04.50>に<00:04.20>登<00:05.00>る<00:05.30>\n"
    "[00:04.00]攀登高山\n"
    "[00:07.00]<00:07.00>空<00:07.50>が<00:08.00>青<00:08.50>い<00:08.80>\n"
    "[00:07.00]天空很藍\n"
    "[00:10.00]<00:10.00>風<00:10.50>が<00:11.00>吹<00:11.50>く<00:11.80>\n"
    "[00:10.00]風在吹\n"
)


def test_generated_file_is_fresh():
    out = ROOT / G.OUT
    assert out.is_file(), "還沒有 studio_context_data.rs：跑 tools/gen_studio_context.py"
    assert out.read_text(encoding="utf-8") == G.render(ROOT), "studio_context_data.rs 過期了：重跑 tools/gen_studio_context.py"


def expected(sid, conds=()):
    """資料照條件算出來的項目（分隔線收斂）：指令或子選單 ID、("local", id, 文字)、"@text"、"@docks"、None＝分隔線。"""
    out, pending = [], False
    for x in G.areas(ROOT)[sid]:
        if isinstance(x, tuple) and x[0] == "when":
            if x[1] not in conds:
                continue
            x = x[2]
        if x is None:
            pending = bool(out)
            continue
        if isinstance(x, tuple):
            x = ("local", x[1], x[3])
        if pending:
            out.append(None)
            pending = False
        out.append(x)
    return out


def actual(win, menu):
    """Qt 的選單照同樣的寫法：內建文字選單的項目收成一個 "@text"、面板與工具列的開關收成 "@docks"（中間的分隔線一起收掉）；
    沒有 objectName 的動作用文字。分隔線收斂。"""
    toggles = {d.toggleViewAction() for d in win.findChildren(QDockWidget)} | {t.toggleViewAction() for t in win.findChildren(QToolBar)}
    out, pending = [], False
    for a in menu.actions():
        if a.isSeparator():
            pending = bool(out)
            continue
        name = a.objectName() or (a.menu().objectName() if a.menu() else "")
        if name in ("edit-undo", "edit-redo", "edit-cut", "edit-copy", "edit-paste", "edit-delete", "select-all"):
            tok = "@text"
        elif a in toggles:
            tok = "@docks"
        else:
            tok = name or a.text()
        if out and tok in ("@text", "@docks") and out[-1] == tok:
            pending = False
            continue
        if pending:
            out.append(None)
            pending = False
        out.append(tok)
    return out


def same(win, want, got):
    """比對：本地的子選單與動作，Qt 有 objectName 時是 ID、沒有時是文字，兩種都算對；選單列的子選單在 Qt 那一側
    另建一份同名的（例：驗證的「篩選 ▸」）時比標題。"""
    if len(want) != len(got):
        return False
    for w, g in zip(want, got, strict=True):
        if isinstance(w, tuple):
            ok = g in (w[1], w[2])
        elif isinstance(w, str) and w.startswith("menu."):
            ok = g in (w, win.menus[w].title())
        else:
            ok = w == g
        if not ok:
            return False
    return True


def check(win, sid, menu, conds=()):
    want, got = expected(sid, conds), actual(win, menu)
    assert same(win, want, got), (sid, want, got)


@pytest.fixture
def win(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    w = build_main_window()
    qtbot.addWidget(w)
    w.resize(1400, 800)
    w.show()
    p = tmp_path / "song.lrc"
    p.write_text(LRC, encoding="utf-8")
    w.document.open_path(p)
    qtbot.waitUntil(lambda: not w.document.busy, timeout=10_000)
    qtbot.waitExposed(w.timeline.view)
    return w


def test_timeline_areas_match_qt(qtbot, win):
    tl, view = win.timeline, win.timeline.view
    m = view.metrics()

    def at(p):
        tl.context_lane = view.lane_at(p.y())
        return tl.build_context_menu(view.hit(QPointF(p)), view.t_of(p.x()))

    # S8：波形空白處（沒有音檔：不是「遺失」，沒有重新定位）
    check(win, "S8", at(QPoint(m["label"] + 5, m["ruler"] + 5)))
    # S9：單位方塊
    rects = {lane[0]: (y, sub) for lane, y, _h, sub in view.lane_rects()}
    sp = tl.spans(0, 10_000)[1]
    y, sub_h = rects[tl.core_lanes[sp[0]][0]]
    p = QPoint(round((view.x_of(sp[5]) + view.x_of(sp[6])) / 2), round(y + sp[1] * sub_h + sub_h / 2))
    check(win, "S9", at(p))
    # S11：A-B 循環區
    win.transport.loop_a, win.transport.loop_b = 1000.0, 2500.0
    check(win, "S11", tl.build_context_menu(("wave", None), 1500.0))
    win.transport.loop_a = win.transport.loop_b = None
    # S24：翻譯列的列名
    lane = next(ln for ln in tl.lanes if ln[1] == "translation")
    tl.context_lane = lane
    check(win, "S24", tl.build_context_menu(("label", None), 0.0), ("LaneTranslation", "LaneTrack"))
    # S10：拖曳出的選取範圍
    _lane, y0, _h, sub0 = view.lane_rects()[0]
    y = round(y0 + sub0 / 2)
    x0, x1 = round(view.x_of(1200)), round(view.x_of(2200))
    qtbot.mousePress(view, Qt.MouseButton.LeftButton, pos=QPoint(x0, y))
    for x in range(x0, x1 + 1, max(1, (x1 - x0) // 6)):
        qtbot.mouseMove(view, QPoint(x, y))
    qtbot.mouseRelease(view, Qt.MouseButton.LeftButton, pos=QPoint(x1, y))
    assert win.document.session.selection_range() is not None
    check(win, "S10", at(QPoint(round(view.x_of(1700)), y)))


def test_panel_areas_match_qt(win):
    s = win.document.session
    main = [r for r in s.rows(0, s.row_count()) if r[0] == "main"]
    win.editing.on_click(main[0][1], main[0][2], 1)
    # S12：屬性的時間欄位
    check(win, "S12", win.properties.time.build_context_menu())
    # S14：驗證（有快速修正的「標籤逆序」）
    v = win.validation
    v.refresh()
    for i in range(v.tree.topLevelItemCount()):
        v.tree.setCurrentItem(v.tree.topLevelItem(i))
        if v.current() is not None and v.current().code == "time.non_monotonic":
            break
    assert v.current().code == "time.non_monotonic"
    check(win, "S14", v.build_context_menu(), ("HasQuickFix",))
    # 驗證另建的「篩選 ▸」和選單列的是同一組指令
    local = next(a.menu() for a in v.build_context_menu().actions() if a.menu() is not None and a.text() == win.menus["menu.tools.validate.filter"].title())
    assert [a.objectName() for a in local.actions()] == [a.objectName() for a in win.menus["menu.tools.validate.filter"].actions() if not a.isSeparator()]
    # S15、S16：文字面板、讀音面板
    check(win, "S15", win.textpanel.build_context_menu())
    check(win, "S16", win.reading_panel.build_context_menu())
    # S17：翻譯面板選的是翻譯軌
    check(win, "S17", win.translation_panel.build_track_menu(), ("TrackTranslation",))
    # S18：即時預覽
    check(win, "S18", win.preview.build_context_menu())
    # S19、S20：主視窗（面板與工具列的開關＋工作區 ▸）
    check(win, "S19", win.window_menu())
    check(win, "S20", win.window_menu())
    # S22：狀態列（一般的欄位；輸出裝置欄）
    sf = win.status_fields
    check(win, "S22", sf.build_context_menu(win.document.format_label))
    check(win, "S22", sf.build_context_menu(win.transport.device_label), ("FieldDevice",))
    check(win, "S22", sf.build_context_menu(win.validation.counts), ("FieldDiagnostics",))
    # S26：觸控打點鈕
    check(win, "S26", win.tap_pad.build_context_menu())
    # S27：快速打點
    check(win, "S27", win.quick_tap.build_context_menu())


def test_every_area_has_items_and_known_ids(win):
    reg, menus = win.commands, win.menus
    areas = G.areas(ROOT)
    assert list(areas) == [f"S{i}" for i in range(1, 28)]
    for sid, items in areas.items():
        flat = [x[2] if isinstance(x, tuple) and x[0] == "when" else x for x in items]
        assert any(x is not None for x in flat), sid
        for x in flat:
            if isinstance(x, str) and not x.startswith("@"):
                if x.startswith("menu."):
                    assert x in menus, (sid, x)
                else:
                    assert x in reg.ids(), (sid, x)
            elif isinstance(x, tuple) and x[0] == "local":
                assert all(c in reg.ids() for c in x[4]), (sid, x)
    for cid in G.quick_fix(ROOT).values():
        assert cid in reg.ids(), cid
