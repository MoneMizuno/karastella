"""內建預設樣式與角色樣式（overlay-design §3「角色樣式」；lyrics-ui §3.3）。

Studio 預覽的「透明 KTV」與桌面歌詞用同一份（暫定，PV-67）。這裡是「內建預設 ← 你的覆寫」兩層；樣式包在 `skinpack.py`。

- **角色**：`main`、`ruby`、`simultaneous`、`translation`（設定 `[overlay.fonts."<角色>"]`）。`simultaneous` 沒設的欄位
  跟著 `main`、大小是 `main` 的 80%；羅馬字用 `translation`；字型家族不在角色裡（fonts.py 的文字系統 → 字型）。
- **列的角色**（顯示視圖的 `role`）對到角色：`main`、`next`（下一行預告，`main` 的 85%）→ `main`；`simultaneous` →
  `simultaneous`；`reading`（雙行的假名行）→ `ruby`；`romanization`、`translation` → `translation`。
  每一列的ルビ用 `ruby` 角色，大小照那一列與主歌詞實際大小的比例縮放。
- **欄位**（暫定，PV-85；值的寫法待定）：`size`（像素，8～400）、`weight`（100～900）、`color`（`#RRGGBB`，
  未唱的顏色）、`outline`（`#RRGGBB`＝外框顏色，`""`＝沒有外框）、`letter_spacing`（像素，−20～100）。
  已唱的顏色是整體的掃光配色（`[overlay] sweep_colors.sung`）。
- **陰影**（位移的第二份文字、不模糊）：`shadow`（`#RRGGBB`；`""`＝沒有，預設）、
  `shadow_alpha`（0～100 %，預設 60）、`shadow_dx`、`shadow_dy`（像素 −20～20，預設 2、2；照字級縮放）。只畫在未唱的底層
  下面（不隨掃光改變）；陰影那份也有外框（陰影色）。預設值暫定（PV-102）。
- **字級**（整體縮放，`font_scale`）乘在所有角色的大小上，不改各角色自己的大小。
"""

import math
import sys

import karastella

# 主歌詞的字級（像素）；其他角色照 ROLE_DEFAULTS 的比例
FONT_BASE = 48

KTV = {
    # 預覽的底色（桌面歌詞的視窗是透明的，不用它）
    "background": (16, 16, 16, 255),
    "text": "#ffffff",
    "sung": "#40b0ff",
}

ROLES = ("main", "ruby", "simultaneous", "translation", "singer")

# 各角色沒設時的大小（主歌詞的倍數）與其他欄位（PV-85）
ROLE_SIZE = {"main": 1.0, "ruby": 0.5, "simultaneous": 0.8, "translation": 0.6, "singer": 0.6}
# 演唱者名牌沒設時的字重（和 Rust 版 SINGER_WEIGHT 一樣）
SINGER_WEIGHT = 700
DEFAULT_WEIGHT = 400
DEFAULT_OUTLINE = "#202020"

# 列的角色 → 樣式角色、對主歌詞的額外倍數
ROW_ROLE = {
    "main": ("main", 1.0),
    "next": ("main", 0.85),
    "simultaneous": ("simultaneous", 1.0),
    "reading": ("ruby", 1.0),
    "romanization": ("translation", 1.0),
    "translation": ("translation", 1.0),
    # 前奏、間奏、尾奏的提示：和主歌詞同一種樣式
    "hint": ("main", 1.0),
    # 演唱者的名牌（singer-display §3.1）
    "singer": ("singer", 1.0),
}

# 數值欄位的值域：只在核心定一處（`skin::RANGES`），樣式包、設定畫面、畫面都照它
RANGES = dict(karastella.skin_ranges())
SIZE_RANGE = RANGES["fonts.size"]
WEIGHT_RANGE = RANGES["fonts.weight"]
SPACING_RANGE = RANGES["fonts.letter_spacing"]
# 外框粗細（綁定還是舊的時照 0～8）
OUTLINE_WIDTH_RANGE = RANGES.get("fonts.outline_width", (0, 8))
# 沒設外框粗細時的預設（px；和 Rust 版 style::default_outline_width 一樣）：每個角色一律 1.5（PV-439；
# 取代原本的主歌詞 3、翻譯 2）
DEFAULT_OUTLINE_WIDTH = {"main": 1.5, "ruby": 1.5, "simultaneous": 1.5, "translation": 1.5, "singer": 1.5}
SHADOW_ALPHA_RANGE = RANGES["fonts.shadow_alpha"]
# 名牌讀音的大小（名字字級的倍數；0＝不顯示；綁定還是舊的時照 0～1）。
# 沒設時 0.55（和 Rust 版 karastella_view::look::PLATE_RUBY_SCALE 一樣）
RUBY_SCALE_RANGE = RANGES.get("fonts.ruby_scale", (0, 1))
PLATE_RUBY_SCALE = 0.55
SHADOW_OFFSET_RANGE = RANGES["fonts.shadow_dx"]
OPACITY_RANGE = RANGES["opacity"]
LAYOUT_RANGES = {k: RANGES[f"layout.{k}"] for k in ("margin", "max_width", "line_spacing")}
# 陰影沒設的欄位（暫定，PV-102）
SHADOW_ALPHA, SHADOW_DX, SHADOW_DY = 60, 2, 2


