"""畫面上的時間與代碼的句子（diagnostics §3.3、§4.2；studio-ui §1.9）。

- `time_text(ms)`：時間的顯示（`mm:ss.mmm`，一小時以上加小時；負的加負號）。
- `clock_text(ms, fmt)`：傳輸控制列的時間照「檢視 ▸ 時間格式」（`mmss` 同上；`seconds` 是秒數到毫秒，例：`62.500`）。
- `code_text(code, args)`：代碼照 §4.1 查句子（有選句參數時先查那個值的一句，查不到退回代碼本身的一句），
  `{名稱}` 換成照型別顯示的值，次數參數當 Qt 的 n（英文的單複數）。結果一律當純文字顯示。
- 編碼、格式、外掛、播放器寫名稱，不寫內部代號；輸出檔由呼叫端換成檔名（第幾個檔，只有匯出那邊知道）。
"""

import re

from karastella_qt import plugins
from karastella_qt.codes_table import CODES
from karastella_qt.i18n import translate, translate_key

# 雙向控制字元（偽裝副檔名用的那幾個）：檔名與路徑裡換成看得見的符號（lyrics-ui §9.1；PV-92）
BIDI = {0x200E, 0x200F, 0x061C, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068, 0x2069}
# 外部的一行文字最多顯示多少字（超過的截斷加「…」）
EXTERNAL_MAX = 300


def one_line(text, limit=EXTERNAL_MAX):
    """外部字串收成一行：換行與其他控制字元換成空白，太長的截斷（PV-92）。"""
    s = "".join(" " if (ord(c) < 32 or 0x7F <= ord(c) < 0xA0 or c in "\u2028\u2029") else c for c in str(text or ""))
    s = " ".join(s.split())
    return s if len(s) <= limit else s[: limit - 1] + "…"


def visible_bidi(text):
    """檔名與路徑：雙向控制字元以可見符號顯示（例：〔U+202E〕），不讓檔名偽裝副檔名。"""
    return "".join(f"\u3014U+{ord(c):04X}\u3015" if ord(c) in BIDI else c for c in one_line(text))


def file_label(path):
    """檔名（畫面上顯示用；複製與寫檔照原字串）。"""
    from pathlib import Path

    return visible_bidi(Path(path).name)


def time_text(ms):
    if ms is None:
        return ""
    sign = "-" if ms < 0 else ""
    ms = abs(int(ms))
    h, rest = divmod(ms, 3_600_000)
    m, rest = divmod(rest, 60_000)
    s, frac = divmod(rest, 1000)
    if h:
        return f"{sign}{h}:{m:02d}:{s:02d}.{frac:03d}"
    return f"{sign}{m:02d}:{s:02d}.{frac:03d}"


def clock_text(ms, fmt="mmss"):
    if ms is None:
        return ""
    if fmt == "seconds":
        sign = "-" if ms < 0 else ""
        s, frac = divmod(abs(int(ms)), 1000)
        return f"{sign}{s}.{frac:03d}"
    return time_text(ms)


def parse_time(text):
    """輸入的時間 → 毫秒（有效時間）；看不懂時 None。收 `mm:ss.mmm`、`h:mm:ss.mmm`、`ss.mmm`，可以帶負號；
    小數不足三位照補零（`1:02.5` 是 62.500 秒）。"""
    t = text.strip().replace("−", "-").replace("：", ":").replace("．", ".")
    if not t:
        return None
    sign = -1 if t.startswith("-") else 1
    t = t.lstrip("+-")
    whole, _, frac = t.partition(".")
    if frac and (not frac.isdigit() or len(frac) > 3):
        return None
    parts = whole.split(":")
    if not 1 <= len(parts) <= 3 or not all(p.isdigit() for p in parts):
        return None
    nums = [int(p) for p in parts]
    if len(parts) > 1 and any(n >= 60 for n in nums[1:]):
        return None
    h, m, s = ([0] * (3 - len(nums)) + nums)
    ms = ((h * 60 + m) * 60 + s) * 1000 + (int(frac.ljust(3, "0")) if frac else 0)
    return sign * ms


# 內建的格式：（格式 id, 名稱, 副檔名）
FORMATS = (
    ("a2", "A2 LRC", "lrc"),
    ("spec", "タイムタグ仕様書", "lrc"),
    ("dot", "LRC（[mm:ss.xxx]）", "lrc"),
    ("simple", "Simple LRC", "lrc"),
    ("srt", "SRT", "srt"),
    ("vtt", "WebVTT", "vtt"),
    ("ass", "ASS", "ass"),
)
# 播放器的代號（外掛或桌面環境報的）→ 名稱
PLAYER_NAMES = {"fb2k": "foobar2000", "vlc": "VLC", "winamp": "Winamp", "aimp": "AIMP", "rhythmbox": "Rhythmbox", "elisa": "Elisa"}


