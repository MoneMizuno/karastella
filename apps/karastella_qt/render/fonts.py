"""字型表（overlay-design §3；lyrics-ui §3.3「文字系統 → 字型」）。

顯示視圖的每一段只帶字型代號（`ja`、`zh-Hant`…；核心 `fontrun` 分好段、`zh` 已照全域預設定好去處）；
這裡把代號換成**一串字型**（依序、缺字就用下一個、最後是系統預設），做成設好 `setFamilies` 的 `QFont` 交給 QML。

- 這一版的 QML（Qt 6.11）`font` 沒有 `families` 可寫，`Qt.font({families})` 也只留下一個；從 Python 交 `QFont` 進去，
  清單整串保留，畫出來也照清單找替代（實測：清單第一個是沒裝的字型時，畫出來和只設第二個逐像素一樣）。
- 字型有沒有裝用 `QFontDatabase.families` 判斷（`QRawFont.fromFont` 對沒裝的字型會拿替代字型回來）。
  **內建預設清單裡沒裝的**直接略過、不提示；**你自己設的字型沒裝**→ `missing_fonts` 記下（`overlay.font_missing`）。
- 缺字：每一段的字逐字對清單查（`QRawFont.supportsCharacter`），結果依（代號、字）快取；清單裡每個字型都沒有那個字時
  記一次那種文字（`overlay.glyph_missing`）。清單是空的（系統預設）就不查。
- emoji 用系統的彩色 emoji 字型（不在 `script_font_map` 裡，也不讓你改；char-classes §5.1）。
- 字型風格（`overlay.font_style`）：明體（預設；明體包）／黑體（黑體包，有掃到才出現）／系統字型／
  自訂（用你設的 `script_font_map`）。風格決定每種文字的預設清單（後面接系統字型當後備）；樣式包的 `script_font_map` 疊在上面；
  你的 `script_font_map` 只在「自訂」時用。舊的設定檔沒有風格、但設過 `script_font_map` 的，當作「自訂」。
"""

import sys
import unicodedata

CODES = ("ja", "zh-Hant", "zh-Hans", "zh", "ko", "latin", "emoji", "other")

# 預設字型表（暫定，PV-82）。沒裝的照順序略過；空清單＝系統預設
DEFAULT_MAP = {
    "ja": ("Noto Sans JP", "Yu Gothic UI", "Meiryo"),
    "zh-Hant": ("Noto Sans TC", "Microsoft JhengHei"),
    "zh-Hans": ("Noto Sans SC", "Microsoft YaHei"),
    "ko": ("Noto Sans KR", "Malgun Gothic"),
    "latin": (),
    "other": (),
}

# 字型風格
STYLES = ("mincho", "gothic", "system", "custom")
# 明體包、黑體包裡的字型家族（tools/fontpack.py；簡體中文預設也用尙古 TC）
PACKS = {
    "mincho": {
        "ja": ("GenYoMin2 PJP",),
        "zh-Hant": ("Shanggu Serif TC VF",),
        "zh-Hans": ("Shanggu Serif TC VF",),
        "ko": ("Source Han Serif KR",),
        "latin": ("Shanggu Serif TC VF",),
        "other": (),
    },
    "gothic": {
        "ja": ("GenYoGothic2 PJP",),
        "zh-Hant": ("Shanggu Sans TC VF",),
        "zh-Hans": ("Shanggu Sans TC VF",),
        "ko": ("Source Han Sans KR",),
        "latin": ("Shanggu Sans TC VF",),
        "other": (),
    },
}


def pack_families(style):
    """這個字型包裡的字型家族。"""
    return sorted({f for lst in PACKS.get(style, {}).values() for f in lst})


def style_map(style):
    """風格的預設清單：字型包的，後面接系統字型（沒裝的照順序略過）；系統字型、自訂＝系統的預設表。"""
    pack = PACKS.get(style)
    if pack is None:
        return dict(DEFAULT_MAP)
    return {code: tuple(dict.fromkeys((*pack.get(code, ()), *DEFAULT_MAP[code]))) for code in DEFAULT_MAP}


def font_style(value, user_map=None, available=None):
    """設定的風格（不合的值照預設）；沒設過但有你自己的字型表＝自訂（舊設定檔照原樣顯示）。
    預設（PV-415）：`available`＝裝了的字型包（`available_packs`）；有明體包用明體、只有黑體包用黑體、都沒有用系統字型。
    不知道裝了什麼（None）時照舊是明體。"""
    if value in STYLES:
        return value
    if isinstance(user_map, dict) and user_map:
        return "custom"
    if available is None:
        return "mincho"
    return next((s for s in ("mincho", "gothic") if s in available), "system")


def available_packs(library):
    """裝了的字型包：字型包裡的字型家族都找得到（程式附的、你的字型資料夾、系統裝的都算）。`library`＝字型管理庫。"""
    if library is None:
        return None
    have = set(library.families())
    return tuple(s for s in ("mincho", "gothic") if all(f in have for f in pack_families(s)))


def table_inputs(style, layered_map, skin_map):
    """(交給 FontTable 的你設的表, 預設表)。自訂：樣式包＋你的；其他：只有樣式包的疊在風格上。"""
    if style == "custom":
        return layered_map, DEFAULT_MAP
    return (skin_map if isinstance(skin_map, dict) else None), style_map(style)