# 伴唱與強調的樣子（`[overlay] part_style`、`emphasis_style`；PV-570，和 Rust 版 karastella_view::look 一樣）：
# 伴唱（濃度, 大小）、強調（大小, 下面有沒有線）；大小是那一列字級的倍數
PART_STYLES = {"dim": (0.55, 1.0), "dim_small": (0.6, 0.82), "plain": (1.0, 1.0)}
EMPHASIS_STYLES = {"line": (1.0, True), "large": (1.18, False), "plain": (1.0, False)}


def unit_styles(conf, high_contrast=False):
    """標成伴唱、強調的字怎麼畫（`host.set_unit_styles` 的參數）。桌面歌詞與 Studio 預覽共用；
    不認得的值照預設（淡化、底線）。高對比時不淡化（字要看得清楚）。"""
    part, emphasis = conf("overlay.part_style"), conf("overlay.emphasis_style")
    fade, small = PART_STYLES[part if isinstance(part, str) and part in PART_STYLES else "dim"]
    large, line = EMPHASIS_STYLES[emphasis if isinstance(emphasis, str) and emphasis in EMPHASIS_STYLES else "line"]
    return {"fade": 1.0 if high_contrast else fade, "small": small, "large": large, "line": line}


def line_flow(conf):
    """換句方式與顯示行數（`[overlay] line_flow`、`lines_shown`）：交給核心的 `flow`、`lines`。
    `conf(key)` 給分層後的值；不認得的照預設（捲動、2 行）。桌面歌詞與 Studio 預覽共用。"""
    flow = conf("overlay.line_flow")
    lines = conf("overlay.lines_shown")
    ok = isinstance(lines, int) and not isinstance(lines, bool) and 2 <= lines <= 4
    return {"flow": flow if flow in ("scroll", "slots") else "scroll", "lines": lines if ok else 2}


def _num(v, lo, hi):
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not lo <= v <= hi:
        return None
    return v


def color_ok(v):
    return isinstance(v, str) and len(v) == 7 and v[0] == "#" and all(c in "0123456789abcdefABCDEF" for c in v[1:])


def clean_role(raw):
    """設定裡的一個角色：只留合乎值域的欄位（不合的當沒設）。"""
    out = {}
    if not isinstance(raw, dict):
        return out
    if (v := _num(raw.get("size"), *SIZE_RANGE)) is not None:
        out["size"] = float(v)
    if (v := _num(raw.get("weight"), *WEIGHT_RANGE)) is not None:
        out["weight"] = int(v)
    if color_ok(raw.get("color")):
        out["color"] = raw["color"]
    o = raw.get("outline")
    if o == "" or color_ok(o):
        out["outline"] = o
    if (v := _num(raw.get("outline_width"), *OUTLINE_WIDTH_RANGE)) is not None:
        out["outline_width"] = float(v)
    if (v := _num(raw.get("letter_spacing"), *SPACING_RANGE)) is not None:
        out["letter_spacing"] = float(v)
    # 名牌讀音的大小：值域外的夾進值域（和 Rust 版 look.rs 一樣），不是數字的當沒設
    v = raw.get("ruby_scale")
    if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v):
        out["ruby_scale"] = float(min(max(v, RUBY_SCALE_RANGE[0]), RUBY_SCALE_RANGE[1]))
    sh = raw.get("shadow")
    if sh == "" or color_ok(sh):
        out["shadow"] = sh
    for k, rng in (("shadow_alpha", SHADOW_ALPHA_RANGE), ("shadow_dx", SHADOW_OFFSET_RANGE), ("shadow_dy", SHADOW_OFFSET_RANGE)):
        v = raw.get(k)
        if isinstance(v, int) and not isinstance(v, bool) and rng[0] <= v <= rng[1]:
            out[k] = v
    return out


