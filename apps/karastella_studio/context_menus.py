"""右鍵選單（studio-ui §3.2；gui-style：右鍵選單必做）：歌詞表 S1～S7、S23，提示列 S25，主視窗的選單列、工具列、
面板標題列 S19 與停靠分頁列 S20，傳輸控制列 S21，快速打點 S27。

- 和選單列共用同一組 QAction（studio-ui §1.8）；只放已經做好的指令（還沒做的不出現），
  每一段做完就照 §3.2 的順序補上。
- 在行或單位上按右鍵時先選到那裡（指令作用在選取上）。
- 鍵盤：Menu 鍵、Shift+F10 叫出同一份選單（Qt 照鍵盤的位置給）。
"""

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QMenu

# S2：單位
UNIT = (
    "play.selection",
    "play.toSelection",
    None,
    "tag.setToPlayhead",
    "menu.tag.nudge",
    "tag.setTime",
    # 整段平移…（沒拉範圍時是這一行；PV-425）
    "tag.shift",
    "tag.clear",
    None,
    "lyric.seg.merge",
    "lyric.seg.mergePrev",
    "lyric.seg.split",
    None,
    "menu.lyric.reading",
    "menu.lyric.mark",
    None,
    "menu.tag.fill",
    None,
    "edit.copy",
    "edit.copyTimes",
    "edit.pasteTimes",
)
# S3：多選（多行或多單位）
MULTI = (
    "play.selection",
    "play.loop.selection",
    None,
    "tag.distribute",
    "tag.shift",
    "tag.scale",
    "tag.clear",
    "menu.tag.fill",
    None,
    "lyric.seg.merge",
    "menu.lyric.seg",
    None,
    "menu.lyric.mark",
    "menu.lyric.moveToTrack",
    None,
    "edit.cut",
    "edit.copy",
    "edit.delete",
    "edit.copyTimes",
    "edit.pasteTimes",
)
# S1、S23：行（行號或行內空白處）
LINE = (
    "play.selection",
    "play.loop.selection",
    None,
    "tag.tapMode",
    "menu.tag.target",
    None,
    "lyric.editLine",
    "menu.lyric.insertLine",
    "lyric.splitLine",
    "lyric.joinLine",
    "lyric.deleteLine",
    "menu.lyric.moveToTrack",
    None,
    "menu.lyric.seg",
    "menu.lyric.reading",
    "menu.lyric.mark",
    None,
    "menu.tag.fill",
    # 整段平移…（沒拉範圍時是這一行；PV-425）
    "tag.shift",
    "tag.clear",
    None,
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.copyTimes",
    "edit.pasteTimes",
)
# S23：同時歌詞列（列首或行內空白處）——同 S1，另在「移到軌 ▸」後面多「配對到行…」，最後是軌 ▸
_at = LINE.index("menu.lyric.moveToTrack") + 1
SIMULTANEOUS = LINE[:_at] + ("lyric.pairTo",) + LINE[_at:] + (None, "menu.lyric.track", None, "menu.view.simultaneous")
# S5：翻譯列、羅馬字列
TRANSLATION = ("lyric.editLine", "lyric.deleteLine", "menu.lyric.moveToTrack", "lyric.pairTo", None, "menu.lyric.track", None, "menu.view.translation")
# S7：空白處
EMPTY = ("edit.paste", "menu.lyric.insertLine", None, "file.open", "file.loadAudio", "file.relinkAudio")
# S4：讀音列
READING = ("menu.lyric.reading", None, "menu.view.reading")
# S6：欄位標題
HEADER = ("menu.view.sheetColumns", None, "menu.view.reading", "menu.view.simultaneous", "menu.view.translation")
# S25：開檔後的提示列
PROMPT = ("tools.conventions.openResults", "tools.conventions.revert", "tools.conventions.roles", None, "lyric.reading.auto")
# S27：快速打點的全螢幕畫面（quicktap.py）
QUICK = (
    "play.toggle",
    "play.loop.line",
    "menu.play.speed",
    None,
    "tag.target.line",
    "tag.target.word",
    "tag.target.reading",
    "tag.target.kana",
    None,
    "edit.undo",
    "edit.redo",
    None,
    "file.save",
    "play.calibrate",
    None,
    # 再按一次＝結束
    "tag.quickTap",
)
# S21：傳輸控制列的時間顯示與速度
TRANSPORT = ("menu.view.timeFormat", None, "menu.play.speed")


