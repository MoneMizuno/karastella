//! 桌面歌詞（透明 KTV）的視窗放在哪裡、多大（Qt 版 `apps/karastella_lyrics/overlay.py` 的 `layout`、`_width_for`、`place`）。
//!
//! 照 `[overlay.layout]` 的錨點、邊距、最大寬度放在螢幕的可用範圍（扣掉工作列）裡；高度跟著內容（至少主歌詞字級的 1.5 倍，
//! 上下各留 8 px，不超出可用範圍）；拖移過的位置優先（還是夾在螢幕裡）。座標的單位由呼叫端決定（照螢幕的像素或邏輯像素，
//! 前後一致就好）。上緣的錨點時歌詞從上往下排，其他貼著下緣（KTV 的習慣，換行時主歌詞不跳）。

use karastella_core::settings::{Layer, Value};

/// 九個錨點（設定的寫法）。
pub const ANCHORS: [&str; 9] = [
    "top_left",
    "top",
    "top_right",
    "left",
    "center",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];
pub const DEFAULT_ANCHOR: &str = "bottom";
/// 預設與值域（和核心 `skin::RANGES` 的 `layout.*` 相同）。
pub const MARGIN_PX: i64 = 48;
pub const MAX_WIDTH_PX: i64 = 1600;
pub const LINE_SPACING_PX: i64 = 8;
const MARGIN_RANGE: (i64, i64) = (0, 1000);
const MAX_WIDTH_RANGE: (i64, i64) = (200, 16000);
const LINE_SPACING_RANGE: (i64, i64) = (0, 400);
/// 拉過的寬度：最窄、Ctrl＋←／→ 一格（Qt 版 `WIDTH_MIN_PX`、`WIDTH_STEP_PX`）。
pub const WIDTH_MIN_PX: i64 = 200;
pub const WIDTH_STEP_PX: i64 = 40;
/// 內容上下各留的空白、最少幾行高。
pub const CONTENT_PAD_PX: f64 = 8.0;
pub const MIN_HEIGHT_LINES: f64 = 1.5;

/// 一個矩形（左上角與大小）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// `[overlay.layout]`（不合的值照預設）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub anchor: String,
    /// 放在哪個螢幕（`[overlay.layout] monitor`：螢幕的識別「名稱｜型號｜序號」；None＝主螢幕）。
    pub monitor: Option<String>,
    /// 拖移過的位置與拉過的寬度（`[overlay.layout] positions`、`widths`；依螢幕的識別；邏輯像素，相對可用範圍的左上角）。
    pub positions: std::collections::BTreeMap<String, (i64, i64)>,
    pub widths: std::collections::BTreeMap<String, i64>,
    pub margin: i64,
    pub max_width: i64,
    pub line_spacing: i64,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            anchor: DEFAULT_ANCHOR.to_string(),
            monitor: None,
            positions: Default::default(),
            widths: Default::default(),
            margin: MARGIN_PX,
            max_width: MAX_WIDTH_PX,
            line_spacing: LINE_SPACING_PX,
        }
    }
}

impl Layout {
    /// 從設定讀（`overlay` 是 `[overlay]` 那一整張表）。
    pub fn from_overlay(overlay: Option<&Value>) -> Layout {
        let t = match overlay {
            Some(Value::Table(t)) => match t.get("layout") {
                Some(Value::Table(l)) => Some(l),
                _ => None,
            },
            _ => None,
        };
        let num = |k: &str, (lo, hi): (i64, i64), d: i64| -> i64 {
            let v = match t.and_then(|l| l.get(k)) {
                Some(Value::Int(i)) => Some(*i as f64),
                Some(Value::Float(f)) => Some(*f),
                _ => None,
            };
            v.filter(|v| (lo as f64..=hi as f64).contains(v))
                .map_or(d, |v| v as i64)
        };
        let anchor = match t.and_then(|l| l.get("anchor")) {
            Some(Value::Str(a)) if ANCHORS.contains(&a.as_str()) => a.clone(),
            _ => DEFAULT_ANCHOR.to_string(),
        };
        let monitor = match t.and_then(|l| l.get("monitor")) {
            Some(Value::Str(m)) if !m.is_empty() => Some(m.clone()),
            _ => None,
        };
        let mut positions = std::collections::BTreeMap::new();
        if let Some(Value::Table(p)) = t.and_then(|l| l.get("positions")) {
            for (k, v) in p {
                if let Value::List(xy) = v
                    && let [Value::Int(x), Value::Int(y)] = xy.as_slice()
                {
                    positions.insert(k.clone(), (*x, *y));
                }
            }
        }
        let mut widths = std::collections::BTreeMap::new();
        if let Some(Value::Table(w)) = t.and_then(|l| l.get("widths")) {
            for (k, v) in w {
                if let Value::Int(n) = v
                    && *n > 0
                {
                    widths.insert(k.clone(), *n);
                }
            }
        }
        Layout {
            anchor,
            monitor,
            positions,
            widths,
            margin: num("margin", MARGIN_RANGE, MARGIN_PX),
            max_width: num("max_width", MAX_WIDTH_RANGE, MAX_WIDTH_PX),
            line_spacing: num("line_spacing", LINE_SPACING_RANGE, LINE_SPACING_PX),
        }
    }

