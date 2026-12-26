//! 桌面歌詞設定（design/lyrics-ui §3）。每一頁是一張欄位表（設定鍵、標籤、型別、預設），
//! `ui/settings.slint` 照表畫；欄位的字照 Qt 版的翻譯（情境 `LyricsSettings`，拿掉助記符的 &）。
//!
//! - **草稿**（和 Qt 版一樣）：改的先放在記憶體；主程式即時套用「設定檔 ⊕ 草稿」
//!   （[`SettingsUi::effective`]）。**確定**＝經核心的設定模組一次寫進 `karastella.toml`（保留手寫的樣子）；**取消**（或關掉
//!   視窗）＝丟掉草稿，設定檔一個位元組都沒動。設定視窗開著時從系統匣改的也進草稿。例外：刪除樣式包、清除紀錄立即生效。
//!   （原暫定值 PV-157 作廢。）
//! - **版面**：每一頁是一張列表（`ui/settings.slint` 照 `ui/kit.slint` 的尺寸畫：一列 32 px、標籤欄 200 px、內容靠上）；
//!   標籤拿掉助記符。「字型與語系」頁的角色下拉只顯示那個角色的幾列、文字系統 → 字型可收合、一排按鈕作用在選到的那一列。
//! - 頁與欄位（`pages()`）照 Qt 版的設定畫面，順序與字相同。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use karastella_core::settings::Value;
use karastella_core::settings::edit::Change;
// Android 上設定畫面是包裝型別（settings_host），不用 ComponentHandle
#[cfg(not(target_os = "android"))]
use slint::ComponentHandle;
use slint::{ModelRc, SharedString, StandardListViewItem, VecModel};

#[cfg(not(target_os = "android"))]
use crate::SettingsWindow;
use crate::{SField, SFolder, SRow, SettingsText};
#[cfg(target_os = "android")]
use host::SettingsWindow;

/// Android 才有的頁與列（單元測試在桌面也跑）
#[cfg(any(target_os = "android", test))]
#[path = "settings_rows_android.rs"]
mod android_rows;
/// Android 新版：設定畫面嵌在主畫面裡（tablet-adaptation §2.1；src/settings_host.rs）
#[cfg(target_os = "android")]
#[path = "settings_host.rs"]
pub(crate) mod host;

/// 預覽外觀模式的「從桌面歌詞複製外觀」（不是交給桌面歌詞的指令，設定視窗自己做）。
// Android 新版的設定頁只用到一部分（嵌在主畫面、由 settings_host 開關），其餘在 Android 上用不到；
// 桌面歌詞單獨建置（沒有 Studio）時預覽外觀模式也用不到
#[cfg_attr(any(target_os = "android", not(kt_studio)), allow(dead_code))]
const COPY_LOOK: &str = "preview.copyLook";

