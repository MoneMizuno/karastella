//! 內建預設樣式與角色樣式（lyrics-ui §3.3）。Qt 版 `apps/karastella_qt/render/style.py` 的
//! Rust 版，規則與數字相同；數值的值域照核心 `skin::RANGES`（只在核心定一處）。
//!
//! - 角色：`main`、`ruby`、`simultaneous`、`translation`。`simultaneous` 沒設的欄位跟著 `main`、大小是 `main` 的 80%；
//!   羅馬字用 `translation`；字型家族不在角色裡（[`crate::fonts`]）。
//! - 列的角色（顯示視圖的 `role`）對到角色：`main`、`next`（`main` 的 85%）、`hint` → `main`；`simultaneous` →
//!   `simultaneous`；`reading` → `ruby`；`romanization`、`translation` → `translation`。每一列的ルビ用 `ruby` 角色，
//!   大小照那一列與主歌詞實際大小的比例。
//! - 陰影：位移的第二份文字、不模糊；位移照字級縮放。

use std::collections::BTreeMap;

use karastella_core::skin::RANGES;

/// 主歌詞的字級（像素）。
pub const FONT_BASE: f64 = 48.0;
/// 內建（KTV）的未唱、已唱色。
pub const KTV_TEXT: &str = "#ffffff";
pub const KTV_SUNG: &str = "#40b0ff";
pub const DEFAULT_WEIGHT: i64 = 400;
pub const DEFAULT_OUTLINE: &str = "#202020";
/// 陰影沒設的欄位（PV-102）。
pub const SHADOW_ALPHA: i64 = 60;
pub const SHADOW_DX: i64 = 2;
pub const SHADOW_DY: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Main,
    Ruby,
    Simultaneous,
    Translation,
    /// 演唱者的名牌（singer-display §3.1；可調大小與字重，字照字型表）
    Singer,
}

pub const ROLES: [Role; 5] = [
    Role::Main,
    Role::Ruby,
    Role::Simultaneous,
    Role::Translation,
    Role::Singer,
];

/// 名牌沒設時的字重（名字要在小字級下讀得清楚）。
pub const SINGER_WEIGHT: i64 = 700;

fn role_size(r: Role) -> f64 {
    match r {
        Role::Main => 1.0,
        Role::Ruby => 0.5,
        Role::Simultaneous => 0.8,
        Role::Translation => 0.6,
        Role::Singer => 0.6,
    }
}

/// 列的角色 → 樣式角色與對主歌詞的額外倍數；不認得的列照主歌詞。
pub fn row_role(row: &str) -> (Role, f64) {
    match row {
        "next" => (Role::Main, 0.85),
        "simultaneous" => (Role::Simultaneous, 1.0),
        "reading" => (Role::Ruby, 1.0),
        "romanization" | "translation" => (Role::Translation, 1.0),
        "singer" => (Role::Singer, 1.0),
        _ => (Role::Main, 1.0),
    }
}

fn range(key: &str) -> (f64, f64) {
    RANGES
        .iter()
        .find(|(k, _, _)| *k == key)
        .map_or((f64::MIN, f64::MAX), |(_, lo, hi)| (*lo as f64, *hi as f64))
}

pub fn color_ok(v: &str) -> bool {
    v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// 設定裡一個角色的原始值（還沒檢查）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawRole {
    pub size: Option<f64>,
    pub weight: Option<f64>,
    pub color: Option<String>,
    pub outline: Option<String>,
    pub outline_width: Option<f64>,
    pub letter_spacing: Option<f64>,
    pub shadow: Option<String>,
    pub shadow_alpha: Option<f64>,
    pub shadow_dx: Option<f64>,
    pub shadow_dy: Option<f64>,
}

/// 檢查過的角色：只留合乎值域的欄位（不合的當沒設）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CleanRole {
    pub size: Option<f64>,
    pub weight: Option<i64>,
    pub color: Option<String>,
    pub outline: Option<String>,
    pub outline_width: Option<f64>,
    pub letter_spacing: Option<f64>,
    pub shadow: Option<String>,
    pub shadow_alpha: Option<i64>,
    pub shadow_dx: Option<i64>,
    pub shadow_dy: Option<i64>,
}