def build(win, items):
    """照 `items` 組一份選單：指令 ID、子選單 ID（`menu.` 開頭）或 None（分隔線）；沒登錄、停用的關係照選單列。"""
    reg = win.commands
    menus = getattr(win, "menus", {})
    menu = QMenu(win)
    pending = False
    for cid in items:
        if cid is None:
            pending = not menu.isEmpty()
            continue
        if cid.startswith("menu."):
            sub = menus.get(cid)
            if sub is None:
                continue
            if pending:
                menu.addSeparator()
                pending = False
            menu.addMenu(sub)
        elif cid in reg.ids():
            if cid == "file.relinkAudio" and not reg.action(cid).isEnabled():
                # 只在音檔遺失時出現（studio-ui §3.2 S7）
                continue
            if pending:
                menu.addSeparator()
                pending = False
            menu.addAction(reg.action(cid))
    return menu


def install(win):
    table = win.document.table
    table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)

    def menu_at(pos):
        """`pos`（viewport 座標）的右鍵選單；沒有項目時 None。在行或單位上時先選到那裡。"""
        at = table.station_at(pos)
        if at is None:
            index = table.indexAt(pos)
            if index.isValid():
                # 讀音列（S4）：先選到那一行
                s = win.document.session
                row = s.rows(index.row(), index.row() + 1)[0] if s is not None else None
                if row is None or row[0] != "reading":
                    return None
                if not table.menu_by_key:
                    win.editing.on_click(row[1], row[2], "head")
                items = READING
            else:
                items = EMPTY
        else:
            track, line, station, kind = at
            ranges = getattr(win, "ranges", None)
            if ranges is not None and ranges.in_range(track, line, station):
                # 在範圍裡按右鍵：不改選取（S3）
                menu = build(win, MULTI)
                return None if menu.isEmpty() else menu
            if not table.menu_by_key:
                win.editing.on_click(track, line, station)
            if kind in ("translation", "romanization"):
                items = TRANSLATION
            elif kind == "simultaneous" and station == "head":
                items = SIMULTANEOUS
            else:
                items = LINE if station == "head" else UNIT
                tidying = getattr(win, "tidying", None)
                if items is UNIT and (tidying is None or not tidying.fillable_here()):
                    # S2：只在後面接著未編標籤的停留字元時出現
                    items = tuple(x for x in UNIT if x != "menu.tag.fill")
                if (track, line) in table.model_.misaligned():
                    # 假名對不上原文的行：最上面直接給「自動對齊假名」
                    items = ("lyric.reading.autoAlign", None) + items
                elif (track, line) in table.model_.seg_differs():
                    # 讀進來已切好、和切分規則不同的行：最上面直接給「依規則重切本行…」
                    items = ("lyric.seg.resegLine", None) + items
        menu = build(win, items)
        return None if menu.isEmpty() else menu

    def show(pos):
        menu = menu_at(pos)
        if menu is not None:
            menu.exec(table.viewport().mapToGlobal(pos))

    table.customContextMenuRequested.connect(show)
    win.lyrics_menu = menu_at
    # S6：欄位標題
    header = table.horizontalHeader()
    header.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
    win.header_menu = lambda: build(win, HEADER)
    header.customContextMenuRequested.connect(lambda pos: win.header_menu().exec(header.mapToGlobal(pos)))
    # S25：開檔後的提示列
    prompt = win.document.prompt
    prompt.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
    win.prompt_menu = lambda: build(win, PROMPT)
    prompt.customContextMenuRequested.connect(lambda pos: win.prompt_menu().exec(prompt.mapToGlobal(pos)))
    # S21：傳輸控制列的時間顯示與速度
    win.transport_menu = lambda: build(win, TRANSPORT)
    for w in (win.transport.time_label, win.transport.speed_box):
        w.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        w.customContextMenuRequested.connect(lambda pos, w=w: win.transport_menu().exec(w.mapToGlobal(pos)))
    install_window_menu(win)
    return show


def window_menu(win):
    """S19、S20：Qt 的預設清單（各面板與工具列的顯示開關）＋ 工作區 ▸。"""
    menu = win.createPopupMenu() or QMenu(win)
    ws = getattr(win, "menus", {}).get("menu.view.workspace")
    if ws is not None:
        if menu.actions():
            menu.addSeparator()
        menu.addMenu(ws)
    return menu


def install_window_menu(win):
    """選單列、工具列、面板標題列、停靠分頁列上按右鍵：主視窗自己出選單（其他元件自己處理右鍵的不經過這裡）。"""
    from PySide6.QtWidgets import QDockWidget, QMenuBar, QTabBar, QToolBar

    win.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
    win.window_menu = lambda: window_menu(win)

    def show(pos):
        w = win.childAt(pos)
        while w is not None and w is not win:
            if isinstance(w, (QMenuBar, QToolBar, QDockWidget)) or (isinstance(w, QTabBar) and w.parentWidget() is win):
                win.window_menu().exec(win.mapToGlobal(pos))
                return
            w = w.parentWidget()

    win.customContextMenuRequested.connect(show)