/// 欄位的型別。
enum Kind {
    /// 選項：（存進設定的值, 畫面上的字）
    Enum(Vec<(Value, &'static str)>),
    Bool,
    /// 整數：下限、上限、單位（畫面上的字）
    Int(i64, i64, &'static str),
    /// 畫面上是整數秒、設定檔裡是毫秒
    SecondsMs(i64, i64, &'static str),
    Note,
    /// 一行文字：最多幾個字、空白時的提示（`[overlay] interlude_hint_text`）
    Text(usize, &'static str),
    /// 全域熱鍵（`[overlay.hotkeys]` 的按鍵字串；預設不指派）
    Hotkey,
    /// 找歌詞的順序（`[discovery] order`）：四種來源照目前的順序排成一張清單（勾選的才找、上面的優先），
    /// 沒勾的排在後面；可以勾選、上移、下移
    Order,
    /// 指定演唱者的顏色（`[overlay.singer_colors]`：名字 → `#rrggbb`；Qt 版 `_singer_colors_section`）：
    /// 一列一位（名字、色碼可以直接改、移除）＋輸入名字新增（顏色照色盤依序給，之後再改）
    SingerColors,
    /// 歌詞資料夾清單（`[discovery] lyric_folders`：`{path, recursive}` 的清單；同一個資料夾不重複）
    Folders,
    /// 顯示在哪個螢幕：「主螢幕」＋目前接著的螢幕（照名稱、型號、序號記，和 Qt 版同一套；選主螢幕＝拿掉這個鍵）
    Monitor,
    /// 只顯示、不在這裡改的一行：`"location"` 設定檔的位置、`"language"` 介面語言、`"workdir"` 工作目錄（後兩項在 Studio 改）
    Info(&'static str),
    /// 清除一種記住的紀錄（`"audio"`／`"lyrics"`，核心的 `settings::files::clear_records`）；畫面上先問一次（問句），
    /// 按下「清除」馬上生效，「取消」也不會復原（和 Qt 版一樣）
    Clear(&'static str, &'static str),
    /// 角色（`main`、`ruby`、`simultaneous`、`translation`）的大小（px）：沒設時顯示實際用的值（跟著主歌詞的比例，
    /// `karastella_view::style::resolve_roles`）
    Size(&'static str),
    /// 角色的字重（100～900）：沒設時顯示實際用的值（同時歌詞跟著主歌詞）
    Weight(&'static str),
    /// 角色的外框粗細（0～8 px、0.5 一格的下拉）：沒設時顯示實際用的值（同時歌詞跟著主歌詞）
    OutlineWidth(&'static str),
    /// 演唱者名牌的讀音大小（四檔的下拉；singer-display §3.7）：沒設時顯示預設的那一檔
    PlateRuby,
    /// 顏色 `#rrggbb`（一行文字＋色塊）：照格式的才存、清空＝拿掉這個鍵（用預設）；預設的色
    Color(&'static str),
    /// 角色的文字色（同 [`Kind::Color`]）；沒設時的色照實際用的（角色沒設就是未唱色，同時歌詞跟著主歌詞）
    RoleColor(&'static str),
    /// 角色的字距（px，整數；Qt 版可到小數一位，這裡讀到小數的照四捨五入顯示）
    Spacing(&'static str),
    /// 角色的外框或陰影（角色、`outline`／`shadow`、打開時沒有色可用的預設色）：勾選＋色碼。打開＝寫進實際用的色
    /// （沒有就用預設色），關掉＝寫空字串（沒有），色碼清空＝拿掉這個鍵（照 Qt 版 `_outline_toggled`、`_shadow_toggled`）
    Toggle(&'static str, &'static str, &'static str),
    /// 角色的陰影數值（角色、鍵、下限、上限、單位）：沒設時顯示實際用的
    RoleInt(&'static str, &'static str, i64, i64, &'static str),
    /// 樣式包（`[overlay] skin`）：「不用樣式包」＋內建兩種＋你工作目錄 `skins/` 底下的；選「不用」＝拿掉這個鍵
    Skin,
    /// 匯入樣式包（選資料夾 → 核心驗證 → 經沙箱複製到工作目錄的 `skins/`；同名的已經有時不匯入，PV-162）
    SkinImport,
    /// 刪除目前選的樣式包（你的才能刪；同一列先問一次，PV-162）
    SkinDelete,
    /// 用檔案總管打開目前選的樣式包的資料夾（你的才有；內建的停用，和 Qt 版一樣）
    SkinFolder,
    /// 你的覆寫（蓋在樣式包上面）：每一列一項、右邊 ↺ 拿掉它（Qt 版 `overrides`）
    Overrides,
    /// 全部改回樣式包（拿掉清單上全部的覆寫；草稿，取消還原）
    ResetOverrides,
    /// 交給桌面歌詞的指令（按鈕；和系統匣同一個分派，例 `lyrics.backToAnchor`）
    Command(&'static str),
    /// 只顯示的即時表格（桌面歌詞交來的）：`"players"` 播放器的連線狀態、`"errors"` 外掛送來的錯誤；沒有時顯示第二個字
    Live(&'static str, &'static str),
    /// 桌面歌詞顯示哪一條翻譯軌（`[overlay] translation_track`）：選項見 [`translation_choices`]
    TranslationTrack,
    /// 「字型與語系」頁的角色下拉（只在畫面上：換了下面幾列換成那個角色的值；不是設定）
    RolePick,
    /// 分隔線
    Separator,
    /// 字型風格（`[overlay] font_style`；Qt 版同一列）：明體、黑體（有黑體包才列）、系統字型、自訂
    FontStyle,
    /// 「管理字型…」：字型管理庫（和字型風格同一列，選哪一種風格都看得到）
    FontManage,
    /// 可收合的組「文字系統 → 字型」（字型風格是「自訂」時才有；預設收合；標題列寫摘要）
    FontGroup,
    /// 字型清單的一排按鈕（作用在選到的那一列）
    FontButtons,
    /// 一種文字的字型清單（`[overlay.script_font_map]` 的代號：`ja`、`zh-Hant`、`zh-Hans`、`ko`、`latin`、`other`）：
    /// 依序、缺字就用下一個、最後是系統預設；沒設時顯示內建的預設清單（`karastella_view::fonts::default_families`）
    Fonts(&'static str),
}

/// 字型清單的改動。
enum FontOp {
    Add(String),
    /// 變更字型…：第幾個換成別的
    Replace(usize, String),
    Remove(usize),
    Move(usize, i64),
    Reset,
}

/// 樣式包頁的選項：「不用」（空字串）、內建兩種、你的（照名稱）；目前設定的不在清單裡時也列出來（照樣可以選回）。
pub(crate) fn skin_ids(layer: &karastella_core::settings::Layer) -> Vec<String> {
    let mut v = vec![String::new()];
    v.extend(crate::BUILTIN_SKINS.iter().map(|n| format!("builtin:{n}")));
    v.extend(crate::user_skins(Some(layer)));
    if let Some(Value::Str(cur)) = lookup(layer, &["overlay", "skin"])
        && !cur.is_empty()
        && !v.contains(&cur)
    {
        v.push(cur);
    }
    v
}

/// 樣式包選項的字：內建的照 Qt 版的翻譯（情境 Skins），你的照資料夾名。
pub(crate) fn skin_label(id: &str) -> SharedString {
    match id {
        "" => crate::tc("TapTablet", "", "不使用樣式包（依內建預設值）").into(),
        "builtin:ktv-classic" => crate::tc("Skins", "", "KTV 經典").into(),
        "builtin:minimal-window" => crate::tc("Skins", "", "簡約視窗").into(),
        other => other.into(),
    }
}

/// 字型風格的選項：（風格, 設定的值, 畫面上的字）。黑體要有黑體包才列；已經選了黑體的照樣列（Qt 版 `_fill_styles`）。
fn style_choices(
    now: karastella_view::fonts::Style,
) -> Vec<(karastella_view::fonts::Style, &'static str, &'static str)> {
    use karastella_view::fonts::Style;
    [
        (Style::Mincho, "mincho", "明體"),
        (Style::Gothic, "gothic", "黑體"),
        (Style::System, "system", "系統字型"),
        (Style::Custom, "custom", "自訂（依文字系統分別選擇）"),
    ]
    .into_iter()
    .filter(|(x, ..)| {
        *x != Style::Gothic || now == Style::Gothic || karastella_view::fonts::gothic_available()
    })
    .collect()
}

/// 現在用的字型風格（沒設過但有你的字型清單＝自訂；都沒有＝照裝了的字型包）。
fn style_now(layer: &karastella_core::settings::Layer) -> karastella_view::fonts::Style {
    karastella_view::look::look(lookup(layer, &["overlay"]).as_ref()).font_style
}

/// 可以自己設字型清單的六種文字：代號與設定鍵。
const FONT_MAPS: [(&str, &[&str]); 6] = [
    ("ja", &["overlay", "script_font_map", "ja"]),
    ("zh-Hant", &["overlay", "script_font_map", "zh-Hant"]),
    ("zh-Hans", &["overlay", "script_font_map", "zh-Hans"]),
    ("ko", &["overlay", "script_font_map", "ko"]),
    ("latin", &["overlay", "script_font_map", "latin"]),
    ("other", &["overlay", "script_font_map", "other"]),
];

/// 代號 → 字型代號（和 `karastella_view::fonts` 可以自己設的那幾種一樣）。
fn font_of(code: &str) -> Option<karastella_core::fontrun::Font> {
    use karastella_core::fontrun::Font;
    Some(match code {
        "ja" => Font::Ja,
        "zh-Hant" => Font::ZhHant,
        "zh-Hans" => Font::ZhHans,
        "ko" => Font::Ko,
        "latin" => Font::Latin,
        "other" => Font::Other,
        _ => return None,
    })
}

/// 這種文字現在的字型清單：你設的（清單；不是字串的項目略過），沒設照內建預設。第二個值＝是不是你設的。
fn font_list(layer: &karastella_core::settings::Layer, code: &str) -> (Vec<String>, bool) {
    match lookup(layer, &["overlay", "script_font_map", code]) {
        Some(Value::List(l)) => (
            l.iter()
                .filter_map(|v| match v {
                    Value::Str(x) if !x.trim().is_empty() => Some(x.clone()),
                    _ => None,
                })
                .collect(),
            true,
        ),
        _ => (
            font_of(code)
                .map(|f| {
                    karastella_view::fonts::default_families(f)
                        .iter()
                        .map(|x| (*x).to_string())
                        .collect()
                })
                .unwrap_or_default(),
            false,
        ),
    }
}

/// 字重的選項（和 Qt 版同一組；有名字的照 Qt 版的字）。
const WEIGHTS: [(i64, &str); 9] = [
    (100, "極細"),
    (200, ""),
    (300, "細"),
    (400, "標準"),
    (500, "中等"),
    (600, "半粗"),
    (700, "粗"),
    (800, ""),
    (900, "特粗"),
];

/// 角色現在實際用的樣式（照設定裡的 `[overlay]`，和桌面歌詞同一套規則）。
fn role_now(
    layer: &karastella_core::settings::Layer,
    role: &str,
) -> Option<karastella_view::style::Resolved> {
    use karastella_view::style::Role;
    let r = match role {
        "main" => Role::Main,
        "ruby" => Role::Ruby,
        "simultaneous" => Role::Simultaneous,
        "translation" => Role::Translation,
        "singer" => Role::Singer,
        _ => return None,
    };
    let ov = lookup(layer, &["overlay"]);
    karastella_view::look::look(ov.as_ref()).roles.remove(&r)
}

/// `#rrggbb` → 色塊的顏色（不合的回 None）。
fn hex_color(s: &str) -> Option<slint::Color> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(slint::Color::from_rgb_u8(
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8,
    ))
}

struct Field {
    path: &'static [&'static str],
    label: &'static str,
    kind: Kind,
    /// 設定檔沒寫時實際用的值（照 Rust 版顯示端的預設；畫面上顯示它）
    default: Value,
    /// 和上一個欄位排在同一列
    inline: bool,
}

fn s(v: &str) -> Value {
    Value::Str(v.to_string())
}

fn f(path: &'static [&'static str], label: &'static str, kind: Kind, default: Value) -> Field {
    Field {
        path,
        label,
        kind,
        default,
        inline: false,
    }
}

/// 和上一個欄位排在同一列。
fn inl(mut x: Field) -> Field {
    x.inline = true;
    x
}

/// Android 螢幕常亮那一組：總開關關著時其他三列變灰；「電量低於」另外要「電量低時不保持」勾著。
/// 其他欄位一律可用。
fn keep_awake_enabled(layer: &karastella_core::settings::Layer, path: &[&str]) -> bool {
    let on = |k: &str, default: bool| match lookup(layer, &["overlay", k]) {
        Some(Value::Bool(b)) => b,
        _ => default,
    };
    match path {
        [
            "overlay",
            "android_keep_awake_pause_min" | "android_keep_awake_battery",
        ] => on("android_keep_awake", true),
        ["overlay", "android_keep_awake_battery_pct"] => {
            on("android_keep_awake", true) && on("android_keep_awake_battery", false)
        }
        _ => true,
    }
}

fn note(text: &'static str) -> Field {
    f(&[], text, Kind::Note, Value::Bool(false))
}

/// 一個角色的陰影那四列（五個角色都有；演唱者名牌的陰影是整塊名牌的，PV-362）。
macro_rules! shadow_fields {
    ($r:literal) => {
        [
            f(
                &["overlay", "fonts", $r, "shadow"],
                "陰影(&B)",
                Kind::Toggle($r, "shadow", "#000000"),
                Value::Bool(false),
            ),
            inl(f(
                &["overlay", "fonts", $r, "shadow_alpha"],
                "陰影的不透明度",
                Kind::RoleInt($r, "shadow_alpha", 0, 100, " %"),
                Value::Bool(false),
            )),
            f(
                &["overlay", "fonts", $r, "shadow_dx"],
                "陰影往右移",
                Kind::RoleInt($r, "shadow_dx", -20, 20, " px"),
                Value::Bool(false),
            ),
            inl(f(
                &["overlay", "fonts", $r, "shadow_dy"],
                "陰影往下移",
                Kind::RoleInt($r, "shadow_dy", -20, 20, " px"),
                Value::Bool(false),
            )),
        ]
    };
}

/// 一個角色的欄位（大小｜字重、顏色｜字距、外框、陰影｜不透明度、往右｜往下）。
/// 畫面上只顯示「角色」下拉選到的那一個角色的。
macro_rules! role_fields {
    ($r:literal) => {
        vec![
            f(
                &["overlay", "fonts", $r, "size"],
                "字級(&Z)：",
                Kind::Size($r),
                Value::Bool(false),
            ),
            inl(f(
                &["overlay", "fonts", $r, "weight"],
                "字重(&W)：",
                Kind::Weight($r),
                Value::Bool(false),
            )),
            f(
                &["overlay", "fonts", $r, "color"],
                "顏色(&K)：",
                Kind::RoleColor($r),
                Value::Bool(false),
            ),
            inl(f(
                &["overlay", "fonts", $r, "letter_spacing"],
                "字距(&G)：",
                Kind::Spacing($r),
                Value::Bool(false),
            )),
            f(
                &["overlay", "fonts", $r, "outline"],
                "外框(&E)",
                Kind::Toggle($r, "outline", "#202020"),
                Value::Bool(false),
            ),
            inl(f(
                &["overlay", "fonts", $r, "outline_width"],
                "外框粗細",
                Kind::OutlineWidth($r),
                Value::Bool(false),
            )),
        ]
        .into_iter()
        .chain(shadow_fields!($r))
        .collect::<Vec<Field>>()
    };
}

/// 角色（設定裡的名字、畫面上的字）。
const ROLES: [(&str, &str); 5] = [
    ("main", "主歌詞"),
    ("ruby", "振假名"),
    ("simultaneous", "同時歌詞"),
    ("translation", "翻譯與羅馬字"),
    ("singer", "演唱者名牌"),
];

/// 「字型與語系」頁：角色下拉 → 那個角色的幾列 → 掃光配色 → 文字系統 → 字型（可收合）→
/// 中日漢字、字級。
fn font_page() -> Vec<Field> {
    let mut v = vec![f(&[], "角色(&O)：", Kind::RolePick, Value::Bool(false))];
    v.extend(role_fields!("main"));
    v.extend(role_fields!("ruby"));
    v.extend(role_fields!("simultaneous"));
    v.extend(role_fields!("translation"));
    // 演唱者名牌：大小、字重，與名牌的邊框（外框色、外框粗細；預設 1.5 px）。顏色照演唱者
    v.push(f(
        &["overlay", "fonts", "singer", "size"],
        "字級(&Z)：",
        Kind::Size("singer"),
        Value::Bool(false),
    ));
    v.push(inl(f(
        &["overlay", "fonts", "singer", "weight"],
        "字重(&W)：",
        Kind::Weight("singer"),
        Value::Bool(false),
    )));
    v.push(f(
        &["overlay", "fonts", "singer", "outline"],
        "外框(&E)",
        Kind::Toggle("singer", "outline", "#202020"),
        Value::Bool(false),
    ));
    v.push(inl(f(
        &["overlay", "fonts", "singer", "outline_width"],
        "外框粗細",
        Kind::OutlineWidth("singer"),
        Value::Bool(false),
    )));
    v.extend(shadow_fields!("singer"));
    v.push(f(
        &["overlay", "fonts", "singer", "ruby_scale"],
        "讀音大小：",
        Kind::PlateRuby,
        Value::Bool(false),
    ));
    v.push(f(&[], "", Kind::Separator, Value::Bool(false)));
    v.push(f(
        &["overlay", "sweep_colors", "unsung"],
        "未唱(&U)：",
        Kind::Color(karastella_view::style::KTV_TEXT),
        Value::Bool(false),
    ));
    v.push(inl(f(
        &["overlay", "sweep_colors", "sung"],
        "已唱(&D)：",
        Kind::Color(karastella_view::style::KTV_SUNG),
        Value::Bool(false),
    )));
    // 合唱色、指定演唱者的顏色（Qt 版同一頁、已唱色下面；Studio 總覽 #10）
    v.push(f(
        &["overlay", "singer_chorus_color"],
        "合唱色(&C)：",
        Kind::Color(karastella_core::display::singers::CHORUS_DEFAULT),
        Value::Bool(false),
    ));
    v.push(f(
        &["overlay", "singer_colors"],
        "指定演唱者的顏色（未指定者：演唱最多句的使用已唱色，其餘依色盤）：",
        Kind::SingerColors,
        Value::Table(BTreeMap::new()),
    ));
    v.push(f(&[], "", Kind::Separator, Value::Bool(false)));
    v.push(f(
        &["overlay", "font_style"],
        "字型風格(&S)：",
        Kind::FontStyle,
        Value::Bool(false),
    ));
    // 沒有 Studio 的 Android 建置不能疊對話框，不放這顆鈕
    if cfg!(any(windows, all(target_os = "android", kt_studio_ui))) {
        v.push(inl(f(
            &[],
            "管理字型…(&M)",
            Kind::FontManage,
            Value::Bool(false),
        )));
    }
    v.push(f(
        &[],
        "文字系統 → 字型（缺字時改用下一個，最後為系統預設）：",
        Kind::FontGroup,
        Value::Bool(false),
    ));
    for (code, name) in [
        ("ja", "日文"),
        ("zh-Hant", "繁體中文"),
        ("zh-Hans", "簡體中文"),
        ("ko", "韓文"),
        ("latin", "拉丁字母"),
        ("other", "其他文字"),
    ] {
        v.push(f(
            FONT_MAPS
                .iter()
                .find(|(c, _)| *c == code)
                .map_or(&[], |(_, p)| *p),
            name,
            Kind::Fonts(code),
            Value::Bool(false),
        ));
    }
    v.push(f(&[], "", Kind::FontButtons, Value::Bool(false)));
    v.push(f(&[], "", Kind::Separator, Value::Bool(false)));
    v.push(f(
        &["overlay", "cjk_default"],
        "中日漢字無法判定時當作(&J)：",
        Kind::Enum(vec![
            (s("ja"), "日文"),
            (s("zh-Hant"), "繁體中文"),
            (s("zh-Hans"), "簡體中文"),
        ]),
        s("ja"),
    ));
    v.push(f(
        &["overlay", "font_scale"],
        "整體縮放(&L)：",
        Kind::Int(50, 200, " %"),
        Value::Int(100),
    ));
    v
}

/// 這個欄位屬於哪個角色（「字型與語系」頁的角色欄位；其他回 None）。
fn role_of(kind: &Kind) -> Option<&'static str> {
    match kind {
        Kind::Size(r)
        | Kind::Weight(r)
        | Kind::OutlineWidth(r)
        | Kind::RoleColor(r)
        | Kind::Spacing(r)
        | Kind::Toggle(r, ..)
        | Kind::RoleInt(r, ..) => Some(r),
        // 讀音大小只有演唱者名牌有（Qt 版 `_show_role` 其他角色整列藏起來）
        Kind::PlateRuby => Some("singer"),
        _ => None,
    }
}

/// 標籤裡的助記符（PV-443）：（字母前, 字母, 字母後）。「(&E)」→（「外框(」, 「E」, 「)」）、
/// 「Outlin&e」→（「Outlin」, 「e」, 「」）；「&&」是字面上的 &。沒有就 None。
pub(crate) fn split_mnemonic(s: &str) -> Option<(String, String, String)> {
    let cs: Vec<char> = s.chars().collect();
    let lit = |x: &[char]| x.iter().collect::<String>().replace("&&", "&");
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '&' {
            if cs.get(i + 1) == Some(&'&') {
                i += 2;
                continue;
            }
            let c = *cs.get(i + 1)?;
            if !c.is_ascii_alphanumeric() {
                return None;
            }
            return Some((lit(&cs[..i]), c.to_string(), lit(&cs[i + 2..])));
        }
        i += 1;
    }
    None
}

/// 這一頁按 Alt＋`key` 落到哪一個欄位（SField.idx）：字母相同（不分大小寫）、能改的第一個。
#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn mnemonic_target(rows: &ModelRc<SRow>, key: &str) -> Option<i32> {
    use slint::Model;
    let mut cs = key.chars();
    let k = cs.next()?.to_ascii_uppercase();
    if cs.next().is_some() || !k.is_ascii_alphanumeric() {
        return None;
    }
    rows.iter()
        .flat_map(|r| r.items.iter().collect::<Vec<_>>())
        .find(|f| f.enabled && f.mn.chars().eq(std::iter::once(k)))
        .map(|f| f.idx)
}

use crate::plain;

/// 各頁的欄位（照 Qt 版 settings_dialog.py 的順序與字）。
/// 歌詞沒標演唱者時的提示（和 Qt 版設定視窗同一句）。
const SINGERS_NONE: &str =
    "此歌曲的歌詞未標示演唱者，因此不會顯示名牌與演唱者的顏色（不會以曲目的演唱者推測）。";

/// 這個平台支援的播放器：（代號、名稱、時間偏移的設定鍵）。Linux 讀桌面環境的播放器。
#[cfg(not(target_os = "linux"))]
const PLAYERS: [(&str, &str, &[&str]); 4] = [
    ("fb2k", "foobar2000", &["overlay", "player_offsets", "fb2k"]),
    ("vlc", "VLC", &["overlay", "player_offsets", "vlc"]),
    ("winamp", "Winamp", &["overlay", "player_offsets", "winamp"]),
    ("aimp", "AIMP", &["overlay", "player_offsets", "aimp"]),
];
#[cfg(target_os = "linux")]
const PLAYERS: [(&str, &str, &[&str]); 3] = [
    ("vlc", "VLC", &["overlay", "player_offsets", "vlc"]),
    (
        "rhythmbox",
        "Rhythmbox",
        &["overlay", "player_offsets", "rhythmbox"],
    ),
    ("elisa", "Elisa", &["overlay", "player_offsets", "elisa"]),
];

fn pages() -> Vec<(&'static str, Vec<Field>)> {
    use Kind::*;
    vec![
        (
            "顯示",
            vec![
                // 模式（Qt 版一樣在最上面）：Rust 版換模式要重新啟動，按「確定」之後才換
                f(
                    &["overlay", "mode"],
                    "模式(&D)：",
                    Enum(vec![(s("ktv"), "透明 KTV"), (s("window"), "視窗樣式")]),
                    s("ktv"),
                ),
                note("TapTablet|變更模式時將重新啟動桌面歌詞（按「確定」之後）。"),
                f(
                    &["overlay", "opacity"],
                    "視窗樣式的背景不透明度(&O)：",
                    Int(20, 100, " %"),
                    Value::Int(100),
                ),
                f(
                    &["overlay", "topmost"],
                    "視窗樣式時置頂(&W)",
                    Bool,
                    Value::Bool(false),
                ),
                f(
                    &["overlay", "high_contrast"],
                    "高對比(&H)：",
                    Enum(vec![
                        (s("system"), "跟隨系統"),
                        (s("on"), "開"),
                        (s("off"), "關"),
                    ]),
                    s("system"),
                ),
                f(
                    &["overlay", "align"],
                    "對齊(&A)：",
                    Enum(vec![
                        (s("center"), "置中"),
                        (s("left"), "靠左"),
                        (s("right"), "靠右"),
                        (s("alternate"), "左右交錯（KTV）"),
                    ]),
                    s("center"),
                ),
                f(
                    &["overlay", "sweep_easing"],
                    "掃光(&E)：",
                    Enum(vec![
                        (s("linear"), "等速"),
                        (s("ease"), "緩動（每個字慢—快—慢）"),
                    ]),
                    s("linear"),
                ),
                f(
                    &["overlay", "line_flow"],
                    "換句方式(&I)：",
                    Enum(vec![
                        (s("scroll"), "捲動（目前行在最上面）"),
                        (s("slots"), "固定位置輪替（KTV：唱完的那一格換成下一句）"),
                    ]),
                    s("scroll"),
                ),
                f(
                    &["overlay", "lines_shown"],
                    "顯示行數(&B)：",
                    Int(2, 4, " 行"),
                    Value::Int(2),
                ),
                f(
                    &["overlay", "reading_display"],
                    "讀音顯示(&R)：",
                    Enum(vec![
                        (s("ruby"), "ルビ"),
                        (s("dual"), "雙行"),
                        (s("none"), "不顯示"),
                    ]),
                    s("ruby"),
                ),
                f(
                    &["overlay", "translation_visible"],
                    "顯示翻譯(&T)",
                    Bool,
                    Value::Bool(true),
                ),
                f(
                    &["overlay", "translation_track"],
                    "翻譯軌：",
                    TranslationTrack,
                    s("auto"),
                ),
                f(
                    &["overlay", "translation_fallback"],
                    "指定的翻譯軌找不到時(&F)：",
                    Enum(vec![
                        (s("first"), "用第一條翻譯軌"),
                        (s("none"), "不顯示翻譯"),
                    ]),
                    s("first"),
                ),
                f(
                    &["overlay", "romaji"],
                    "顯示羅馬字(&M)",
                    Bool,
                    Value::Bool(true),
                ),
                f(
                    &["overlay", "simultaneous"],
                    "顯示同時歌詞(&S)",
                    Bool,
                    Value::Bool(true),
                ),
                // 標成伴唱、強調的字（樣式包也能設定；PV-570）
                f(
                    &["overlay", "part_style"],
                    "伴唱的字：",
                    Enum(vec![
                        (s("dim"), "淡化"),
                        (s("dim_small"), "淡化並縮小"),
                        (s("plain"), "不區分"),
                    ]),
                    s("dim"),
                ),
                f(
                    &["overlay", "emphasis_style"],
                    "強調的字：",
                    Enum(vec![
                        (s("line"), "下方加底線"),
                        (s("large"), "放大"),
                        (s("plain"), "不區分"),
                    ]),
                    s("line"),
                ),
                note(
                    "只影響在 Studio 的「歌詞 ▸ 標註」標示為伴唱或強調的字；沒有標示的字維持原樣。",
                ),
                // 演唱者（singer-display §4）
                f(
                    &["overlay", "singer_style"],
                    "演唱者標示(&U)：",
                    Enum(vec![
                        (s("plate_color"), "LyricsSettings|名牌＋顏色"),
                        (s("plate"), "LyricsSettings|只有名牌"),
                        (s("color"), "LyricsSettings|只用顏色"),
                        (s("text"), "LyricsSettings|依原文字"),
                    ]),
                    s("plate_color"),
                ),
                f(
                    &["overlay", "singer_single"],
                    "只有一位演唱者時也標(&V)",
                    Bool,
                    Value::Bool(false),
                ),
                f(
                    &["overlay", "singer_plates"],
                    "多人同唱的名牌(&Z)：",
                    Enum(vec![
                        (s("stack"), "LyricsSettings|各自一個（上下疊）"),
                        (s("merged"), "LyricsSettings|合成一個（合唱色）"),
                    ]),
                    s("stack"),
                ),
                // 目前這首沒有標演唱者時才留（platform_pages 照 singers_unmarked 拿掉）
                note(SINGERS_NONE),
                f(
                    &["conventions", "recognize_prefix"],
                    "辨識演唱者前綴(&Y)",
                    Bool,
                    // 預設開（和核心的內建預設一致）
                    Value::Bool(true),
                ),
                note(
                    "將行首的「名字：」辨識為演唱者（與 Studio 的「選項 ▸ 慣例」為同一個開關）；下一首或重新尋找歌詞時生效。顏色：唱最多句的演唱者使用已唱色，其他人依色盤；一起唱的句子使用合唱色。",
                ),
                // 製作資訊名牌
                f(
                    &["overlay", "credit_style"],
                    "製作資訊的名牌(&Q)：",
                    Enum(vec![
                        (s("plate"), "LyricsSettings|名牌式"),
                        (s("caption"), "LyricsSettings|字幕式"),
                        (s("text"), "LyricsSettings|依原文字"),
                    ]),
                    s("plate"),
                ),
                f(
                    &["overlay", "intro_countdown_ms"],
                    "前奏倒數(&C)：",
                    SecondsMs(0, 60, " 秒以上的間隔"),
                    Value::Int(5_000),
                ),
                note("行前的空白超過這個秒數時，最後 3 秒顯示倒數的點；0＝不顯示。"),
                f(
                    &["overlay", "interlude_gap_ms"],
                    "間奏的門檻(&G)：",
                    SecondsMs(1, 600, " 秒以上的空白"),
                    Value::Int(5_000),
                ),
                note(
                    "兩句之間有空白行，且空白達到此秒數時視為間奏；第一句之前與最後一句之後為前奏與尾奏。若要為個別歌曲另行設定，請使用右鍵選單的「這首的間奏門檻」。",
                ),
                f(
                    &["overlay", "interlude_hint"],
                    "間奏的提示(&J)：",
                    Enum(vec![
                        (s("note"), "InterludeHint|♪"),
                        (s("position"), "InterludeHint|前奏／間奏／尾奏"),
                        (s("cheer"), "InterludeHint|鼓勵標語（例：請掌聲鼓勵！）"),
                        (
                            s("slogan"),
                            "InterludeHint|仿 KTV 標語（例：星光一閃，歌聲接上）",
                        ),
                        (
                            s("slogan_plain"),
                            "InterludeHint|仿 KTV 標語・不帶名稱（例：字字有時，句句入耳）",
                        ),
                        (s("custom"), "InterludeHint|自訂文字"),
                        (s("none"), "InterludeHint|不顯示"),
                    ]),
                    s("note"),
                ),
                f(
                    &["overlay", "interlude_hint_text"],
                    "自訂的提示(&X)：",
                    Text(karastella_view::shown::CUSTOM_MAX, "例：{title}，間奏中"),
                    s(""),
                ),
                note(
                    "自訂文字可使用 {title}（曲名）、{artist}（歌手）；提示僅顯示於畫面，不會寫入歌詞檔。",
                ),
                f(
                    &["timing", "stall_untagged_safe_render"],
                    "空格與標點的掃光(&K)：",
                    Enum(vec![
                        (
                            Value::Bool(true),
                            "安全呈現（沒有時間的空格與標點只在最後一瞬掃過）",
                        ),
                        (Value::Bool(false), "依檔案原樣"),
                    ]),
                    Value::Bool(true),
                ),
                note(
                    "建議在 Studio 編輯時處理（停留字元補完）；此處僅影響顯示，不會修改歌詞檔。",
                ),
                f(
                    &["overlay", "when_no_lyrics"],
                    "找不到歌詞時(&N)：",
                    Enum(vec![(s("title"), "顯示曲名"), (s("blank"), "留空")]),
                    s("title"),
                ),
                f(
                    &["overlay", "when_player_stopped"],
                    "播放器停止時(&P)：",
                    Enum(vec![
                        (s("idle"), "閒置（淡色顯示曲名）"),
                        (s("hide"), "隱藏"),
                    ]),
                    s("idle"),
                ),
                f(
                    &["overlay", "when_player_closed"],
                    "播放器關閉時(&L)：",
                    Enum(vec![(s("hide"), "隱藏"), (s("idle"), "閒置")]),
                    s("hide"),
                ),
            ],
        ),
        ("字型與語系", font_page()),
        (
            "樣式包",
            vec![
                f(
                    &["overlay", "skin"],
                    "樣式包(&K)：",
                    Skin,
                    Value::Str(String::new()),
                ),
                f(&[], "匯入…(&I)", SkinImport, Value::Bool(false)),
                f(&[], "刪除…(&D)", SkinDelete, Value::Bool(false)),
                f(&[], "開啟所在資料夾(&F)", SkinFolder, Value::Bool(false)),
                note("匯入與刪除會立即生效，按「取消」也不會復原。"),
                f(
                    &[],
                    "樣式包可設定的欄位（已覆寫的排在前面）(&V)：",
                    Overrides,
                    Value::Bool(false),
                ),
                f(
                    &[],
                    "全部改回樣式包(&A)",
                    ResetOverrides,
                    Value::Bool(false),
                ),
                note(
                    "樣式包僅決定外觀；螢幕、位置、行為、熱鍵與時間偏移屬於您的個人設定，不受樣式包影響。您的樣式包存放在工作目錄的 skins/ 資料夾。",
                ),
                note(
                    "TapTablet|選取後立即套用；您的設定仍會覆蓋樣式包。匯入的樣式包存放於工作目錄的 skins/；若已有同名的樣式包，請先刪除，或將來源資料夾重新命名後再匯入。",
                ),
            ],
        ),
        (
            "位置與螢幕",
            vec![
                f(
                    &["overlay", "layout", "anchor"],
                    "錨點(&A)：",
                    Enum(vec![
                        (s("top_left"), "左上"),
                        (s("top"), "上方置中"),
                        (s("top_right"), "右上"),
                        (s("left"), "左側置中"),
                        (s("center"), "正中間"),
                        (s("right"), "右側置中"),
                        (s("bottom_left"), "左下"),
                        (s("bottom"), "下方置中"),
                        (s("bottom_right"), "右下"),
                    ]),
                    s(karastella_view::place::DEFAULT_ANCHOR),
                ),
                f(
                    &["overlay", "layout", "margin"],
                    "邊距(&M)：",
                    Int(0, 1000, " px"),
                    Value::Int(karastella_view::place::MARGIN_PX),
                ),
                f(
                    &["overlay", "layout", "max_width"],
                    "最大寬度(&W)：",
                    Int(200, 16_000, " px"),
                    Value::Int(karastella_view::place::MAX_WIDTH_PX),
                ),
                f(
                    &["overlay", "layout", "line_spacing"],
                    "行距(&L)：",
                    Int(0, 400, " px"),
                    Value::Int(karastella_view::place::LINE_SPACING_PX),
                ),
                f(
                    &["overlay", "layout", "monitor"],
                    "顯示在哪個螢幕(&S)：",
                    Monitor,
                    s(""),
                ),
                note(
                    "依螢幕的名稱與型號記住，不依連接順序；更換連接的螢幕後仍可找回。找不到時使用主螢幕。",
                ),
                f(
                    &[],
                    "回到錨點位置(&B)",
                    Command("lyrics.backToAnchor"),
                    Value::Bool(false),
                ),
                note(
                    "在互動模式拖移過的位置會依螢幕記住，優先於錨點與邊距；「回到錨點位置」會移除此螢幕記住的位置。",
                ),
            ],
        ),
        (
            "行為",
            vec![
                f(
                    &["overlay", "click_through"],
                    "滑鼠穿透(&T)",
                    Bool,
                    Value::Bool(true),
                ),
                note(
                    "僅於透明 KTV 有作用。關閉時可直接以滑鼠拖移桌面歌詞、按右鍵開啟選單，但無法操作歌詞下方的視窗。",
                ),
                f(
                    &["overlay", "interactive_timeout_s"],
                    "互動模式閒置多久回到穿透(&I)：",
                    Int(0, 600, " 秒"),
                    Value::Int(0),
                ),
                note(
                    "互動模式可拖移桌面歌詞；設定秒數時，閒置超過該時間即恢復滑鼠穿透。不自動結束時，請按 Esc 或從選單結束。",
                ),
                // 系統匣圖示的左鍵與連按兩下
                f(
                    &["overlay", "tray_left_click"],
                    "按一下系統匣圖示(&L)：",
                    Enum(vec![
                        (s("toggle_visible"), "LyricsSettings|切換顯示桌面歌詞"),
                        (s("panel"), "LyricsSettings|開啟控制面板"),
                        (s("menu"), "LyricsSettings|開啟選單"),
                        (s("interactive"), "LyricsSettings|進出互動模式"),
                        (s("settings"), "LyricsSettings|開啟設定"),
                        (s("none"), "LyricsSettings|不做事"),
                    ]),
                    s("toggle_visible"),
                ),
                f(
                    &["overlay", "tray_double_click"],
                    "連按兩下系統匣圖示(&D)：",
                    Enum(vec![
                        (s("panel"), "LyricsSettings|開啟控制面板"),
                        (s("toggle_visible"), "LyricsSettings|切換顯示桌面歌詞"),
                        (s("menu"), "LyricsSettings|開啟選單"),
                        (s("interactive"), "LyricsSettings|進出互動模式"),
                        (s("settings"), "LyricsSettings|開啟設定"),
                        (s("none"), "LyricsSettings|不做事"),
                    ]),
                    s("panel"),
                ),
                note(
                    "按右鍵一律開啟選單。連按兩下設為「不做事」時，按一下會立即反應；設定動作時，按一下需等系統的連按間隔過後才會反應。",
                ),
            ],
        ),
        (
            "時間",
            vec![
                f(
                    &["overlay", "offset_ms"],
                    "全域時間偏移(&O)：",
                    Int(-10_000, 10_000, " ms"),
                    Value::Int(0),
                ),
                note(
                    "正值＝歌詞延後出現，負值＝提早出現；不會修改歌詞檔。只有個別歌曲偏移時，請使用系統匣的「時間微調」（換曲時歸零），或在 Studio 修改歌詞檔。",
                ),
                note("更換輸出裝置（喇叭、耳機）後聲音較晚時，亦可在此處補償。"),
            ],
        ),
        (
            "熱鍵",
            vec![
                f(
                    &["overlay", "hotkeys", "visible"],
                    "顯示桌面歌詞(&V)：",
                    Hotkey,
                    s(""),
                ),
                f(
                    &["overlay", "hotkeys", "interactive"],
                    "互動模式(&I)：",
                    Hotkey,
                    s(""),
                ),
                f(
                    &["overlay", "hotkeys", "adjust_plus10"],
                    "時間微調 +10 ms(&P)：",
                    Hotkey,
                    s(""),
                ),
                f(
                    &["overlay", "hotkeys", "adjust_minus10"],
                    "時間微調 −10 ms(&M)：",
                    Hotkey,
                    s(""),
                ),
                f(
                    &["overlay", "hotkeys", "adjust_reset"],
                    "時間微調歸零(&R)：",
                    Hotkey,
                    s(""),
                ),
                // 點一下對齊（預設不指派）
                f(
                    &["overlay", "hotkeys", "align"],
                    "按一下對齊(&A)：",
                    Hotkey,
                    s(""),
                ),
                // 叫出桌面歌詞選單（預設指派；檔案總管當掉時的退路，PV-173）
                f(
                    &["overlay", "hotkeys", "menu"],
                    "叫出桌面歌詞選單(&U)：",
                    Hotkey,
                    s("Ctrl+Alt+Shift+L"),
                ),
                note(
                    "「叫出桌面歌詞選單」預設為 Ctrl+Alt+Shift+L：檔案總管異常終止或系統匣圖示消失時，可用它叫出選單或結束桌面歌詞。",
                ),
                Field {
                    path: &[],
                    label: "預設不指派。按一下欄位後再按下要使用的組合鍵（至少包含 Ctrl、Alt、Shift 或 Win 其中之一；F1～F24 可單獨使用）；按 Esc 可取消本次錄製。儲存後，桌面歌詞會在一秒內向系統註冊（若已被其他程式佔用，該熱鍵將無作用，詳情請見記錄檔）。",
                    kind: Note,
                    default: Value::Bool(false),
                    inline: false,
                },
            ],
        ),
        (
            "歌詞探索",
            vec![
                note("歌詞的搜尋順序（僅搜尋已勾選的項目；順序較前者優先）："),
                f(&["discovery", "order"], "", Order, Value::Bool(true)),
                note("工作目錄僅搜尋最上層；請在 Studio 變更工作目錄。"),
                f(
                    &["discovery", "lyric_folders"],
                    "歌詞資料夾：",
                    Folders,
                    Value::List(Vec::new()),
                ),
                note("不跟隨捷徑、符號連結與 junction。"),
                f(
                    &["discovery", "fuzzy_match"],
                    "模糊比對檔名(&F)",
                    Bool,
                    Value::Bool(true),
                ),
                note(
                    "找不到完全相同的檔名時，會忽略括號內的註記與語言、版本等後綴再比對一次（大小寫、全形半形與多餘的空白原本就不區分）。",
                ),
            ],
        ),
        (
            "播放器",
            [
                vec![
                f(
                    &[],
                    "播放器的連線狀態：",
                    Live("players", "（沒有播放器連線）"),
                    Value::Bool(false),
                ),
                f(
                    &["overlay", "source"],
                    "歌詞跟隨的播放器(&S)：",
                    Enum(
                        std::iter::once((s("auto"), "自動（最近開始播放或換曲的播放器）"))
                            .chain(PLAYERS.iter().map(|&(id, name, _)| (s(id), name)))
                            .collect(),
                    ),
                    s("auto"),
                ),
                note(
                    "已量測的播放器有內建值；聲音與歌詞不同步時可在此微調，正值＝歌詞延後。",
                ),
                ],
                PLAYERS
                    .iter()
                    .map(|&(id, name, path)| {
                        f(path, name, Int(-5_000, 5_000, " ms"), Value::Int(builtin_offset(id)))
                    })
                    .collect(),
                vec![
                f(
                    &[],
                    "最近的錯誤（外掛送來的，最多 100 筆）：",
                    Live("errors", "Recent|（沒有）"),
                    Value::Bool(false),
                ),
                note(
                    "安裝：將 foo_karastella.fb2k-component 拖放至 foobar2000 的「File ▸ Preferences ▸ Components」，按 OK 後重新啟動 foobar2000。",
                ),
                f(
                    &[],
                    "顯示第一次啟動的說明…(&W)",
                    Command("lyrics.welcome"),
                    Value::Bool(false),
                ),
                ],
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        (
            "一般",
            vec![
                // 記錄檔（Qt 版同一列在最上面）：按「確定」後生效
                f(
                    &["logging", "lyrics"],
                    "寫記錄檔（桌面歌詞）(&G)",
                    Bool,
                    Value::Bool(true),
                ),
                note(
                    "寫在工作目錄，有大小上限與輪替；和 Studio 的開關各自獨立。按「確定」後生效。",
                ),
                #[cfg(not(target_os = "android"))]
                f(
                    &[],
                    "開啟記錄檔位置(&O)",
                    Command("logs.open"),
                    Value::Bool(false),
                ),
                f(&[], "設定存放位置：", Info("location"), Value::Bool(false)),
                // 介面語言：這裡也能改（和 Studio 共用；lyrics-ui §2 的例外）；重新啟動後生效。
                // 語言的名字照各自的寫法（不翻譯）
                f(
                    &["general", "ui_language"],
                    "介面語言(&I)：",
                    Enum(vec![
                        (s("system"), "Options|跟隨系統"),
                        (s("zh-Hant-TW"), "Native|繁體中文"),
                        (s("ja"), "Native|日本語"),
                        (s("en"), "Native|English"),
                        (s("ko"), "Native|한국어"),
                    ]),
                    s("system"),
                ),
                // 其他共用的設定只在 Studio 改（lyrics-ui §2）：這裡顯示目前值，按鈕開到那一頁
                f(
                    &[],
                    "Options|工作目錄：",
                    Info("workdir"),
                    Value::Bool(false),
                ),
                #[cfg(not(target_os = "android"))]
                f(
                    &[],
                    "在 Studio 變更…",
                    Command("studio.options:workdir"),
                    Value::Bool(false),
                ),
                #[cfg(not(target_os = "android"))]
                f(
                    &[],
                    "Options|外觀(&P)：",
                    Info("appearance"),
                    Value::Bool(false),
                ),
                #[cfg(not(target_os = "android"))]
                f(
                    &[],
                    "在 Studio 變更…",
                    Command("studio.options:appearance"),
                    Value::Bool(false),
                ),
                note(
                    "介面語言、工作目錄、外觀和 Studio 共用；介面語言在兩個程式都是重新啟動後生效。",
                ),
                f(
                    &[],
                    "清除依音檔記住的選擇…(&A)",
                    Clear(
                        "audio",
                        "要清除所有音檔記住的選擇（使用的歌詞、漢字當作、間奏門檻、微調）嗎？清除後無法復原。",
                    ),
                    Value::Bool(false),
                ),
                f(
                    &[],
                    "清除「這首記住的設定」…(&L)",
                    Clear(
                        "lyrics",
                        "清除每份歌詞檔記住的設定（Studio 的辨識結果）？無法復原。",
                    ),
                    Value::Bool(false),
                ),
                note("清除會立即生效，按「取消」也不會復原。"),
            ],
        ),
    ]
}

/// 這個平台的頁（Android：拿掉用不到的、加上 Android 才有的列；tablet-adaptation §2.1）。
/// 設定的頁（代號 → 清單上的名稱；Qt 版 settings_dialog 的 page_keys）；不認得的 None。
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn page_named(key: &str) -> Option<&'static str> {
    Some(match key {
        "display" => "顯示",
        "fonts" => "字型與語系",
        "skins" => "樣式包",
        "position" if cfg!(target_os = "android") => "位置",
        "position" => "位置與螢幕",
        "behavior" => "行為",
        "time" => "時間",
        "hotkeys" => "熱鍵",
        "discovery" => "歌詞探索",
        "players" => "播放器",
        "general" => "一般",
        "about" => "關於",
        _ => return None,
    })
}

fn platform_pages() -> Vec<(&'static str, Vec<Field>)> {
    #[cfg(target_os = "android")]
    let mut v = android_rows::android_pages(pages());
    #[cfg(not(target_os = "android"))]
    let mut v = pages();
    // 「這首的歌詞沒有標演唱者」只在目前這首真的沒標時留
    if !crate::singers_unmarked() {
        for (_, p) in &mut v {
            p.retain(|x| x.label != SINGERS_NONE);
        }
    }
    v
}

/// 選資料夾，選好了才呼叫 `done`：Windows 是系統的對話框（同步）；Android 叫出系統的選資料夾，
/// 選好之後才交回（[`host::pick_dir`]；可能是 `content://` 的網址）。
fn pick_folder_then(title: String, guid: u128, done: impl FnOnce(String) + 'static) {
    #[cfg(target_os = "android")]
    {
        let _ = (title, guid);
        host::pick_dir(done);
    }
    #[cfg(not(target_os = "android"))]
    if let Ok(Some(p)) = karastella_shell::pick_folder(
        crate::shell::dialog_owner(),
        &karastella_shell::Common {
            title: Some(title),
            client_guid: Some(guid),
            ..Default::default()
        },
    ) {
        done(p.display().to_string());
    }
}

/// 歌詞探索的四層（`[discovery] order` 的預設順序）。
const LAYERS: [&str; 4] = ["workdir", "sidecar", "folder", "embedded"];

/// 你的覆寫：樣式包能設定的欄位裡你設了的（設定鍵的路徑；Qt 版 `overrides`）。
fn overrides(layer: &karastella_core::settings::Layer) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let path = |p: &[&str]| p.iter().map(|x| (*x).to_string()).collect::<Vec<String>>();
    for k in [
        "sweep_colors",
        "align",
        "sweep_easing",
        "line_flow",
        "part_style",
        "emphasis_style",
        "singer_chorus_color",
        "window_background",
        "opacity",
        "script_font_map",
    ] {
        match lookup(layer, &["overlay", k]) {
            None => {}
            Some(Value::Table(t)) => {
                out.extend(t.keys().map(|sub| path(&["overlay", k, sub.as_str()])));
            }
            Some(_) => out.push(path(&["overlay", k])),
        }
    }
    for (r, _) in ROLES {
        if let Some(Value::Table(t)) = lookup(layer, &["overlay", "fonts", r]) {
            out.extend(t.keys().map(|f| path(&["overlay", "fonts", r, f.as_str()])));
        }
    }
    for f in ["anchor", "margin", "max_width", "line_spacing"] {
        if lookup(layer, &["overlay", "layout", f]).is_some() {
            out.push(path(&["overlay", "layout", f]));
        }
    }
    out
}

/// 「翻譯軌」的選項（設定的值, 畫面上的字）：自動、常用語言、目前這首的翻譯軌（語言、軌名）、設定裡寫的別的值（lyrics-ui §3.1）。
fn translation_choices(now: &str) -> Vec<(String, SharedString)> {
    let mut out = vec![("auto".to_string(), t("自動（第一條翻譯軌）"))];
    for (code, name) in [
        ("zh-Hant", "繁體中文"),
        ("zh-Hans", "簡體中文"),
        ("en", "英文"),
        ("ja", "日文"),
        ("ko", "韓文"),
    ] {
        out.push((format!("lang:{code}"), t(name)));
    }
    let mut more: Vec<String> = Vec::new();
    for (lang, name) in crate::translation_tracks() {
        more.extend(lang.map(|l| format!("lang:{l}")));
        more.extend(name.map(|n| format!("name:{n}")));
    }
    // 設定裡寫的別的值：這一首沒有也列，不換掉你的選擇
    more.push(now.to_string());
    for v in more {
        if out.iter().any(|(x, _)| x.eq_ignore_ascii_case(&v)) {
            continue;
        }
        let text = if let Some(l) = v.strip_prefix("lang:") {
            crate::tf("LyricsSettings", "語言 {0}", &[l])
        } else if let Some(n) = v.strip_prefix("name:") {
            crate::tf("LyricsSettings", "名稱是「{0}」的軌", &[n])
        } else {
            continue;
        };
        out.push((v, text.into()));
    }
    out
}

/// 樣式包能設定的欄位（lyrics-ui §3.3；其他的——螢幕、位置、行為、熱鍵、時間偏移——只屬於你）。
fn skinnable(path: &[&str]) -> bool {
    matches!(
        path,
        [
            "overlay",
            "align"
                | "sweep_easing"
                | "line_flow"
                | "part_style"
                | "emphasis_style"
                | "opacity"
                | "singer_chorus_color"
        ] | ["overlay", "sweep_colors" | "script_font_map", _]
            | ["overlay", "fonts", _, _]
            | [
                "overlay",
                "layout",
                "anchor" | "margin" | "max_width" | "line_spacing"
            ]
    )
}

/// 一欄的值從哪裡來。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// 你設的（已覆寫）
    Mine,
    /// 同時歌詞沒設、樣式包也沒設：跟著主歌詞
    Main,
    /// 樣式包（或內建預設）
    Skin,
}

/// `own`＝只有你設的；`layer`＝加上樣式包、實際生效的值。同時歌詞的大小一律照主歌詞的比例，不算「跟著」。
fn origin(
    own: &karastella_core::settings::Layer,
    layer: &karastella_core::settings::Layer,
    path: &[&str],
) -> Origin {
    if lookup(own, path).is_some() {
        return Origin::Mine;
    }
    match path {
        &["overlay", "fonts", "simultaneous", field]
            if field != "size"
                && lookup(layer, path).is_none()
                && lookup(layer, &["overlay", "fonts", "main", field]).is_some() =>
        {
            Origin::Main
        }
        _ => Origin::Skin,
    }
}

fn origin_text(o: Origin) -> SharedString {
    match o {
        Origin::Mine => t("已覆寫"),
        Origin::Main => t("跟隨主歌詞"),
        Origin::Skin => t("沿用樣式包"),
    }
}

/// 一個欄位目前的值寫成一行字（總覽用）。
fn value_text(r: &SField) -> SharedString {
    use slint::Model;
    let or = |a: &SharedString, b: &SharedString| if a.is_empty() { b.clone() } else { a.clone() };
    match r.kind {
        0 => usize::try_from(r.index)
            .ok()
            .and_then(|i| r.options.row_data(i))
            .unwrap_or_default(),
        2 => format!("{}{}", r.value, r.suffix).into(),
        // 顏色：沒設的是實際用的色
        10 => or(&r.text, &r.suffix),
        12 if !r.checked => crate::tc("Recent", "", "（沒有）").into(),
        12 => or(&r.text, &r.suffix),
        _ => r.text.clone(),
    }
}

/// `[discovery] order` 現在的內容（沒寫時是四層照預設順序）；認不得的拿掉。
fn layers(v: &Value) -> Vec<String> {
    match v {
        Value::List(l) => l
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) if LAYERS.contains(&s.as_str()) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => LAYERS.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// 找歌詞的順序畫在畫面上的列：目前的順序（勾選的），後面接沒勾的（照預設順序）。
fn order_rows(v: &Value) -> Vec<(&'static str, bool)> {
    let on = layers(v);
    let mut rows: Vec<(&'static str, bool)> = on
        .iter()
        .filter_map(|k| {
            LAYERS
                .iter()
                .find(|x| **x == k.as_str())
                .map(|x| (*x, true))
        })
        .collect();
    rows.extend(
        LAYERS
            .iter()
            .filter(|x| !on.iter().any(|k| k == *x))
            .map(|x| (*x, false)),
    );
    rows
}

/// 來源的名稱（畫面上；Qt 版的同一串）。
fn layer_name(key: &str) -> &'static str {
    match key {
        "workdir" => "工作目錄",
        "sidecar" => "音檔旁（同名）",
        "folder" => "歌詞資料夾",
        _ => "內嵌歌詞",
    }
}

/// 播放器的內建時間偏移（量過的值；`karastella_view::shown::PLAYER_OFFSETS`）。
fn builtin_offset(player: &str) -> i64 {
    use karastella_view::shown::{DESKTOP_OFFSETS, PLAYER_OFFSETS};
    PLAYER_OFFSETS
        .iter()
        .chain(&DESKTOP_OFFSETS)
        .find(|(p, _)| *p == player)
        .map_or(0, |(_, ms)| *ms)
}

/// 選項的字：「情境|原文」照那個情境（例 `InterludeHint|♪`），沒寫情境是 LyricsSettings；拿掉助記符的 &。
fn t_ctx(src: &str) -> SharedString {
    match src.split_once('|') {
        Some((ctx, s)) => glyph_safe(&no_mnemonic(&crate::tc(ctx, "", s))).into(),
        None => t(src),
    }
}

/// 和 [`t_ctx`] 一樣翻譯，但留著助記符的 &（給 [`split_mnemonic`] 拆字母；PV-443）。
fn t_raw(src: &str) -> String {
    match src.split_once('|') {
        Some((ctx, s)) => glyph_safe(&crate::tc(ctx, "", s)),
        None => glyph_safe(&crate::tc("LyricsSettings", "", src)),
    }
}

/// 字照介面語言（情境 LyricsSettings），拿掉助記符的 &。
fn t(src: &str) -> SharedString {
    glyph_safe(&no_mnemonic(&crate::tc("LyricsSettings", "", src))).into()
}

/// 拿掉助記符的 &；Android 沒有 Alt 可按，「(&A)」整個拿掉。
fn no_mnemonic(s: &str) -> String {
    if cfg!(target_os = "android") {
        crate::menu_label(s)
    } else {
        s.replace('&', "")
    }
}

/// 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸，畫成空白（ui-shots 看到「File Preferences」；
/// 同一類的 ↺ 在 Windows 上可能畫成方框）。
fn glyph_safe(s: &str) -> String {
    s.replace('▸', "›")
}

/// 設定裡某個鍵現在的值：開放的表格（`[overlay]`）在核心裡是一整張表，往下一層一層找。
fn lookup(layer: &karastella_core::settings::Layer, path: &[&str]) -> Option<Value> {
    for n in (1..=path.len()).rev() {
        if let Some(v) = layer.get(&path[..n]) {
            let mut cur = v;
            for k in &path[n..] {
                match cur {
                    Value::Table(t) => cur = t.get(*k)?,
                    _ => return None,
                }
            }
            return Some(cur.clone());
        }
    }
    None
}

/// 名牌讀音大小的四檔（名字字級的倍數；0＝不顯示；PV-445）。
const PLATE_RUBY: [(f64, &str); 4] = [
    (0.0, "不顯示"),
    (0.45, "小（0.45 倍）"),
    (0.55, "標準（0.55 倍）"),
    (0.7, "大（0.7 倍）"),
];

/// 外框粗細的檔數：0、0.5、…、8 px。
const OUTLINE_STEPS: usize = 16;

/// 外框粗細下拉的一項（第 k 檔＝k/2 px；0＝沒有外框）。
fn outline_label(k: usize) -> String {
    if k == 0 {
        crate::tc("LyricsSettings", "", "0 px（沒有外框）")
    } else if k.is_multiple_of(2) {
        format!("{} px", k / 2)
    } else {
        format!("{}.5 px", k / 2)
    }
}

fn number(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Float(x) if x.is_finite() => Some(x.round() as i64),
        _ => None,
    }
}

/// 設定畫面：視窗、設定資料夾、這次動過的鍵原本的值。
pub struct SettingsUi {
    #[cfg_attr(target_os = "android", allow(dead_code))]
    win: SettingsWindow,
    st: Rc<std::cell::RefCell<State>>,
}

/// Android 換歌時設定畫面要帶到下一輪的狀態（播放畫面每首重建，設定畫面掛在它上面；
/// 換歌時被拉回播放器畫面）。
#[cfg(target_os = "android")]
pub struct Carry {
    page: usize,
    draft: BTreeMap<Vec<String>, Option<Value>>,
    role: &'static str,
    open: std::collections::BTreeSet<usize>,
}

/// 匯入時的資料夾名（lyrics-ui §3.6；Qt 版 `skinpack.folder_name`）：去掉路徑分隔與控制字元、開頭的點、結尾的點與空白，
/// Windows 保留名稱前面加底線，最長 64 個字元；清完是空的用 `skin`。
fn skin_folder_name(source: &str) -> String {
    let s: String = source
        .chars()
        .filter(|c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()
        })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let mut s: String = s.chars().take(64).collect();
    s = s.trim_end_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.chars().count() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem
            .chars()
            .nth(3)
            .is_some_and(|c| "123456789¹²³".contains(c)));
    if reserved {
        s = format!("_{s}");
    }
    if s.split('.').next().unwrap_or("").contains('~') {
        s = s.replace('~', "-");
    }
    if s.is_empty() { "skin".to_string() } else { s }
}

/// 目前選的是你自己的樣式包、資料夾也在：它的資料夾（內建的、沒選、不在了回 None）。
fn skin_user_folder(layer: &karastella_core::settings::Layer) -> Option<PathBuf> {
    match lookup(layer, &["overlay", "skin"]) {
        Some(Value::Str(id)) if !id.is_empty() && !id.starts_with("builtin:") => {
            crate::skin_dir(&id, Some(layer))
        }
        _ => None,
    }
}

/// 「一般」頁只顯示的一行的字。
fn info_text(
    dir: &std::path::Path,
    layer: &karastella_core::settings::Layer,
    which: &str,
) -> String {
    match which {
        "location" => {
            let p = dir.join("karastella.toml");
            if karastella_core::settings::location::is_portable_dir(dir) {
                crate::tf("Options", "{0}（可攜模式）", &[&dir.display().to_string()])
            } else if p.is_file() {
                p.display().to_string()
            } else {
                format!("{}　{}", dir.display(), t("（沒有設定檔）"))
            }
        }
        "language" => match lookup(layer, &["general", "ui_language"]) {
            Some(Value::Str(l)) if l != "system" => match l.as_str() {
                "zh-Hant-TW" => "繁體中文".to_string(),
                "ja" => "日本語".to_string(),
                "en" => "English".to_string(),
                "ko" => "한국어".to_string(),
                other => other.to_string(),
            },
            _ => crate::tc("Options", "", "跟隨系統"),
        },
        "appearance" => match lookup(layer, &["general", "appearance"]) {
            Some(Value::Str(a)) if a == "light" => crate::tc("Options", "", "淺色"),
            Some(Value::Str(a)) if a == "dark" => crate::tc("Options", "", "深色"),
            _ => crate::tc("Options", "", "跟隨系統"),
        },
        #[cfg(all(target_os = "android", kt_studio_ui))]
        "backup.last" => crate::backup_ui::last(dir),
        #[cfg(target_os = "android")]
        "workdir" => host::workdir_text(dir, layer),
        #[cfg(not(target_os = "android"))]
        "workdir" => match lookup(layer, &["general", "workdir"]) {
            Some(Value::Str(w)) if !w.is_empty() => w,
            _ => "—".to_string(),
        },
        _ => String::new(),
    }
}

/// 遙控器正在編輯的一格：第幾個欄位、開始時的草稿、這一格改到了哪些鍵。
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
struct Edit {
    field: usize,
    /// 演唱者的顏色：整張表是同一個鍵，改的是哪一位、原本的表
    singer: Option<(String, Vec<(String, String)>)>,
    draft: BTreeMap<Vec<String>, Option<Value>>,
    touched: std::collections::BTreeSet<Vec<String>>,
}

struct State {
    dir: PathBuf,
    pages: Vec<(&'static str, Vec<Field>)>,
    page: usize,
    /// 草稿：這次改的鍵 → 新的值（None＝拿掉這個鍵）。只在記憶體；「確定」才寫進設定檔，
    /// 「取消」丟掉。桌面歌詞即時套用「設定檔 ⊕ 草稿」（[`SettingsUi::effective`]）。
    draft: BTreeMap<Vec<String>, Option<Value>>,
    /// 遙控器開始編輯一格時的草稿（桌面的設定視窗不用）
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    before_edit: Option<Edit>,
    /// 正在改第幾個欄位（[`State::change`]、[`State::singers_edit`] 進行中）
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    changing: Option<usize>,
    /// 草稿變了、桌面歌詞還沒照新的套用
    changed: bool,
    /// 「字型與語系」頁選的角色
    role: &'static str,
    /// 展開的組與文字系統（欄位的位置）
    open: std::collections::BTreeSet<usize>,
    /// 系統裝了的字型（照名稱排；第一次用到才查）
    installed: std::cell::OnceCell<Vec<String>>,
    /// 桌面歌詞交來的即時清單（播放器頁：`players`、`errors`）
    live: BTreeMap<&'static str, Vec<(String, [String; 4])>>,
    /// Studio「編輯獨立外觀…」：畫面上的 `[overlay]` 其實是 `[preview.custom]`——讀的時候
    /// `[overlay]` 換成它（還沒有時從桌面歌詞的外觀起算），寫的時候路徑換成 `preview.custom`
    look_mode: bool,
    /// 目前的樣式包讀出來的 `[overlay]`：（識別碼, 內容；找不到、不能用時 None）。換了樣式包、重新打開才再讀
    skin: std::cell::RefCell<Option<(String, Option<Value>)>>,
}

impl State {
    fn installed(&self) -> &[String] {
        self.installed.get_or_init(|| {
            let mut v: Vec<String> = crate::installed_families()
                .into_iter()
                .filter(|x| !x.starts_with('@') && !x.trim().is_empty())
                .collect();
            v.sort_by_key(|x| x.to_lowercase());
            v
        })
    }

    /// 字型清單的一個改動；回傳有沒有改（改了要重建這一頁）。
    fn fonts_edit(&mut self, i: usize, op: FontOp) -> bool {
        let Some(Field {
            kind: Kind::Fonts(code),
            path,
            ..
        }) = self.pages[self.page].1.get(i)
        else {
            return false;
        };
        let (code, path) = (*code, *path);
        if matches!(op, FontOp::Reset) {
            self.put(path, None);
            self.keep_custom();
            println!("設定 {}：重設為預設", path.join("."));
            return true;
        }
        let (mut list, _) = font_list(&self.layer(), code);
        match op {
            FontOp::Add(x) => {
                let x = x
                    .trim()
                    .chars()
                    .take(karastella_view::fonts::MAX_NAME)
                    .collect::<String>();
                if x.is_empty()
                    || list.contains(&x)
                    || list.len() >= karastella_view::fonts::MAX_FAMILIES
                {
                    return false;
                }
                list.push(x);
            }
            FontOp::Replace(k, x) => {
                let x = x
                    .trim()
                    .chars()
                    .take(karastella_view::fonts::MAX_NAME)
                    .collect::<String>();
                if x.is_empty() || k >= list.len() || list.contains(&x) {
                    return false;
                }
                list[k] = x;
            }
            FontOp::Remove(k) => {
                if k >= list.len() {
                    return false;
                }
                list.remove(k);
            }
            FontOp::Move(k, step) => {
                let to = k as i64 + step;
                if k >= list.len() || to < 0 || to as usize >= list.len() {
                    return false;
                }
                list.swap(k, to as usize);
            }
            FontOp::Reset => {}
        }
        println!("設定 {}：{list:?}", path.join("."));
        self.set(
            path,
            Value::List(list.into_iter().map(Value::Str).collect()),
        );
        self.keep_custom();
        true
    }

    /// 動了逐文字系統的清單＝自訂：拿掉最後一項也不會跳回別的風格（Qt 版 `_set_families`）。
    fn keep_custom(&mut self) {
        let custom = Value::Str("custom".to_string());
        if lookup(&self.layer(), &["overlay", "font_style"]).as_ref() != Some(&custom) {
            self.set(&["overlay", "font_style"], custom);
        }
    }

    /// 換字型風格（Qt 版 `_style_picked`）：改成自訂、而且還沒有自己的清單時，從剛才那個風格的清單開始（看到的字不會
    /// 突然變），並展開清單。
    fn pick_style(&mut self, k: usize) {
        use karastella_view::fonts::{Style, style_families};
        let layer = self.layer();
        let before = style_now(&layer);
        let Some(&(new, id, _)) = style_choices(before).get(k) else {
            return;
        };
        if new == before {
            return;
        }
        if new == Style::Custom {
            if FONT_MAPS.iter().all(|(c, _)| !font_list(&layer, c).1) {
                for (code, path) in FONT_MAPS {
                    let list = font_of(code).map_or_else(Vec::new, |x| style_families(before, x));
                    if !list.is_empty() {
                        self.set(
                            path,
                            Value::List(list.into_iter().map(Value::Str).collect()),
                        );
                    }
                }
            }
            let group = self.pages[self.page]
                .1
                .iter()
                .position(|fd| matches!(fd.kind, Kind::FontGroup));
            self.open.extend(group);
        }
        println!("設定 overlay.font_style：{id}");
        self.set(&["overlay", "font_style"], Value::Str(id.to_string()));
    }

    /// 現在的設定：設定檔 ⊕ 草稿。
    fn layer(&self) -> karastella_core::settings::Layer {
        let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&self.dir, false) else {
            return karastella_core::settings::Layer::default();
        };
        #[cfg_attr(not(all(windows, kt_studio)), allow(unused_mut))]
        let mut layer = match self.effective_text(&cd) {
            Some(text) => karastella_core::settings::parse_global(text.as_bytes()).layer,
            None => karastella_core::settings::store::load(&cd).layer,
        };
        #[cfg(kt_studio)]
        if self.look_mode {
            let look = crate::studio_preview::custom_of(Some(&layer))
                .unwrap_or_else(|| crate::studio_preview::look_of(Some(&layer)));
            layer
                .values
                .insert(vec!["overlay".to_string()], Value::Table(look));
        }
        layer
    }

    /// 要寫進設定檔的改動：草稿；預覽外觀模式時 `overlay.*` 換成 `preview.custom.*`。
    fn file_changes(&self) -> Vec<Change> {
        let mut out = self.draft_changes();
        if self.look_mode {
            for c in &mut out {
                if c.path.first().is_some_and(|p| p == "overlay") {
                    let mut p = vec!["preview".to_string(), "custom".to_string()];
                    p.extend(c.path.iter().skip(1).cloned());
                    c.path = p;
                }
            }
        }
        out
    }

    /// 從桌面歌詞複製外觀（預覽外觀模式；Qt 版 `copy_from_lyrics`）：草稿換成桌面歌詞 `[overlay]` 裡外觀的鍵整組
    /// （獨立外觀多出來的鍵拿掉）。取消時一起還原。
    #[cfg(kt_studio)]
    fn copy_look(&mut self) {
        let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&self.dir, false) else {
            return;
        };
        let file = karastella_core::settings::store::load(&cd).layer;
        let from = crate::studio_preview::look_of(Some(&file));
        let now: Vec<String> = match lookup(&self.layer(), &["overlay"]) {
            Some(Value::Table(t)) => t.keys().cloned().collect(),
            _ => Vec::new(),
        };
        for k in now {
            if !from.contains_key(&k) {
                self.put(&["overlay", k.as_str()], None);
            }
        }
        for (k, v) in from {
            self.put(&["overlay", k.as_str()], Some(v));
        }
        println!("設定：預覽外觀從桌面歌詞複製");
    }

    fn draft_changes(&self) -> Vec<Change> {
        self.draft
            .iter()
            .map(|(p, v)| {
                let p: Vec<&str> = p.iter().map(String::as_str).collect();
                match v {
                    Some(v) => Change::set(&p, v.clone()),
                    None => Change::reset(&p),
                }
            })
            .collect()
    }

    /// 草稿套上去之後的設定檔內容（沒有草稿、或設定檔讀不了時 None）。
    fn effective_text(&self, cd: &karastella_core::sandbox::ConfigDir) -> Option<String> {
        if self.draft.is_empty() {
            return None;
        }
        karastella_core::settings::store::preview(cd, &self.file_changes()).ok()
    }

    /// 放進草稿（`None`＝拿掉這個鍵）；不合鍵一覽的不收。
    fn put(&mut self, path: &[&str], value: Option<Value>) {
        let ch = match &value {
            Some(v) => Change::set(path, v.clone()),
            None => Change::reset(path),
        };
        if !karastella_core::settings::store::valid_change(&ch) {
            println!("設定 {}：不合鍵一覽，不收", path.join("."));
            return;
        }
        let key: Vec<String> = path.iter().map(|x| (*x).to_string()).collect();
        if let Some(e) = &mut self.before_edit
            && self.changing == Some(e.field)
        {
            e.touched.insert(key.clone());
        }
        self.draft.insert(key, value);
        self.changed = true;
    }

    /// 遙控器開始編輯第 `i` 格（`line`：清單裡的第幾列）：記下現在的草稿（[`State::edit_undo`]）。
    #[cfg(any(target_os = "android", test))]
    fn edit_begin(&mut self, i: usize, line: Option<usize>) {
        let singer = self.pages[self.page]
            .1
            .get(i)
            .filter(|f| matches!(f.kind, Kind::SingerColors))
            .and_then(|f| lookup(&self.layer(), f.path))
            .map(|v| singer_rows(&v))
            .and_then(|rows| Some((rows.get(line?)?.0.clone(), rows)));
        self.before_edit = Some(Edit {
            field: i,
            singer,
            draft: self.draft.clone(),
            touched: std::collections::BTreeSet::new(),
        });
    }

    /// 遙控器在編輯中按了返回：那一格放回開始編輯時的樣子——原本沒有設過的照樣沒有設；
    /// 編輯途中用手指改了別格的留著。沒有在編輯時回 false。
    #[cfg(any(target_os = "android", test))]
    fn edit_undo(&mut self) -> bool {
        let Some(mut e) = self.before_edit.take() else {
            return false;
        };
        if let Some((name, was)) = e.singer
            && self.singer_undo(e.field, &name, &was)
        {
            return true;
        }
        for k in e.touched {
            match e.draft.remove(&k) {
                Some(v) => self.draft.insert(k, v),
                None => self.draft.remove(&k),
            };
        }
        self.changed = true;
        true
    }

    /// 演唱者的顏色：只把 `name` 放回 `was` 裡的顏色，編輯途中用手指改了別位的留著。
    /// 別位都沒有動過時回 false：照一般的放回整格（原本沒有設過的照樣沒有設）。
    #[cfg(any(target_os = "android", test))]
    fn singer_undo(&mut self, i: usize, name: &str, was: &[(String, String)]) -> bool {
        let Some(path) = self.pages[self.page].1.get(i).map(|f| f.path) else {
            return false;
        };
        let mut rows = lookup(&self.layer(), path)
            .map(|v| singer_rows(&v))
            .unwrap_or_default();
        let color = was.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone());
        if let (Some(row), Some(c)) = (rows.iter_mut().find(|(n, _)| n == name), color) {
            row.1 = c;
        }
        if rows == was {
            return false;
        }
        let table = rows.into_iter().map(|(n, c)| (n, Value::Str(c))).collect();
        self.set(path, Value::Table(table));
        true
    }

    /// 確定：草稿一次寫進設定檔。
    fn commit(&mut self) {
        let changes = self.file_changes();
        self.draft.clear();
        if !changes.is_empty() {
            self.write_now(&changes);
            self.changed = true;
            println!("設定：確定，寫進 {} 項", changes.len());
        }
    }

    /// 這一頁畫面上的列：「字型與語系」頁只放選到的角色的欄位；「文字系統 → 字型」收合時不放
    /// 字型清單；`inline` 的欄位和上一個排在同一列。角色欄位的列，最後一個欄位右邊標「已覆寫 ↺」或「沿用樣式包」
    /// （同時歌詞沒設的是「跟著主歌詞」）。
    fn rows_model(&self) -> ModelRc<SRow> {
        use slint::Model;
        let flat = self.fields_model();
        let own = self.layer();
        let shown = self.shown_layer(&own);
        let page = &self.pages[self.page].1;
        let mut rows: Vec<(Vec<SField>, Vec<usize>)> = Vec::new();
        for (i, ids) in self.row_layout() {
            let items: Vec<SField> = ids.iter().filter_map(|&k| flat.row_data(k)).collect();
            rows.push((items, ids));
            let _ = i;
        }
        for (items, ids) in &mut rows {
            // 字型清單自己在標題寫「（已覆寫）」
            let from: Vec<Origin> = ids
                .iter()
                .filter(|&&k| skinnable(page[k].path) && !matches!(page[k].kind, Kind::Fonts(_)))
                .map(|&k| origin(&own, &shown, page[k].path))
                .collect();
            if from.is_empty() {
                continue;
            }
            // 同一列有好幾個欄位：有一個是你設的就算已覆寫，有一個跟著主歌詞就寫跟著主歌詞
            let state = [Origin::Mine, Origin::Main]
                .into_iter()
                .find(|o| from.contains(o))
                .unwrap_or(Origin::Skin);
            if let Some(last) = items.last_mut() {
                last.state = origin_text(state);
                last.resettable = state == Origin::Mine;
            }
        }
        ModelRc::new(VecModel::from(
            rows.into_iter()
                .map(|(items, _)| SRow {
                    items: ModelRc::new(VecModel::from(items)),
                })
                .collect::<Vec<_>>(),
        ))
    }

    /// 畫面上的列：（第幾列, 這一列的欄位位置）。
    fn row_layout(&self) -> Vec<(usize, Vec<usize>)> {
        let page = &self.pages[self.page].1;
        let group = page
            .iter()
            .position(|fd| matches!(fd.kind, Kind::FontGroup));
        let group_open = group.is_some_and(|g| self.open.contains(&g));
        // 逐文字系統的清單只在字型風格是「自訂」時有用
        let custom =
            group.is_some() && style_now(&self.layer()) == karastella_view::fonts::Style::Custom;
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        for (i, fd) in page.iter().enumerate() {
            if role_of(&fd.kind).is_some_and(|r| r != self.role) {
                continue;
            }
            if matches!(fd.kind, Kind::FontGroup) && !custom {
                continue;
            }
            if matches!(fd.kind, Kind::Fonts(_) | Kind::FontButtons) && !(group_open && custom) {
                continue;
            }
            match out.last_mut() {
                Some((_, ids)) if fd.inline && !(compact() && has_label(&fd.kind)) => ids.push(i),
                _ => {
                    let n = out.len();
                    out.push((n, vec![i]));
                }
            }
        }
        out
    }

    /// 狀態標示的 ↺：拿掉這一列角色欄位你的覆寫。
    fn reset_row(&mut self, idx: usize) {
        let Some((_, ids)) = self
            .row_layout()
            .into_iter()
            .find(|(_, ids)| ids.contains(&idx))
        else {
            return;
        };
        let paths: Vec<&'static [&'static str]> = ids
            .iter()
            .filter(|&&k| skinnable(self.pages[self.page].1[k].path))
            .map(|&k| self.pages[self.page].1[k].path)
            .collect();
        for p in paths {
            self.put(p, None);
        }
        println!("設定：拿掉這一列的覆寫");
    }

    /// 「新增備用字型…」的小清單：系統裝了的字型，照打的字篩（不分大小寫）。
    fn font_choices(&self, filter: &str) -> ModelRc<StandardListViewItem> {
        let q = filter.trim().to_lowercase();
        ModelRc::new(VecModel::from(
            self.installed()
                .iter()
                .filter(|x| q.is_empty() || x.to_lowercase().contains(&q))
                .map(|x| StandardListViewItem::from(x.as_str()))
                .collect::<Vec<_>>(),
        ))
    }

    /// 畫面上顯示的值：你沒覆寫的照目前的樣式包（和桌面歌詞實際用的一樣；lyrics-ui §3「顯示實際生效的值」、Qt 版 `conf()`）。
    fn shown_layer(
        &self,
        own: &karastella_core::settings::Layer,
    ) -> karastella_core::settings::Layer {
        let Some(id) = crate::skin_id_of(Some(own)) else {
            return own.clone();
        };
        let mut read = self.skin.borrow_mut();
        if read.as_ref().is_none_or(|(x, _)| *x != id) {
            *read = Some((id.clone(), crate::skin_overlay(&id, Some(own))));
        }
        match read.as_ref().and_then(|(_, ov)| ov.as_ref()) {
            // 系統色照原樣（不換成現在的顏色值）
            Some(ov) => karastella_view::skin::layer_with_colors(Some(own), ov, &|_| None),
            None => own.clone(),
        }
    }

    fn fields_model(&self) -> ModelRc<SField> {
        let own = self.layer();
        let layer = self.shown_layer(&own);
        let rows: Vec<SField> = self.pages[self.page]
            .1
            .iter()
            .enumerate()
            .map(|(i, fd)| self.field_row(i, fd, &own, &layer))
            .collect();
        ModelRc::new(VecModel::from(rows))
    }

    /// 一個欄位在畫面上的樣子（`own`＝只有你設的；`layer`＝加上樣式包、實際生效的值）。
    fn field_row(
        &self,
        i: usize,
        fd: &Field,
        own: &karastella_core::settings::Layer,
        layer: &karastella_core::settings::Layer,
    ) -> SField {
        let cur = lookup(layer, fd.path).unwrap_or_else(|| fd.default.clone());
        let mut r = SField {
            idx: i32::try_from(i).unwrap_or(-1),
            kind: 3,
            // 熱鍵頁的說明是 Rust 版自己的一句（tr_extra.rs），其他照 Qt 版
            label: if fd.label.contains("一秒內向系統註冊") {
                crate::tc("TapTablet", "", fd.label).into()
            } else {
                plain(&t_ctx(fd.label)).into()
            },
            mn: SharedString::new(),
            lpre: SharedString::new(),
            lch: SharedString::new(),
            lpost: SharedString::new(),
            enabled: true,
            state: SharedString::new(),
            resettable: false,
            open: self.open.contains(&i),
            text: SharedString::new(),
            folders: ModelRc::default(),
            singers: ModelRc::default(),
            table: ModelRc::default(),
            options: ModelRc::default(),
            index: 0,
            checked: false,
            value: 0,
            minimum: 0,
            maximum: 0,
            suffix: SharedString::new(),
            swatch: slint::Color::default(),
        };
        match &fd.kind {
            Kind::RolePick => {
                r.kind = 14;
                r.options = ModelRc::new(VecModel::from(
                    ROLES.iter().map(|(_, n)| t(n)).collect::<Vec<_>>(),
                ));
                r.index = ROLES.iter().position(|(k, _)| *k == self.role).unwrap_or(0) as i32;
            }
            Kind::Separator => r.kind = 17,
            Kind::FontStyle => {
                r.kind = 0;
                let now = style_now(layer);
                let all = style_choices(now);
                r.options = ModelRc::new(VecModel::from(
                    all.iter().map(|(.., x)| t(x)).collect::<Vec<_>>(),
                ));
                r.index = all.iter().position(|(x, ..)| *x == now).unwrap_or(0) as i32;
            }
            Kind::FontManage => r.kind = 13,
            Kind::FontGroup => {
                r.kind = 15;
                let codes = ["ja", "zh-Hant", "zh-Hans", "ko", "latin", "other"];
                let mine = codes.iter().filter(|c| font_list(own, c).1).count();
                r.text = crate::tf(
                    "LyricsSettings",
                    "{0} 種、{1} 種已覆寫",
                    &[&codes.len().to_string(), &mine.to_string()],
                )
                .into();
            }
            Kind::FontButtons => r.kind = 16,
            Kind::Enum(opts) => {
                r.kind = 0;
                r.options = ModelRc::new(VecModel::from(
                    opts.iter().map(|(_, l)| t_ctx(l)).collect::<Vec<_>>(),
                ));
                r.index = opts
                    .iter()
                    .position(|(v, _)| *v == cur)
                    .or_else(|| opts.iter().position(|(v, _)| *v == fd.default))
                    .unwrap_or(0) as i32;
                r.enabled = keep_awake_enabled(layer, fd.path);
            }
            Kind::Bool => {
                r.kind = 1;
                r.checked = matches!(cur, Value::Bool(true));
                r.enabled = keep_awake_enabled(layer, fd.path);
            }
            Kind::Int(lo, hi, suffix) => {
                // 背景不透明度只在視窗樣式時可調（lyrics-ui §3.2）
                if fd.path == ["overlay", "opacity"] {
                    r.enabled = matches!(lookup(layer, &["overlay", "mode"]), Some(Value::Str(m)) if m == "window");
                }
                r.kind = 2;
                r.minimum = *lo as i32;
                r.maximum = *hi as i32;
                r.value = number(&cur)
                    .filter(|v| (*lo..=*hi).contains(v))
                    .or_else(|| number(&fd.default))
                    .unwrap_or(*lo) as i32;
                r.suffix = t(suffix);
            }
            Kind::SecondsMs(lo, hi, suffix) => {
                r.kind = 2;
                r.minimum = *lo as i32;
                r.maximum = *hi as i32;
                r.value = number(&cur)
                    .map(|ms| (ms as f64 / 1000.0).round() as i64)
                    .filter(|v| (*lo..=*hi).contains(v))
                    .or_else(|| number(&fd.default).map(|ms| ms / 1000))
                    .unwrap_or(*lo) as i32;
                r.suffix = t(suffix);
            }
            Kind::Note => {}
            Kind::Text(max, hint) => {
                r.kind = 7;
                r.text = match &cur {
                    Value::Str(x) => x.chars().take(*max).collect::<String>().into(),
                    _ => SharedString::new(),
                };
                r.value = i32::try_from(*max).unwrap_or(40);
                r.suffix = t(hint);
            }
            #[cfg(not(windows))]
            Kind::Monitor => r.kind = 0,
            #[cfg(windows)]
            Kind::Monitor => {
                r.kind = 0;
                let mons = karastella_shell::screen::monitors();
                let mut opts = vec![t("主螢幕")];
                opts.extend(mons.iter().map(|m| -> SharedString {
                    if m.model.is_empty() {
                        m.name.clone().into()
                    } else {
                        format!("{} ({})", m.model, m.name).into()
                    }
                }));
                r.options = ModelRc::new(VecModel::from(opts));
                r.index = match &cur {
                    Value::Str(id) if !id.is_empty() => {
                        mons.iter().position(|m| m.id() == *id).map_or(0, |k| k + 1) as i32
                    }
                    _ => 0,
                };
            }
            Kind::SingerColors => {
                r.kind = 19;
                r.options = ModelRc::new(VecModel::from(vec![t("名字"), t("顏色")]));
                r.suffix = crate::tc("Options", "", "（無資料）").into();
                r.singers = ModelRc::new(VecModel::from(
                    singer_rows(&cur)
                        .into_iter()
                        .map(|(name, color)| crate::SSinger {
                            swatch: hex_color(&color).unwrap_or_default(),
                            name: name.into(),
                            color: color.into(),
                        })
                        .collect::<Vec<_>>(),
                ));
            }
            Kind::Folders => {
                r.kind = 5;
                let rows: Vec<SFolder> = folders(&cur)
                    .into_iter()
                    .map(|(p, rec)| SFolder {
                        path: p.into(),
                        recursive: rec,
                    })
                    .collect();
                #[cfg(target_os = "android")]
                let rows = host::with_trees(rows, layer);
                r.folders = ModelRc::new(VecModel::from(rows));
            }
            Kind::Order => {
                r.kind = 6;
                let rows: Vec<SFolder> = order_rows(&cur)
                    .into_iter()
                    .map(|(key, on)| SFolder {
                        path: t(layer_name(key)),
                        recursive: on,
                    })
                    .collect();
                r.folders = ModelRc::new(VecModel::from(rows));
            }
            Kind::Info(which) => {
                r.kind = 8;
                r.text = info_text(&self.dir, layer, which).into();
            }
            Kind::Clear(_, question) => {
                r.kind = 9;
                r.suffix = t(question);
            }
            Kind::Size(role) => {
                let (lo, hi) = (8, 400);
                r.kind = 2;
                r.minimum = lo;
                r.maximum = hi;
                let now = role_now(layer, role).map_or(48.0, |v| v.size);
                r.value = match &cur {
                    Value::Int(_) | Value::Float(_) => number(&cur),
                    _ => None,
                }
                .unwrap_or(now.round() as i64)
                .clamp(i64::from(lo), i64::from(hi)) as i32;
                r.suffix = " px".into();
            }
            Kind::Weight(role) => {
                r.kind = 0;
                r.options = ModelRc::new(VecModel::from(
                    WEIGHTS
                        .iter()
                        .map(|(w, n)| -> SharedString {
                            if n.is_empty() {
                                w.to_string().into()
                            } else {
                                format!("{} ({w})", t(n)).into()
                            }
                        })
                        .collect::<Vec<_>>(),
                ));
                let now =
                    number(&cur).unwrap_or_else(|| role_now(layer, role).map_or(400, |v| v.weight));
                r.index = WEIGHTS
                    .iter()
                    .position(|(w, _)| *w >= now)
                    .unwrap_or(WEIGHTS.len() - 1) as i32;
            }
            Kind::OutlineWidth(role) => {
                r.kind = 0;
                r.options = ModelRc::new(VecModel::from(
                    (0..=OUTLINE_STEPS)
                        .map(|k| -> SharedString { outline_label(k).into() })
                        .collect::<Vec<_>>(),
                ));
                let now = match &cur {
                    Value::Int(i) => Some(*i as f64),
                    Value::Float(x) if x.is_finite() => Some(*x),
                    _ => None,
                }
                .unwrap_or_else(|| role_now(layer, role).map_or(0.0, |v| v.outline_width));
                r.index = (now * 2.0).round().clamp(0.0, OUTLINE_STEPS as f64) as i32;
            }
            Kind::PlateRuby => {
                r.kind = 0;
                r.options = ModelRc::new(VecModel::from(
                    PLATE_RUBY
                        .iter()
                        .map(|(_, l)| -> SharedString { crate::tc("LyricsSettings", "", l).into() })
                        .collect::<Vec<_>>(),
                ));
                let now = match &cur {
                    Value::Int(i) => *i as f64,
                    Value::Float(x) if x.is_finite() => *x,
                    _ => karastella_view::look::PLATE_RUBY_SCALE,
                };
                // 樣式包或手改的別的值：顯示最接近的一檔
                r.index = PLATE_RUBY
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1.0 - now).abs().total_cmp(&(b.1.0 - now).abs()))
                    .map_or(2, |(k, _)| k) as i32;
            }
            Kind::Skin => {
                r.kind = 0;
                let ids = skin_ids(own);
                r.options = ModelRc::new(VecModel::from(
                    ids.iter()
                        .map(|id| skin_label(id))
                        .collect::<Vec<SharedString>>(),
                ));
                r.index = match &cur {
                    Value::Str(id) if !id.is_empty() => {
                        ids.iter().position(|x| x == id).unwrap_or(0)
                    }
                    _ => 0,
                } as i32;
            }
            Kind::SkinImport => {
                r.kind = 13;
            }
            Kind::Overrides => {
                r.kind = 20;
                r.options = ModelRc::new(VecModel::from(vec![t("欄位"), t("目前的值"), t("狀態")]));
                r.table = ModelRc::new(VecModel::from(
                    self.overview(own, layer)
                        .into_iter()
                        .map(|(_, o)| o)
                        .collect::<Vec<_>>(),
                ));
            }
            Kind::Command(which) => {
                r.kind = 13;
                #[cfg(all(target_os = "android", kt_studio_ui))]
                if *which == "backup.undo" {
                    r.enabled = crate::backup_ui::can_undo(&self.dir);
                }
                let _ = which;
            }
            Kind::Live(which, none) => {
                r.kind = 18;
                r.checked = *which == "errors";
                let heads = if r.checked {
                    ["時間", "播放器", "代碼", "訊息"]
                } else {
                    ["播放器", "狀態", "播放器版本", "外掛版本"]
                };
                r.options = ModelRc::new(VecModel::from(
                    heads.iter().map(|h| t(h)).collect::<Vec<_>>(),
                ));
                let rows: Vec<crate::STRow> = self
                    .live
                    .get(*which)
                    .into_iter()
                    .flatten()
                    .map(|(_, [a, b, c, d])| crate::STRow {
                        a: a.into(),
                        b: b.into(),
                        c: c.into(),
                        d: d.into(),
                        mine: false,
                    })
                    .collect();
                r.table = ModelRc::new(VecModel::from(rows));
                r.text = t_ctx(none);
            }
            Kind::TranslationTrack => {
                r.kind = 0;
                let now = match &cur {
                    Value::Str(x) => x.as_str(),
                    _ => "auto",
                };
                let all = translation_choices(now);
                r.index = all
                    .iter()
                    .position(|(v, _)| v.eq_ignore_ascii_case(now))
                    .unwrap_or(0) as i32;
                r.options = ModelRc::new(VecModel::from(
                    all.into_iter().map(|(_, x)| x).collect::<Vec<_>>(),
                ));
            }
            Kind::ResetOverrides => {
                r.kind = 13;
                r.enabled = !overrides(own).is_empty();
            }
            Kind::SkinFolder => {
                r.kind = 13;
                r.enabled = skin_user_folder(own).is_some();
            }
            Kind::SkinDelete => {
                r.kind = 9;
                r.text = t("刪除(&D)");
                match lookup(own, &["overlay", "skin"]) {
                    Some(Value::Str(id)) if !id.is_empty() && !id.starts_with("builtin:") => {
                        r.suffix = t("要刪除樣式包 {0} 嗎？整個資料夾將會刪除，且無法復原。")
                            .replace("{0}", &id)
                            .into();
                    }
                    // 沒選、或選的是內建的：不能刪（按鈕停用）
                    _ => r.enabled = false,
                }
            }
            Kind::Fonts(code) => {
                r.kind = 11;
                let mine = font_list(own, code).1;
                let list = font_list(layer, code).0;
                if mine {
                    r.label = format!("{}{}", r.label, t("（已覆寫）")).into();
                }
                // 清單裡每個字型都沒有的字，改用系統的字型顯示：標出是哪一種文字（lyrics-ui §5）
                if crate::lacks_glyphs(code) {
                    r.label = format!("{}{}", r.label, t("（缺字）")).into();
                }
                let installed = self.installed();
                let rows: Vec<SFolder> = list
                    .iter()
                    .map(|x| SFolder {
                        path: if installed.iter().any(|i| i == x) {
                            x.as_str().into()
                        } else {
                            format!("{x}{}", t("（沒有安裝）")).into()
                        },
                        recursive: false,
                    })
                    .collect();
                r.folders = ModelRc::new(VecModel::from(rows));
                // 收合時的摘要：字型甲 → 字型乙 → 系統預設
                let mut chain: Vec<String> = list.clone();
                chain.push(t("系統預設").to_string());
                r.text = chain.join(" → ").into();
                r.suffix = t("系統預設");
                r.checked = mine;
            }
            Kind::RoleColor(role) => {
                r.kind = 10;
                r.text = match &cur {
                    Value::Str(x) if hex_color(x).is_some() => x.as_str().into(),
                    _ => SharedString::new(),
                };
                let ov = lookup(layer, &["overlay"]);
                let look = karastella_view::look::look(ov.as_ref());
                let now = role_now(layer, role)
                    .and_then(|v| v.color)
                    .filter(|c| hex_color(c).is_some())
                    .unwrap_or(look.unsung);
                r.swatch = hex_color(r.text.as_str())
                    .or_else(|| hex_color(&now))
                    .unwrap_or_default();
                r.suffix = now.into();
            }
            Kind::Toggle(role, key, fallback) => {
                r.kind = 12;
                let now = role_now(layer, role)
                    .map(|v| {
                        if *key == "outline" {
                            v.outline
                        } else {
                            v.shadow
                        }
                    })
                    .unwrap_or_default();
                r.checked = !now.is_empty();
                r.text = match &cur {
                    Value::Str(x) if hex_color(x).is_some() => x.as_str().into(),
                    _ => SharedString::new(),
                };
                let shown = if hex_color(&now).is_some() {
                    now.as_str()
                } else {
                    fallback
                };
                r.suffix = shown.into();
                r.swatch = hex_color(r.text.as_str())
                    .or_else(|| hex_color(shown))
                    .unwrap_or_default();
            }
            Kind::RoleInt(role, key, lo, hi, unit) => {
                r.kind = 2;
                r.minimum = *lo as i32;
                r.maximum = *hi as i32;
                let now = role_now(layer, role).map_or(0, |v| match *key {
                    "shadow_alpha" => v.shadow_alpha,
                    "shadow_dx" => v.shadow_dx,
                    _ => v.shadow_dy,
                });
                r.value = number(&cur).unwrap_or(now).clamp(*lo, *hi) as i32;
                r.suffix = (*unit).into();
                r.enabled = role_now(layer, role).is_some_and(|v| !v.shadow.is_empty());
            }
            Kind::Spacing(role) => {
                r.kind = 2;
                r.minimum = -20;
                r.maximum = 100;
                let now = role_now(layer, role).map_or(0.0, |v| v.letter_spacing);
                r.value = number(&cur).unwrap_or(now.round() as i64).clamp(-20, 100) as i32;
                r.suffix = " px".into();
            }
            Kind::Color(default) => {
                r.kind = 10;
                r.text = match &cur {
                    Value::Str(x) if hex_color(x).is_some() => x.as_str().into(),
                    _ => SharedString::new(),
                };
                r.suffix = (*default).into();
                r.swatch = hex_color(r.text.as_str())
                    .or_else(|| hex_color(default))
                    .unwrap_or_default();
            }
            Kind::Hotkey => {
                r.kind = 4;
                r.text = match &cur {
                    Value::Str(x) if !x.trim().is_empty() => x.trim().into(),
                    _ => t("沒有指派"),
                };
                #[cfg(windows)]
                {
                    r.state = hotkey_state_text(fd.path);
                }
            }
        }
        // 助記符（PV-443）：按得到的欄位（下拉、勾選、數字、文字、按鈕、色碼、可收合的組）才畫出字母、接 Alt＋字母；Android 不畫
        if !cfg!(target_os = "android")
            && matches!(r.kind, 0 | 1 | 2 | 7 | 9 | 10 | 12 | 13 | 14 | 15 | 20)
            && !fd.label.contains("一秒內向系統註冊")
            && let Some((pre, ch, post)) = split_mnemonic(&t_raw(fd.label))
        {
            r.label = format!("{pre}{ch}{post}").into();
            r.mn = ch.to_ascii_uppercase().into();
            r.lpre = pre.into();
            r.lch = ch.into();
            r.lpost = post.into();
        }
        r
    }

    /// 樣式包能設定的每一欄（lyrics-ui §2 的總覽）：（設定鍵的路徑, 名稱、目前的值、狀態）。你設過的排在最前面，
    /// 其餘照各頁的順序。
    fn overview(
        &self,
        own: &karastella_core::settings::Layer,
        layer: &karastella_core::settings::Layer,
    ) -> Vec<(Vec<String>, crate::STRow)> {
        let mut out: Vec<(Vec<String>, crate::STRow)> = Vec::new();
        for (i, fd) in self
            .pages
            .iter()
            .flat_map(|(_, fields)| fields.iter().enumerate())
        {
            if !skinnable(fd.path) {
                continue;
            }
            let from = origin(own, layer, fd.path);
            let label = plain(&t_ctx(fd.label));
            let label = label.trim().trim_end_matches(['：', ':']).trim_end();
            let name = match role_of(&fd.kind) {
                Some(role) => ROLES
                    .iter()
                    .find(|(k, _)| *k == role)
                    .map_or_else(String::new, |(_, n)| format!("{}・{label}", t(n))),
                None if matches!(fd.kind, Kind::Fonts(_)) => format!("{}・{label}", t("字型")),
                None => label.to_string(),
            };
            out.push((
                fd.path.iter().map(|x| (*x).to_string()).collect(),
                crate::STRow {
                    a: name.into(),
                    b: value_text(&self.field_row(i, fd, own, layer)),
                    c: origin_text(from),
                    d: SharedString::new(),
                    mine: from == Origin::Mine,
                },
            ));
        }
        // 視窗樣式的背景色沒有自己的欄位：你（在設定檔裡）或樣式包設了才列
        let path = ["overlay", "window_background"];
        if let Some(Value::Str(c)) = lookup(layer, &path) {
            let from = origin(own, layer, &path);
            out.push((
                path.map(str::to_string).to_vec(),
                crate::STRow {
                    a: t("視窗樣式的背景色"),
                    b: c.into(),
                    c: origin_text(from),
                    d: SharedString::new(),
                    mine: from == Origin::Mine,
                },
            ));
        }
        // 色盤也沒有欄位：樣式包（或你在設定檔裡）設了才列
        let path = ["overlay", "singer_palette"];
        if let Some(Value::List(v)) = lookup(layer, &path) {
            let from = origin(own, layer, &path);
            let colors: Vec<String> = v
                .iter()
                .filter_map(|c| match c {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            out.push((
                path.map(str::to_string).to_vec(),
                crate::STRow {
                    a: t("演唱者的色盤"),
                    b: colors.join(" ").into(),
                    c: origin_text(from),
                    d: SharedString::new(),
                    mine: from == Origin::Mine,
                },
            ));
        }
        out.sort_by_key(|(_, o)| !o.mine);
        out
    }

    /// 改一個鍵（進草稿）。
    fn set(&mut self, path: &'static [&'static str], value: Value) {
        self.put(path, Some(value));
    }

    /// 馬上寫進設定檔（只有「確定」與刪除樣式包——刪了就是刪了，取消也不放回）。
    fn write_now(&self, changes: &[Change]) {
        let code = match karastella_core::sandbox::ConfigDir::open(&self.dir, false) {
            Ok(cd) => match karastella_core::settings::store::save(&cd, changes) {
                Ok(()) => return,
                Err(e) => {
                    println!("設定：寫不進設定檔（{e:?}）");
                    e.diagnostic().code
                }
            },
            Err(e) => {
                println!("設定：設定資料夾打不開（{}）", e.code);
                e.code.to_string()
            }
        };
        // 不假裝成功（Qt 版同一句）
        #[cfg(not(target_os = "android"))]
        crate::shell::warning_box(
            &crate::tc("TapTablet", "", "設定"),
            &t("無法儲存：無法寫入設定檔（{0}）。變更僅在本次執行期間有效。").replace("{0}", &code),
        );
        #[cfg(target_os = "android")]
        let _ = code;
    }

    /// 匯入樣式包（`src`：選好的資料夾）：核心唯讀驗證（不複製任何東西）→ 經沙箱寫進工作目錄的 `skins/<名稱>`（先寫暫存
    /// 資料夾、寫完才改名）。名稱照來源資料夾名清理（和 Qt 版 `skinpack.folder_name` 同一套）；同名的已經有時不匯入。
    /// 回傳畫面下方要顯示的字。
    /// 匯入前的驗證（唯讀，不複製任何東西）：（名稱、作者、說明、大小、附的字型、略過幾項, 工作目錄裡有沒有同名的）；
    /// 不能用時是給人看的原因。
    fn skin_check(&self, src: &std::path::Path) -> Result<(String, bool), String> {
        let folder = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let installed: Vec<String> = crate::installed_families().into_iter().collect();
        let skin = karastella_core::skin::load_dir(src, &installed).map_err(|r| {
            println!("設定：樣式包不能用（{}）：{}", r.reason, r.detail);
            let args = [("skin", folder.as_str()), ("reason", r.reason)]
                .into_iter()
                .map(|(k, v)| {
                    (
                        k.to_string(),
                        karastella_core::diag::ArgValue::Str(v.to_string()),
                    )
                })
                .collect();
            crate::codes::code_text("skin.rejected", &args)
        })?;
        let mut lines = vec![skin.name.clone()];
        if let Some(a) = &skin.author {
            lines.push(t("作者：{0}").replace("{0}", a));
        }
        if let Some(d) = &skin.description {
            lines.push(d.clone());
        }
        let bytes: usize = skin.files.values().map(Vec::len).sum();
        lines.push(
            t("{0} 個檔案，{1}")
                .replace("{0}", &skin.files.len().to_string())
                .replace(
                    "{1}",
                    &crate::codes::data_size(i64::try_from(bytes).unwrap_or(i64::MAX)),
                ),
        );
        let fonts: Vec<&str> = skin.fonts.iter().map(|f| f.family.as_str()).collect();
        if !fonts.is_empty() {
            lines.push(t("附的字型：{0}").replace("{0}", &fonts.join("、")));
        }
        if !skin.notes.is_empty() {
            lines.push(
                t("略過 {0} 項（樣式包無法設定的鍵、值不正確的鍵、系統產生的檔案等）")
                    .replace("{0}", &skin.notes.len().to_string()),
            );
        }
        let taken = matches!(
            lookup(&self.layer(), &["general", "workdir"]),
            Some(Value::Str(wd)) if std::path::Path::new(&wd)
                .join("skins")
                .join(skin_folder_name(&folder))
                .exists()
        );
        Ok((lines.join("\n"), taken))
    }

    /// 複製進工作目錄的 `skins/`；`replace`＝換掉同名的。
    fn skin_import(&self, src: &std::path::Path, replace: bool) -> SharedString {
        let layer = self.layer();
        let Some(Value::Str(wd)) = lookup(&layer, &["general", "workdir"])
            .filter(|v| matches!(v, Value::Str(w) if !w.is_empty()))
        else {
            return crate::tc(
                "TapTablet",
                "",
                "尚未設定工作目錄：請先在 Studio 的「工具 ▸ 選項」設定。",
            )
            .into();
        };
        let installed: Vec<String> = crate::installed_families().into_iter().collect();
        let skin = match karastella_core::skin::load_dir(src, &installed) {
            Ok(s) => s,
            Err(r) => {
                println!("設定：樣式包不能用（{}）：{}", r.reason, r.detail);
                return crate::tf(
                    "TapTablet",
                    "此資料夾無法作為樣式包（{0}）：未複製任何檔案。",
                    &[r.reason],
                )
                .into();
            }
        };
        let name = skin_folder_name(
            &src.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        let wd = std::path::Path::new(&wd);
        if !replace && wd.join("skins").join(&name).exists() {
            return crate::tf(
                "TapTablet",
                "工作目錄的 skins/ 已有 {0}：請先刪除，或將來源資料夾重新命名後再匯入。",
                &[&name],
            )
            .into();
        }
        let policy = karastella_core::sandbox::Policy {
            config_dir: Some(self.dir.clone()),
            broad_confirmed: true,
            ..karastella_core::sandbox::Policy::default()
        };
        let done = karastella_core::sandbox::Sandbox::open(wd, &policy)
            .and_then(|sb| sb.install_skin(&name, &skin.files, replace));
        match done {
            Ok(()) => {
                println!("設定：匯入樣式包 {name}");
                crate::tf(
                    "TapTablet",
                    "已匯入樣式包 {0}：在上方清單中選取即可套用。",
                    &[&name],
                )
                .into()
            }
            Err(e) => {
                println!("設定：匯入樣式包失敗（{}）", e.code);
                crate::tf(
                    "TapTablet",
                    "匯入失敗（{0}）：工作目錄的 skins/ 未變更。",
                    &[e.code],
                )
                .into()
            }
        }
    }

    /// 用檔案總管打開目前選的樣式包的資料夾（你的才有）；回傳畫面下方要顯示的字（開了就不顯示）。
    /// 測試（[`crate::NO_SHELL_OPEN`]）時不開，只印出會開哪個資料夾。
    fn skin_open_folder(&self) -> SharedString {
        let Some(d) = skin_user_folder(&self.layer()) else {
            return SharedString::new();
        };
        if crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
            println!("設定：（測試，不開）樣式包的資料夾 {}", d.display());
            return SharedString::new();
        }
        if crate::shell::open_folder(&d) {
            println!("設定：開啟樣式包的資料夾 {}", d.display());
            return SharedString::new();
        }
        crate::tf(
            "TapTablet",
            "無法開啟資料夾 {0}。",
            &[&d.display().to_string()],
        )
        .into()
    }

    /// 刪除目前選的樣式包（你的才能刪）：經沙箱刪掉 `skins/<名稱>` 整個資料夾；刪掉的是目前套用的 → 拿掉設定（照內建預設）。
    /// 不經「取消」還原（和 Qt 版一樣，刪了就是刪了）。
    fn skin_delete(&mut self) -> SharedString {
        let layer = self.layer();
        let (Some(Value::Str(id)), Some(Value::Str(wd))) = (
            lookup(&layer, &["overlay", "skin"]),
            lookup(&layer, &["general", "workdir"]),
        ) else {
            return SharedString::new();
        };
        if id.is_empty() || id.starts_with("builtin:") || wd.is_empty() {
            return SharedString::new();
        }
        let policy = karastella_core::sandbox::Policy {
            config_dir: Some(self.dir.clone()),
            broad_confirmed: true,
            ..karastella_core::sandbox::Policy::default()
        };
        let done = karastella_core::sandbox::Sandbox::open(std::path::Path::new(&wd), &policy)
            .and_then(|sb| sb.remove(&karastella_core::sandbox::RemoveOp::Skin(id.clone())));
        match done {
            Ok(()) => {
                println!("設定：刪除樣式包 {id}");
                // 目前套用的就是它：拿掉設定（取消也不放回——資料夾已經沒了）
                self.draft
                    .remove(&vec!["overlay".to_string(), "skin".to_string()]);
                self.write_now(&[Change::reset(&["overlay", "skin"])]);
                self.changed = true;
                crate::tf("TapTablet", "刪除了樣式包 {0}：改回內建預設。", &[&id]).into()
            }
            Err(e) => {
                println!("設定：刪除樣式包失敗（{}）", e.code);
                crate::tf("TapTablet", "無法刪除樣式包（{0}）。", &[e.code]).into()
            }
        }
    }

    /// 清除第 `i` 個欄位的紀錄（「清除」按下去之後）；回傳畫面下方要顯示的字。不經「取消」還原。
    fn clear(&mut self, i: usize) -> Option<SharedString> {
        if let Some(Field {
            kind: Kind::SkinDelete,
            ..
        }) = self.pages[self.page].1.get(i)
        {
            return Some(self.skin_delete());
        }
        let Some(Field {
            kind: Kind::Clear(which, _),
            ..
        }) = self.pages[self.page].1.get(i)
        else {
            return None;
        };
        let kind = karastella_core::settings::files::RecordKind::parse(which)?;
        let done = karastella_core::sandbox::ConfigDir::open(&self.dir, false)
            .map_err(|e| e.code.to_string())
            .and_then(|cd| {
                karastella_core::settings::files::clear_records(
                    &cd,
                    kind,
                    std::time::SystemTime::now(),
                )
                .map_err(|e| format!("{e:?}"))
            });
        match done {
            Ok(kept) => {
                println!("設定：清除 {which} 的紀錄（壞檔改名保留：{kept:?}）");
                Some(t("已清除。"))
            }
            Err(e) => {
                println!("設定：清除 {which} 的紀錄失敗（{e}）");
                Some(t("無法清除：無法寫入設定資料夾。"))
            }
        }
    }

    /// 拿掉一項覆寫（`k`＝清單上的第幾個；None＝全部改回樣式包）；回傳有沒有改。改的是草稿。
    fn override_reset(&mut self, k: Option<usize>) -> bool {
        let own = self.layer();
        let pick: Vec<Vec<String>> = match k {
            Some(k) => self
                .overview(&own, &self.shown_layer(&own))
                .into_iter()
                .nth(k)
                .filter(|(_, o)| o.mine)
                .map(|(p, _)| vec![p])
                .unwrap_or_default(),
            None => overrides(&own),
        };
        for p in &pick {
            let p: Vec<&str> = p.iter().map(String::as_str).collect();
            self.put(&p, None);
        }
        if !pick.is_empty() {
            println!("設定：改回樣式包 {} 項", pick.len());
        }
        !pick.is_empty()
    }

    /// 取消：丟掉草稿（設定檔沒有動過；桌面歌詞照設定檔還原）。
    fn revert(&mut self) {
        if !self.draft.is_empty() {
            println!("設定：取消，丟掉 {} 項改動", self.draft.len());
            self.draft.clear();
            self.changed = true;
        }
    }

    /// 清單一列的右鍵選單（lyrics-ui §9.2 的 L4～L9、L11）：第 `i` 個欄位的第 `k` 列（None＝不在哪一列上，例：字型清單的標題）。
    /// 三組，中間有分隔線；沒有選單的欄位三組都是空的。
    fn row_menu(&self, i: usize, k: Option<usize>) -> [Vec<crate::SMenu>; 3] {
        let item = |id: &str, label: &str, enabled: bool| crate::SMenu {
            id: id.into(),
            title: t(label),
            enabled,
            checkable: false,
            checked: false,
        };
        let check = |id: &str, label: &str, on: bool| crate::SMenu {
            checkable: true,
            checked: on,
            ..item(id, label, k.is_some())
        };
        let Some(fd) = self.pages[self.page].1.get(i) else {
            return <[Vec<crate::SMenu>; 3]>::default();
        };
        let own = self.layer();
        let up_down = |n: usize| {
            (
                k.is_some_and(|k| k > 0 && k < n),
                k.is_some_and(|k| k + 1 < n),
            )
        };
        match &fd.kind {
            Kind::Fonts(code) => {
                let n = font_list(&self.shown_layer(&own), code).0.len();
                let (here, (up, down)) = (k.is_some_and(|k| k < n), up_down(n));
                [
                    vec![
                        item("font.change", "變更字型…(&H)", here),
                        item("font.add", "新增備用字型…(&A)", true),
                        item("font.remove", "移除(&V)", here),
                    ],
                    vec![
                        item("font.up", "上移(&P)", up),
                        item("font.down", "下移(&N)", down),
                    ],
                    vec![item(
                        "font.reset",
                        "重設為預設(&T)",
                        font_list(&own, code).1,
                    )],
                ]
            }
            Kind::Order => {
                let (up, down) = up_down(LAYERS.len());
                [
                    vec![
                        item("order.up", "上移(&U)", up),
                        item("order.down", "下移(&D)", down),
                    ],
                    vec![check("order.on", "啟用(&E)", self.row_checked(i, k))],
                    Vec::new(),
                ]
            }
            Kind::Folders => {
                let n = lookup(&own, fd.path).map_or(0, |v| folders(&v).len());
                // Android：後面接著系統授權的資料夾，只能移除
                let trees = if cfg!(target_os = "android") {
                    crate::tablet_settings::lyrics_trees(&own).len()
                } else {
                    0
                };
                let gone = k.is_some_and(|k| k < n + trees);
                let (here, (up, down)) = (k.is_some_and(|k| k < n), up_down(n));
                [
                    vec![
                        item("folder.add", "新增…(&A)", true),
                        item("folder.remove", "移除(&V)", gone),
                    ],
                    vec![
                        item("folder.up", "上移(&U)", up),
                        item("folder.down", "下移(&D)", down),
                    ],
                    vec![
                        // 系統授權的一律含子資料夾，改不了
                        crate::SMenu {
                            enabled: here,
                            ..check("folder.recursive", "含子資料夾(&S)", self.row_checked(i, k))
                        },
                        item("folder.open", "開啟所在資料夾(&O)", here),
                    ],
                ]
            }
            Kind::Hotkey => {
                let has = matches!(lookup(&own, fd.path), Some(Value::Str(x)) if !x.trim().is_empty())
                    || (lookup(&own, fd.path).is_none() && hotkey_default_of(fd.path).is_some());
                [
                    vec![
                        item("hotkey.record", "錄製(&R)", true),
                        item("hotkey.clear", "清除(&C)", has),
                    ],
                    vec![item(
                        "hotkey.default",
                        "重設為預設(&D)",
                        lookup(&own, fd.path).is_some(),
                    )],
                    Vec::new(),
                ]
            }
            Kind::Live("players", _) => {
                let known = !self.live_code(i, k).is_empty();
                [
                    vec![
                        item("source.this", "設為來源(&S)", known),
                        item("source.auto", "改回自動(&A)", true),
                    ],
                    vec![
                        item("plugins.howto", "安裝說明…(&I)", true),
                        item(
                            "plugins.folder",
                            "開啟外掛檔所在資料夾(&O)",
                            plugins_folder_known(),
                        ),
                    ],
                    vec![item("copy", "複製資訊(&C)", known)],
                ]
            }
            Kind::Live(..) => [
                vec![item("copy", "複製(&C)", !self.row_text(i, k).is_empty())],
                vec![item(
                    "logs",
                    "開啟記錄檔位置(&L)",
                    self.log_folder().is_some(),
                )],
                Vec::new(),
            ],
            Kind::Overrides => {
                let list = self.overview(&own, &self.shown_layer(&own));
                let row = k.and_then(|k| list.get(k));
                [
                    vec![item(
                        "override.reset",
                        "改回樣式包(&R)",
                        row.is_some_and(|x| x.1.mine),
                    )],
                    vec![item("copy", "複製(&C)", row.is_some())],
                    Vec::new(),
                ]
            }
            _ => <[Vec<crate::SMenu>; 3]>::default(),
        }
    }

    /// 這一列勾著沒有（找歌詞的順序、歌詞資料夾的「含子資料夾」）。
    fn row_checked(&self, i: usize, k: Option<usize>) -> bool {
        let (Some(fd), Some(k)) = (self.pages[self.page].1.get(i), k) else {
            return false;
        };
        let cur = lookup(&self.layer(), fd.path).unwrap_or_else(|| fd.default.clone());
        match fd.kind {
            Kind::Order => order_rows(&cur).get(k).is_some_and(|x| x.1),
            Kind::Folders => folders(&cur).get(k).is_some_and(|x| x.1),
            _ => false,
        }
    }

    /// 播放器表第 `k` 列是哪一個播放器（代號）；沒有是空的。
    fn live_code(&self, i: usize, k: Option<usize>) -> String {
        match (self.pages[self.page].1.get(i).map(|f| &f.kind), k) {
            (Some(Kind::Live(which, _)), Some(k)) => self
                .live
                .get(*which)
                .and_then(|v| v.get(k))
                .map(|x| x.0.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// 這一列的文字（複製用；各欄用定位字元接起來，總覽是「名稱 = 值」）。
    fn row_text(&self, i: usize, k: Option<usize>) -> String {
        let (Some(fd), Some(k)) = (self.pages[self.page].1.get(i), k) else {
            return String::new();
        };
        match &fd.kind {
            Kind::Live(which, _) => self
                .live
                .get(*which)
                .and_then(|v| v.get(k))
                .map(|(_, cells)| {
                    cells
                        .iter()
                        .filter(|x| !x.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\t")
                })
                .unwrap_or_default(),
            Kind::Overrides => {
                let own = self.layer();
                self.overview(&own, &self.shown_layer(&own))
                    .get(k)
                    .map(|(_, o)| format!("{} = {}", o.a, o.b))
                    .unwrap_or_default()
            }
            _ => String::new(),
        }
    }

    /// 記錄檔的資料夾（工作目錄的 `logs/`；還沒有記錄檔時是工作目錄本身）。
    fn log_folder(&self) -> Option<PathBuf> {
        let Some(Value::Str(wd)) = lookup(&self.layer(), &["general", "workdir"]) else {
            return None;
        };
        let wd = PathBuf::from(wd);
        [wd.join("logs"), wd].into_iter().find(|d| d.is_dir())
    }

    /// 熱鍵改回預設（拿掉這個鍵）；回傳這一欄要顯示的字。
    fn hotkey_default(&mut self, i: usize) -> Option<SharedString> {
        let fd = self.pages[self.page].1.get(i)?;
        if !matches!(fd.kind, Kind::Hotkey) {
            return None;
        }
        let path = fd.path;
        self.put(path, None);
        println!("設定 {}：重設為預設", path.join("."));
        Some(hotkey_default_of(path).map_or_else(|| t("沒有指派"), Into::into))
    }

    /// 錄到熱鍵：組成字串、核心認得才存；回傳這一欄要顯示的字。
    fn hotkey(&mut self, i: usize, combo: Option<String>) -> Option<SharedString> {
        let fd = self.pages[self.page].1.get(i)?;
        if !matches!(fd.kind, Kind::Hotkey) {
            return None;
        }
        let path = fd.path;
        match combo {
            // 清除：拿掉這個鍵（沒有指派）
            None => {
                // 有預設的（叫出選單）清除時寫空字串：你明確不要，不再套預設
                let has_default = crate::HOTKEY_DEFAULTS
                    .iter()
                    .any(|(k, _)| path.last() == Some(k));
                self.put(path, has_default.then(|| Value::Str(String::new())));
                println!("設定 {}：清除", path.join("."));
                Some(t("沒有指派"))
            }
            Some(c) => {
                #[cfg(windows)]
                if karastella_shell::hotkey::parse(&c).is_none() {
                    println!("設定 {}：{c} 不能當熱鍵", path.join("."));
                    return Some(t("此按鍵無法作為熱鍵"));
                }
                println!("設定 {}：{c}", path.join("."));
                self.set(path, Value::Str(c.clone()));
                Some(c.into())
            }
        }
    }

    /// 歌詞資料夾清單的第 `k` 個（開啟所在資料夾用）。
    fn folder_at(&self, i: usize, k: usize) -> Option<String> {
        let fd = self.pages[self.page].1.get(i)?;
        if !matches!(fd.kind, Kind::Folders) {
            return None;
        }
        folders(&lookup(&self.layer(), fd.path)?)
            .get(k)
            .map(|x| x.0.clone())
    }

    /// 這次改了樣式包、而且你有覆寫過的欄位：幾項（按確定時先問要不要保留；lyrics-ui §3.3、Qt 版 `ask_keep_overrides`）。
    fn skin_changed_over(&self) -> Option<usize> {
        let key: Vec<String> = ["overlay", "skin"].map(str::to_string).to_vec();
        let new = self.draft.get(&key)?;
        let cd = karastella_core::sandbox::ConfigDir::open(&self.dir, false).ok()?;
        let old = lookup(
            &karastella_core::settings::store::load(&cd).layer,
            &["overlay", "skin"],
        );
        if self.look_mode || *new == old {
            return None;
        }
        Some(overrides(&self.layer()).len()).filter(|&n| n > 0)
    }

    /// 找歌詞的順序的一個改動：第 `k` 列勾選（`toggle`）或往上下移（`step`）；回傳有沒有改。
    fn order_edit(&mut self, i: usize, k: usize, toggle: Option<bool>, step: i64) -> bool {
        let Some(fd) = self.pages[self.page].1.get(i) else {
            return false;
        };
        if !matches!(fd.kind, Kind::Order) {
            return false;
        }
        let path = fd.path;
        let mut rows = order_rows(&lookup(&self.layer(), path).unwrap_or(Value::Bool(true)));
        if k >= rows.len() {
            return false;
        }
        if let Some(on) = toggle {
            rows[k].1 = on;
        }
        if step != 0 {
            // 上移、下移一格，或拖到第幾列（拖出去的算到頭、到尾）
            let last = i64::try_from(rows.len()).unwrap_or(1) - 1;
            let j = usize::try_from((k as i64 + step).clamp(0, last)).unwrap_or(0);
            if j == k {
                return false;
            }
            let row = rows.remove(k);
            rows.insert(j, row);
        }
        let value = Value::List(
            rows.into_iter()
                .filter(|(_, on)| *on)
                .map(|(key, _)| Value::Str(key.to_string()))
                .collect(),
        );
        println!("設定 {}：{value:?}", path.join("."));
        self.set(path, value);
        true
    }

    /// 資料夾清單的一個改動（`op`：加一個資料夾、改第幾個的含子資料夾、移除第幾個）；回傳有沒有改。
    /// 演唱者顏色表的編輯（新增、改色碼、移除）：寫進草稿；回 true＝清單變了（要重建這一頁）。
    /// 改色碼只在格式正確時存（還在打字時不存），不重建（焦點留在色碼框）。
    fn singers_edit(&mut self, i: usize, op: SingerOp) -> bool {
        self.changing = Some(i);
        let done = self.edit_singers(i, op);
        self.changing = None;
        done
    }

    fn edit_singers(&mut self, i: usize, op: SingerOp) -> bool {
        let Some(fd) = self.pages[self.page].1.get(i) else {
            return false;
        };
        if !matches!(fd.kind, Kind::SingerColors) {
            return false;
        }
        let path = fd.path;
        let mut rows =
            singer_rows(&lookup(&self.layer(), path).unwrap_or(Value::Table(BTreeMap::new())));
        let rebuild = match op {
            SingerOp::Add(name) => {
                let name = name.trim().to_string();
                if name.is_empty() || rows.iter().any(|(n, _)| *n == name) {
                    return false;
                }
                let palette = karastella_core::display::singers::PALETTE;
                let color = palette[rows.len() % palette.len()].to_ascii_lowercase();
                rows.push((name, color));
                true
            }
            SingerOp::Color(k, text) => {
                let x = text.trim().to_ascii_lowercase();
                match rows.get_mut(k) {
                    Some(e) if hex_color(&x).is_some() => e.1 = x,
                    _ => return false,
                }
                false
            }
            SingerOp::Remove(k) => {
                if k >= rows.len() {
                    return false;
                }
                rows.remove(k);
                true
            }
        };
        let table: BTreeMap<String, Value> =
            rows.into_iter().map(|(n, c)| (n, Value::Str(c))).collect();
        self.set(path, Value::Table(table));
        rebuild
    }

    fn folders_edit(&mut self, i: usize, op: FolderOp) -> bool {
        let Some(fd) = self.pages[self.page].1.get(i) else {
            return false;
        };
        if !matches!(fd.kind, Kind::Folders) {
            return false;
        }
        let path = fd.path;
        let mut list = folders(&lookup(&self.layer(), path).unwrap_or(Value::List(Vec::new())));
        // Android：系統授權的歌詞資料夾（content://）另外記，排在清單後面
        #[cfg(target_os = "android")]
        if let Some(done) = self.tree_edit(&op, list.len()) {
            return done;
        }
        match op {
            FolderOp::Add(p) => {
                let key = p.to_lowercase();
                if list.iter().any(|(x, _)| x.to_lowercase() == key) {
                    return false;
                }
                list.push((p, false));
            }
            FolderOp::Recursive(k, on) => match list.get_mut(k) {
                Some(e) => e.1 = on,
                None => return false,
            },
            FolderOp::Remove(k) => {
                if k >= list.len() {
                    return false;
                }
                list.remove(k);
            }
            FolderOp::Move(k, step) => {
                let to = k as i64 + step;
                if k >= list.len() || to < 0 || to as usize >= list.len() {
                    return false;
                }
                list.swap(k, to as usize);
            }
        }
        let value = Value::List(
            list.into_iter()
                .map(|(p, rec)| {
                    let mut t = BTreeMap::new();
                    t.insert("path".to_string(), Value::Str(p));
                    t.insert("recursive".to_string(), Value::Bool(rec));
                    Value::Table(t)
                })
                .collect(),
        );
        println!("設定 {}：{value:?}", path.join("."));
        self.set(path, value);
        true
    }

    fn change(&mut self, i: usize, raw: Raw) {
        self.changing = Some(i);
        self.change_field(i, raw);
        self.changing = None;
    }

    fn change_field(&mut self, i: usize, raw: Raw) {
        let Some(fd) = self.pages[self.page].1.get(i) else {
            return;
        };
        if let (Kind::FontStyle, Raw::Index(k)) = (&fd.kind, &raw) {
            let k = *k;
            self.pick_style(k);
            return;
        }
        let value = match (&fd.kind, raw) {
            (Kind::Enum(opts), Raw::Index(k)) => match opts.get(k) {
                Some((v, _)) => v.clone(),
                None => return,
            },
            (Kind::Bool, Raw::Bool(b)) => Value::Bool(b),
            (Kind::Text(max, _), Raw::Text(x)) => Value::Str(x.chars().take(*max).collect()),

            (Kind::Int(lo, hi, _), Raw::Int(v)) => Value::Int(v.clamp(*lo, *hi)),
            (Kind::Size(_), Raw::Int(v)) => Value::Int(v.clamp(8, 400)),
            // 樣式包：第 0 個是「不用」（拿掉這個鍵，下面）
            (Kind::TranslationTrack, Raw::Index(k)) => {
                let now = match lookup(&self.layer(), fd.path) {
                    Some(Value::Str(x)) => x,
                    _ => "auto".to_string(),
                };
                match translation_choices(&now).into_iter().nth(k) {
                    Some((v, _)) => Value::Str(v),
                    None => return,
                }
            }
            (Kind::Skin, Raw::Index(k)) => match skin_ids(&self.layer()).get(k) {
                Some(id) => Value::Str(id.clone()),
                None => return,
            },
            (Kind::Spacing(_), Raw::Int(v)) => Value::Int(v.clamp(-20, 100)),
            (Kind::RoleInt(_, _, lo, hi, _), Raw::Int(v)) => Value::Int(v.clamp(*lo, *hi)),
            // 外框／陰影的勾選：打開寫實際用的色（沒有就預設色），關掉寫空字串
            (Kind::Toggle(role, key, fallback), Raw::Bool(on)) => {
                if on {
                    let now = role_now(&self.layer(), role)
                        .map(|v| {
                            if *key == "outline" {
                                v.outline
                            } else {
                                v.shadow
                            }
                        })
                        .unwrap_or_default();
                    Value::Str(if hex_color(&now).is_some() {
                        now
                    } else {
                        (*fallback).to_string()
                    })
                } else {
                    Value::Str("#off".to_string())
                }
            }
            (Kind::Toggle(..), Raw::Text(x)) => {
                let x = x.trim().to_string();
                if x.is_empty() {
                    Value::Str(String::new())
                } else if hex_color(&x).is_some() {
                    Value::Str(x.to_ascii_lowercase())
                } else {
                    return;
                }
            }
            // 外框粗細：0.5 一格；整數照整數存（設定檔好讀）
            (Kind::OutlineWidth(_), Raw::Index(k)) if k <= OUTLINE_STEPS => {
                if k.is_multiple_of(2) {
                    Value::Int((k / 2) as i64)
                } else {
                    Value::Float(k as f64 / 2.0)
                }
            }
            // 名牌讀音大小：不顯示存 0（整數），其他存小數
            (Kind::PlateRuby, Raw::Index(k)) => match PLATE_RUBY.get(k) {
                Some((x, _)) if *x == 0.0 => Value::Int(0),
                Some((x, _)) => Value::Float(*x),
                None => return,
            },
            (Kind::Weight(_), Raw::Index(k)) => match WEIGHTS.get(k) {
                Some((w, _)) => Value::Int(*w),
                None => return,
            },
            // 顏色：清空＝拿掉這個鍵（下面）；不合格式的不存（還在打字）
            (Kind::Color(_) | Kind::RoleColor(_), Raw::Text(x)) => {
                let x = x.trim().to_string();
                if x.is_empty() {
                    Value::Str(String::new())
                } else if hex_color(&x).is_some() {
                    Value::Str(x.to_ascii_lowercase())
                } else {
                    return;
                }
            }
            (Kind::SecondsMs(lo, hi, _), Raw::Int(v)) => Value::Int(v.clamp(*lo, *hi) * 1000),
            // 選「主螢幕」回空字串（下面拿掉這個鍵）
            (Kind::Monitor, Raw::Index(k)) => match k.checked_sub(1) {
                None => Value::Str(String::new()),
                #[cfg(windows)]
                Some(j) => match karastella_shell::screen::monitors().get(j) {
                    Some(m) => Value::Str(m.id()),
                    None => return,
                },
                #[cfg(not(windows))]
                Some(_) => return,
            },
            _ => return,
        };
        let path = fd.path;
        // 螢幕選「主螢幕」：拿掉這個鍵（照 Qt 版）
        let unset = matches!(
            fd.kind,
            Kind::Monitor | Kind::Color(_) | Kind::RoleColor(_) | Kind::Toggle(..) | Kind::Skin
        ) && value == Value::Str(String::new());
        if unset {
            self.put(path, None);
            println!("設定 {}：拿掉（用預設）", path.join("."));
            return;
        }
        // 外框／陰影關掉：寫空字串（「沒有」；和拿掉這個鍵不同）
        let value = if value == Value::Str("#off".to_string()) {
            Value::Str(String::new())
        } else {
            value
        };
        println!("設定 {}：{value:?}", path.join("."));
        self.set(path, value);
    }
}

thread_local! {
    /// 畫面不夠寬（嵌在主畫面裡的設定頁交來；桌面的設定視窗最窄 720，照舊並排）
    static COMPACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 同一列的欄位要不要各排一列。
fn compact() -> bool {
    COMPACT.with(std::cell::Cell::get)
}

/// 改成（或改回）各排一列；有變時回 true。
#[cfg(any(target_os = "android", feature = "blueprint"))]
pub(crate) fn set_compact(on: bool) -> bool {
    COMPACT.with(|c| c.replace(on)) != on
}

/// 自己有標籤的欄位才拆得開（按鈕留在它作用的那一格旁邊；「管理字型…」排在寬的下拉旁邊，放不下，也自己一列）。
fn has_label(k: &Kind) -> bool {
    !matches!(
        k,
        Kind::SkinImport
            | Kind::SkinDelete
            | Kind::SkinFolder
            | Kind::ResetOverrides
            | Kind::FontButtons
            | Kind::Command(_)
    )
}

/// 資料夾清單的改動。
/// 就地更新設定頁的各欄（列數、每列的欄數都一樣時）：回 false＝結構變了，要整頁重建。
/// 整頁重建會換掉所有欄位，焦點跟著不見（數字欄連按 ↑／↓ 只有第一下有效）。
fn patch_rows(cur: &ModelRc<SRow>, new: &ModelRc<SRow>) -> bool {
    use slint::Model;
    if cur.row_count() != new.row_count() {
        return false;
    }
    let pairs: Vec<(SRow, SRow)> = (0..cur.row_count())
        .filter_map(|r| Some((cur.row_data(r)?, new.row_data(r)?)))
        .collect();
    if pairs.len() != cur.row_count()
        || pairs.iter().any(|(a, b)| {
            a.items.row_count() != b.items.row_count()
                || a.items
                    .as_any()
                    .downcast_ref::<VecModel<SField>>()
                    .is_none()
        })
    {
        return false;
    }
    for (a, b) in pairs {
        if let Some(items) = a.items.as_any().downcast_ref::<VecModel<SField>>() {
            for k in 0..items.row_count() {
                if let Some(f) = b.items.row_data(k) {
                    items.set_row_data(k, f);
                }
            }
        }
    }
    true
}

enum SingerOp {
    Add(String),
    Color(usize, String),
    Remove(usize),
}

/// `[overlay.singer_colors]` 的列（名字照字典序；不是色碼的略過）。
fn singer_rows(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Table(t) => t
            .iter()
            .filter_map(|(n, c)| match c {
                Value::Str(c) if hex_color(c).is_some() => {
                    Some((n.clone(), c.to_ascii_lowercase()))
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

enum FolderOp {
    Add(String),
    Recursive(usize, bool),
    Remove(usize),
    Move(usize, i64),
}

/// `[discovery] lyric_folders` 的內容：（路徑, 含子資料夾）。
fn folders(v: &Value) -> Vec<(String, bool)> {
    match v {
        Value::List(l) => l
            .iter()
            .filter_map(|x| match x {
                Value::Table(t) => match (t.get("path"), t.get("recursive")) {
                    (Some(Value::Str(p)), r) => {
                        Some((p.clone(), matches!(r, Some(Value::Bool(true)))))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

enum Raw {
    Index(usize),
    Bool(bool),
    Int(i64),
    Text(String),
}

/// 錄到的一個按鍵 → 熱鍵字串的按鍵名稱（`karastella_shell::hotkey::parse` 認得的；認不得回 None）。
fn key_name(text: &str) -> Option<String> {
    use slint::platform::Key;
    let k = |key: Key| -> SharedString { key.into() };
    let named = [
        (k(Key::Space), "Space"),
        (k(Key::PageUp), "PgUp"),
        (k(Key::PageDown), "PgDown"),
        (k(Key::End), "End"),
        (k(Key::Home), "Home"),
        (k(Key::LeftArrow), "Left"),
        (k(Key::UpArrow), "Up"),
        (k(Key::RightArrow), "Right"),
        (k(Key::DownArrow), "Down"),
        (k(Key::Insert), "Ins"),
        (k(Key::Delete), "Del"),
    ];
    if let Some((_, n)) = named.iter().find(|(s, _)| s.as_str() == text) {
        return Some((*n).to_string());
    }
    let fkeys = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
        Key::F13,
        Key::F14,
        Key::F15,
        Key::F16,
        Key::F17,
        Key::F18,
        Key::F19,
        Key::F20,
        Key::F21,
        Key::F22,
        Key::F23,
        Key::F24,
    ];
    if let Some(i) = fkeys.iter().position(|f| k(*f).as_str() == text) {
        return Some(format!("F{}", i + 1));
    }
    let mut cs = text.chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase().to_string()),
        _ => None,
    }
}

/// 修飾鍵＋按鍵 → 熱鍵字串（`Ctrl+Alt+L`；修飾鍵本身按下時還不算）。
fn hotkey_text(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<String> {
    let key = key_name(text)?;
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if meta {
        parts.push("Meta");
    }
    let mut s = parts.join("+");
    if !s.is_empty() {
        s.push('+');
    }
    s.push_str(&key);
    Some(s)
}

/// 介面狀態檔（`ui-state.json`，Qt 版與 Rust 版共用）裡這個視窗的鍵：「字型與語系」頁展開的組與文字種。
/// 存欄位的原文標籤（不存位置：改版後位置會變）。
const UI_STATE_KEY: &str = "lyrics_settings";
/// 記住大小與位置用的名稱（window_stack 的 `windows_slint`）。
#[cfg(not(target_os = "android"))]
const WINDOW_KEY: &str = "SettingsWindow";

/// 記住設定視窗擺在哪裡（Android 是蓋滿畫面的一頁，沒有位置可記）。
fn note_window(win: &SettingsWindow) {
    #[cfg(not(target_os = "android"))]
    crate::window_stack::note_place(WINDOW_KEY, win.window());
    #[cfg(target_os = "android")]
    let _ = win;
}

impl State {
    /// 有可收合列的那一頁（字型與語系）。
    fn font_page(&self) -> Option<usize> {
        self.pages
            .iter()
            .position(|(_, fields)| fields.iter().any(|fd| matches!(fd.kind, Kind::FontGroup)))
    }

    /// 展開的列的原文標籤（照頁面上的順序）。
    fn open_labels(&self) -> Vec<String> {
        let Some(p) = self.font_page() else {
            return Vec::new();
        };
        self.pages[p]
            .1
            .iter()
            .enumerate()
            .filter(|(i, fd)| {
                self.open.contains(i) && matches!(fd.kind, Kind::FontGroup | Kind::Fonts(_))
            })
            .map(|(_, fd)| fd.label.to_string())
            .collect()
    }

    /// 照記住的標籤展開（找不到的標籤略過）。
    fn restore_open(&mut self, labels: &[String]) {
        let Some(p) = self.font_page() else { return };
        let idx: Vec<usize> = self.pages[p]
            .1
            .iter()
            .enumerate()
            .filter(|(_, fd)| {
                matches!(fd.kind, Kind::FontGroup | Kind::Fonts(_))
                    && labels.iter().any(|l| l == fd.label)
            })
            .map(|(i, _)| i)
            .collect();
        self.open.extend(idx);
    }

    /// 讀介面狀態檔裡記住的展開狀態（沒有、讀不到時空的）。
    fn load_open(&mut self) {
        let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&self.dir, false) else {
            return;
        };
        let st = karastella_core::settings::files::load_ui_state(&cd, std::time::SystemTime::now())
            .state;
        let labels: Vec<String> = st
            .get(UI_STATE_KEY)
            .and_then(|v| v.get("open"))
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        self.restore_open(&labels);
    }

    /// 關掉視窗時記住展開狀態（確定、取消都記；記不進去只寫在輸出，不擋關視窗）。
    fn save_open(&self) {
        let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&self.dir, false) else {
            return;
        };
        let mut st =
            karastella_core::settings::files::load_ui_state(&cd, std::time::SystemTime::now())
                .state;
        karastella_core::settings::files::merge_into(
            &mut st,
            UI_STATE_KEY,
            serde_json::json!({ "open": self.open_labels() }),
        );
        if let Err(e) = karastella_core::settings::files::save_ui_state(&cd, &st) {
            eprintln!("介面狀態存不進去：{}", e.diagnostic().code);
        }
    }
}

/// 熱鍵註冊的結果（lyrics-ui §3.5；Qt 版 `_show_hotkeys`）；沒有指派時不寫（欄位裡已經寫了）。
#[cfg(windows)]
fn hotkey_state_text(path: &[&str]) -> SharedString {
    let Some(i) = path
        .last()
        .and_then(|n| crate::HOTKEY_NAMES.iter().position(|x| x == n))
    else {
        return SharedString::new();
    };
    match crate::hotkey_states()[i] {
        "ok" => t("已註冊"),
        "taken" => t("被其他程式佔用"),
        "invalid" => t("此按鍵無法作為熱鍵"),
        "failed" => t("註冊失敗（{0}）").replace("{0}", "failed").into(),
        _ => SharedString::new(),
    }
}

/// 匯入樣式包（lyrics-ui §3.6；Qt 版 `_skin_import`、`SkinImport`）：先唯讀驗證、把結果列出來，按了「匯入」（同名時是「取代」）才複製；
/// 被拒的寫出原因，一個檔都不複製。訊息框的內容可以用 Ctrl+C 複製。
fn import_skin(
    st: &Rc<std::cell::RefCell<State>>,
    src: &std::path::Path,
    done: impl FnOnce(SharedString) + 'static,
) {
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = t("匯入樣式包").to_string();
    let checked = st.borrow().skin_check(src);
    let (text, taken) = match checked {
        Ok(x) => x,
        Err(why) => {
            crate::shell::warning_box(&title, &format!("{name}\n\n{why}"));
            done(why.into());
            return;
        }
    };
    let text = if taken {
        format!(
            "{text}\n\n{}",
            t("已經有同名的樣式包：可以取代（無法復原），或改一個資料夾名另存。")
        )
    } else {
        text
    };
    let act = if taken {
        t("取代(&R)")
    } else {
        t("匯入(&I)")
    };
    let (st, src) = (st.clone(), src.to_path_buf());
    crate::shell::must_confirm_then(&title, &text, &act, move |yes| {
        if yes {
            let shown = st.borrow().skin_import(&src, taken);
            done(shown);
        }
    });
}

#[cfg_attr(any(target_os = "android", not(kt_studio)), allow(dead_code))]
impl SettingsUi {
    /// 建立並顯示。`dir`：設定資料夾（寫 `karastella.toml` 的地方）。
    /// 觸控尺寸（docs/design/tablet-adaptation.md §3）：Android 與畫圖用；PC 不開。
    pub fn set_touch(&self, on: bool) {
        #[cfg(not(target_os = "android"))]
        use slint::ComponentHandle;
        self.win.global::<crate::Kit>().set_touch(on);
    }

    pub fn open(dir: PathBuf) -> Result<SettingsUi, slint::PlatformError> {
        let win = SettingsWindow::new()?;
        #[cfg(not(target_os = "android"))]
        crate::text_menu::wire_window!(&win);
        let st = Rc::new(std::cell::RefCell::new(State {
            dir,
            pages: platform_pages(),
            page: 0,
            draft: BTreeMap::new(),
            before_edit: None,
            changing: None,
            changed: false,
            role: "main",
            open: std::collections::BTreeSet::new(),
            installed: std::cell::OnceCell::new(),
            live: BTreeMap::new(),
            look_mode: false,
            skin: std::cell::RefCell::default(),
        }));
        st.borrow_mut().load_open();
        win.set_text(SettingsText {
            title: t("桌面歌詞設定"),
            message: t("變更會即時套用到桌面歌詞；按「確定」才會儲存。沒有播放時顯示示範文字。"),
            cancel: t("取消"),
            ok: t("確定"),
            clear: t("清除"),
            add: plain(&t("新增…(&A)")).into(),
            recursive: plain(&t("含子資料夾(&S)")).into(),
            remove: plain(&t("移除(&V)")).into(),
            up: plain(&t("上移(&U)")).into(),
            down: plain(&t("下移(&D)")).into(),
            recording: crate::tc("TapTablet", "", "請按想用的組合鍵…").into(),
            clear_confirm: plain(&t("清除(&C)")).into(),
            font_add: plain(&t("新增備用字型…(&A)")).into(),
            font_reset: plain(&t("重設為預設(&T)")).into(),
            font_up: plain(&t("上移(&P)")).into(),
            font_down: plain(&t("下移(&N)")).into(),
            font_change: plain(&t("變更字型…(&H)")).into(),
            open_folder: plain(&t("開啟所在資料夾(&O)")).into(),
            font_pick: t("選字型"),
            font_filter: plain(&t("篩選(&F)：")).trim_end_matches(['：', ':']).into(),
            font_none: SharedString::new(),
            font_manage: t("管理字型…(&M)"),
        });
        {
            let s = st.borrow();
            let items: Vec<StandardListViewItem> = s
                .pages
                .iter()
                .map(|(n, _)| StandardListViewItem::from(t(n)))
                .collect();
            win.set_pages(ModelRc::new(VecModel::from(items)));
            win.set_page(0);
            win.set_rows(s.rows_model());
        }
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_page_changed(move |i| {
            let mut s = s2.borrow_mut();
            s.page = usize::try_from(i).unwrap_or(0).min(s.pages.len() - 1);
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        #[cfg(target_os = "android")]
        {
            let s2 = st.clone();
            win.on_edit_begin(move |i, line| {
                s2.borrow_mut().edit_begin(
                    usize::try_from(i).unwrap_or(usize::MAX),
                    usize::try_from(line).ok(),
                );
            });
            let (s2, w) = (st.clone(), win.as_weak());
            win.on_edit_undo(move || {
                let mut s = s2.borrow_mut();
                if s.edit_undo()
                    && let Some(u) = w.upgrade()
                {
                    // 整頁重建：文字框裡打過的字才會跟著換掉
                    u.set_rows(s.rows_model());
                }
            });
            let (s2, w) = (st.clone(), win.as_weak());
            win.on_edit_done(move || {
                if let Some(u) = w.upgrade() {
                    u.set_rows(s2.borrow().rows_model());
                }
            });
            let (s2, w) = (st.clone(), win.as_weak());
            win.on_compact_changed(move |c| {
                if set_compact(c)
                    && let Some(u) = w.upgrade()
                {
                    u.set_rows(s2.borrow().rows_model());
                }
            });
        }
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_role_changed(move |k| {
            let mut s = s2.borrow_mut();
            s.role = ROLES
                .get(usize::try_from(k).unwrap_or(0))
                .map_or("main", |(r, _)| *r);
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_toggle_open(move |i| {
            let mut s = s2.borrow_mut();
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            if !s.open.remove(&i) {
                s.open.insert(i);
            }
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_reset_field(move |i| {
            let mut s = s2.borrow_mut();
            s.reset_row(usize::try_from(i).unwrap_or(usize::MAX));
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_filter(move |q| {
            if let Some(u) = w.upgrade() {
                u.set_font_choices(s2.borrow().font_choices(&q));
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_enum_changed(move |i, k| {
            let mut s = s2.borrow_mut();
            s.change(
                usize::try_from(i).unwrap_or(usize::MAX),
                Raw::Index(usize::try_from(k).unwrap_or(usize::MAX)),
            );
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        // Alt＋字母（PV-443；只有 PC：Android 的設定頁沒有 Alt）
        #[cfg(not(target_os = "android"))]
        {
            let w = win.as_weak();
            win.on_mnemonic(move |key| {
                let Some(u) = w.upgrade() else { return false };
                match mnemonic_target(&u.get_rows(), &key) {
                    Some(idx) => {
                        u.set_mn_hit(idx);
                        u.set_mn_seq(u.get_mn_seq().wrapping_add(1));
                        true
                    }
                    None => false,
                }
            });
        }
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_bool_changed(move |i, b| {
            let mut s = s2.borrow_mut();
            s.change(usize::try_from(i).unwrap_or(usize::MAX), Raw::Bool(b));
            if let Some(u) = w.upgrade() {
                u.set_rows(s.rows_model());
            }
        });
        let s2 = st.clone();
        win.on_text_changed(move |i, v| {
            s2.borrow_mut().change(
                usize::try_from(i).unwrap_or(usize::MAX),
                Raw::Text(v.to_string()),
            );
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_int_changed(move |i, v| {
            let mut s = s2.borrow_mut();
            s.change(
                usize::try_from(i).unwrap_or(usize::MAX),
                Raw::Int(i64::from(v)),
            );
            // 數字欄（↑／↓、滾輪、上下小鈕）改了：就地更新各欄，不重建這一頁——焦點留在原來的欄，連按才有效；
            // 欄位的數目變了才整頁重建
            if let Some(u) = w.upgrade() {
                let new = s.rows_model();
                if !patch_rows(&u.get_rows(), &new) {
                    u.set_rows(new);
                }
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_hotkey_pressed(move |i, text, ctrl, alt, shift, meta| {
            // 只按了修飾鍵（Ctrl、Alt、Shift、Win）本身：還在等
            if key_name(&text).is_none() && text.chars().all(|c| ('\u{10}'..='\u{18}').contains(&c))
            {
                return;
            }
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            let shown = s2.borrow_mut().hotkey(
                i,
                Some(hotkey_text(&text, ctrl, alt, shift, meta).unwrap_or_default()),
            );
            if let (Some(u), Some(shown)) = (w.upgrade(), shown) {
                refresh_text(&u, i, shown);
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_hotkey_cleared(move |i| {
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            let shown = s2.borrow_mut().hotkey(i, None);
            if let (Some(u), Some(shown)) = (w.upgrade(), shown) {
                refresh_text(&u, i, shown);
            }
        });
        // 找歌詞的順序：改完重建這一頁（列的順序變了）
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_order_toggled(move |i, k, on| {
            let mut s = s2.borrow_mut();
            if s.order_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                usize::try_from(k).unwrap_or(usize::MAX),
                Some(on),
                0,
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_order_moved(move |i, k, step| {
            let mut s = s2.borrow_mut();
            if s.order_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                usize::try_from(k).unwrap_or(usize::MAX),
                None,
                i64::from(step),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        // 演唱者顏色表：新增、移除後重建這一頁；改色碼不重建（焦點留在色碼框）
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_singer_add(move |i, name| {
            let mut s = s2.borrow_mut();
            if s.singers_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                SingerOp::Add(name.to_string()),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let s2 = st.clone();
        win.on_singer_color(move |i, k, v| {
            s2.borrow_mut().singers_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                SingerOp::Color(usize::try_from(k).unwrap_or(usize::MAX), v.to_string()),
            );
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_singer_remove(move |i, k| {
            let mut s = s2.borrow_mut();
            if s.singers_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                SingerOp::Remove(usize::try_from(k).unwrap_or(usize::MAX)),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        // 資料夾清單：改完重建這一頁（清單的列數變了）
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_folder_add(move |i| {
            let (s2, w) = (s2.clone(), w.clone());
            pick_folder_then(
                t("加入歌詞資料夾").to_string(),
                0x6B6F746F_6E6F_6861_0010_000000000001,
                move |p| {
                    let mut s = s2.borrow_mut();
                    if s.folders_edit(usize::try_from(i).unwrap_or(usize::MAX), FolderOp::Add(p))
                        && let Some(u) = w.upgrade()
                    {
                        u.set_rows(s.rows_model());
                    }
                },
            );
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_folder_recursive(move |i, k, on| {
            let mut s = s2.borrow_mut();
            s.folders_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FolderOp::Recursive(usize::try_from(k).unwrap_or(usize::MAX), on),
            );
            let _ = &w;
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_folder_moved(move |i, k, step| {
            let mut s = s2.borrow_mut();
            if s.folders_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FolderOp::Move(usize::try_from(k).unwrap_or(usize::MAX), i64::from(step)),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_folder_open(move |i, k| {
            let at = s2.borrow().folder_at(
                usize::try_from(i).unwrap_or(usize::MAX),
                usize::try_from(k).unwrap_or(usize::MAX),
            );
            let Some(p) = at else { return };
            println!("設定：開啟歌詞資料夾 {p}");
            if !crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed)
                && !crate::shell::open_folder(std::path::Path::new(&p))
                && let Some(u) = w.upgrade()
            {
                let mut tx = u.get_text();
                tx.message = crate::tf("TapTablet", "無法開啟資料夾 {0}。", &[&p]).into();
                u.set_text(tx);
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_folder_remove(move |i, k| {
            let mut s = s2.borrow_mut();
            if s.folders_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FolderOp::Remove(usize::try_from(k).unwrap_or(usize::MAX)),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        // 清除記住的紀錄（畫面上已經問過一次）：馬上清，告訴開著的 Studio 重讀（兩個程式之間的 settings_changed；
        // Studio 沒在執行就不送、不啟動它）
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_clear_records(move |i| {
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            let skin = matches!(
                s2.borrow().pages[s2.borrow().page]
                    .1
                    .get(i)
                    .map(|f| &f.kind),
                Some(Kind::SkinDelete)
            );
            let shown = s2.borrow_mut().clear(i);
            if let (Some(u), Some(shown)) = (w.upgrade(), shown) {
                let mut tx = u.get_text();
                tx.message = shown;
                u.set_text(tx);
                if skin {
                    u.set_rows(s2.borrow().rows_model());
                } else {
                    notify_studio("records");
                }
            }
        });
        // 你的覆寫：↺ 拿掉一項
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_override_reset(move |_i, k| {
            let mut s = s2.borrow_mut();
            if s.override_reset(usize::try_from(k).ok())
                && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        // 清單一列的右鍵選單（L4～L9、L11）：有哪些項目照狀態；選了之後走和按鈕同一條路
        let s2 = st.clone();
        win.on_row_menu(move |i, k| {
            let s = s2.borrow();
            let [a, b, c] = usize::try_from(i)
                .ok()
                .map(|i| s.row_menu(i, usize::try_from(k).ok()))
                .unwrap_or_default();
            let model = |v: Vec<crate::SMenu>| ModelRc::new(VecModel::from(v));
            crate::SMenus {
                a: model(a),
                b: model(b),
                c: model(c),
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_row_command(move |i, k, id| {
            let Some(u) = w.upgrade() else { return };
            let (at, row) = (
                usize::try_from(i).unwrap_or(usize::MAX),
                usize::try_from(k).ok(),
            );
            println!("設定：右鍵選單 {id}（第 {i} 欄第 {k} 列）");
            match id.as_str() {
                "font.remove" => u.invoke_font_removed(i, k),
                "font.up" => u.invoke_font_moved(i, k, -1),
                "font.down" => u.invoke_font_moved(i, k, 1),
                "font.reset" => u.invoke_font_reset(i),
                "order.up" => u.invoke_order_moved(i, k, -1),
                "order.down" => u.invoke_order_moved(i, k, 1),
                "order.on" => {
                    let on = s2.borrow().row_checked(at, row);
                    u.invoke_order_toggled(i, k, !on);
                }
                "folder.add" => u.invoke_folder_add(i),
                "folder.remove" => u.invoke_folder_remove(i, k),
                "folder.up" => u.invoke_folder_moved(i, k, -1),
                "folder.down" => u.invoke_folder_moved(i, k, 1),
                "folder.recursive" => {
                    let on = s2.borrow().row_checked(at, row);
                    u.invoke_folder_recursive(i, k, !on);
                    let rows = s2.borrow().rows_model();
                    u.set_rows(rows);
                }
                "folder.open" => u.invoke_folder_open(i, k),
                "hotkey.clear" => u.invoke_hotkey_cleared(i),
                "hotkey.default" => {
                    let shown = s2.borrow_mut().hotkey_default(at);
                    if let Some(shown) = shown {
                        refresh_text(&u, at, shown);
                    }
                }
                "override.reset" => u.invoke_override_reset(i, k),
                "copy" => {
                    let text = s2.borrow().row_text(at, row);
                    let _ = crate::shell::set_clipboard_text(&text);
                }
                #[cfg(windows)]
                "logs" | "plugins.folder" => {
                    let dir = if id == "logs" {
                        s2.borrow().log_folder()
                    } else {
                        crate::welcome::adapters_dir()
                    };
                    if let Some(d) = dir
                        && !crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        let _ = crate::shell::open_folder(&d);
                    }
                }
                #[cfg(windows)]
                "source.this" | "source.auto" | "plugins.howto" => {
                    let code = s2.borrow().live_code(at, row);
                    crate::players::push_command(match id.as_str() {
                        "source.auto" => "lyrics.source:auto".to_string(),
                        "source.this" => format!("lyrics.source:{code}"),
                        _ => "lyrics.welcome".to_string(),
                    });
                }
                _ => {}
            }
        });
        // 匯入樣式包：選資料夾（各自記住上次的位置）→ 驗證 → 複製；清單重建
        // （同一種按鈕也是「全部改回樣式包」：照欄位分開）
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_skin_import(move |i| {
            let manage = {
                let s = s2.borrow();
                usize::try_from(i)
                    .ok()
                    .and_then(|i| s.pages[s.page].1.get(i))
                    .is_some_and(|f| matches!(f.kind, Kind::FontManage))
            };
            if manage {
                if let Some(u) = w.upgrade() {
                    u.invoke_font_manage();
                }
                return;
            }
            let reset_all = {
                let s = s2.borrow();
                matches!(
                    usize::try_from(i)
                        .ok()
                        .and_then(|i| s.pages[s.page].1.get(i))
                        .map(|f| &f.kind),
                    Some(Kind::ResetOverrides)
                )
            };
            let command = {
                let s = s2.borrow();
                match usize::try_from(i)
                    .ok()
                    .and_then(|i| s.pages[s.page].1.get(i))
                    .map(|f| &f.kind)
                {
                    Some(Kind::Command(c)) => Some(*c),
                    _ => None,
                }
            };
            #[cfg(kt_studio)]
            if command == Some(COPY_LOOK) {
                let mut s = s2.borrow_mut();
                s.copy_look();
                if let Some(u) = w.upgrade() {
                    u.set_rows(s.rows_model());
                }
                return;
            }
            if command == Some("logs.open") {
                #[cfg(windows)]
                if let Some(d) = s2.borrow().log_folder()
                    && !crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed)
                {
                    let _ = crate::shell::open_folder(&d);
                }
                return;
            }
            // 備份與還原（背景做；開著的對話框疊在設定上面）
            #[cfg(all(target_os = "android", kt_studio_ui))]
            if let Some(c) = command.and_then(|c| c.strip_prefix("backup.")) {
                let dir = s2.borrow().dir.clone();
                match c {
                    "create" => crate::backup_ui::open_create(&dir),
                    "restore" => crate::backup_ui::open_restore(&dir),
                    _ => crate::backup_ui::undo(&dir),
                }
                let (s3, w3) = (s2.clone(), w.clone());
                crate::backup_ui::when_closed(move || {
                    if let (Some(u), Ok(s)) = (w3.upgrade(), s3.try_borrow()) {
                        u.set_rows(s.rows_model());
                    }
                });
                return;
            }
            // 分享記錄檔（App 的資料夾多半打不開）
            #[cfg(target_os = "android")]
            if command == Some("android.shareLogs") {
                let dir = s2.borrow().dir.clone();
                let work = lookup(&s2.borrow().layer(), &["general", "workdir"]);
                let mut folders = vec![dir.join(karastella_core::sandbox::APP_SAVED), dir];
                if let Some(Value::Str(w)) = work.filter(|w| *w != Value::Str(String::new())) {
                    folders.push(w.into());
                }
                if let Some(msg) = crate::logs::share(&folders) {
                    crate::intent::toast(&msg);
                }
                return;
            }
            // 浮動歌詞的位置與寬度：馬上拿掉記著的（浮動歌詞每秒看設定檔，看到就重擺）
            #[cfg(target_os = "android")]
            if command == Some("android.resetBox") {
                let dir = s2.borrow().dir.clone();
                let done = karastella_core::sandbox::ConfigDir::open(&dir, false).is_ok_and(|cd| {
                    let keys = ["android_x", "android_y", "android_w"];
                    let ch: Vec<Change> = keys
                        .iter()
                        .map(|k| Change::reset(&["overlay", k]))
                        .collect();
                    karastella_core::settings::store::save(&cd, &ch).is_ok()
                });
                crate::intent::toast(&crate::tc(
                    "Player",
                    "",
                    if done {
                        "浮動歌詞已回到預設的位置與寬度"
                    } else {
                        "無法寫入設定檔。"
                    },
                ));
                return;
            }
            if let Some(c) = command {
                #[cfg(windows)]
                crate::players::push_command(c.to_string());
                #[cfg(not(windows))]
                let _ = c;
                return;
            }
            let folder = {
                let s = s2.borrow();
                matches!(
                    usize::try_from(i)
                        .ok()
                        .and_then(|i| s.pages[s.page].1.get(i))
                        .map(|f| &f.kind),
                    Some(Kind::SkinFolder)
                )
            };
            if folder {
                let shown = s2.borrow().skin_open_folder();
                if let Some(u) = w.upgrade() {
                    let mut tx = u.get_text();
                    tx.message = shown;
                    u.set_text(tx);
                }
                return;
            }
            if reset_all {
                let mut s = s2.borrow_mut();
                if s.override_reset(None)
                    && let Some(u) = w.upgrade()
                {
                    u.set_rows(s.rows_model());
                }
                return;
            }
            let (s2, w) = (s2.clone(), w.clone());
            pick_folder_then(
                crate::tc("LyricsSettings", "", "匯入樣式包"),
                0x6B6F746F_6E6F_6861_0010_000000000002,
                move |p| {
                    let s3 = s2.clone();
                    let show = move |shown: SharedString| {
                        if let Some(u) = w.upgrade() {
                            let mut tx = u.get_text();
                            tx.message = shown;
                            u.set_text(tx);
                            u.set_rows(s3.borrow().rows_model());
                        }
                    };
                    #[cfg(target_os = "android")]
                    if p.starts_with("content://") {
                        show(host::skin_needs_all_files());
                        return;
                    }
                    import_skin(&s2, std::path::Path::new(&p), show);
                },
            );
        });
        // 字型清單：改完重建這一頁
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_added(move |i, name| {
            let mut s = s2.borrow_mut();
            if s.fonts_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FontOp::Add(name.to_string()),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_changed(move |i, k, name| {
            let mut s = s2.borrow_mut();
            if s.fonts_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FontOp::Replace(usize::try_from(k).unwrap_or(usize::MAX), name.to_string()),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_removed(move |i, k| {
            let mut s = s2.borrow_mut();
            if s.fonts_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FontOp::Remove(usize::try_from(k).unwrap_or(usize::MAX)),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_moved(move |i, k, step| {
            let mut s = s2.borrow_mut();
            if s.fonts_edit(
                usize::try_from(i).unwrap_or(usize::MAX),
                FontOp::Move(usize::try_from(k).unwrap_or(usize::MAX), i64::from(step)),
            ) && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        // 「管理字型…」：字型管理庫；停用、加入之後這一頁的字型清單跟著重列
        #[cfg(any(windows, all(target_os = "android", kt_studio_ui)))]
        {
            let library: Rc<std::cell::RefCell<Option<Rc<crate::fontlibrary_dialog::Dialog>>>> =
                Rc::default();
            let (s2, w) = (st.clone(), win.as_weak());
            win.on_font_manage(move || {
                let (s3, s4, w2) = (s2.clone(), s2.clone(), w.clone());
                *library.borrow_mut() =
                    crate::fontlibrary_dialog::open(crate::fontlibrary_dialog::Host {
                        dir: s2.borrow().dir.clone(),
                        layer: Box::new(move || s3.borrow().layer()),
                        changed: Box::new(move || {
                            let mut s = s4.borrow_mut();
                            s.installed = std::cell::OnceCell::new();
                            if let Some(u) = w2.upgrade() {
                                u.set_rows(s.rows_model());
                            }
                        }),
                    });
            });
        }
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_font_reset(move |i| {
            let mut s = s2.borrow_mut();
            if s.fonts_edit(usize::try_from(i).unwrap_or(usize::MAX), FontOp::Reset)
                && let Some(u) = w.upgrade()
            {
                u.set_rows(s.rows_model());
            }
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_ok(move || {
            let finish = {
                let (s2, w) = (s2.clone(), w.clone());
                move || {
                    let changed = !s2.borrow().draft.is_empty();
                    s2.borrow_mut().commit();
                    s2.borrow().save_open();
                    println!("設定：確定");
                    if changed {
                        // Studio 開著的話照新的設定（預覽和桌面歌詞共用外觀；lyrics-ui §2）
                        notify_studio("config");
                    }
                    if let Some(u) = w.upgrade() {
                        note_window(&u);
                        let _ = u.hide();
                    }
                }
            };
            // 換了樣式包、又有你改過的欄位：先問要不要保留（lyrics-ui §3.3）
            let Some(n) = s2.borrow().skin_changed_over() else {
                finish();
                return;
            };
            let s2 = s2.clone();
            crate::shell::ask_save_then(
                &t("換樣式包"),
                &t("您已修改樣式包可設定的欄位（{0} 項）。要保留這些變更嗎？")
                    .replace("{0}", &n.to_string()),
                &t("保留我的變更(&K)"),
                &t("全部改用新樣式包(&U)"),
                move |a| match a {
                    crate::shell::Answer::Save => finish(),
                    crate::shell::Answer::Discard => {
                        s2.borrow_mut().override_reset(None);
                        finish();
                    }
                    crate::shell::Answer::Cancel => {}
                },
            );
        });
        let (s2, w) = (st.clone(), win.as_weak());
        win.on_cancel(move || {
            s2.borrow_mut().revert();
            s2.borrow().save_open();
            if let Some(u) = w.upgrade() {
                note_window(&u);
                let _ = u.hide();
            }
        });
        // 關掉視窗＝取消
        let (s2, w) = (st.clone(), win.as_weak());
        win.window().on_close_requested(move || {
            s2.borrow_mut().revert();
            s2.borrow().save_open();
            if let Some(u) = w.upgrade() {
                note_window(&u);
            }
            slint::CloseRequestResponse::HideWindow
        });
        // 照上次的大小與位置（那個螢幕不在了、沒記過時照系統的預設）
        #[cfg(not(target_os = "android"))]
        crate::window_stack::restore_place(WINDOW_KEY, win.window(), (0.0, 0.0));
        win.show()?;
        #[cfg(not(target_os = "android"))]
        crate::raise(win.window());
        Ok(SettingsUi { win, st })
    }

    /// 執行中的狀態變了（熱鍵重新註冊、發現缺字）：目前這一頁就地換成新的結果（不重建整頁，正在錄的那一格焦點不跑）。
    #[cfg(windows)]
    pub fn refresh_states(&self) {
        if self.win.window().is_visible() {
            let new = self.st.borrow().rows_model();
            patch_rows(&self.win.get_rows(), &new);
        }
    }

    /// 桌面歌詞即時套用的設定檔內容：設定檔 ⊕ 草稿。沒有草稿時 None（照設定檔）。
    #[must_use]
    pub fn effective(&self) -> Option<Vec<u8>> {
        let s = self.st.borrow();
        let cd = karastella_core::sandbox::ConfigDir::open(&s.dir, false).ok()?;
        s.effective_text(&cd).map(String::into_bytes)
    }

    /// 草稿變了（或確定、取消了）、桌面歌詞還沒照新的套用：拿走這個記號。
    pub fn take_changed(&self) -> bool {
        std::mem::take(&mut self.st.borrow_mut().changed)
    }

    /// 設定視窗開著時從系統匣改的設定也進草稿（取消時一起還原；lyrics-ui §1）。回傳收了沒（視窗沒開著不收）。
    pub fn absorb(&self, changes: &[Change]) -> bool {
        if !self.win.window().is_visible() {
            return false;
        }
        let mut s = self.st.borrow_mut();
        for c in changes {
            let p: Vec<&str> = c.path.iter().map(String::as_str).collect();
            s.put(&p, c.value.clone());
        }
        self.win.set_rows(s.rows_model());
        true
    }

    /// Android 換歌重建畫面時帶到下一輪（[`Carry`]）：頁、草稿、選的角色、展開的組。
    #[cfg(target_os = "android")]
    #[must_use]
    pub fn carry(&self) -> Carry {
        let s = self.st.borrow();
        Carry {
            page: s.page,
            draft: s.draft.clone(),
            role: s.role,
            open: s.open.clone(),
        }
    }

    /// 接著上一輪（[`SettingsUi::carry`]）：回到同一頁、草稿照舊（還沒按確定的改動不會不見）。
    #[cfg(target_os = "android")]
    pub fn resume(&self, c: Carry) {
        let page = {
            let mut s = self.st.borrow_mut();
            let page = c.page.min(s.pages.len().saturating_sub(1));
            s.draft = c.draft;
            s.role = c.role;
            s.open = c.open;
            s.changed = true;
            page
        };
        let page = i32::try_from(page).unwrap_or(0);
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
    }

    /// 打開；已經開著時拉到最前。
    pub fn show(&self) {
        // 上次關掉之後設定可能改過（取消、系統匣改的、別的程式改的、樣式包更新）：重新照現在的顯示
        if !self.win.window().is_visible() {
            let s = self.st.borrow();
            *s.skin.borrow_mut() = None;
            self.win.set_rows(s.rows_model());
        }
        let _ = self.win.show();
        #[cfg(not(target_os = "android"))]
        crate::raise(self.win.window());
    }

    /// 把畫面畫成圖（`ui-shots`）用：頁數。
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.st.borrow().pages.len()
    }

    /// 畫面測試用（`tests/no_mnemonics.rs`）：設定視窗本身，讓 Slint 的測試後端走訪上面的元件。
    #[must_use]
    pub fn window(&self) -> &SettingsWindow {
        &self.win
    }

    /// 把畫面畫成圖用：換到第 `page` 頁（和點左邊清單一樣）。
    pub fn show_page(&self, page: i32) {
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
    }

    /// 把畫面畫成圖用：展開「文字系統 → 字型」與前兩種文字（目前這一頁有的話），選到第一種文字的第一列。
    pub fn expand_fonts(&self) {
        let mut s = self.st.borrow_mut();
        // 逐文字系統的清單只在字型風格是「自訂」時有
        if s.pages[s.page]
            .1
            .iter()
            .any(|fd| matches!(fd.kind, Kind::FontGroup))
            && style_now(&s.layer()) != karastella_view::fonts::Style::Custom
        {
            s.set(&["overlay", "font_style"], Value::Str("custom".to_string()));
        }
        let page = &s.pages[s.page].1;
        let Some(g) = page
            .iter()
            .position(|fd| matches!(fd.kind, Kind::FontGroup))
        else {
            return;
        };
        let scripts: Vec<usize> = page
            .iter()
            .enumerate()
            .filter(|(_, fd)| matches!(fd.kind, Kind::Fonts(_)))
            .map(|(i, _)| i)
            .take(2)
            .collect();
        s.open.insert(g);
        s.open.extend(scripts.iter().copied());
        self.win.set_rows(s.rows_model());
        if let Some(&first) = scripts.first() {
            self.win.set_font_field(i32::try_from(first).unwrap_or(-1));
            self.win.set_font_k(0);
            self.win.set_font_n(2);
        }
    }

    /// 藍圖（打稿用，不是成品）：把這個視窗擺成 Studio「編輯獨立外觀…」的樣子畫成圖
    /// （studio-ergonomics §2、§5.1 PL-1；Qt 版 `preview_look.py` 的實際畫面）——只留「顯示」「字型與語系」「樣式包」三頁，
    /// 藏掉和預覽無關的欄（模式、不透明度、置頂、整體縮放、沒有歌詞／播放器停止／關閉時）、樣式包頁的匯入／刪除／開啟資料夾，
    /// 每頁上方一列說明＋「從桌面歌詞複製外觀」，下方的提示換成預覽大小在哪裡調。按鈕沒有接線。
    /// Studio「編輯獨立外觀…」（照藍圖 bp-preview-look）：同一個設定視窗擺成預覽外觀的樣子，
    /// 讀寫 `[preview.custom]`（[`State::look_mode`]）。改了即時套用到預覽（Studio 照 [`SettingsUi::look_table`] 重畫），
    /// 按「確定」才存起來。
    #[cfg(kt_studio_ui)]
    pub fn open_preview_look(dir: PathBuf) -> Result<SettingsUi, slint::PlatformError> {
        let ui = SettingsUi::open(dir)?;
        ui.st.borrow_mut().look_mode = true;
        ui.blueprint_preview_look();
        Ok(ui)
    }

    /// 預覽外觀模式：現在的獨立外觀（設定檔 ⊕ 草稿）。不是這個模式時 None。
    #[cfg(kt_studio_ui)]
    #[must_use]
    pub fn look_table(&self) -> Option<crate::studio_preview::Table> {
        let s = self.st.borrow();
        if !s.look_mode {
            return None;
        }
        match lookup(&s.layer(), &["overlay"]) {
            Some(Value::Table(t)) => Some(t.clone()),
            _ => None,
        }
    }

    /// 視窗開著沒（Studio 照它決定還要不要跟著草稿重畫預覽）。
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.win.window().is_visible()
    }

    /// 測試用：按第 `field` 欄的按鈕（目前這一頁）。
    pub fn simulate_button(&self, field: i32) {
        self.win.invoke_skin_import(field);
    }

    pub fn blueprint_preview_look(&self) {
        const HIDE: [&str; 7] = [
            "mode",
            "opacity",
            "topmost",
            "font_scale",
            "when_no_lyrics",
            "when_player_stopped",
            "when_player_closed",
        ];
        {
            let mut s = self.st.borrow_mut();
            s.pages.truncate(3);
            for (name, page) in &mut s.pages {
                page.retain(|fd| {
                    let hidden_key = fd.path.len() == 2 && HIDE.contains(&fd.path[1]);
                    let skin_admin = matches!(
                        fd.kind,
                        Kind::SkinImport | Kind::SkinDelete | Kind::SkinFolder
                    );
                    let stale_note = matches!(fd.kind, Kind::Note)
                        && (fd.label.contains("變更模式時") || fd.label.contains("skins/"));
                    !(hidden_key || skin_admin || stale_note)
                });
                let mut button = f(
                    &[],
                    "PreviewLook|從桌面歌詞複製外觀(&L)",
                    Kind::Command(COPY_LOOK),
                    Value::Bool(false),
                );
                button.inline = true;
                page.insert(0, button);
                page.insert(
                    0,
                    // 平板的設定頁蓋住預覽，改了看不到：按「確定」後才套用
                    note(if cfg!(target_os = "android") {
                        "這是 Studio 即時預覽專用的外觀，與桌面歌詞分開；按「確定」後儲存並套用到預覽。"
                    } else {
                        "PreviewLook|這是 Studio 即時預覽專用的外觀，與桌面歌詞分開；變更會即時套用到預覽，按「確定」才會儲存。"
                    }),
                );
                if *name == "樣式包" {
                    page.push(note(
                        "樣式包和桌面歌詞共用同一個資料夾：要匯入或刪除，到桌面歌詞設定的「樣式包」頁。",
                    ));
                }
            }
            let items: Vec<StandardListViewItem> = s
                .pages
                .iter()
                .map(|(n, _)| StandardListViewItem::from(t(n)))
                .collect();
            self.win.set_pages(ModelRc::new(VecModel::from(items)));
        }
        let mut tx = self.win.get_text();
        tx.title = crate::tc("PreviewLook", "", "預覽外觀（獨立設定）").into();
        tx.message = crate::tc(
            "PreviewLook",
            "",
            "預覽的大小（符合預覽框／固定比例／和桌面歌詞同大）在「檢視 ▸ 即時預覽 ▸ 字級」或預覽的右鍵選單調。",
        )
        .into();
        self.win.set_text(tx);
        self.show_page(0);
    }

    /// 把畫面畫成圖用：收起來（同一個繪製視窗輪流畫好幾個畫面）。
    pub fn hide(&self) {
        let _ = self.win.hide();
    }

    /// 測試用：在第 `page` 頁改第 `field` 個欄位（`value`：選項的索引、0／1 的勾選、整數）。
    pub fn simulate(&self, page: i32, field: i32, value: i32) {
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
        self.win.invoke_enum_changed(field, value);
        self.win.invoke_bool_changed(field, value != 0);
        self.win.invoke_int_changed(field, value);
    }

    /// 播放器頁的即時清單（連線中的播放器、最近的錯誤；桌面歌詞每 0.25 秒交一次）：變了、而且正看著播放器頁時才重畫。
    /// 每一列：（播放器的代號, 四欄的字）。
    pub fn set_live(&self, players: Vec<(String, [String; 4])>, errors: Vec<[String; 4]>) {
        let errors: Vec<(String, [String; 4])> =
            errors.into_iter().map(|e| (String::new(), e)).collect();
        let mut s = self.st.borrow_mut();
        let changed =
            s.live.get("players") != Some(&players) || s.live.get("errors") != Some(&errors);
        if !changed {
            return;
        }
        println!(
            "設定：播放器頁的即時清單 {} 個播放器、{} 筆錯誤",
            players.len(),
            errors.len()
        );
        s.live.insert("players", players);
        s.live.insert("errors", errors);
        if s.pages[s.page].0 == "播放器" {
            // 就地更新：正在看的那張表不捲回最上面、焦點不跑掉
            let new = s.rows_model();
            if !patch_rows(&self.win.get_rows(), &new) {
                self.win.set_rows(new);
            }
        }
    }

    /// 換到名稱是 `name` 的那一頁（系統匣「樣式包 ▸ 管理…」開樣式包頁；Qt 版 `open_settings("skins")`）。
    pub fn show_named(&self, name: &str) {
        // 照這個平台的清單找（Android 少了幾頁）；先放掉借用再換頁
        let at = self.st.borrow().pages.iter().position(|(n, _)| *n == name);
        if let Some(i) = at {
            self.show_page(i32::try_from(i).unwrap_or(0));
        }
    }

    /// 測試用：「樣式包」頁的匯入（不叫出選資料夾的對話框，直接用 `src`）。
    pub fn simulate_skin_import(&self, src: &str) {
        let page = pages()
            .iter()
            .position(|(n, _)| *n == "樣式包")
            .map_or(0, |i| i32::try_from(i).unwrap_or(0));
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
        let src = std::path::Path::new(src);
        let checked = self.st.borrow().skin_check(src);
        println!("設定：匯入前的驗證：{checked:?}");
        let shown = match checked {
            Ok(_) => self.st.borrow().skin_import(src, false),
            Err(why) => why.into(),
        };
        let mut tx = self.win.get_text();
        tx.message = shown;
        self.win.set_text(tx);
        self.win.set_rows(self.st.borrow().rows_model());
    }

    /// 測試用：「字型與語系」頁第 `field` 個欄位的字型清單（`op`：`add`＝加入 `arg` 這個字型、`up`／`down`／`remove`＝第
    /// `arg` 個、`reset`＝重設為預設）。照名字找頁。
    pub fn simulate_font(&self, field: i32, op: &str, arg: &str) {
        let page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .map_or(0, |i| i32::try_from(i).unwrap_or(0));
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
        let k = arg.parse::<i32>().unwrap_or(-1);
        match op {
            "add" => self.win.invoke_font_added(field, arg.into()),
            "up" => self.win.invoke_font_moved(field, k, -1),
            "down" => self.win.invoke_font_moved(field, k, 1),
            "remove" => self.win.invoke_font_removed(field, k),
            "reset" => self.win.invoke_font_reset(field),
            _ => {}
        }
    }

    /// 測試用：在第 `page` 頁的第 `field` 個熱鍵欄位錄到一個組合（`text` 是按鍵的字；空字串＝清除）。
    pub fn simulate_hotkey(&self, page: i32, field: i32, text: &str, ctrl: bool, alt: bool) {
        // 頁的順序會變：照名字找熱鍵頁（找不到才用給的）
        let page = pages()
            .iter()
            .position(|(n, _)| *n == "熱鍵")
            .map_or(page, |i| i32::try_from(i).unwrap_or(page));
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
        if text.is_empty() {
            self.win.invoke_hotkey_cleared(field);
        } else {
            self.win
                .invoke_hotkey_pressed(field, text.into(), ctrl, alt, false, false);
        }
    }

    /// 測試用：在「一般」頁按第 `field` 個欄位的「清除」（照名字找頁；不送訊息給 Studio——測試不碰對方）。
    pub fn simulate_clear(&self, field: i32) {
        self.simulate_clear_on("一般", field);
    }

    /// 測試用：在 `page`（頁名）按第 `field` 個欄位的確認鍵（清除紀錄、刪除樣式包；不送訊息給 Studio）。
    pub fn simulate_clear_on(&self, page: &str, field: i32) {
        let page = pages()
            .iter()
            .position(|(n, _)| *n == page)
            .map_or(0, |i| i32::try_from(i).unwrap_or(0));
        self.win.set_page(page);
        self.win.invoke_page_changed(page);
        // 先取出結果、放掉可變的借用，再重建這一頁
        let shown = self
            .st
            .borrow_mut()
            .clear(usize::try_from(field).unwrap_or(usize::MAX));
        if let Some(shown) = shown {
            let mut tx = self.win.get_text();
            tx.message = shown;
            self.win.set_text(tx);
            self.win.set_rows(self.st.borrow().rows_model());
        }
    }

    /// 測試用：按確定或取消。
    pub fn finish(&self, ok: bool) {
        if ok {
            self.win.invoke_ok();
        } else {
            self.win.invoke_cancel();
        }
    }
}

/// 清除紀錄後告訴開著的 Studio 重讀（不等、送不到就算了）。
/// `what`：改了什麼（`config`＝設定檔、`records`＝記住的紀錄）。測試（[`crate::NO_SHELL_OPEN`]）時不送。
fn notify_studio(what: &str) {
    #[cfg(not(windows))]
    let _ = what;
    #[cfg(windows)]
    if crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
        println!("設定：（測試，不送）通知 Studio 重讀 {what}");
    } else {
        let m = karastella_shell::instance::Message::SettingsChanged(what.to_string());
        if m.valid() {
            let _ = karastella_shell::instance::send("studio", &m, std::time::Duration::ZERO);
        }
    }
}

/// 熱鍵欄位顯示的字換成 `shown`（不重建整頁，免得錄製的焦點跑掉）。
/// 這個熱鍵的預設（「叫出桌面歌詞選單」有，其他沒有指派）。
fn hotkey_default_of(path: &[&str]) -> Option<&'static str> {
    crate::HOTKEY_DEFAULTS
        .iter()
        .find(|(k, _)| path.last() == Some(k))
        .map(|(_, v)| *v)
}

/// 找得到外掛檔的資料夾（發行資料夾才有）。
fn plugins_folder_known() -> bool {
    #[cfg(windows)]
    return crate::welcome::adapters_dir().is_some();
    #[cfg(not(windows))]
    return false;
}

fn refresh_text(u: &SettingsWindow, i: usize, shown: SharedString) {
    use slint::Model;
    let rows = u.get_rows();
    for k in 0..rows.row_count() {
        let Some(row) = rows.row_data(k) else {
            continue;
        };
        for j in 0..row.items.row_count() {
            if let Some(mut r) = row.items.row_data(j)
                && usize::try_from(r.idx).ok() == Some(i)
            {
                r.text = shown;
                row.items.set_row_data(j, r);
                return;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    /// 每一列畫面上選得到的值，核心的鍵一覽都要收（不收的會在存檔時被丟掉）。電腦版與手機版的頁都查。
    #[test]
    fn every_value_on_every_page_is_accepted_by_the_core() {
        use super::{Kind, android_rows, pages};
        use karastella_core::settings::{Value, edit::Change, store::valid_change};
        let mut seen = 0;
        for (page, rows) in pages()
            .into_iter()
            .chain(android_rows::android_pages(pages()))
        {
            // 探索順序那幾列的勾選合起來存成一份清單（另有測試）
            for x in rows
                .iter()
                .filter(|x| !x.path.is_empty() && !matches!(x.kind, Kind::Order))
            {
                let values = match &x.kind {
                    Kind::Enum(opts) => opts.iter().map(|(v, _)| v.clone()).collect(),
                    Kind::Bool => vec![Value::Bool(true), Value::Bool(false)],
                    Kind::Int(a, b, _) => vec![Value::Int(*a), Value::Int(*b)],
                    Kind::SecondsMs(a, b, _) => vec![Value::Int(a * 1000), Value::Int(b * 1000)],
                    Kind::Text(..) => vec![Value::Str("字".into())],
                    // 其他的（字型、資料夾、顏色…）各有自己的測試；預設值也要收
                    _ => vec![x.default.clone()],
                };
                for v in values {
                    // 空字串＝沒設（存的時候拿掉這個鍵）
                    if v == Value::Str(String::new()) {
                        continue;
                    }
                    assert!(
                        valid_change(&Change::set(x.path, v.clone())),
                        "{page}「{}」{:?}＝{v:?}",
                        x.label,
                        x.path
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen > 150, "只查到 {seen} 個值");
    }

    #[test]
    fn keep_awake_rows_grey_out_with_their_switches() {
        // 總開關關著時其他三列變灰；「電量低於」另外要「電量低時不保持」勾著
        let en = |toml: &str, k: &str| {
            let layer = karastella_core::settings::parse_global(toml.as_bytes()).layer;
            super::keep_awake_enabled(&layer, &["overlay", k])
        };
        // 預設：開著、電量條件關
        assert!(en("", "android_keep_awake_pause_min"));
        assert!(en("", "android_keep_awake_battery"));
        assert!(!en("", "android_keep_awake_battery_pct"));
        let both = "[overlay]\nandroid_keep_awake_battery = true\n";
        assert!(en(both, "android_keep_awake_battery_pct"));
        let off = "[overlay]\nandroid_keep_awake = false\nandroid_keep_awake_battery = true\n";
        for k in [
            "android_keep_awake_pause_min",
            "android_keep_awake_battery",
            "android_keep_awake_battery_pct",
        ] {
            assert!(!en(off, k), "{k}");
        }
        // 總開關本身與其他欄位一律可用
        assert!(en(off, "android_keep_awake"));
        assert!(en(off, "android_fps"));
    }

    #[test]
    fn singers_hint_only_when_the_song_marks_none() {
        // 目前這首沒標演唱者時，演唱者那一組多一句提示
        let has = || {
            super::platform_pages()
                .iter()
                .any(|(_, p)| p.iter().any(|x| x.label == super::SINGERS_NONE))
        };
        crate::note_singers_marked(false);
        assert!(has());
        crate::note_singers_marked(true);
        assert!(!has());
    }

    use super::*;

    /// 測試的設定資料夾：工作區的 target/tmp/ 底下，放一份設定檔。
    fn fresh(name: &str, toml: &str) -> PathBuf {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("settings-ui")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("karastella.toml"), toml).unwrap();
        p
    }

    /// 同時歌詞的列狀態逐欄比對（Qt 版 _show_role）：主歌詞設了字重 → 字重那一列「跟著主歌詞」；
    /// 主歌詞沒設的欄位、只有大小的列 → 沿用樣式包；同時歌詞自己設了 → 已覆寫。
    #[test]
    fn simultaneous_rows_follow_main_only_where_main_is_set() {
        use slint::Model;
        let states = |toml: &str| -> Vec<String> {
            let mut s = state(fresh("follow-main", toml));
            s.page = s.font_page().expect("有字型與語系頁");
            s.role = "simultaneous";
            let rows = s.rows_model();
            (0..rows.row_count())
                .filter_map(|i| rows.row_data(i))
                .filter_map(|r| r.items.row_data(r.items.row_count().checked_sub(1)?))
                .map(|f| f.state.to_string())
                .filter(|x| !x.is_empty())
                .collect()
        };
        let follow = t("跟隨主歌詞").to_string();
        let skin = t("沿用樣式包").to_string();
        let mine = t("已覆寫").to_string();
        // 都沒設：沒有一列是跟著主歌詞
        let none = states("");
        assert!(
            !none.is_empty() && none.iter().all(|x| *x == skin),
            "{none:?}"
        );
        // 主歌詞設了字重：字級｜字重那一列跟著主歌詞，其餘照樣式包
        let main = states("[overlay.fonts.main]\nweight = 500\n");
        assert_eq!(main.iter().filter(|x| **x == follow).count(), 1, "{main:?}");
        // 主歌詞只設了大小：大小不算跟著主歌詞（照比例另算）
        let size = states("[overlay.fonts.main]\nsize = 60\n");
        assert!(size.iter().all(|x| *x == skin), "{size:?}");
        // 同時歌詞自己設了字重：已覆寫
        let own = states("[overlay.fonts.simultaneous]\nweight = 700\n");
        assert_eq!(own.iter().filter(|x| **x == mine).count(), 1, "{own:?}");
    }

    /// 清單一列的右鍵選單（lyrics-ui §9.2）：每一種清單的項目與能不能按。
    #[test]
    fn list_rows_have_their_menus() {
        let mut s = state(fresh(
            "row-menus",
            "[overlay]\nalign = \"left\"\n[overlay.hotkeys]\nvisible = \"Ctrl+Alt+K\"\n[discovery]\n\
             lyric_folders = [{ path = \"D:/a\", recursive = true }, { path = \"D:/b\" }]\n",
        ));
        let at = |s: &mut State, page: &str, hit: &dyn Fn(&Field) -> bool| -> usize {
            s.page = pages().iter().position(|(n, _)| *n == page).unwrap();
            s.pages[s.page].1.iter().position(hit).unwrap()
        };
        let show = |m: [Vec<crate::SMenu>; 3]| -> Vec<Vec<String>> {
            m.iter()
                .map(|g| {
                    g.iter()
                        .map(|x| format!("{}{}", x.id, if x.enabled { "" } else { "×" }))
                        .collect()
                })
                .collect()
        };
        // L5 順序：第一列不能上移
        let i = at(&mut s, "歌詞探索", &|f| matches!(f.kind, Kind::Order));
        assert_eq!(
            show(s.row_menu(i, Some(0))),
            [vec!["order.up×", "order.down"], vec!["order.on"], vec![]]
        );
        assert!(s.row_menu(i, Some(0))[1][0].checked);
        // L6 資料夾：最後一列不能下移；沒勾含子資料夾
        let i = at(&mut s, "歌詞探索", &|f| matches!(f.kind, Kind::Folders));
        assert_eq!(
            show(s.row_menu(i, Some(1))),
            [
                vec!["folder.add", "folder.remove"],
                vec!["folder.up", "folder.down×"],
                vec!["folder.recursive", "folder.open"]
            ]
        );
        assert!(!s.row_menu(i, Some(1))[2][0].checked && s.row_menu(i, Some(0))[2][0].checked);
        // L7 熱鍵：指派過的可以清除、重設；沒指派的都不行；有預設的（叫出選單）可以清除
        let i = at(&mut s, "熱鍵", &|f| f.path.last() == Some(&"visible"));
        assert_eq!(
            show(s.row_menu(i, Some(0))),
            [
                vec!["hotkey.record", "hotkey.clear"],
                vec!["hotkey.default"],
                vec![]
            ]
        );
        assert_eq!(s.hotkey_default(i), Some(t("沒有指派")));
        assert_eq!(
            show(s.row_menu(i, Some(0))),
            [
                vec!["hotkey.record", "hotkey.clear×"],
                vec!["hotkey.default×"],
                vec![]
            ]
        );
        let i = at(&mut s, "熱鍵", &|f| f.path.last() == Some(&"menu"));
        s.hotkey(i, None);
        assert_eq!(s.hotkey_default(i).as_deref(), Some("Ctrl+Alt+Shift+L"));
        // L8 播放器：認得是哪一個才能設為來源；L9 錯誤
        s.live.insert(
            "players",
            vec![(
                "vlc".into(),
                ["VLC".into(), "未連線".into(), String::new(), String::new()],
            )],
        );
        let i = at(&mut s, "播放器", &|f| {
            matches!(f.kind, Kind::Live("players", _))
        });
        assert!(s.row_menu(i, Some(0))[0][0].enabled && !s.row_menu(i, None)[0][0].enabled);
        assert_eq!(s.live_code(i, Some(0)), "vlc");
        assert_eq!(s.row_text(i, Some(0)), "VLC\t未連線");
        let i = at(&mut s, "播放器", &|f| {
            matches!(f.kind, Kind::Live("errors", _))
        });
        assert_eq!(show(s.row_menu(i, Some(0)))[0], ["copy×"]);
        // L11 總覽：你設過的那一列（排在最前面）可以改回
        let i = at(&mut s, "樣式包", &|f| matches!(f.kind, Kind::Overrides));
        assert_eq!(show(s.row_menu(i, Some(0)))[0], ["override.reset"]);
        assert_eq!(show(s.row_menu(i, Some(5)))[0], ["override.reset×"]);
        // 不是清單的欄位沒有選單
        let i = at(&mut s, "顯示", &|f| matches!(f.kind, Kind::Bool));
        assert!(s.row_menu(i, Some(0)).iter().all(Vec::is_empty));
    }

    /// 翻譯軌的選項：自動、五種常用語言、這首的翻譯軌、設定裡寫的別的值；選了寫進設定（lyrics-ui §3.1）。
    #[test]
    fn the_translation_track_can_be_chosen() {
        let got: Vec<String> = translation_choices("name:另一條")
            .into_iter()
            .map(|x| x.0)
            .collect();
        assert_eq!(got[0], "auto");
        assert_eq!(got.last().map(String::as_str), Some("name:另一條"));
        assert!(got.contains(&"lang:zh-Hant".to_string()));
        // 只差大小寫的不重複列
        assert_eq!(translation_choices("lang:zh-hant").len(), got.len() - 1);
        let mut s = state(fresh("translation-track", ""));
        s.page = pages().iter().position(|(n, _)| *n == "顯示").unwrap();
        let i = s.pages[s.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::TranslationTrack))
            .unwrap();
        let en = got.iter().position(|x| x == "lang:en").unwrap();
        s.change(i, Raw::Index(en));
        assert_eq!(
            lookup(&s.layer(), &["overlay", "translation_track"]),
            Some(Value::Str("lang:en".into()))
        );
        use slint::Model;
        assert_eq!(s.fields_model().row_data(i).unwrap().index, en as i32);
    }

    /// 樣式包能設定的欄位，旁邊都標「沿用樣式包」或「已覆寫 ↺」（lyrics-ui §3.3）；只屬於你的欄位不標。
    #[test]
    fn every_skin_field_says_where_its_value_comes_from() {
        use slint::Model;
        let mut s = state(fresh(
            "field-states",
            "[overlay]\nalign = \"left\"\n[overlay.layout]\nmargin = 10\n",
        ));
        let rows = |s: &State| -> Vec<(String, String, bool)> {
            let m = s.rows_model();
            (0..m.row_count())
                .filter_map(|i| m.row_data(i))
                .filter_map(|r| {
                    let f = r.items.row_data(0)?;
                    let last = r.items.row_data(r.items.row_count() - 1)?;
                    Some((f.label.to_string(), last.state.to_string(), last.resettable))
                })
                .collect()
        };
        s.page = pages().iter().position(|(n, _)| *n == "顯示").unwrap();
        let got = rows(&s);
        // 畫面上的標籤留著助記符的字母（「對齊(A)：」）：只比前面的名稱
        let name = |label: &str| {
            let text = t(label).to_string();
            text.split('(').next().unwrap_or("").to_string()
        };
        let of = |label: &str| {
            let want = name(label);
            got.iter()
                .find(|(l, ..)| l.starts_with(&want))
                .map(|(_, st, r)| (st.clone(), *r))
                .unwrap_or_else(|| panic!("找不到 {want}"))
        };
        assert_eq!(of("對齊(&A)："), (t("已覆寫").to_string(), true));
        assert_eq!(of("掃光(&E)："), (t("沿用樣式包").to_string(), false));
        assert_eq!(of("讀音顯示(&R)："), (String::new(), false));
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "位置與螢幕")
            .unwrap();
        let got = rows(&s);
        let margin = got
            .iter()
            .find(|(l, ..)| l.starts_with(&name("邊距(&M)：")))
            .expect("有邊距");
        assert_eq!((margin.1.as_str(), margin.2), (t("已覆寫").as_str(), true));
        // ↺：回到樣式包（或內建預設）
        let i = s.pages[s.page]
            .1
            .iter()
            .position(|f| f.path == ["overlay", "layout", "margin"])
            .unwrap();
        s.reset_row(i);
        assert!(lookup(&s.layer(), &["overlay", "layout", "margin"]).is_none());
    }

    #[test]
    fn font_page_open_state_is_remembered_by_label() {
        let dir = fresh("open-state", "");
        let mut s = state(dir.clone());
        let p = s.font_page().expect("有字型與語系頁");
        let expandable: Vec<usize> = s.pages[p]
            .1
            .iter()
            .enumerate()
            .filter(|(_, fd)| matches!(fd.kind, Kind::FontGroup | Kind::Fonts(_)))
            .map(|(i, _)| i)
            .take(2)
            .collect();
        assert_eq!(expandable.len(), 2, "組與至少一個文字種");
        s.open.extend(expandable.iter().copied());
        // 別頁的同一個位置不算（只記字型頁的可收合列）
        s.open.insert(9999);
        let labels = s.open_labels();
        assert_eq!(labels.len(), 2);
        s.save_open();
        // 重開：照標籤展開回同樣的列
        let mut back = state(dir);
        back.load_open();
        let mut got: Vec<usize> = back.open.iter().copied().collect();
        got.sort_unstable();
        assert_eq!(got, expandable);
    }

    /// 測試不查系統的字型（查的時候 Slint 會建視窗的後端，和別的測試搶）：裝了的字型當作沒有。
    fn state(dir: PathBuf) -> State {
        State {
            dir,
            pages: pages(),
            page: 0,
            draft: BTreeMap::new(),
            before_edit: None,
            changing: None,
            changed: false,
            role: "main",
            open: std::collections::BTreeSet::new(),
            installed: std::cell::OnceCell::from(Vec::new()),
            live: BTreeMap::new(),
            look_mode: false,
            skin: std::cell::RefCell::default(),
        }
    }

    /// 預覽外觀模式：畫面上的 [overlay] 是 [preview.custom]；改了寫進 [preview.custom]、不動 [overlay]；
    /// 從桌面歌詞複製＝[overlay] 的外觀整組進草稿（多出來的鍵拿掉）。
    #[cfg(kt_studio)]
    #[test]
    fn preview_look_mode_reads_and_writes_preview_custom() {
        let dir = fresh(
            "look",
            "[overlay]
align = \"left\"
mode = \"overlay\"

[preview.custom]
align = \"right\"
lines_shown = 3
",
        );
        let mut st = state(dir.clone());
        st.look_mode = true;
        let l = st.layer();
        assert_eq!(
            lookup(&l, &["overlay", "align"]),
            Some(Value::Str("right".into()))
        );
        st.set(&["overlay", "align"], Value::Str("center".into()));
        st.commit();
        let saved = file(&dir);
        assert!(saved.contains("align = \"left\""), "{saved}");
        assert!(saved.contains("align = \"center\""), "{saved}");
        st.copy_look();
        let l = st.layer();
        assert_eq!(
            lookup(&l, &["overlay", "align"]),
            Some(Value::Str("left".into()))
        );
        assert_eq!(
            lookup(&l, &["overlay", "lines_shown"]),
            None,
            "多出來的鍵拿掉"
        );
        assert_eq!(lookup(&l, &["overlay", "mode"]), None, "不是外觀的鍵不抄");
        st.revert();
        assert_eq!(
            lookup(&st.layer(), &["overlay", "align"]),
            Some(Value::Str("center".into())),
            "取消回到設定檔的"
        );
    }

    fn file(dir: &std::path::Path) -> String {
        std::fs::read_to_string(dir.join("karastella.toml")).unwrap()
    }

    /// 畫面上看到的設定：設定檔 ⊕ 草稿（沒有草稿＝設定檔）。
    fn text(st: &State) -> String {
        let cd = karastella_core::sandbox::ConfigDir::open(&st.dir, false).unwrap();
        st.effective_text(&cd).unwrap_or_else(|| file(&st.dir))
    }

    #[test]
    fn nested_keys_are_found_inside_the_open_overlay_table() {
        let dir = fresh(
            "lookup",
            "[overlay]\nalign = \"left\"\n[overlay.layout]\nmargin = 12\n",
        );
        let st = state(dir);
        let l = st.layer();
        assert_eq!(
            lookup(&l, &["overlay", "align"]),
            Some(Value::Str("left".into()))
        );
        assert_eq!(
            lookup(&l, &["overlay", "layout", "margin"]),
            Some(Value::Int(12))
        );
        assert_eq!(lookup(&l, &["overlay", "opacity"]), None);
        // 畫面上顯示現在的值（不是預設）
        let m = st.fields_model();
        use slint::Model;
        let align = (0..m.row_count())
            .filter_map(|i| m.row_data(i))
            .find(|r| r.label.as_str().starts_with("對齊"))
            .unwrap();
        assert_eq!(align.index, 1);
    }

    #[test]
    fn cancel_puts_an_existing_value_back_and_removes_a_new_one() {
        let dir = fresh("revert", "# 手寫的註解\n[overlay]\nalign = \"left\"\n");
        let mut st = state(dir.clone());
        st.set(&["overlay", "align"], Value::Str("right".into()));
        st.set(&["overlay", "lines_shown"], Value::Int(3));
        assert!(text(&st).contains("align = \"right\""));
        st.revert();
        let after = text(&st);
        assert!(after.contains("align = \"left\""), "{after}");
        assert!(!after.contains("lines_shown"), "{after}");
        assert!(after.contains("# 手寫的註解"), "{after}");
    }

    #[test]
    fn choosing_the_primary_monitor_removes_the_key_and_cancel_brings_it_back() {
        let dir = fresh(
            "monitor",
            "[overlay.layout]\nmonitor = \"DELL|U2720Q|ABC\"\n",
        );
        let mut st = state(dir.clone());
        st.page = pages()
            .iter()
            .position(|(n, _)| *n == "位置與螢幕")
            .unwrap();
        let i = st.pages[st.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::Monitor))
            .unwrap();
        st.change(i, Raw::Index(0));
        assert!(!text(&st).contains("monitor ="), "{}", text(&st));
        st.revert();
        assert!(text(&st).contains("DELL|U2720Q|ABC"), "{}", text(&st));
    }

    #[test]
    fn the_lyrics_search_order_can_be_toggled_and_moved() {
        let dir = fresh(
            "layers",
            "[discovery]\norder = [\"folder\", \"workdir\", \"embedded\"]\n",
        );
        let mut st = state(dir.clone());
        st.page = pages().iter().position(|(n, _)| *n == "歌詞探索").unwrap();
        let i = st.pages[st.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::Order))
            .unwrap();
        // 畫面上：勾選的照順序、沒勾的接在後面
        let cur = lookup(&st.layer(), &["discovery", "order"]).unwrap();
        assert_eq!(
            order_rows(&cur),
            vec![
                ("folder", true),
                ("workdir", true),
                ("embedded", true),
                ("sidecar", false)
            ]
        );
        // 關掉工作目錄（第 2 列）：其他的順序不動
        assert!(st.order_edit(i, 1, Some(false), 0));
        assert!(
            text(&st).contains("order = [\"folder\", \"embedded\"]"),
            "{}",
            text(&st)
        );
        // 把內嵌（現在第 2 列）往上移
        assert!(st.order_edit(i, 1, None, -1));
        assert!(
            text(&st).contains("order = [\"embedded\", \"folder\"]"),
            "{}",
            text(&st)
        );
        // 第一列不能再往上
        assert!(!st.order_edit(i, 0, None, -1));
        st.revert();
        assert!(
            text(&st).contains("order = [\"folder\", \"workdir\", \"embedded\"]"),
            "{}",
            text(&st)
        );
    }

    #[test]
    fn lyric_folders_are_added_once_toggled_and_removed() {
        let dir = fresh("folders", "# 註解\n");
        let mut st = state(dir.clone());
        st.page = pages().iter().position(|(n, _)| *n == "歌詞探索").unwrap();
        let i = st.pages[st.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::Folders))
            .unwrap();
        assert!(st.folders_edit(i, FolderOp::Add("D:\\歌詞".into())));
        // 同一個資料夾（大小寫不同）不重複
        assert!(!st.folders_edit(i, FolderOp::Add("d:\\歌詞".into())));
        assert!(st.folders_edit(i, FolderOp::Add("E:\\Lyrics".into())));
        assert!(st.folders_edit(i, FolderOp::Recursive(1, true)));
        let l = folders(&lookup(&st.layer(), &["discovery", "lyric_folders"]).unwrap());
        assert_eq!(
            l,
            vec![
                ("D:\\歌詞".to_string(), false),
                ("E:\\Lyrics".to_string(), true)
            ]
        );
        assert!(st.folders_edit(i, FolderOp::Remove(0)));
        let l = folders(&lookup(&st.layer(), &["discovery", "lyric_folders"]).unwrap());
        assert_eq!(l, vec![("E:\\Lyrics".to_string(), true)]);
        // 取消：原本沒有這個鍵 → 拿掉
        st.revert();
        assert!(!text(&st).contains("lyric_folders"), "{}", text(&st));
    }

    #[test]
    fn the_custom_hint_text_is_cut_at_the_limit() {
        let dir = fresh("hint", "");
        let mut st = state(dir.clone());
        let i = st.pages[0]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::Text(..)))
            .unwrap();
        st.change(i, Raw::Text("あ".repeat(60)));
        let v = lookup(&st.layer(), &["overlay", "interlude_hint_text"]).unwrap();
        assert_eq!(
            v,
            Value::Str("あ".repeat(karastella_view::shown::CUSTOM_MAX))
        );
        // 間奏提示的選項字照 InterludeHint 的情境（測試裡沒有翻譯，照原文）
        assert_eq!(t_ctx("InterludeHint|♪").as_str(), "♪");
    }

    #[test]
    fn the_general_page_shows_where_settings_live_and_clears_the_records() {
        let dir = fresh(
            "general",
            "[general]\nui_language = \"ja\"\nworkdir = \"D:/songs\"\n",
        );
        let mut s = state(dir.clone());
        s.page = pages().iter().position(|(n, _)| *n == "一般").unwrap();
        let layer = s.layer();
        assert!(info_text(&dir, &layer, "location").ends_with("karastella.toml"));
        assert_eq!(info_text(&dir, &layer, "language"), "日本語");
        assert_eq!(info_text(&dir, &layer, "workdir"), "D:/songs");
        // 記住的紀錄：放一筆，清除後是空的；設定檔沒有被動到
        let rec = dir.join("records");
        std::fs::create_dir_all(&rec).unwrap();
        let before = file(&dir);
        let cd = karastella_core::sandbox::ConfigDir::open(&dir, false).unwrap();
        let mut key = serde_json::Map::new();
        key.insert("audio".into(), serde_json::json!("D:/songs/a.flac"));
        let mut val = serde_json::Map::new();
        val.insert("lyrics".into(), serde_json::json!("D:/songs/a.lrc"));
        karastella_core::settings::files::put_record(
            &cd,
            karastella_core::settings::files::RecordKind::Audio,
            key,
            val,
            std::time::SystemTime::now(),
        )
        .unwrap();
        let n = |cd: &karastella_core::sandbox::ConfigDir| {
            karastella_core::settings::files::load_records(
                cd,
                karastella_core::settings::files::RecordKind::Audio,
            )
            .entries
            .len()
        };
        assert_eq!(n(&cd), 1);
        let i = s.pages[s.page]
            .1
            .iter()
            .position(|fd| matches!(fd.kind, Kind::Clear("audio", _)))
            .unwrap();
        assert_eq!(s.clear(i).unwrap(), t("已清除。"));
        assert_eq!(n(&cd), 0);
        assert_eq!(file(&dir), before);
        // 不是清除的欄位：不做事
        assert!(s.clear(0).is_none());
    }

    #[test]
    fn role_sizes_follow_the_main_size_until_set_and_colors_need_the_hex_form() {
        let dir = fresh("roles", "[overlay.fonts.main]\nsize = 60\n");
        let mut s = state(dir.clone());
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        let find = |s: &State, path: &[&str]| {
            s.pages[s.page]
                .1
                .iter()
                .position(|fd| fd.path == path)
                .unwrap()
        };
        let value = |s: &State, i: usize| {
            use slint::Model;
            s.fields_model().row_data(i).unwrap()
        };
        // 振假名沒設：主歌詞 60 的一半
        let ruby = find(&s, &["overlay", "fonts", "ruby", "size"]);
        assert_eq!(value(&s, ruby).value, 30);
        // 同時歌詞的字重沒設：跟著主歌詞（主歌詞也沒設＝預設字型風格（明體包）的 900，PV-413）
        let w = find(&s, &["overlay", "fonts", "simultaneous", "weight"]);
        assert_eq!(value(&s, w).index, 8);
        s.change(w, Raw::Index(6));
        assert!(text(&s).contains("weight = 700"), "{}", text(&s));
        s.change(ruby, Raw::Int(28));
        assert!(text(&s).contains("size = 28"), "{}", text(&s));
        // 顏色：打到一半不存，格式對了才存，清空拿掉
        let c = find(&s, &["overlay", "sweep_colors", "sung"]);
        s.change(c, Raw::Text("#12".into()));
        assert!(!text(&s).contains("sung"));
        s.change(c, Raw::Text("#12AB34".into()));
        assert!(text(&s).contains("\"#12ab34\""), "{}", text(&s));
        assert_eq!(value(&s, c).text, "#12ab34");
        s.change(c, Raw::Text(String::new()));
        assert!(!text(&s).contains("#12ab34"));
        // 取消：全部回到原樣（主歌詞的 60 還在）
        s.revert();
        let back = text(&s);
        assert!(
            back.contains("size = 60") && !back.contains("weight") && !back.contains("size = 28"),
            "{back}"
        );
    }

    /// 字型風格（Qt 版同一列）：沒設過時照裝了的字型包、逐文字系統的清單只在「自訂」時出現；改成自訂從剛才那個風格的
    /// 清單開始；動了清單就是自訂；換回來清單留著、取消全部還原。
    #[test]
    fn the_font_style_row_switches_the_default_fonts() {
        use karastella_view::fonts::Style;
        let dir = fresh("font-style", "[overlay]\nfont_scale = 100\n");
        let mut s = state(dir);
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        let at = |s: &State, want: fn(&Kind) -> bool| {
            s.pages[s.page]
                .1
                .iter()
                .position(|fd| want(&fd.kind))
                .unwrap()
        };
        let style = at(&s, |k| matches!(k, Kind::FontStyle));
        let ja = at(&s, |k| matches!(k, Kind::Fonts("ja")));
        let shows = |s: &State, want: fn(&Kind) -> bool| {
            let page = &s.pages[s.page].1;
            s.row_layout()
                .iter()
                .flat_map(|(_, v)| v)
                .any(|&i| want(&page[i].kind))
        };
        // 沒設過：明體（測試不知道裝了什麼字型包，照預設）；清單不出現，風格與「管理字型…」在同一列
        assert_eq!(style_now(&s.layer()), Style::Mincho);
        assert!(!shows(&s, |k| matches!(k, Kind::FontGroup)));
        let row = s
            .row_layout()
            .into_iter()
            .find(|(_, v)| v.contains(&style))
            .unwrap()
            .1;
        assert_eq!(row.len(), usize::from(cfg!(windows)) + 1);
        let pick = |s: &mut State, id: &str| {
            let k = style_choices(style_now(&s.layer()))
                .iter()
                .position(|(_, x, _)| *x == id)
                .unwrap();
            s.change(style, Raw::Index(k));
        };
        // 改成自訂：從明體的清單開始、展開清單
        pick(&mut s, "custom");
        assert_eq!(style_now(&s.layer()), Style::Custom);
        assert_eq!(
            font_list(&s.layer(), "ja"),
            (
                karastella_view::fonts::style_families(
                    Style::Mincho,
                    karastella_core::fontrun::Font::Ja
                ),
                true
            )
        );
        assert!(!font_list(&s.layer(), "other").1, "沒有預設的那種不寫");
        assert!(shows(&s, |k| matches!(k, Kind::Fonts("ja"))));
        // 換成系統字型：清單留著、不出現
        pick(&mut s, "system");
        assert_eq!(style_now(&s.layer()), Style::System);
        assert!(font_list(&s.layer(), "ja").1);
        assert!(!shows(&s, |k| matches!(k, Kind::FontGroup)));
        // 動了清單＝自訂；全部重設之後還是自訂（不會跳回明體）
        assert!(s.fonts_edit(ja, FontOp::Remove(0)));
        assert_eq!(style_now(&s.layer()), Style::Custom);
        for (i, _) in FONT_MAPS.iter().enumerate() {
            assert!(s.fonts_edit(ja + i, FontOp::Reset));
        }
        assert!(!font_list(&s.layer(), "ja").1);
        assert_eq!(style_now(&s.layer()), Style::Custom);
        // 取消：回到沒設過
        s.revert();
        assert_eq!(style_now(&s.layer()), Style::Mincho);
        // 黑體沒有黑體包時不列；已經選了的照樣列
        assert!(
            !style_choices(Style::Mincho)
                .iter()
                .any(|(x, ..)| *x == Style::Gothic)
        );
        assert!(
            style_choices(Style::Gothic)
                .iter()
                .any(|(x, ..)| *x == Style::Gothic)
        );
    }

    #[test]
    fn the_font_list_starts_from_the_defaults_and_reset_removes_the_key() {
        let dir = fresh("fonts", "[overlay]\nfont_scale = 100\n");
        let mut s = state(dir.clone());
        s.installed =
            std::cell::OnceCell::from(vec!["Noto Sans JP".to_string(), "Yu Gothic UI".to_string()]);
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        let ja = s.pages[s.page]
            .1
            .iter()
            .position(|fd| matches!(fd.kind, Kind::Fonts("ja")))
            .unwrap();
        // 沒設：內建預設（Noto Sans JP → Yu Gothic UI → Meiryo）
        let (list, mine) = font_list(&s.layer(), "ja");
        assert_eq!(list, ["Noto Sans JP", "Yu Gothic UI", "Meiryo"]);
        assert!(!mine);
        // 把 Meiryo 移到最前面：寫成清單
        assert!(s.fonts_edit(ja, FontOp::Move(2, -1)));
        assert!(s.fonts_edit(ja, FontOp::Move(1, -1)));
        let (list, mine) = font_list(&s.layer(), "ja");
        assert_eq!(list, ["Meiryo", "Noto Sans JP", "Yu Gothic UI"]);
        assert!(mine);
        // 加一個、重複的不加、移除一個
        assert!(s.fonts_edit(ja, FontOp::Add("BIZ UDGothic".into())));
        assert!(!s.fonts_edit(ja, FontOp::Add("Meiryo".into())));
        assert!(s.fonts_edit(ja, FontOp::Remove(1)));
        assert_eq!(
            font_list(&s.layer(), "ja").0,
            ["Meiryo", "Yu Gothic UI", "BIZ UDGothic"]
        );
        // 邊界外不動
        assert!(!s.fonts_edit(ja, FontOp::Move(0, -1)));
        assert!(!s.fonts_edit(ja, FontOp::Remove(9)));
        // 畫面：沒裝的標出來
        {
            use slint::Model;
            let row = s.fields_model().row_data(ja).unwrap();
            assert_eq!(row.kind, 11);
            assert!(
                row.folders
                    .row_data(0)
                    .unwrap()
                    .path
                    .contains(t("（沒有安裝）").as_str())
            );
            assert_eq!(row.folders.row_data(1).unwrap().path, "Yu Gothic UI");
        }
        // 重設為預設：拿掉這個鍵；取消回到原樣
        assert!(s.fonts_edit(ja, FontOp::Reset));
        assert!(!font_list(&s.layer(), "ja").1);
        s.revert();
        // 核心的設定模組會補 settings_version、留下空的表頭（和 Qt 版同一套）：比內容不比字
        let back = s.layer();
        assert!(
            lookup(&back, &["overlay", "script_font_map", "ja"]).is_none(),
            "{}",
            text(&s)
        );
        assert_eq!(
            lookup(&back, &["overlay", "font_scale"]),
            Some(Value::Int(100))
        );
    }

    #[test]
    fn a_role_color_shows_what_is_used_until_set() {
        let dir = fresh(
            "rolecolor",
            "[overlay.sweep_colors]\nunsung = \"#eeeeee\"\n",
        );
        let mut s = state(dir.clone());
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        let find = |s: &State, path: &[&str]| {
            s.pages[s.page]
                .1
                .iter()
                .position(|fd| fd.path == path)
                .unwrap()
        };
        let row = |s: &State, i: usize| {
            use slint::Model;
            s.fields_model().row_data(i).unwrap()
        };
        let main = find(&s, &["overlay", "fonts", "main", "color"]);
        let sim = find(&s, &["overlay", "fonts", "simultaneous", "color"]);
        // 沒設：未唱色
        assert_eq!(row(&s, main).suffix, "#eeeeee");
        assert!(row(&s, main).text.is_empty());
        // 主歌詞設了：同時歌詞跟著主歌詞
        s.change(main, Raw::Text("#ff8800".into()));
        assert_eq!(row(&s, main).text, "#ff8800");
        assert_eq!(row(&s, sim).suffix, "#ff8800");
        // 字距
        let sp = find(&s, &["overlay", "fonts", "ruby", "letter_spacing"]);
        assert_eq!(row(&s, sp).value, 0);
        s.change(sp, Raw::Int(500));
        assert!(text(&s).contains("letter_spacing = 100"), "{}", text(&s));
        s.revert();
        let back = s.layer();
        assert!(lookup(&back, &["overlay", "fonts", "main", "color"]).is_none());
        assert!(lookup(&back, &["overlay", "fonts", "ruby", "letter_spacing"]).is_none());
    }

    #[test]
    fn outline_and_shadow_switch_on_with_the_color_in_use_and_off_with_an_empty_value() {
        let dir = fresh("outline", "[overlay]\nfont_scale = 100\n");
        let mut s = state(dir.clone());
        s.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        let find = |s: &State, path: &[&str]| {
            s.pages[s.page]
                .1
                .iter()
                .position(|fd| fd.path == path)
                .unwrap()
        };
        let row = |s: &State, i: usize| {
            use slint::Model;
            s.fields_model().row_data(i).unwrap()
        };
        let o = find(&s, &["overlay", "fonts", "main", "outline"]);
        let sh = find(&s, &["overlay", "fonts", "main", "shadow"]);
        // 預設：外框開（#202020）、陰影關
        assert!(row(&s, o).checked);
        assert_eq!(row(&s, o).suffix, "#202020");
        assert!(!row(&s, sh).checked);
        // 關掉外框＝寫空字串；打開陰影＝寫預設色
        s.change(o, Raw::Bool(false));
        assert!(text(&s).contains("outline = \"\""), "{}", text(&s));
        assert!(!row(&s, o).checked);
        s.change(sh, Raw::Bool(true));
        assert!(text(&s).contains("shadow = \"#000000\""), "{}", text(&s));
        assert!(row(&s, sh).checked);
        // 陰影的位移：沒設時是實際用的值
        let dx = find(&s, &["overlay", "fonts", "main", "shadow_dx"]);
        assert_eq!(row(&s, dx).value, 2);
        s.change(dx, Raw::Int(99));
        assert!(text(&s).contains("shadow_dx = 20"), "{}", text(&s));
        // 同時歌詞沒設：跟著主歌詞（外框關、陰影開）
        let so = find(&s, &["overlay", "fonts", "simultaneous", "outline"]);
        assert!(!row(&s, so).checked);
        s.revert();
        let back = s.layer();
        assert!(
            lookup(&back, &["overlay", "fonts", "main"])
                .is_none_or(|v| matches!(v, Value::Table(t) if t.is_empty()))
        );
    }

    #[test]
    fn the_skin_page_lists_builtins_and_none_removes_the_key() {
        let dir = fresh("skin", "[overlay]\nfont_scale = 100\n");
        let mut s = state(dir.clone());
        s.page = pages().iter().position(|(n, _)| *n == "樣式包").unwrap();
        let ids = skin_ids(&s.layer());
        assert_eq!(
            ids[..3],
            ["", "builtin:ktv-classic", "builtin:minimal-window"]
        );
        // 選「簡約視窗」：寫代號；選「不用」：拿掉
        s.change(0, Raw::Index(2));
        assert!(
            text(&s).contains("skin = \"builtin:minimal-window\""),
            "{}",
            text(&s)
        );
        {
            use slint::Model;
            assert_eq!(s.fields_model().row_data(0).unwrap().index, 2);
        }
        s.change(0, Raw::Index(0));
        assert!(lookup(&s.layer(), &["overlay", "skin"]).is_none());
        // 設定裡寫了認不得的：也列出來（可以選回），代號 → 資料夾找不到
        let dir2 = fresh("skin2", "[overlay]\nskin = \"gone\"\n");
        let s2 = state(dir2);
        assert_eq!(skin_ids(&s2.layer()).last().unwrap(), "gone");
        assert!(crate::skin_dir("gone", Some(&s2.layer())).is_none());
        assert!(crate::skin_dir("../x", Some(&s2.layer())).is_none());
        assert!(crate::skin_dir("builtin:nope", None).is_none());
        // 內建的資料夾找得到（照目前資料夾或執行檔往上找）
        assert!(crate::skin_dir("builtin:ktv-classic", None).is_some());
    }

    #[test]
    fn the_skin_page_lists_your_overrides_and_resets_them_in_the_draft() {
        // 你的覆寫：掃光配色、角色、版面；位置與熱鍵不算
        let dir = fresh(
            "overrides",
            "[overlay]\nfont_scale = 100\nsweep_colors = { sung = \"#ff0000\" }\n\
             [overlay.fonts.main]\nsize = 60\n[overlay.layout]\nmargin = 10\n",
        );
        let before = file(&dir);
        let mut s = state(dir.clone());
        s.page = pages().iter().position(|(n, _)| *n == "樣式包").unwrap();
        let shown: Vec<String> = overrides(&s.layer())
            .into_iter()
            .map(|x| x.join("."))
            .collect();
        assert_eq!(
            shown,
            [
                "overlay.sweep_colors.sung",
                "overlay.fonts.main.size",
                "overlay.layout.margin"
            ]
        );
        // 總覽：樣式包能設定的每一欄都列，你設過的三項在最前面（照各頁的順序）、其餘標「沿用樣式包」
        let own = s.layer();
        let all = s.overview(&own, &s.shown_layer(&own));
        assert!(all.len() > 50, "{}", all.len());
        let first: Vec<String> = all
            .iter()
            .take(4)
            .map(|(p, o)| format!("{} {} {}", p.join("."), o.b, o.mine))
            .collect();
        assert_eq!(
            first[..3],
            [
                "overlay.fonts.main.size 60 px true",
                "overlay.sweep_colors.sung #ff0000 true",
                "overlay.layout.margin 10 px true",
            ]
        );
        assert!(first[3].ends_with("false"), "{first:?}");
        assert!(
            all[3..]
                .iter()
                .all(|(_, o)| o.c == t("沿用樣式包") || o.c == t("跟隨主歌詞"))
        );
        // 沒有樣式包：同時歌詞的大小照比例，不寫「跟著主歌詞」
        let size = all
            .iter()
            .find(|(p, _)| p.join(".") == "overlay.fonts.simultaneous.size")
            .expect("有同時歌詞的大小");
        assert_eq!(size.1.c, t("沿用樣式包"));
        // 沒覆寫過的那一列按 ↺ 不做事
        assert!(!s.override_reset(Some(10)));
        // ↺ 拿掉第一項（只在草稿；設定檔不動）
        assert!(s.override_reset(Some(0)));
        assert!(lookup(&s.layer(), &["overlay", "fonts", "main", "size"]).is_none());
        assert_eq!(overrides(&s.layer()).len(), 2);
        assert_eq!(file(&dir), before);
        // 全部改回：清單空了、按鈕停用；字級不是樣式包的欄位，留著
        assert!(s.override_reset(None));
        assert!(overrides(&s.layer()).is_empty());
        assert!(text(&s).contains("font_scale = 100"));
        {
            use slint::Model;
            let i = s.pages[s.page]
                .1
                .iter()
                .position(|f| matches!(f.kind, Kind::ResetOverrides))
                .unwrap();
            assert!(!s.fields_model().row_data(i).unwrap().enabled);
        }
        // 取消：設定檔照舊（三項都在）
        s.revert();
        assert_eq!(overrides(&s.layer()).len(), 3);
        // 再全部改回、確定：寫進設定檔
        assert!(s.override_reset(None));
        s.commit();
        assert!(overrides(&state(dir.clone()).layer()).is_empty());
        assert!(file(&dir).contains("font_scale = 100"));
    }

    #[test]
    fn open_folder_is_only_for_your_own_skin_that_still_exists() {
        // 工作目錄在設定資料夾裡（測試用）；你的樣式包 skins/mine
        let dir = fresh("skinfolder", "");
        let wd = dir.join("wd");
        std::fs::create_dir_all(wd.join("skins").join("mine")).unwrap();
        std::fs::write(wd.join("skins").join("mine").join("skin.toml"), "").unwrap();
        let wd_s = wd.display().to_string().replace('\\', "/");
        std::fs::write(
            dir.join("karastella.toml"),
            format!("[general]\nworkdir = \"{wd_s}\"\n[overlay]\nskin = \"mine\"\n"),
        )
        .unwrap();
        let mut s = state(dir.clone());
        s.page = pages().iter().position(|(n, _)| *n == "樣式包").unwrap();
        let i = s.pages[s.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::SkinFolder))
            .unwrap();
        let enabled = |s: &State| {
            use slint::Model;
            s.fields_model().row_data(i).unwrap().enabled
        };
        assert_eq!(
            skin_user_folder(&s.layer()).map(|p| p.ends_with("mine")),
            Some(true)
        );
        assert!(enabled(&s));
        // 測試時不開檔案總管：不顯示錯誤（只印出路徑）
        crate::NO_SHELL_OPEN.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(s.skin_open_folder(), "");
        // 內建的：停用
        let k = ids_index(&s, "builtin:ktv-classic");
        s.change(0, Raw::Index(k));
        assert!(skin_user_folder(&s.layer()).is_none());
        assert!(!enabled(&s));
        // 不用樣式包：停用
        s.change(0, Raw::Index(0));
        assert!(!enabled(&s));
        // 資料夾被拿掉了：停用
        s.revert();
        assert!(enabled(&s));
        std::fs::remove_dir_all(wd.join("skins").join("mine")).unwrap();
        assert!(!enabled(&s));
        assert_eq!(s.skin_open_folder(), "");
    }

    fn ids_index(s: &State, id: &str) -> usize {
        skin_ids(&s.layer()).iter().position(|x| x == id).unwrap()
    }

    #[test]
    fn skin_folder_names_are_cleaned_like_the_qt_version() {
        assert_eq!(skin_folder_name("我的樣式"), "我的樣式");
        assert_eq!(skin_folder_name("..a/b:c. "), "abc");
        assert_eq!(skin_folder_name("CON"), "_CON");
        assert_eq!(skin_folder_name("com1.x"), "_com1.x");
        assert_eq!(skin_folder_name("a~b"), "a-b");
        assert_eq!(skin_folder_name("..."), "skin");
        assert_eq!(skin_folder_name(&"x".repeat(80)).chars().count(), 64);
    }

    #[test]
    fn importing_and_deleting_a_skin_goes_through_the_sandbox() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("settings-ui")
            .join("skin-io");
        let _ = std::fs::remove_dir_all(&root);
        let wd = root.join("work");
        std::fs::create_dir_all(&wd).unwrap();
        let wd_text = wd.display().to_string().replace('\\', "/");
        let dir = fresh(
            "skin-io-config",
            &format!("[general]\nworkdir = \"{wd_text}\"\n"),
        );
        let mut s = state(dir.clone());
        s.page = pages().iter().position(|(n, _)| *n == "樣式包").unwrap();
        // 匯入內建的「簡約視窗」當來源（唯讀；複製到工作目錄的 skins/）
        let src = crate::skin_dir("builtin:minimal-window", None).unwrap();
        // 先驗證（列出名稱、幾個檔、大小；什麼都還沒複製），再匯入
        let (text, taken) = s.skin_check(&src).unwrap();
        assert!(text.contains('\n') && !taken, "{text}");
        assert!(!wd.join("skins").exists());
        let shown = s.skin_import(&src, false);
        assert!(
            wd.join("skins")
                .join("minimal-window")
                .join("skin.toml")
                .is_file(),
            "{shown}"
        );
        assert!(skin_ids(&s.layer()).contains(&"minimal-window".to_string()));
        // 同名的再匯入一次：不匯入
        assert!(s.skin_check(&src).unwrap().1, "同名的要問");
        let again = s.skin_import(&src, false);
        assert!(again.contains("minimal-window"), "{again}");
        // 按了「取代」：換掉同名的
        let mark = wd.join("skins").join("minimal-window").join("old.txt");
        std::fs::write(&mark, "x").unwrap();
        s.skin_import(&src, true);
        assert!(!mark.exists(), "整個資料夾換成新的");
        // 不是樣式包的資料夾：一個檔都不複製
        let bad = root.join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        let why = s.skin_check(&bad).unwrap_err();
        assert!(!why.is_empty() && !why.contains("skin.rejected"), "{why}");
        let _ = s.skin_import(&bad, false);
        assert!(!wd.join("skins").join("bad").exists());
        // 選它、刪除：資料夾沒了、設定拿掉
        let k = skin_ids(&s.layer())
            .iter()
            .position(|x| x == "minimal-window")
            .unwrap();
        s.change(0, Raw::Index(k));
        let del = s.pages[s.page]
            .1
            .iter()
            .position(|f| matches!(f.kind, Kind::SkinDelete))
            .unwrap();
        assert!(s.clear(del).is_some());
        assert!(!wd.join("skins").join("minimal-window").exists());
        assert!(lookup(&s.layer(), &["overlay", "skin"]).is_none());
        // 內建的不能刪：刪除鈕停用
        s.change(0, Raw::Index(1));
        {
            use slint::Model;
            assert!(!s.fields_model().row_data(del).unwrap().enabled);
        }
    }

    #[test]
    fn hotkey_text_is_built_from_the_modifiers_and_the_key() {
        use slint::platform::Key;
        assert_eq!(
            hotkey_text("l", true, true, false, false).as_deref(),
            Some("Ctrl+Alt+L")
        );
        let f5: SharedString = Key::F5.into();
        assert_eq!(
            hotkey_text(&f5, false, false, false, false).as_deref(),
            Some("F5")
        );
        let left: SharedString = Key::LeftArrow.into();
        assert_eq!(
            hotkey_text(&left, false, false, true, true).as_deref(),
            Some("Shift+Meta+Left")
        );
        assert_eq!(hotkey_text("é", true, false, false, false), None);
    }

    #[test]
    fn an_invalid_hotkey_is_not_saved_and_clear_removes_it() {
        let dir = fresh("hotkey", "[overlay.hotkeys]\nvisible = \"Ctrl+Alt+V\"\n");
        let mut st = state(dir.clone());
        st.page = pages().iter().position(|(n, _)| *n == "熱鍵").unwrap();
        // 單一個字母沒有修飾鍵：不能當熱鍵、不存
        let shown = st.hotkey(0, Some("L".into())).unwrap();
        assert_eq!(shown.as_str(), "此按鍵無法作為熱鍵");
        assert!(text(&st).contains("Ctrl+Alt+V"));
        st.hotkey(0, Some("Ctrl+Shift+K".into()));
        assert!(text(&st).contains("Ctrl+Shift+K"));
        st.hotkey(0, None);
        assert!(!text(&st).contains("visible ="), "{}", text(&st));
        // 取消：回到原本的 Ctrl+Alt+V
        st.revert();
        assert!(text(&st).contains("Ctrl+Alt+V"), "{}", text(&st));
    }

    #[test]
    fn changes_stay_in_the_draft_until_ok_and_cancel_leaves_the_file_untouched() {
        let dir = fresh("draft", "# 手寫的註解\n[overlay]\nalign = \"left\"\n");
        let before = std::fs::read(dir.join("karastella.toml")).unwrap();
        let mut st = state(dir.clone());
        st.set(&["overlay", "align"], Value::Str("right".into()));
        st.put(&["overlay", "opacity"], Some(Value::Int(80)));
        // 畫面上（與桌面歌詞即時套用的）是新的；設定檔一個位元組都沒動
        assert!(text(&st).contains("align = \"right\""));
        assert!(st.changed);
        assert_eq!(std::fs::read(dir.join("karastella.toml")).unwrap(), before);
        // 不合鍵一覽的不進草稿（[general] 有型別；[overlay] 是開放表）
        st.put(&["general", "ui_language"], Some(Value::Int(5)));
        assert!(!text(&st).contains("ui_language"), "{}", text(&st));
        assert!(text(&st).contains("opacity = 80"), "{}", text(&st));
        // 取消：丟掉草稿，設定檔照舊
        st.revert();
        assert_eq!(std::fs::read(dir.join("karastella.toml")).unwrap(), before);
        assert!(st.draft.is_empty());
        // 確定：一次寫進去，手寫的註解還在
        st.set(&["overlay", "align"], Value::Str("right".into()));
        st.commit();
        let after = file(&dir);
        assert!(after.contains("align = \"right\""), "{after}");
        assert!(after.contains("# 手寫的註解"), "{after}");
        assert!(st.draft.is_empty());
    }

    /// 編輯中按返回：同一格先前改過的留著，只退這一次；原本沒有設過的不會變成「已覆寫」；別格的不動。
    #[test]
    fn leaving_an_edit_restores_only_that_field() {
        let mut st = state(fresh("edit-undo", ""));
        assert!(!st.edit_undo(), "沒有在編輯");
        let ints: Vec<usize> = (0..st.pages[st.page].1.len())
            .filter(|&i| matches!(st.pages[st.page].1[i].kind, Kind::Int(..)))
            .collect();
        let (a, b) = match ints[..] {
            [a, b, ..] => (a, b),
            _ => {
                // 這一頁沒有兩個數字：換到有的那一頁
                let p = (0..st.pages.len())
                    .find(|&p| {
                        st.pages[p]
                            .1
                            .iter()
                            .filter(|f| matches!(f.kind, Kind::Int(..)))
                            .count()
                            > 1
                    })
                    .unwrap();
                st.page = p;
                let v: Vec<usize> = (0..st.pages[p].1.len())
                    .filter(|&i| matches!(st.pages[p].1[i].kind, Kind::Int(..)))
                    .collect();
                (v[0], v[1])
            }
        };
        let low = |st: &State, i: usize| match st.pages[st.page].1[i].kind {
            Kind::Int(lo, ..) => lo,
            _ => unreachable!(),
        };
        // 第一次編輯：收下
        st.edit_begin(a, None);
        st.change(a, Raw::Int(low(&st, a) + 1));
        let kept = st.draft.clone();
        assert_eq!(kept.len(), 1);
        // 第二次編輯途中，手指改了別格；返回只退這一格、退到第一次收下的值
        st.edit_begin(a, None);
        st.change(a, Raw::Int(low(&st, a) + 2));
        st.change(b, Raw::Int(low(&st, b) + 1));
        st.changed = false;
        assert!(st.edit_undo() && st.changed);
        assert_eq!(st.draft.len(), 2);
        assert!(kept.iter().all(|(k, v)| st.draft.get(k) == Some(v)));
        assert!(!st.edit_undo(), "只退一次");
        // 原本沒有設過的：退掉後草稿裡沒有這一格
        st.draft.clear();
        st.edit_begin(b, None);
        st.change(b, Raw::Int(low(&st, b) + 1));
        assert!(st.edit_undo() && st.draft.is_empty());
    }

    /// 遙控器改演唱者甲的顏色、途中用手指改了乙：按返回只還原甲（整張表是同一個鍵）。
    #[test]
    fn leaving_a_singer_color_keeps_the_other_singers() {
        let mut st = state(fresh(
            "singer-undo",
            "[overlay.singer_colors]\n\"a\" = \"#111111\"\n\"b\" = \"#222222\"\n",
        ));
        let (p, i) = (0..st.pages.len())
            .find_map(|p| {
                let f = &st.pages[p].1;
                let i = f
                    .iter()
                    .position(|f| matches!(f.kind, Kind::SingerColors))?;
                Some((p, i))
            })
            .unwrap();
        st.page = p;
        let path = st.pages[p].1[i].path;
        let colors = |st: &State| -> Vec<String> {
            let rows = singer_rows(&lookup(&st.layer(), path).unwrap());
            rows.into_iter().map(|(n, c)| n + &c).collect()
        };
        let color = |st: &mut State, k: usize, c: &str| {
            st.singers_edit(i, SingerOp::Color(k, c.into()));
        };
        st.edit_begin(i, Some(0));
        color(&mut st, 0, "#aaaaaa");
        color(&mut st, 1, "#bbbbbb");
        color(&mut st, 0, "#cccccc");
        assert!(st.edit_undo());
        assert_eq!(colors(&st), ["a#111111", "b#bbbbbb"]);
        // 只改了那一位：整格放回編輯前（乙先前改過的留著）
        let kept = st.draft.clone();
        st.edit_begin(i, Some(0));
        color(&mut st, 0, "#dddddd");
        assert!(st.edit_undo());
        assert_eq!(st.draft, kept);
        // 原本沒有改過的：草稿回到空的
        st.draft.clear();
        st.edit_begin(i, Some(1));
        color(&mut st, 1, "#eeeeee");
        assert!(st.edit_undo() && st.draft.is_empty());
        // 編輯途中移除了那一位：其他的照樣留著，不會把他加回來
        st.edit_begin(i, Some(0));
        color(&mut st, 0, "#aaaaaa");
        st.singers_edit(i, SingerOp::Remove(0));
        assert!(st.edit_undo());
        assert_eq!(colors(&st), ["b#222222"]);
    }

    #[test]
    fn labels_show_only_reachable_mnemonics_and_the_font_page_shows_one_role() {
        assert_eq!(plain("大小(&Z)："), "大小：");
        assert_eq!(plain("サイズ(&Z):"), "サイズ:");
        assert_eq!(plain("Si&ze:"), "Size:");
        assert_eq!(plain("（括號）(說明)"), "（括號）(說明)");
        let dir = fresh("labels", "");
        let mut st = state(dir);
        use slint::Model;
        for p in 0..st.pages.len() {
            st.page = p;
            let m = st.fields_model();
            for i in 0..m.row_count() {
                let f = m.row_data(i).unwrap();
                let l = f.label.to_string();
                assert!(!l.contains('&'), "第 {p} 頁：{l}");
                // 「(X)」只出現在接了 Alt＋字母的欄位，而且就是那個字母（PV-443）
                let cs: Vec<char> = l.chars().collect();
                for w in cs.windows(3) {
                    if w[0] == '(' && w[1].is_ascii_alphanumeric() && w[2] == ')' {
                        assert_eq!(f.mn.as_str(), w[1].to_string(), "第 {p} 頁：{l}");
                    }
                }
            }
        }
        // 「字型與語系」頁：只放選到的角色的欄位；字型表收合時不放字型清單
        st.page = pages()
            .iter()
            .position(|(n, _)| *n == "字型與語系")
            .unwrap();
        st.set(&["overlay", "font_style"], Value::Str("custom".to_string()));
        let ids: Vec<usize> = st.row_layout().into_iter().flat_map(|(_, v)| v).collect();
        let page = &st.pages[st.page].1;
        assert!(
            ids.iter()
                .all(|&i| role_of(&page[i].kind).is_none_or(|r| r == "main"))
        );
        assert!(!ids.iter().any(|&i| matches!(page[i].kind, Kind::Fonts(_))));
        // 讀音大小只有演唱者名牌有
        assert!(!ids.iter().any(|&i| matches!(page[i].kind, Kind::PlateRuby)));
        st.role = "singer";
        let ids: Vec<usize> = st.row_layout().into_iter().flat_map(|(_, v)| v).collect();
        let page = &st.pages[st.page].1;
        assert!(ids.iter().any(|&i| matches!(page[i].kind, Kind::PlateRuby)));
        st.role = "ruby";
        let g = page
            .iter()
            .position(|fd| matches!(fd.kind, Kind::FontGroup))
            .unwrap();
        st.open.insert(g);
        let ids: Vec<usize> = st.row_layout().into_iter().flat_map(|(_, v)| v).collect();
        let page = &st.pages[st.page].1;
        assert!(ids.iter().any(|&i| role_of(&page[i].kind) == Some("ruby")));
        assert_eq!(
            ids.iter()
                .filter(|&&i| matches!(page[i].kind, Kind::Fonts(_)))
                .count(),
            6
        );
        // 同一列：大小｜字重
        let row = st
            .row_layout()
            .into_iter()
            .find(|(_, v)| v.iter().any(|&i| matches!(page[i].kind, Kind::Size(_))))
            .unwrap()
            .1;
        assert!(matches!(page[row[1]].kind, Kind::Weight(_)));
        // ↺：拿掉這一列的覆寫
        st.set(&["overlay", "fonts", "ruby", "size"], Value::Int(30));
        st.reset_row(row[0]);
        assert_eq!(
            st.draft.get(&vec![
                "overlay".to_string(),
                "fonts".into(),
                "ruby".into(),
                "size".into()
            ]),
            Some(&None)
        );
    }
}
