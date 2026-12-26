//! 桌面歌詞的外觀設定（`[overlay]` 底下的 `fonts`、`font_scale`、`sweep_colors`）→ 角色樣式、字級、配色。
//! Qt 版 `apps/karastella_lyrics/app.py`（`_scale`、`apply_look`）與 `render/style.py` 的規則：
//! 字級夾在 50%～200%（讀不懂＝100%）；配色不合格式的照內建（KTV）；角色樣式不合值域的欄位當沒設。

use std::collections::BTreeMap;

use karastella_core::settings::Value;

use crate::fonts::UserValue;
use crate::style::{RawRole, Resolved, Role, sweep_colors};

/// 每一列的左右對齊（`[overlay] align`；Qt 版 `LyricsView.qml` 的 `align`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    /// 左右交錯（像 KTV）：奇數組靠右（顯示視圖的 `alt`），其他靠左。
    Alternate,
}

impl Align {
    /// 這一列實際的對齊：`alt`＝顯示視圖那一列的 `alt`。
    pub fn of_row(self, alt: bool) -> Align {
        match self {
            Align::Alternate if alt => Align::Right,
            Align::Alternate => Align::Left,
            a => a,
        }
    }
}

/// 字級的範圍與預設（Qt 版 `SCALE_MIN`、`SCALE_MAX`）。
pub const SCALE_MIN: i64 = 50;
pub const SCALE_MAX: i64 = 200;

/// 名牌讀音的預設大小（名字字級的倍數；預設 0.55；PV-445）。
pub const PLATE_RUBY_SCALE: f64 = 0.55;

/// 標成伴唱、強調的字怎麼畫（`[overlay] part_style`、`emphasis_style`；PV-570；Qt 版 `style.unit_styles`）。
/// 大小是那一列字級的倍數；基線和其他字對齊，那一列的高度不變。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitLook {
    /// 伴唱的濃度（1＝不淡化）：字、外框、陰影、讀音、已唱的部分整個一起變淡。
    pub fade: f64,
    /// 伴唱的大小。
    pub small: f64,
    /// 強調的大小。
    pub large: f64,
    /// 強調的字下面加一條線（跟著一起掃）。
    pub line: bool,
}

/// 下面那一條線的位置（基線往下）與粗細：字級的倍數。
pub const LINE_DROP: f64 = 0.2;
pub const LINE_THICK: f64 = 0.07;

impl Default for UnitLook {
    fn default() -> Self {
        UnitLook::parse(None, None)
    }
}

impl UnitLook {
    /// 不認得的值照預設（淡化、底線）。
    pub fn parse(part: Option<&str>, emphasis: Option<&str>) -> UnitLook {
        let (fade, small) = match part {
            Some("dim_small") => (0.6, 0.82),
            Some("plain") => (1.0, 1.0),
            _ => (0.55, 1.0),
        };
        let (large, line) = match emphasis {
            Some("large") => (1.18, false),
            Some("plain") => (1.0, false),
            _ => (1.0, true),
        };
        UnitLook {
            fade,
            small,
            large,
            line,
        }
    }

    /// 這個單位是不是伴唱（即興、合唱不算）。
    pub fn is_backing(u: &karastella_core::display::Unit) -> bool {
        u.part == Some("backing")
    }

    /// 這個單位的字級倍數。
    pub fn scale(&self, u: &karastella_core::display::Unit) -> f64 {
        let part = if Self::is_backing(u) { self.small } else { 1.0 };
        part * if u.emphasis { self.large } else { 1.0 }
    }