fn within(v: Option<f64>, key: &str) -> Option<f64> {
    let (lo, hi) = range(key);
    v.filter(|x| x.is_finite() && (lo..=hi).contains(x))
}

/// 整數欄位：值域內而且是整數。
fn within_int(v: Option<f64>, key: &str) -> Option<i64> {
    within(v, key)
        .filter(|x| x.fract() == 0.0)
        .map(|x| x as i64)
}

fn color_or_none(v: &Option<String>) -> Option<String> {
    v.as_ref().filter(|c| c.is_empty() || color_ok(c)).cloned()
}

pub fn clean_role(raw: &RawRole) -> CleanRole {
    CleanRole {
        size: within(raw.size, "fonts.size"),
        weight: within_int(raw.weight, "fonts.weight"),
        color: raw.color.as_ref().filter(|c| color_ok(c)).cloned(),
        outline: color_or_none(&raw.outline),
        outline_width: within(raw.outline_width, "fonts.outline_width"),
        letter_spacing: within(raw.letter_spacing, "fonts.letter_spacing"),
        shadow: color_or_none(&raw.shadow),
        shadow_alpha: within_int(raw.shadow_alpha, "fonts.shadow_alpha"),
        shadow_dx: within_int(raw.shadow_dx, "fonts.shadow_dx"),
        shadow_dy: within_int(raw.shadow_dy, "fonts.shadow_dy"),
    }
}

/// 一個角色實際的值（字級 100% 時）。`color` 是 None＝用整體的未唱色。
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub size: f64,
    pub weight: i64,
    pub color: Option<String>,
    pub outline: String,
    /// 外框粗細（px，字級 100% 時）。名牌是名牌的邊框
    pub outline_width: f64,
    pub letter_spacing: f64,
    pub shadow: String,
    pub shadow_alpha: i64,
    pub shadow_dx: i64,
    pub shadow_dy: i64,
}

/// 沒設外框粗細時的預設（px）：每個角色一律 1.5（PV-439：在 2K 螢幕上粗細適中，
/// 也不像 1px 那麼細；
/// 取代原本的主歌詞 3、翻譯 2）。
#[must_use]
pub fn default_outline_width(_r: Role) -> f64 {
    1.5
}

/// 沒設字重時的預設（PV-413）：(主歌詞、ルビ、同時歌詞, 翻譯與羅馬字, 演唱者名牌)。
/// 字型包（明體、黑體）與自訂 900／500／900；系統字型 Android 400／400／400，macOS 600／400／600（蘋方沒有 Bold），Windows、Linux 700／400／700（使用者更正：Bold＝700）。
#[must_use]
pub fn default_weights(style: crate::fonts::Style) -> (i64, i64, i64) {
    use crate::fonts::Style;
    match style {
        Style::System if cfg!(target_os = "android") => (400, 400, 400),
        // macOS 的蘋方最重是 Semibold（600；沒有 Bold），冬青黑體 W6、Apple SD Gothic Neo SemiBold 也是 600
        Style::System if cfg!(target_os = "macos") => (600, 400, 600),
        Style::System => (700, 400, 700),
        Style::Mincho | Style::Gothic | Style::Custom => (900, 500, 900),
    }
}

/// 舊的呼叫（測試、沒有字型風格時）：照預設的字型風格（明體包）。
pub fn resolve_roles(user: &BTreeMap<Role, RawRole>) -> BTreeMap<Role, Resolved> {
    resolve_roles_with(user, default_weights(crate::fonts::Style::default()))
}

