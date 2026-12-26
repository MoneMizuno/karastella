"""前奏、間奏、尾奏的提示文字（暫定，PV-108）。桌面歌詞與 Studio 預覽共用。

- `[overlay] interlude_hint`：`note`（♪，預設）｜`position`（前奏／間奏／尾奏）｜`cheer`（鼓勵標語）｜`slogan`（仿 KTV 的
  標語，新名稱的意象；官方建置句尾署名）｜`slogan_plain`（仿 KTV 的標語，不帶名稱）｜`custom`
  （`interlude_hint_text`，可以放 `{title}`、`{artist}`）｜`none`（不顯示）。舊版不認得 `slogan_plain`，照預設顯示 ♪。
- `[overlay] interlude_gap_ms`：間奏的門檻（毫秒，預設 5000；這一首另外設的在「這首記住的設定」的 `interlude_gap_ms`）。
- 句子照介面的語言（三語各自造句，不從繁中直翻）；交給核心的是三串文字，第 k 次間奏用第 k 句（核心輪流）。
"""

from karastella_qt.i18n import translate

KINDS = ("note", "position", "cheer", "slogan", "slogan_plain", "custom", "none")
DEFAULT_KIND = "note"
# 間奏的門檻（毫秒）：範圍與預設
GAP_RANGE = (1000, 600_000)
DEFAULT_GAP_MS = 5000
# 自訂文字最多幾個字（和核心的 MAX_HINT_CHARS 一樣）
CUSTOM_MAX = 40


def kind_labels():
    """設定畫面的選項（值, 顯示文字）。"""
    return (
        ("note", translate("InterludeHint", "♪")),
        ("position", translate("InterludeHint", "前奏／間奏／尾奏")),
        ("cheer", translate("InterludeHint", "鼓勵標語（例：請掌聲鼓勵！）")),
        ("slogan", translate("InterludeHint", "仿 KTV 標語（例：星光一閃，歌聲接上）")),
        ("slogan_plain", translate("InterludeHint", "仿 KTV 標語・不帶名稱（例：字字有時，句句入耳）")),
        ("custom", translate("InterludeHint", "自訂文字")),
        ("none", translate("InterludeHint", "不顯示")),
    )


def slogans():
    """新名稱意象的那一組（第一句當前奏、最後一句當尾奏）；官方建置句尾加署名。"""
    from karastella_qt import brand

    sign = translate("InterludeHint", "——歌籟") if brand.OFFICIAL else ""
    return [s + sign for s in (
        translate("InterludeHint", "星光一閃，歌聲接上"),
        translate("InterludeHint", "歌聲稍歇，星光正亮"),
        translate("InterludeHint", "下一句，換你發光"),
        translate("InterludeHint", "字字如星，句句閃亮"),
    )]


def slogans_plain():
    """不帶名稱的那一組。"""
    return [
        translate("InterludeHint", "千言萬語，一字一拍"),
        translate("InterludeHint", "翻開歌詞的下一頁"),
        translate("InterludeHint", "一字不漏，準時開唱"),
        translate("InterludeHint", "字字有時，句句入耳"),
    ]


def _fill(text, title, artist):
    """自訂文字：換掉 `{title}`、`{artist}`，收成一行、截到上限（外部文字只當純文字）。"""
    s = str(text or "").replace("{title}", str(title or "")).replace("{artist}", str(artist or ""))
    s = " ".join("".join(" " if ord(c) < 32 or 0x7F <= ord(c) < 0xA0 else c for c in s).split())
    return s[:CUSTOM_MAX]


def texts(kind, custom="", title="", artist=""):
    """（前奏, 間奏, 尾奏）三串提示文字；不顯示時三串都是空的。看不懂的種類照預設（♪）。"""
    if kind not in KINDS:
        kind = DEFAULT_KIND
    note = translate("InterludeHint", "♪")
    if kind == "none":
        return [], [], []
    if kind == "position":
        return [translate("InterludeHint", "前奏")], [translate("InterludeHint", "間奏")], [translate("InterludeHint", "尾奏")]
    if kind == "cheer":
        return (
            [translate("InterludeHint", "準備好了嗎？")],
            [
                translate("InterludeHint", "請掌聲鼓勵！"),
                translate("InterludeHint", "休息一下，喝口水"),
                translate("InterludeHint", "大家一起來！"),
            ],
            [translate("InterludeHint", "謝謝收聽！")],
        )
    if kind in ("slogan", "slogan_plain"):
        s = slogans() if kind == "slogan" else slogans_plain()
        return [s[0]], s, [s[-1]]
    if kind == "custom":
        t = _fill(custom, title, artist)
        if t:
            return [t], [t], [t]
    return [note], [note], [note]


def gap_ms(v):
    """間奏的門檻：不合的值（不是整數、超出範圍）照預設。"""
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not GAP_RANGE[0] <= v <= GAP_RANGE[1]:
        return DEFAULT_GAP_MS
    return int(v)


def options(conf, title="", artist="", song_gap=None):
    """交給核心 `display`／`display_scene` 的參數。`conf(key)` 給分層後的值；`song_gap`＝這一首另外設的門檻。"""
    intro, mid, outro = texts(conf("overlay.interlude_hint"), conf("overlay.interlude_hint_text"), title, artist)
    ok = not isinstance(song_gap, bool) and isinstance(song_gap, (int, float)) and GAP_RANGE[0] <= song_gap <= GAP_RANGE[1]
    gap = int(song_gap) if ok else gap_ms(conf("overlay.interlude_gap_ms"))
    return {"interlude_gap_ms": gap, "hint_intro": intro, "hint_interlude": mid, "hint_outro": outro}
