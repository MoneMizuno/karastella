"""桌面歌詞的選單目錄：系統匣 L1 與桌面歌詞本體 L2（design/studio-ui §3.3；lyrics-ui §9.3 的助記符）。

- 三語的文字與助記符一次定完（同 Studio 的 `karastella_studio.menus`）；情境 `LyricsMenu`，區分註記＝指令 ID。
- 畫面只放已登錄的指令。`tools/check_i18n.py` 檢查三語的助記符在同一層不重複。
- 動態子選單（螢幕、來源播放器）的內容由程式填、不設助記符，外部文字的 `&` 寫成 `&&`。
"""

from karastella_studio.menus import SEPARATOR, Item, Menu


def l1(translate):
    """系統匣的選單（L1）。"""
    return (
        Item("lyrics.visible", translate("LyricsMenu", "顯示桌面歌詞(&V)", "lyrics.visible")),
        Item("lyrics.interactive", translate("LyricsMenu", "互動模式(&I)", "lyrics.interactive")),
        SEPARATOR,
        Menu("menu.lyrics.mode", translate("LyricsMenu", "模式(&M)", "menu.lyrics.mode"), (
            Item("lyrics.mode.ktv", translate("LyricsMenu", "透明 KTV(&K)", "lyrics.mode.ktv")),
            Item("lyrics.mode.window", translate("LyricsMenu", "視窗樣式(&W)", "lyrics.mode.window")),
            Item("lyrics.mode.topmost", translate("LyricsMenu", "視窗置頂(&T)", "lyrics.mode.topmost")),
        )),
        Item("lyrics.translation", translate("LyricsMenu", "顯示翻譯(&T)", "lyrics.translation")),
        Menu("menu.lyrics.reading", translate("LyricsMenu", "讀音顯示(&Y)", "menu.lyrics.reading"), (
            Item("lyrics.reading.none", translate("LyricsMenu", "不顯示(&N)", "lyrics.reading.none")),
            Item("lyrics.reading.ruby", translate("LyricsMenu", "ルビ(&R)", "lyrics.reading.ruby")),
            Item("lyrics.reading.dual", translate("LyricsMenu", "雙行(&D)", "lyrics.reading.dual")),
        )),
        Menu("menu.lyrics.fontSize", translate("LyricsMenu", "字級(&Z)", "menu.lyrics.fontSize"), (
            Item("lyrics.fontSize.in", translate("LyricsMenu", "放大(&I)", "lyrics.fontSize.in")),
            Item("lyrics.fontSize.out", translate("LyricsMenu", "縮小(&O)", "lyrics.fontSize.out")),
            Item("lyrics.fontSize.reset", translate("LyricsMenu", "重設(&R)", "lyrics.fontSize.reset")),
        )),
        Menu("menu.lyrics.skin", translate("LyricsMenu", "樣式包(&K)", "menu.lyrics.skin"), (), dynamic=True),
        Menu("menu.lyrics.adjust", translate("LyricsMenu", "時間微調(&J)", "menu.lyrics.adjust"), (
            Item("lyrics.adjust.plus100", translate("LyricsMenu", "+100 ms(&1)", "lyrics.adjust.plus100")),
            Item("lyrics.adjust.minus100", translate("LyricsMenu", "−100 ms(&2)", "lyrics.adjust.minus100")),
            Item("lyrics.adjust.plus10", translate("LyricsMenu", "+10 ms(&3)", "lyrics.adjust.plus10")),
            Item("lyrics.adjust.minus10", translate("LyricsMenu", "−10 ms(&4)", "lyrics.adjust.minus10")),
            Item("lyrics.adjust.reset", translate("LyricsMenu", "歸零(&0)", "lyrics.adjust.reset")),
            SEPARATOR,
            Item("lyrics.adjust.align", translate("LyricsMenu", "按一下對齊(&A)", "lyrics.adjust.align")),
            Item("lyrics.adjust.remember", translate("LyricsMenu", "記住這首的微調(&S)", "lyrics.adjust.remember")),
            Item("lyrics.adjust.toGlobal", translate("LyricsMenu", "把這個值加到全域偏移(&G)", "lyrics.adjust.toGlobal")),
            SEPARATOR,
            Item("lyrics.adjust.help", translate("LyricsMenu", "微調的說明…(&H)", "lyrics.adjust.help")),
        )),
        Menu("menu.lyrics.screen", translate("LyricsMenu", "顯示在螢幕(&N)", "menu.lyrics.screen"), (), dynamic=True),
        Item("lyrics.resetWidth", translate("LyricsMenu", "重設寬度(&D)", "lyrics.resetWidth")),
        Menu("menu.lyrics.cjk", translate("LyricsMenu", "這首的漢字當作(&H)", "menu.lyrics.cjk"), (
            Item("lyrics.cjk.auto", translate("LyricsMenu", "自動(&A)", "lyrics.cjk.auto")),
            Item("lyrics.cjk.ja", translate("LyricsMenu", "日文(&J)", "lyrics.cjk.ja")),
            Item("lyrics.cjk.zhHant", translate("LyricsMenu", "中文（繁）(&T)", "lyrics.cjk.zhHant")),
            Item("lyrics.cjk.zhHans", translate("LyricsMenu", "中文（簡）(&S)", "lyrics.cjk.zhHans")),
        )),
        Menu("menu.lyrics.gap", translate("LyricsMenu", "這首的間奏門檻(&G)", "menu.lyrics.gap"), (
            Item("lyrics.gap.default", translate("LyricsMenu", "依設定(&D)", "lyrics.gap.default")),
            Item("lyrics.gap.3", translate("LyricsMenu", "3 秒(&3)", "lyrics.gap.3")),
            Item("lyrics.gap.5", translate("LyricsMenu", "5 秒(&5)", "lyrics.gap.5")),
            Item("lyrics.gap.8", translate("LyricsMenu", "8 秒(&8)", "lyrics.gap.8")),
            Item("lyrics.gap.10", translate("LyricsMenu", "10 秒(&0)", "lyrics.gap.10")),
            Item("lyrics.gap.15", translate("LyricsMenu", "15 秒(&L)", "lyrics.gap.15")),
            Item("lyrics.gap.20", translate("LyricsMenu", "20 秒(&2)", "lyrics.gap.20")),
        )),
        SEPARATOR,
        Menu("menu.lyrics.source", translate("LyricsMenu", "來源播放器(&P)", "menu.lyrics.source"), (), dynamic=True),
        Item("lyrics.choose", translate("LyricsMenu", "改選歌詞…(&C)", "lyrics.choose")),
        Item("lyrics.research", translate("LyricsMenu", "重新搜尋歌詞(&R)", "lyrics.research")),
        Item("lyrics.openInEditor", translate("LyricsMenu", "在編輯器開啟目前歌詞(&E)", "lyrics.openInEditor")),
        SEPARATOR,
        Item("lyrics.panel", translate("LyricsMenu", "顯示控制面板(&W)", "lyrics.panel")),
        SEPARATOR,
        Item("lyrics.settings", translate("LyricsMenu", "設定…(&S)", "lyrics.settings")),
        Item("lyrics.about", translate("LyricsMenu", "關於 {lyrics}(&A)", "lyrics.about")),
        SEPARATOR,
        Item("lyrics.quit", translate("LyricsMenu", "結束桌面歌詞(&X)", "lyrics.quit")),
    )