/// 各角色實際的值；`weights` 是沒設字重時的預設（[`default_weights`]）。
pub fn resolve_roles_with(
    user: &BTreeMap<Role, RawRole>,
    weights: (i64, i64, i64),
) -> BTreeMap<Role, Resolved> {
    let clean: BTreeMap<Role, CleanRole> = ROLES
        .iter()
        .map(|r| (*r, user.get(r).map(clean_role).unwrap_or_default()))
        .collect();
    let main = clean[&Role::Main].clone();
    let main_size = main.size.unwrap_or(FONT_BASE);
    ROLES
        .iter()
        .map(|&r| {
            let mut mine = clean[&r].clone();
            if r == Role::Simultaneous {
                // 沒設的欄位跟著主歌詞，大小是主歌詞的 80%
                mine.weight = mine.weight.or(main.weight);
                mine.color = mine.color.or(main.color.clone());
                mine.outline = mine.outline.or(main.outline.clone());
                mine.outline_width = mine.outline_width.or(main.outline_width);
                mine.letter_spacing = mine.letter_spacing.or(main.letter_spacing);
                mine.shadow = mine.shadow.or(main.shadow.clone());
                mine.shadow_alpha = mine.shadow_alpha.or(main.shadow_alpha);
                mine.shadow_dx = mine.shadow_dx.or(main.shadow_dx);
                mine.shadow_dy = mine.shadow_dy.or(main.shadow_dy);
            }
            let v = Resolved {
                size: mine.size.unwrap_or(main_size * role_size(r)),
                weight: mine.weight.unwrap_or(match r {
                    Role::Singer => weights.2,
                    Role::Translation => weights.1,
                    Role::Main | Role::Ruby | Role::Simultaneous => weights.0,
                }),
                color: mine.color,
                outline: mine.outline.unwrap_or_else(|| DEFAULT_OUTLINE.to_string()),
                outline_width: mine
                    .outline_width
                    .unwrap_or_else(|| default_outline_width(r)),
                letter_spacing: mine.letter_spacing.unwrap_or(0.0),
                shadow: mine.shadow.unwrap_or_default(),
                shadow_alpha: mine.shadow_alpha.unwrap_or(SHADOW_ALPHA),
                shadow_dx: mine.shadow_dx.unwrap_or(SHADOW_DX),
                shadow_dy: mine.shadow_dy.unwrap_or(SHADOW_DY),
            };
            (r, v)
        })
        .collect()
}

/// `[overlay] sweep_colors`：整體的未唱、已唱色；沒設或不合的照內建（KTV）。
pub fn sweep_colors(unsung: Option<&str>, sung: Option<&str>) -> (String, String) {
    (
        unsung
            .filter(|c| color_ok(c))
            .unwrap_or(KTV_TEXT)
            .to_string(),
        sung.filter(|c| color_ok(c)).unwrap_or(KTV_SUNG).to_string(),
    )
}

/// 一列實際的樣式（像素、顏色）。`shadow` 是 `#AARRGGBB`（空＝沒有）。
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub px: f64,
    pub weight: i64,
    pub color: String,
    pub sung: String,
    pub outline: String,
    /// 外框粗細（px，照字級縮放）
    pub outline_w: f64,
    pub spacing: f64,
    pub shadow: String,
    pub shadow_dx: f64,
    pub shadow_dy: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowStyle {
    pub body: Paint,
    pub ruby: Paint,
}

fn paint(st: &Resolved, px: f64, k: f64, text: &str, sung: &str) -> Paint {
    // 陰影的位移照這一列對主歌詞內建字級的比例縮放（字級放大時陰影一起放大）
    let r = px / FONT_BASE;
    let shadow = if st.shadow.is_empty() {
        String::new()
    } else {
        let a = (255.0 * st.shadow_alpha as f64 / 100.0).round() as u8;
        format!("#{a:02x}{}", &st.shadow[1..])
    };
    Paint {
        px,
        weight: st.weight,
        color: st.color.clone().unwrap_or_else(|| text.to_string()),
        sung: sung.to_string(),
        outline: st.outline.clone(),
        // 外框照整體字級等比例
        outline_w: st.outline_width * k,
        spacing: st.letter_spacing * k,
        shadow,
        shadow_dx: st.shadow_dx as f64 * r,
        shadow_dy: st.shadow_dy as f64 * r,
    }
}