def build_table(conf, mine, skin_overlay=None, library=None):
    """照設定建字型表（桌面歌詞與 Studio 的預覽共用）。`conf`：含樣式包的值；`mine`：只有你設的；`library`：字型管理庫
    （先把用得到的字型家族載入）。"""
    style = font_style(conf("overlay.font_style"), mine("overlay.script_font_map"), available_packs(library))
    skin_map = (skin_overlay or {}).get("script_font_map") if isinstance(skin_overlay, dict) else None
    user_map, base = table_inputs(style, conf("overlay.script_font_map"), skin_map)
    if library is not None:
        want = {f for lst in base.values() for f in lst}
        if isinstance(user_map, dict):
            want |= {f for lst in user_map.values() if isinstance(lst, list) for f in lst if isinstance(f, str)}
        library.ensure_loaded(sorted(want))
    table = FontTable(user_map, base=base)
    table.style = style
    return table


# 系統的彩色 emoji 字型（PV-82）
EMOJI = {
    "win32": ("Segoe UI Emoji",),
    "darwin": ("Apple Color Emoji",),
}
EMOJI_OTHER = ("Noto Color Emoji",)

# 每種文字最多幾個字型、每個字型名多長（設定檔是你的，照樣防一下）
MAX_FAMILIES = 16
MAX_NAME = 200

# 不查缺字的字：組合字元、格式字元（零寬、變體選擇符）、控制字元、空白
_SKIP = {"Mn", "Me", "Cf", "Cc", "Zs", "Zl", "Zp"}


def _user_list(value):
    """設定裡的一種文字：字型名的清單（不合的項目略過）。不是清單 → None（照預設）。"""
    if not isinstance(value, list):
        return None
    out = []
    for name in value[:MAX_FAMILIES]:
        if isinstance(name, str) and 0 < len(name.strip()) <= MAX_NAME and name.strip() not in out:
            out.append(name.strip())
    return out


class FontTable:
    """代號 → 字型清單與 `QFont`。`user_map`＝設定的 `[overlay.script_font_map]`（只寫你設過的那幾種）。"""

    def __init__(self, user_map=None, installed=None, platform=None, base=None):
        from PySide6.QtGui import QFontDatabase

        base = DEFAULT_MAP if base is None else base
        self.style = None
        self.installed = set(installed) if installed is not None else set(QFontDatabase.families())
        self.user_map = {}
        if isinstance(user_map, dict):
            for code, value in user_map.items():
                lst = _user_list(value)
                if code in DEFAULT_MAP and lst is not None:
                    self.user_map[code] = lst
        emoji = EMOJI.get(platform or sys.platform, EMOJI_OTHER)
        self._lists = {}
        # 你自己設、但沒裝的字型：（代號, 字型名）
        self.missing_fonts = []
        for code in CODES:
            if code == "emoji":
                wanted, mine = list(emoji), False
            elif code == "zh":
                # 核心已把 zh 定好去處（fontrun::settle_zh）；萬一還有就當繁中
                continue
            elif code in self.user_map:
                wanted, mine = self.user_map[code], True
            else:
                wanted, mine = list(base.get(code, DEFAULT_MAP[code])), False
            have = [f for f in wanted if f in self.installed]
            if mine:
                self.missing_fonts += [(code, f) for f in wanted if f not in self.installed]
            self._lists[code] = have
        self._lists["zh"] = self._lists["zh-Hant"]
        self._qfonts = {}
        self._raw = {}
        self._glyph = {}
        # 缺字的文字（代號）：每種記一次
        self.missing_glyphs = set()
        self.on_missing_glyph = None

    def families(self, code):
        """這種文字實際用的字型清單（只含有裝的；空＝系統預設）。"""
        return list(self._lists.get(code, self._lists["other"]))

    def usage(self):
        """字型家族 → 實際排第一、用在哪些文字（管理庫的「使用中」）。"""
        out = {}
        for code in ("ja", "zh-Hant", "zh-Hans", "ko", "latin"):
            fams = self.families(code)
            if fams:
                out.setdefault(fams[0], []).append(code)
        return out

    def qfont(self, code):
        """設好字型清單的 `QFont`（大小由 QML 照角色設）。"""
        if code not in self._qfonts:
            from PySide6.QtGui import QFont

            f = QFont()
            fams = self.families(code)
            if fams:
                f.setFamilies(fams)
            # 灰階反鋸齒：Qt Quick 改用軟體繪製時（boot.renderer_fallback；沒有 OpenGL 的 Linux）字由 QPainter 畫，
            # 不吃 QSG_DISTANCEFIELD_ANTIALIASING，透明的底上會出次像素彩邊（軟體繪製下 1375 個有色像素）。
            # 用顯示卡時字是距離場、本來就是灰階，這一行不影響
            f.setStyleStrategy(QFont.StyleStrategy.NoSubpixelAntialias)
            self._qfonts[code] = f
        return self._qfonts[code]

    def _raw_font(self, family):
        if family not in self._raw:
            from PySide6.QtGui import QFont, QRawFont

            f = QFont()
            f.setFamilies([family])
            self._raw[family] = QRawFont.fromFont(f)
        return self._raw[family]

    def check(self, code, text):
        """查這一段有沒有清單裡每個字型都沒有的字；有就記下那種文字（第一次時呼叫 `on_missing_glyph(代號, 清單)`）。"""
        fams = self.families(code)
        if not fams or code in self.missing_glyphs:
            return
        for ch in text:
            key = (code, ch)
            ok = self._glyph.get(key)
            if ok is None:
                if unicodedata.category(ch) in _SKIP:
                    ok = True
                else:
                    ok = any(self._raw_font(f).supportsCharacter(ord(ch)) for f in fams)
                self._glyph[key] = ok
            if not ok:
                self.missing_glyphs.add(code)
                if self.on_missing_glyph is not None:
                    self.on_missing_glyph(code, fams)
                return