    /// 從整層設定讀。
    pub fn from_layer(layer: Option<&Layer>) -> Layout {
        Layout::from_overlay(layer.and_then(|l| l.get(&["overlay"])))
    }

    /// 歌詞從下往上排（貼著下緣）：上緣的錨點以外都是。
    pub fn align_bottom(&self) -> bool {
        !self.anchor.starts_with("top")
    }
}

/// 視窗的寬：拉過的（`mine`；夾在最窄與可用寬之間），沒有就照「最大寬度」與邊距（至少 100）。
pub fn width_for(layout: &Layout, area: Rect, mine: Option<i64>) -> i64 {
    match mine {
        Some(w) => w.min(area.w).max(WIDTH_MIN_PX.min(area.w)),
        None => (area.w - 2 * layout.margin).min(layout.max_width).max(100),
    }
}

/// Ctrl＋←／→：窄／寬一格，中心不動（Qt 版 `step_width`）。`now`：視窗現在的位置與大小；回傳新的（寬, 拖移過的位置）。
/// 寬度沒變（已經到最窄或可用寬）回 None。`min_px`：最窄（照縮放換算過的）；`step_px`：一格（同）。
pub fn step_width(
    now: Rect,
    area: Rect,
    step: i64,
    min_px: i64,
    step_px: i64,
) -> Option<(i64, (i64, i64))> {
    let w = (now.w + step * step_px).min(area.w).max(min_px.min(area.w));
    if w == now.w {
        return None;
    }
    let cx = now.x + now.w / 2;
    Some((w, (cx - w / 2 - area.x, now.y - area.y)))
}

/// 畫面量到的內容高（邏輯像素，已含上下各 [`CONTENT_PAD_PX`] 的留白）換成 [`place`] 的 `content_h`（螢幕像素、不含留白）。
/// [`place`] 加回的留白是固定的 2 × [`CONTENT_PAD_PX`]，所以這裡只扣那一份，視窗就剛好等於內容 × 縮放。
/// （原本扣的是乘了縮放的留白：125%～175% 的螢幕上視窗比內容矮 4～12 px，g、y、p 的下緣被切。）
#[must_use]
pub fn content_for_place(content_with_pad: f64, scale: f64) -> f64 {
    (content_with_pad * scale - 2.0 * CONTENT_PAD_PX).max(0.0)
}