    /// 這個單位的濃度。
    pub fn opacity(&self, u: &karastella_core::display::Unit) -> f64 {
        if Self::is_backing(u) { self.fade } else { 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub roles: BTreeMap<Role, Resolved>,
    pub scale_percent: f64,
    pub unsung: String,
    pub sung: String,
    /// `[overlay.script_font_map]`（只含你設過的那幾種文字）。
    pub script_font_map: BTreeMap<String, UserValue>,
    /// 字型風格（`[overlay] font_style`）：沒設過但有字型表＝自訂，其他沒設＝明體。
    pub font_style: crate::fonts::Style,
    /// `[overlay] align`；不認得的值＝置中。
    pub align: Align,
    /// `[overlay] sweep_easing`＝`ease`：每個單位裡慢—快—慢（正弦的緩入緩出）；其他＝等速。
    pub ease: bool,
    /// 標成伴唱、強調的字怎麼畫（`[overlay] part_style`、`emphasis_style`）。
    pub units: UnitLook,
    /// 視窗樣式的背景色（`[overlay] window_background`，`#rrggbb`；None＝跟著系統的視窗色）。
    pub window_background: Option<String>,
    /// 視窗樣式的背景不透明度（%，`[overlay] opacity`，20～100；不合的照 100）。只套在背景上，字不變。
    pub opacity: i64,
    /// `[overlay] mode`：Some(true)＝透明 KTV（`ktv`）、Some(false)＝視窗樣式（`window`）、None＝沒寫（照呼叫端的預設）。
    pub ktv: Option<bool>,
    /// `[overlay] topmost`：視窗樣式時永遠在最上層（透明 KTV 一律在最上層）。
    pub topmost: bool,
    /// `[overlay.fonts.singer] ruby_scale`：名牌裡標名字讀音的大小（名字字級的倍數；0＝不顯示；
    /// singer-display §3.7）。沒設時 [`PLATE_RUBY_SCALE`]。
    pub plate_ruby_scale: f64,
    /// `[overlay] credit_style = "caption"`：製作資訊名牌畫成字幕式（其餘照名牌式）。
    pub credit_caption: bool,
    /// 高對比時演唱者名牌的系統色（PV-358）；None＝照演唱者的顏色。
    pub plate_colors: Option<PlateColors>,
}

/// 視窗樣式背景不透明度的範圍（和核心 `skin::RANGES` 的 `opacity` 相同）。
pub const OPACITY_MIN: i64 = 20;

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn table(v: Option<&Value>) -> Option<&BTreeMap<String, Value>> {
    match v? {
        Value::Table(t) => Some(t),
        _ => None,
    }
}

fn raw_role(t: &BTreeMap<String, Value>) -> RawRole {
    RawRole {
        size: num(t.get("size")),
        weight: num(t.get("weight")),
        color: text(t.get("color")),
        outline: text(t.get("outline")),
        outline_width: num(t.get("outline_width")),
        letter_spacing: num(t.get("letter_spacing")),
        shadow: text(t.get("shadow")),
        shadow_alpha: num(t.get("shadow_alpha")),
        shadow_dx: num(t.get("shadow_dx")),
        shadow_dy: num(t.get("shadow_dy")),
    }
}

/// 高對比時用的系統色（`#rrggbb`）：文字、反白、反白上的字、視窗（Qt 版用調色盤的 WindowText、Highlight、HighlightedText、
/// Window）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contrast {
    pub text: String,
    pub highlight: String,
    pub highlighted: String,
    pub window: String,
}

/// 高對比時的演唱者名牌（PV-358）：底＝系統醒目提示色、字＝醒目提示文字色、1 px 框＝視窗文字色。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlateColors {
    pub fill: String,
    pub text: String,
    pub border: String,
}

/// `[overlay] high_contrast`：`on`＝Some(true)、`off`＝Some(false)、`system`（預設）或其他＝None（跟著系統）。
pub fn high_contrast_setting(overlay: Option<&Value>) -> Option<bool> {
    match table(overlay).and_then(|t| t.get("high_contrast")) {
        Some(Value::Str(s)) if s == "on" => Some(true),
        Some(Value::Str(s)) if s == "off" => Some(false),
        _ => None,
    }
}

/// `overlay`：設定裡 `[overlay]` 那一整張表（開放的表格，settings §8）；None＝全用內建。
pub fn look(overlay: Option<&Value>) -> Look {
    look_with(overlay, None)
}