def l2(translate):
    """桌面歌詞本體的右鍵選單（L2：互動模式或視窗樣式）：同 L1＋結束互動模式。"""
    return (
        *l1(translate),
        SEPARATOR,
        Item("lyrics.interactive.end", translate("LyricsMenu", "結束互動模式(&Q)", "lyrics.interactive.end")),
    )


def nudge(translate):
    """互動模式右上角點目前值打開的小選單（design/offset-nudge §4.2）：和系統匣「時間微調 ▸」同一組指令。"""
    return (
        Item("lyrics.adjust.minus10", translate("LyricsMenu", "−10 ms(&4)", "lyrics.adjust.minus10")),
        Item("lyrics.adjust.plus10", translate("LyricsMenu", "+10 ms(&3)", "lyrics.adjust.plus10")),
        Item("lyrics.adjust.reset", translate("LyricsMenu", "歸零(&0)", "lyrics.adjust.reset")),
        SEPARATOR,
        Item("lyrics.adjust.remember", translate("LyricsMenu", "記住這首的微調(&S)", "lyrics.adjust.remember")),
        Item("lyrics.adjust.toGlobal", translate("LyricsMenu", "把這個值加到全域偏移(&G)", "lyrics.adjust.toGlobal")),
        SEPARATOR,
        Item("lyrics.adjust.help", translate("LyricsMenu", "微調的說明…(&H)", "lyrics.adjust.help")),
    )


def source_auto(translate):
    """「來源播放器 ▸」的第一項（動態清單，不設助記符）。"""
    return translate("LyricsMenu", "自動（最近開始播放或換曲的播放器）")


def tray_clicks(translate, first="toggle_visible"):
    """系統匣圖示按一下、連按兩下可選的動作：（設定值, 顯示的字）。`first`：排第一的
    （設定沒有值時用第一個；按一下預設切換顯示、連按兩下預設開啟控制面板）。"""
    acts = [
        ("toggle_visible", translate("LyricsSettings", "切換顯示桌面歌詞")),
        ("panel", translate("LyricsSettings", "開啟控制面板")),
        ("menu", translate("LyricsSettings", "開啟選單")),
        ("interactive", translate("LyricsSettings", "進出互動模式")),
        ("settings", translate("LyricsSettings", "開啟設定")),
        ("none", translate("LyricsSettings", "不做事")),
    ]
    acts.sort(key=lambda a: a[0] != first)
    return acts


def skin_manage(translate):
    """「樣式包 ▸」清單的最後一項（固定的，有助記符；清單本身不設）。"""
    return translate("LyricsMenu", "管理…(&M)", "lyrics.skin.manage")