def encoding_name(label):
    """顯示名稱＝語言或地區加正式名稱（encoding-detection §4.1、§7.1）；存的是 WHATWG 標籤。"""
    names = {
        "utf-8": translate("Encoding", "Unicode（UTF-8）"),
        "utf-16le": translate("Encoding", "Unicode（UTF-16LE）"),
        "utf-16be": translate("Encoding", "Unicode（UTF-16BE）"),
        "shift_jis": translate("Encoding", "日文（Shift_JIS）"),
        "euc-jp": translate("Encoding", "日文（EUC-JP）"),
        "iso-2022-jp": translate("Encoding", "日文（ISO-2022-JP）"),
        "gbk": translate("Encoding", "簡體中文（GBK）"),
        "gb18030": translate("Encoding", "簡體中文（GB18030）"),
        "big5": translate("Encoding", "繁體中文（Big5）"),
        "euc-kr": translate("Encoding", "韓文（EUC-KR）"),
        "windows-1252": translate("Encoding", "西歐（Windows-1252）"),
        "windows-1250": translate("Encoding", "中歐（Windows-1250）"),
        "windows-1251": translate("Encoding", "西里爾（Windows-1251）"),
        "windows-1253": translate("Encoding", "希臘（Windows-1253）"),
        "windows-1254": translate("Encoding", "土耳其（Windows-1254）"),
        "windows-1255": translate("Encoding", "希伯來（Windows-1255）"),
        "windows-1256": translate("Encoding", "阿拉伯（Windows-1256）"),
        "windows-1257": translate("Encoding", "波羅的海（Windows-1257）"),
        "windows-1258": translate("Encoding", "越南（Windows-1258）"),
        "windows-874": translate("Encoding", "泰文（Windows-874）"),
    }
    return names.get(label, label.upper() if label.startswith(("iso-", "koi8", "ibm")) else label)


def format_name(fid):
    """格式的名稱：內建的，或外掛描述檔裡寫的；不認得的照代號。"""
    return next((name for f, name, _ext in FORMATS if f == fid), None) or one_line(plugins.FORMATS.get(fid) or fid)


def plugin_name(plugin):
    """外掛的名稱（描述檔裡寫的）；沒掃到、沒寫名稱的照代號。"""
    return one_line(plugins.NAMES.get(plugin) or plugin)


def player_name(player):
    """播放器的名稱；不認得的照代號。"""
    return PLAYER_NAMES.get(player, player)


def _quote(text):
    return translate("Texts", "「{0}」").format(text)


def _value(kind, value):
    from PySide6.QtCore import QLocale

    if value is None:
        return ""
    if kind in ("count", "int") and isinstance(value, int):
        return QLocale().toString(value)
    if kind == "time" and isinstance(value, int):
        return time_text(value)
    if kind == "duration" and isinstance(value, int):
        if abs(value) < 60_000:
            return translate("Texts", "{0} 秒").format(QLocale().toString(value / 1000, "f", 1))
        return time_text(value)
    if kind == "bytes" and isinstance(value, int):
        return QLocale().formattedDataSize(value)
    if kind == "string":
        return _quote(str(value))
    if kind == "encoding":
        return encoding_name(str(value))
    if kind == "encodings":
        return translate("LyricsTable", "、").join(encoding_name(x) for x in str(value).split(","))
    if kind == "format":
        return format_name(str(value))
    if kind == "plugin":
        return plugin_name(str(value))
    if kind == "player":
        return player_name(str(value))
    if kind == "code" and isinstance(value, str):
        label = translate_key("Codes", f"{value}#label")
        return label if label != f"{value}#label" else value
    return str(value)


def code_label(code):
    """代碼的短名（diagnostics §4.1 的 `代碼#label`，例：「讀音的逐字時間」）；沒有短名時寫代碼本身。"""
    key = f"{code}#label"
    label = translate_key("Codes", key)
    return code if label == key else label


def code_text(code, args=None):
    """代碼的一句話（查不到翻譯時照 diagnostics §4.4 顯示代碼）。句子要填的參數少了的時候改用代碼的短名，不讓句子空一格。"""
    args = args or {}
    entry = CODES.get(code)
    if entry is None:
        return code
    _cat, _sev, params, select, _values = entry
    n = -1
    for name, kind, sentence, _opt in params:
        if sentence and kind == "count" and isinstance(args.get(name), int):
            n = args[name]
            break
    text = None
    if select and select in args:
        key = f"{code}#{select}={args[select]}"
        text = translate_key("Codes", key, n)
        if text == key:
            text = None
    if text is None:
        text = translate_key("Codes", code, n)
        if text == code:
            return code
    if any(sentence and not opt and args.get(name) is None and "{" + name + "}" in text for name, _kind, sentence, opt in params):
        short = translate_key("Codes", f"{code}#label")
        if short != f"{code}#label":
            return short
    # 一次填好：逐一取代的話，填進去的值（例如檔名）剛好有 `{format}` 這種字時會再被換一次
    values = {name: _value(kind, args.get(name)) for name, kind, sentence, _opt in params if sentence}
    return re.sub(r"\{(\w+)\}", lambda m: values.get(m[1], m[0]), text)