/// 一種列的樣式。`scale_percent`：字級（`font_scale`）；`text`、`sung`：整體的未唱、已唱色。
pub fn row_style(
    roles: &BTreeMap<Role, Resolved>,
    row: &str,
    scale_percent: f64,
    text: &str,
    sung: &str,
) -> RowStyle {
    let k = (scale_percent / 100.0).max(0.1);
    let main_px = roles[&Role::Main].size * k;
    let (role, extra) = row_role(row);
    let px = roles[&role].size * k * extra;
    let ratio = if main_px > 0.0 { px / main_px } else { 1.0 };
    let ruby = &roles[&Role::Ruby];
    RowStyle {
        body: paint(&roles[&role], px, k, text, sung),
        // 這一列的ルビ：照這一列與主歌詞實際大小的比例
        ruby: paint(ruby, ruby.size * k * ratio, k, text, sung),
    }
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_style.py`。
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn outline_widths_default_per_role_follow_main_and_scale() {
        // PV-439：每個角色一律 1.5
        let r = resolve_roles(&BTreeMap::new());
        let w = |k: Role| r[&k].outline_width;
        assert!(close(w(Role::Main), 1.5) && close(w(Role::Ruby), 1.5));
        assert!(close(w(Role::Simultaneous), 1.5) && close(w(Role::Translation), 1.5));
        assert!(close(w(Role::Singer), 1.5));
        // 同時歌詞沒設時跟著主歌詞；值域外（> 8）當沒設
        let mut u = BTreeMap::new();
        u.insert(
            Role::Main,
            RawRole {
                outline_width: Some(4.5),
                ..RawRole::default()
            },
        );
        u.insert(
            Role::Translation,
            RawRole {
                outline_width: Some(9.0),
                ..RawRole::default()
            },
        );
        let r = resolve_roles(&u);
        assert!(close(r[&Role::Simultaneous].outline_width, 4.5));
        assert!(close(r[&Role::Translation].outline_width, 1.5));
        // 整體字級 200%：外框跟著變粗
        let st = row_style(&r, "current", 200.0, KTV_TEXT, KTV_SUNG);
        assert!(close(st.body.outline_w, 9.0), "{}", st.body.outline_w);
    }

    #[test]
    fn defaults_follow_the_role_ratios() {
        let r = resolve_roles(&BTreeMap::new());
        assert!(close(r[&Role::Main].size, FONT_BASE));
        assert!(close(r[&Role::Ruby].size, FONT_BASE * 0.5));
        assert!(close(r[&Role::Simultaneous].size, FONT_BASE * 0.8));
        assert!(close(r[&Role::Translation].size, FONT_BASE * 0.6));
        assert!(close(r[&Role::Singer].size, FONT_BASE * 0.6));
        // 預設字重照字型風格（預設明體包）：主歌詞、ルビ、同時歌詞 900，翻譯與羅馬字 500，名牌 900（PV-413）
        assert!(r.iter().all(
            |(k, v)| v.weight == if *k == Role::Translation { 500 } else { 900 }
                && v.color.is_none()
                && v.outline == "#202020"
        ));
    }

    #[test]
    fn simultaneous_follows_main_except_size() {
        let mut u = BTreeMap::new();
        u.insert(
            Role::Main,
            RawRole {
                size: Some(60.0),
                weight: Some(700.0),
                color: Some("#ffeeaa".into()),
                outline: Some(String::new()),
                ..RawRole::default()
            },
        );
        let r = resolve_roles(&u);
        let m = &r[&Role::Main];
        assert!(
            close(m.size, 60.0)
                && m.weight == 700
                && m.color.as_deref() == Some("#ffeeaa")
                && m.outline.is_empty()
        );
        let s = &r[&Role::Simultaneous];
        // 沒設的跟著主歌詞，大小是主歌詞的 80%
        assert!(
            close(s.size, 48.0)
                && s.weight == 700
                && s.color.as_deref() == Some("#ffeeaa")
                && s.outline.is_empty()
        );
        assert_eq!(
            (s.shadow.as_str(), s.shadow_alpha, s.shadow_dx, s.shadow_dy),
            ("", 60, 2, 2)
        );
        // 其他角色的大小也跟著主歌詞的大小，但其他欄位不跟
        assert!(close(r[&Role::Ruby].size, 30.0) && r[&Role::Ruby].weight == 900);
        let mut u = BTreeMap::new();
        u.insert(
            Role::Main,
            RawRole {
                size: Some(60.0),
                ..RawRole::default()
            },
        );
        u.insert(
            Role::Simultaneous,
            RawRole {
                size: Some(30.0),
                color: Some("#000000".into()),
                ..RawRole::default()
            },
        );
        let r = resolve_roles(&u);
        assert!(close(r[&Role::Simultaneous].size, 30.0));
        assert_eq!(r[&Role::Simultaneous].color.as_deref(), Some("#000000"));
    }

    #[test]
    fn bad_values_count_as_not_set() {
        let bad = RawRole {
            size: Some(0.0),
            weight: Some(50.0),
            color: Some("red".into()),
            outline: Some("#12345".into()),
            ..RawRole::default()
        };
        assert_eq!(clean_role(&bad), CleanRole::default());
        assert_eq!(
            clean_role(&RawRole {
                size: Some(500.0),
                ..RawRole::default()
            }),
            CleanRole::default()
        );
        assert_eq!(
            clean_role(&RawRole {
                outline: Some(String::new()),
                ..RawRole::default()
            }),
            CleanRole {
                outline: Some(String::new()),
                ..CleanRole::default()
            }
        );
    }

    #[test]
    fn rows_scale_together_and_ruby_follows_the_row_size() {
        let mut u = BTreeMap::new();
        u.insert(
            Role::Translation,
            RawRole {
                color: Some("#aabbcc".into()),
                ..RawRole::default()
            },
        );
        let r = resolve_roles(&u);
        let st = |row| row_style(&r, row, 150.0, "#ffffff", "#40b0ff");
        assert!(close(st("main").body.px, FONT_BASE * 1.5));
        assert!(close(st("next").body.px, FONT_BASE * 1.5 * 0.85));
        assert!(close(st("main").ruby.px, FONT_BASE * 0.5 * 1.5));
        // 同時歌詞的ルビ照同時歌詞與主歌詞的比例縮小
        assert!(close(
            st("simultaneous").ruby.px,
            FONT_BASE * 0.5 * 1.5 * 0.8
        ));
        // 雙行的假名行用ルビ角色、羅馬字用翻譯角色
        assert!(close(st("reading").body.px, FONT_BASE * 0.5 * 1.5));
        assert_eq!(st("romanization").body.color, "#aabbcc");
        assert_eq!(st("translation").body.color, "#aabbcc");
        // 角色沒設顏色時用整體的未唱色；已唱色一律是整體的
        assert_eq!(
            (
                st("main").body.color.as_str(),
                st("main").body.sung.as_str()
            ),
            ("#ffffff", "#40b0ff")
        );
    }

    #[test]
    fn sweep_colors_fall_back_to_ktv() {
        assert_eq!(
            sweep_colors(None, None),
            (KTV_TEXT.to_string(), KTV_SUNG.to_string())
        );
        assert_eq!(
            sweep_colors(Some("#010203"), Some("bad")),
            ("#010203".to_string(), KTV_SUNG.to_string())
        );
    }

    #[test]
    fn shadow_color_carries_its_alpha() {
        let mut u = BTreeMap::new();
        u.insert(
            Role::Main,
            RawRole {
                shadow: Some("#102030".into()),
                ..RawRole::default()
            },
        );
        let r = resolve_roles(&u);
        let s = row_style(&r, "main", 100.0, "#ffffff", "#40b0ff");
        assert_eq!(s.body.shadow, "#99102030");
        assert!(close(s.body.shadow_dx, 2.0));
    }
}