/// 同 [`look`]；`contrast` 有給＝高對比（Qt 版 `apply_style`）：未唱／已唱用系統的文字色與反白色，
/// 各角色自己的顏色拿掉、外框一律用視窗色；視窗樣式的背景跟著系統、不透明。
pub fn look_with(overlay: Option<&Value>, contrast: Option<&Contrast>) -> Look {
    let o = table(overlay);
    let get = |k: &str| o.and_then(|t| t.get(k));
    let mut user = BTreeMap::new();
    if let Some(fonts) = table(get("fonts")) {
        for (name, role) in [
            ("main", Role::Main),
            ("ruby", Role::Ruby),
            ("simultaneous", Role::Simultaneous),
            ("translation", Role::Translation),
            ("singer", Role::Singer),
        ] {
            if let Some(t) = table(fonts.get(name)) {
                user.insert(role, raw_role(t));
            }
        }
    }
    if let Some(c) = contrast {
        for role in crate::style::ROLES {
            let r = user.entry(role).or_insert_with(RawRole::default);
            r.color = None;
            r.outline = Some(c.window.clone());
        }
    }
    // 字級：整數才收（Qt 版 int 讀不懂就 100），夾進範圍
    let scale = match get("font_scale") {
        Some(Value::Int(i)) => (*i).clamp(SCALE_MIN, SCALE_MAX),
        _ => 100,
    };
    let colors = table(get("sweep_colors"));
    let (unsung, sung) = sweep_colors(
        colors.and_then(|c| match c.get("unsung") {
            Some(Value::Str(s)) => Some(s.as_str()),
            _ => None,
        }),
        colors.and_then(|c| match c.get("sung") {
            Some(Value::Str(s)) => Some(s.as_str()),
            _ => None,
        }),
    );
    // 各種文字的字型清單：清單裡不是字串的項目略過；不是清單的照預設（fonts.rs 的規則）
    let mut script_font_map = BTreeMap::new();
    if let Some(m) = table(get("script_font_map")) {
        for (k, v) in m {
            let uv = match v {
                Value::List(items) => UserValue::List(
                    items
                        .iter()
                        .map(|x| match x {
                            Value::Str(s) => Some(s.clone()),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => UserValue::NotList,
            };
            script_font_map.insert(k.clone(), uv);
        }
    }
    let align = match get("align") {
        Some(Value::Str(s)) => match s.as_str() {
            "left" => Align::Left,
            "right" => Align::Right,
            "alternate" => Align::Alternate,
            _ => Align::Center,
        },
        _ => Align::Center,
    };
    let ease = matches!(get("sweep_easing"), Some(Value::Str(s)) if s == "ease");
    let word = |k: &str| match get(k) {
        Some(Value::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    let mut units = UnitLook::parse(word("part_style"), word("emphasis_style"));
    if contrast.is_some() {
        // 高對比：不淡化（字要看得清楚）
        units.fade = 1.0;
    }
    let window_background = match get("window_background") {
        Some(Value::Str(s)) if is_hex_rgb(s) => Some(s.clone()),
        _ => None,
    };
    let opacity = match get("opacity") {
        Some(Value::Int(i)) if (OPACITY_MIN..=100).contains(i) => *i,
        _ => 100,
    };
    let (unsung, sung, window_background, opacity) = match contrast {
        Some(c) => (c.text.clone(), c.highlight.clone(), None, 100),
        None => (unsung, sung, window_background, opacity),
    };
    let font_style = crate::fonts::Style::parse(
        match get("font_style") {
            Some(Value::Str(s)) => Some(s.as_str()),
            _ => None,
        },
        !script_font_map.is_empty(),
    );
    Look {
        roles: crate::style::resolve_roles_with(&user, crate::style::default_weights(font_style)),
        font_style,
        script_font_map,
        align,
        ease,
        units,
        scale_percent: scale as f64,
        unsung,
        sung,
        window_background,
        opacity,
        ktv: match get("mode") {
            Some(Value::Str(m)) if m == "ktv" => Some(true),
            Some(Value::Str(m)) if m == "window" => Some(false),
            _ => None,
        },
        topmost: matches!(get("topmost"), Some(Value::Bool(true))),
        plate_ruby_scale: match table(get("fonts"))
            .and_then(|f| table(f.get("singer")))
            .and_then(|s| s.get("ruby_scale"))
        {
            Some(Value::Int(i)) => (*i as f64).clamp(0.0, 1.0),
            Some(Value::Float(x)) if x.is_finite() => x.clamp(0.0, 1.0),
            _ => PLATE_RUBY_SCALE,
        },
        credit_caption: matches!(get("credit_style"), Some(Value::Str(s)) if s == "caption"),
        plate_colors: contrast.map(|c| PlateColors {
            fill: c.highlight.clone(),
            text: c.highlighted.clone(),
            border: c.text.clone(),
        }),
    }
}

fn is_hex_rgb(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{FONT_BASE, KTV_SUNG, KTV_TEXT};

    fn t(pairs: Vec<(&str, Value)>) -> Value {
        Value::Table(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    #[test]
    fn nothing_set_uses_the_builtin_look() {
        let l = look(None);
        assert_eq!(l.scale_percent, 100.0);
        assert_eq!((l.unsung.as_str(), l.sung.as_str()), (KTV_TEXT, KTV_SUNG));
        assert_eq!(l.roles[&Role::Main].size, FONT_BASE);
    }

    #[test]
    fn your_settings_are_read_and_bad_ones_ignored() {
        let o = t(vec![
            ("font_scale", Value::Int(300)),
            (
                "sweep_colors",
                t(vec![
                    ("unsung", Value::Str("#112233".into())),
                    ("sung", Value::Str("blue".into())),
                ]),
            ),
            (
                "fonts",
                t(vec![(
                    "main",
                    t(vec![("size", Value::Int(60)), ("weight", Value::Int(700))]),
                )]),
            ),
        ]);
        let l = look(Some(&o));
        // 字級夾到 200%；壞的已唱色照內建
        assert_eq!(l.scale_percent, 200.0);
        assert_eq!((l.unsung.as_str(), l.sung.as_str()), ("#112233", KTV_SUNG));
        assert_eq!(l.roles[&Role::Main].size, 60.0);
        assert_eq!(l.roles[&Role::Main].weight, 700);
        // 同時歌詞跟著主歌詞的字重、大小是 80%
        assert_eq!(l.roles[&Role::Simultaneous].weight, 700);
        assert_eq!(l.roles[&Role::Simultaneous].size, 48.0);
    }

    #[test]
    fn script_font_map_keeps_strings_and_marks_non_lists() {
        let o = t(vec![(
            "script_font_map",
            t(vec![
                (
                    "ja",
                    Value::List(vec![Value::Str("A".into()), Value::Int(1)]),
                ),
                ("ko", Value::Str("B".into())),
            ]),
        )]);
        let l = look(Some(&o));
        assert_eq!(
            l.script_font_map["ja"],
            UserValue::List(vec![Some("A".into()), None])
        );
        assert_eq!(l.script_font_map["ko"], UserValue::NotList);
    }

    #[test]
    fn align_and_easing() {
        let l = look(None);
        assert_eq!((l.align, l.ease), (Align::Center, false));
        let l = look(Some(&t(vec![
            ("align", Value::Str("alternate".into())),
            ("sweep_easing", Value::Str("ease".into())),
        ])));
        assert_eq!((l.align, l.ease), (Align::Alternate, true));
        assert_eq!(l.align.of_row(true), Align::Right);
        assert_eq!(l.align.of_row(false), Align::Left);
        assert_eq!(Align::Center.of_row(true), Align::Center);
        let l = look(Some(&t(vec![("align", Value::Str("diagonal".into()))])));
        assert_eq!(l.align, Align::Center);
    }

    #[test]
    fn backing_vocals_and_emphasis() {
        // 沒設：伴唱淡化、強調下面加線
        let l = look(None);
        assert_eq!(l.units, UnitLook::default());
        assert_eq!(
            (l.units.small, l.units.large, l.units.line),
            (1.0, 1.0, true)
        );
        assert!(l.units.fade < 1.0);
        let set = |p: &str, e: &str| {
            t(vec![
                ("part_style", Value::Str(p.into())),
                ("emphasis_style", Value::Str(e.into())),
            ])
        };
        let l = look(Some(&set("dim_small", "large")));
        assert!(l.units.fade < 1.0 && l.units.small < 1.0 && l.units.large > 1.0 && !l.units.line);
        let plain = UnitLook {
            fade: 1.0,
            small: 1.0,
            large: 1.0,
            line: false,
        };
        assert_eq!(look(Some(&set("plain", "plain"))).units, plain);
        // 不認得的值照預設
        assert_eq!(look(Some(&set("bold", "bold"))).units, UnitLook::default());
        // 高對比：不淡化，大小與線照舊
        let c = Contrast {
            text: "#ffffff".into(),
            highlight: "#00ff00".into(),
            highlighted: "#000000".into(),
            window: "#000000".into(),
        };
        let l = look_with(Some(&set("dim_small", "line")), Some(&c));
        assert_eq!((l.units.fade, l.units.line), (1.0, true));
        assert!(l.units.small < 1.0);
    }

    #[test]
    fn window_background_and_opacity() {
        let l = look(None);
        assert_eq!((l.window_background.clone(), l.opacity), (None, 100));
        let l = look(Some(&t(vec![
            ("window_background", Value::Str("#203040".into())),
            ("opacity", Value::Int(60)),
        ])));
        assert_eq!(
            (l.window_background.as_deref(), l.opacity),
            (Some("#203040"), 60)
        );
        // 系統色沒換成實際顏色、或不合格式的：跟著系統；不透明度超出範圍：100
        let l = look(Some(&t(vec![
            ("window_background", Value::Str("system:window".into())),
            ("opacity", Value::Int(5)),
        ])));
        assert_eq!((l.window_background, l.opacity), (None, 100));
    }

    #[test]
    fn plate_ruby_scale_defaults_and_clamps() {
        assert_eq!(look(None).plate_ruby_scale, PLATE_RUBY_SCALE);
        let with = |v: Value| {
            look(Some(&t(vec![(
                "fonts",
                t(vec![("singer", t(vec![("ruby_scale", v)]))]),
            )])))
            .plate_ruby_scale
        };
        assert_eq!(with(Value::Int(0)), 0.0);
        assert_eq!(with(Value::Float(0.7)), 0.7);
        assert_eq!(with(Value::Float(3.0)), 1.0);
        assert_eq!(with(Value::Float(-1.0)), 0.0);
        assert_eq!(with(Value::Str("big".into())), PLATE_RUBY_SCALE);
    }

    #[test]
    fn mode_and_topmost() {
        let l = look(None);
        assert_eq!((l.ktv, l.topmost), (None, false));
        let l = look(Some(&t(vec![
            ("mode", Value::Str("window".into())),
            ("topmost", Value::Bool(true)),
        ])));
        assert_eq!((l.ktv, l.topmost), (Some(false), true));
        let l = look(Some(&t(vec![("mode", Value::Str("ktv".into()))])));
        assert_eq!(l.ktv, Some(true));
    }

    #[test]
    fn high_contrast_uses_system_colours_everywhere() {
        let o = t(vec![
            (
                "sweep_colors",
                t(vec![("sung", Value::Str("#ff0000".into()))]),
            ),
            (
                "fonts",
                t(vec![(
                    "main",
                    t(vec![("color", Value::Str("#00ff00".into()))]),
                )]),
            ),
            ("opacity", Value::Int(50)),
            ("high_contrast", Value::Str("on".into())),
        ]);
        assert_eq!(high_contrast_setting(Some(&o)), Some(true));
        let c = Contrast {
            text: "#ffffff".into(),
            highlight: "#00ffff".into(),
            highlighted: "#010101".into(),
            window: "#000000".into(),
        };
        let l = look_with(Some(&o), Some(&c));
        assert_eq!((l.unsung.as_str(), l.sung.as_str()), ("#ffffff", "#00ffff"));
        for r in crate::style::ROLES {
            assert_eq!(l.roles[&r].color, None, "{r:?}");
            assert_eq!(l.roles[&r].outline, "#000000", "{r:?}");
        }
        assert_eq!((l.window_background, l.opacity), (None, 100));
        // 名牌：底是反白色、字是反白上的字、框是文字色；平常照演唱者的顏色
        let p = l.plate_colors.expect("有名牌的顏色");
        assert_eq!(
            (p.fill.as_str(), p.text.as_str(), p.border.as_str()),
            ("#00ffff", "#010101", "#ffffff")
        );
        assert_eq!(look(Some(&o)).plate_colors, None);
        assert_eq!(high_contrast_setting(None), None);
    }

    #[test]
    fn font_scale_that_is_not_an_integer_counts_as_100() {
        let l = look(Some(&t(vec![("font_scale", Value::Str("big".into()))])));
        assert_eq!(l.scale_percent, 100.0);
    }
}