def default_weights(style="mincho", platform=None):
    """沒設字重時的預設（PV-413）：(主歌詞、ルビ、同時歌詞, 翻譯與羅馬字, 演唱者名牌)。
    字型包（明體、黑體）與自訂 900／500／900；系統字型 Android 400／400／400，macOS 600／400／600（蘋方沒有 Bold），Windows、Linux 700／400／700（Bold＝700）。"""
    if style == "system":
        plat = platform or sys.platform
        if plat == "android":
            return (400, 400, 400)
        if plat == "darwin":
            # 蘋方最重是 Semibold（600；沒有 Bold）；冬青黑體 W6、Apple SD Gothic Neo SemiBold 也是 600
            return (600, 400, 600)
        return (700, 400, 700)
    return (900, 500, 900)


def resolve_roles(user_fonts=None, weights=None):
    """各角色實際的值（scale＝100% 時）：{角色: {size, weight, color?, outline, letter_spacing}}。color 沒設＝None（用整體的未唱色）。"""
    user = {r: clean_role((user_fonts or {}).get(r)) for r in ROLES} if isinstance(user_fonts, dict) else {r: {} for r in ROLES}
    w = weights or default_weights()
    main = user["main"]
    main_size = main.get("size", float(FONT_BASE))
    out = {}
    for r in ROLES:
        mine = dict(user[r])
        if r == "simultaneous":
            # 沒設的欄位跟著主歌詞，大小是主歌詞的 80%
            for k, v in main.items():
                if k != "size":
                    mine.setdefault(k, v)
        out[r] = {
            "size": mine.get("size", main_size * ROLE_SIZE[r]),
            "weight": mine.get("weight", w[2] if r == "singer" else w[1] if r == "translation" else w[0]),
            "color": mine.get("color"),
            "outline": mine.get("outline", DEFAULT_OUTLINE),
            "outline_width": mine.get("outline_width", DEFAULT_OUTLINE_WIDTH[r]),
            "letter_spacing": mine.get("letter_spacing", 0.0),
            "shadow": mine.get("shadow", ""),
            "shadow_alpha": mine.get("shadow_alpha", SHADOW_ALPHA),
            "shadow_dx": mine.get("shadow_dx", SHADOW_DX),
            "shadow_dy": mine.get("shadow_dy", SHADOW_DY),
        }
        if r == "singer":
            # 名牌裡的讀音大小（singer-display §3.7）：只有「演唱者名牌」有這一欄
            out[r]["ruby_scale"] = mine.get("ruby_scale", PLATE_RUBY_SCALE)
    return out


def sweep_colors(raw):
    """`[overlay] sweep_colors`＝{unsung?, sung?}（`#RRGGBB`）：整體的未唱、已唱色；沒設或不合的照內建（KTV）。"""
    raw = raw if isinstance(raw, dict) else {}
    unsung = raw.get("unsung") if color_ok(raw.get("unsung")) else KTV["text"]
    sung = raw.get("sung") if color_ok(raw.get("sung")) else KTV["sung"]
    return unsung, sung


def row_styles(roles, scale_percent, text, sung):
    """交給 QML 的每種列的樣式：{列的角色: {px, weight, color, sung, outline, spacing, ruby: {...}}}。text、sung：整體的未唱、已唱色。"""
    k = max(0.1, float(scale_percent) / 100.0)
    main_px = roles["main"]["size"] * k

    def one(style, px):
        # 陰影的位移照這一列對主歌詞內建字級的比例縮放（字級放大時陰影一起放大）
        r = px / FONT_BASE if FONT_BASE else 1.0
        shadow = ""
        if style["shadow"]:
            a = round(255 * style["shadow_alpha"] / 100)
            shadow = f"#{a:02x}{style['shadow'][1:]}"
        return {
            "px": px,
            "weight": style["weight"],
            "color": style["color"] or text,
            "sung": sung,
            "outline": style["outline"] or "",
            # 外框粗細照整體字級等比例
            "outline_w": style["outline_width"] * k,
            "spacing": style["letter_spacing"] * k,
            "shadow": shadow,
            "shadow_dx": style["shadow_dx"] * r,
            "shadow_dy": style["shadow_dy"] * r,
        }

    out = {}
    for row, (role, extra) in ROW_ROLE.items():
        px = roles[role]["size"] * k * extra
        st = one(roles[role], px)
        # 這一列的ルビ：照這一列與主歌詞實際大小的比例
        st["ruby"] = one(roles["ruby"], roles["ruby"]["size"] * k * (px / main_px if main_px > 0 else 1.0))
        if "ruby_scale" in roles[role]:
            # 名牌裡的讀音大小（只有「演唱者名牌」；名字字級的倍數，不跟著整體縮放）
            st["ruby_scale"] = roles[role]["ruby_scale"]
        out[row] = st
    return out