/// 視窗放在哪裡。`area`：螢幕的可用範圍；`content_h`：內容的高；`main_px`：主歌詞字級；`moved`：拖移過的位置（相對可用範圍的左上角）。
/// `width`：拉過的寬度（None＝照最大寬度）。
pub fn place(
    layout: &Layout,
    area: Rect,
    content_h: f64,
    main_px: f64,
    moved: Option<(i64, i64)>,
    width: Option<i64>,
) -> Rect {
    let m = layout.margin;
    let w = width_for(layout, area, width);
    let mut h = (main_px * MIN_HEIGHT_LINES)
        .max(content_h + 2.0 * CONTENT_PAD_PX)
        .ceil() as i64;
    if area.h > 2 * m {
        h = h.min(area.h - 2 * m);
    }
    let a = layout.anchor.as_str();
    let mut x = if a.ends_with("left") {
        area.x + m
    } else if a.ends_with("right") {
        area.x + area.w - m - w
    } else {
        area.x + (area.w - w).div_euclid(2)
    };
    let mut y = if a.starts_with("top") {
        area.y + m
    } else if a.starts_with("bottom") {
        area.y + area.h - m - h
    } else {
        area.y + (area.h - h).div_euclid(2)
    };
    if let Some((mx, my)) = moved {
        x = area.x + mx.min(area.w - w).max(0);
        y = area.y + my.min(area.h - h).max(0);
    }
    Rect { x, y, w, h }
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_lyrics_layout.py` 的位置規則（螢幕換成固定的可用範圍）。
    use super::*;

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        w: 2560,
        h: 1392,
    };

    #[test]
    fn default_is_bottom_centre() {
        let r = place(&Layout::default(), AREA, 120.0, 48.0, None, None);
        assert_eq!(r.w, 1600.min(AREA.w - 96));
        assert_eq!(r.x, AREA.x + (AREA.w - r.w) / 2);
        assert_eq!(r.y, AREA.y + AREA.h - 48 - r.h);
        assert_eq!(r.h, 136);
        assert!(Layout::default().align_bottom());
    }

    #[test]
    fn anchor_margin_and_width() {
        for (anchor, fx, fy, bottom) in [
            ("top_left", 'l', 't', false),
            ("top_right", 'r', 't', false),
            ("center", 'c', 'c', true),
            ("bottom_left", 'l', 'b', true),
        ] {
            let lay = Layout {
                anchor: anchor.into(),
                monitor: None,
                positions: Default::default(),
                widths: Default::default(),
                margin: 20,
                max_width: 800,
                line_spacing: 14,
            };
            let r = place(&lay, AREA, 200.0, 48.0, None, None);
            assert_eq!(r.w, 800.min(AREA.w - 40));
            let x = match fx {
                'l' => AREA.x + 20,
                'r' => AREA.x + AREA.w - 20 - r.w,
                _ => AREA.x + (AREA.w - r.w) / 2,
            };
            let y = match fy {
                't' => AREA.y + 20,
                'b' => AREA.y + AREA.h - 20 - r.h,
                _ => AREA.y + (AREA.h - r.h) / 2,
            };
            assert_eq!((r.x, r.y), (x, y), "{anchor}");
            assert_eq!(lay.align_bottom(), bottom, "{anchor}");
        }
    }

    #[test]
    fn height_follows_content_but_has_a_floor_and_a_ceiling() {
        let lay = Layout::default();
        // 至少主歌詞字級的 1.5 倍
        assert_eq!(place(&lay, AREA, 10.0, 48.0, None, None).h, 72);
        // 不超出可用範圍
        assert_eq!(place(&lay, AREA, 5000.0, 48.0, None, None).h, AREA.h - 96);
    }

    #[test]
    fn window_covers_the_content_at_any_scale() {
        // 內容 133.4 邏輯像素（含留白）：視窗的高＝內容 × 縮放、無條件進位，一個像素都不少（否則下緣會被切）
        let lay = Layout::default();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let c = 133.4;
            let h = place(&lay, AREA, content_for_place(c, scale), 10.0, None, None).h;
            assert_eq!(h, (c * scale).ceil() as i64, "縮放 {scale}");
        }
    }

    #[test]
    fn a_dragged_place_wins_but_stays_on_the_screen() {
        let lay = Layout::default();
        let r = place(&lay, AREA, 120.0, 48.0, Some((100, 200)), None);
        assert_eq!((r.x, r.y), (100, 200));
        let r = place(&lay, AREA, 120.0, 48.0, Some((99_999, -5)), None);
        assert_eq!((r.x, r.y), (AREA.w - r.w, 0));
    }

    #[test]
    fn width_steps_keep_the_centre_and_stay_in_range() {
        let lay = Layout::default();
        let now = place(&lay, AREA, 120.0, 48.0, None, None);
        let (w, (x, _)) = step_width(now, AREA, -1, WIDTH_MIN_PX, WIDTH_STEP_PX).expect("窄一格");
        assert_eq!(w, now.w - 40);
        assert_eq!(x + w / 2, now.x + now.w / 2);
        let r = place(&lay, AREA, 120.0, 48.0, Some((x, 0)), Some(w));
        assert_eq!(r.w, w);
        // 最窄 200、最寬是可用寬
        let tiny = Rect { w: 200, ..now };
        assert!(step_width(tiny, AREA, -1, WIDTH_MIN_PX, WIDTH_STEP_PX).is_none());
        assert_eq!(width_for(&lay, AREA, Some(99_999)), AREA.w);
        assert_eq!(width_for(&lay, AREA, Some(10)), WIDTH_MIN_PX);
    }

    #[test]
    fn layout_from_settings_ignores_bad_values() {
        let cfg = karastella_core::settings::parse_global(
            b"[overlay.layout]\nanchor = \"top_right\"\nmargin = 2000\nmax_width = 900\n",
        );
        let lay = Layout::from_layer(Some(&cfg.layer));
        assert_eq!(lay.anchor, "top_right");
        assert_eq!(lay.margin, MARGIN_PX);
        assert_eq!(lay.max_width, 900);
        let bad = karastella_core::settings::parse_global(b"[overlay.layout]\nanchor = \"up\"\n");
        assert_eq!(Layout::from_layer(Some(&bad.layer)).anchor, DEFAULT_ANCHOR);
    }
}
