//! 平板的設定頁（`ui/tablet_settings.slint`）。Android 沒有桌面版那種另開的設定視窗（只能有一個視窗），
//! 這一頁和桌面歌詞、打點畫面在同一個視窗裡切換。
//!
//! 只放顯示相關、觸控好按的欄位（暫定 PV-303）；鍵、值域、預設和桌面設定畫面（`settings_ui.rs` 的「顯示」「字型與語系」頁）
//! 一樣，所以同一個設定檔兩邊通用。按了什麼就經核心的設定模組（`ConfigDir` → `store::save`，保留手寫的樣子）寫進設定檔；
//! 示範程式本來就每秒看設定檔、改了即時套用，這裡不必另外通知。
//!
//! 欄位表、讀目前的值、「按了什麼 → 設定的變更」和平台無關（單元測試在 Windows 跑）；Slint 的接線在 [`wire`]（只在 Android）。

use karastella_core::settings::edit::Change;
use karastella_core::settings::{Layer, Value};

/// 欄位的種類。
#[derive(Clone, Debug)]
pub(crate) enum Kind {
    /// 選一個：（存的值, 選項的原文〔LyricsSettings 情境〕）
    Choice(Vec<(Value, &'static str)>),
    Toggle,
    /// 整數步進：最小、最大、一步、單位
    Step(i64, i64, i64, &'static str),
    /// 色塊（第一個是預設色）
    Colors(&'static [&'static str]),
    /// 按鈕列（按鈕的原文〔TapTablet 情境〕）；值顯示成一行字（例：歌詞資料夾的名稱）。按了不改設定，由接線處理
    Action(&'static [&'static str]),
    /// 一種文字的字型（文字的代號是設定鍵 `[overlay.script_font_map]` 的最後一段）：「系統預設」＋候選字型家族（執行時給）；存成只有一個字型家族的清單
    Font,
    /// 秒的步進，存成毫秒（同桌面歌詞設定的 SecondsMs）：最小秒、最大秒、一步幾秒、單位（LyricsSettings 情境的原文）
    StepMs(i64, i64, i64, &'static str),
    /// 一行文字：最多幾個字
    Text(usize),
    /// 演唱者 → 顏色的表（`[overlay.singer_colors]`；桌面歌詞設定的同一份）
    SingerColors,
}

/// 一個欄位：設定鍵、標籤的原文（LyricsSettings 情境，桌面設定畫面的同一句）、種類、預設。
#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub path: &'static [&'static str],
    pub label: &'static str,
    pub kind: Kind,
    pub default: Value,
}

/// 浮動歌詞開著沒有（`[overlay] android_floating`；只在 Android 有意義）。
pub(crate) const FLOATING: &[&str] = &["overlay", "android_floating"];
/// 浮動歌詞跟著別的音樂 App 的歌（`[overlay] android_follow_apps`，要通知存取）。
pub(crate) const FOLLOW_APPS: &[&str] = &["overlay", "android_follow_apps"];
/// 歌詞資料夾（`[overlay] android_lyrics_tree`：系統選資料夾給的 content:// 網址）。
pub(crate) const LYRICS_TREE: &[&str] = &["overlay", "android_lyrics_tree"];

/// 直接讀音樂與歌詞（「所有檔案存取權」，`[overlay] android_all_files`；預設關；PV-313）。
pub(crate) const ALL_FILES: &[&str] = &["overlay", "android_all_files"];

/// 工作資料夾（`[general] workdir`，和 PC 同一個鍵；唯一可寫的地方：打點存檔、自動存、改選歌詞的記錄、記錄檔。
/// 沒寫＝App 資料夾；PV-320）。
pub(crate) const WORKDIR: &[&str] = &["general", "workdir"];

/// 設定裡的歌詞資料夾（一個到多個；舊的寫法是一個字串，新的是清單；PV-321）。
pub(crate) fn lyrics_trees(layer: &Layer) -> Vec<String> {
    match lookup(layer, LYRICS_TREE) {
        Some(Value::Str(t)) if !t.is_empty() => vec![t],
        Some(Value::List(l)) => l
            .into_iter()
            .filter_map(|v| match v {
                Value::Str(t) if !t.is_empty() => Some(t),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 歌詞資料夾同步到 App 資料夾 `lyrics/` 底下的哪個子資料夾（每個歌詞資料夾一個，用它的名稱；`/` 換成 `_`）。
pub(crate) fn tree_slot(uri: &str) -> String {
    let name: String = tree_label(uri)
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches(|c| c == '.' || c == ' ').to_string();
    if name.is_empty() {
        "folder".into()
    } else {
        name
    }
}

/// 打點存檔、自動存寫到哪裡（照 PC：只寫工作資料夾；PV-316）。Android：設定的 `[general] workdir`
/// 是存在的資料夾、而且在 App 資料夾裡面或「所有檔案存取權」真的有時用它，不然是 App 資料夾。其他平台照舊（目前的資料夾）。
#[cfg(target_os = "android")]
pub(crate) fn write_dir() -> std::io::Result<std::path::PathBuf> {
    let base = std::env::current_dir()?;
    #[cfg(target_os = "android")]
    let base = work_dir_of(&base);
    Ok(base)
}

#[cfg(target_os = "android")]
pub(crate) fn work_dir_of(app: &std::path::Path) -> std::path::PathBuf {
    let set = karastella_core::sandbox::ConfigDir::open(app, false)
        .map(|cd| karastella_core::settings::store::load(&cd).layer)
        .ok()
        .and_then(|l| lookup(&l, WORKDIR));
    let Some(Value::Str(w)) = set else {
        return app.to_path_buf();
    };
    let p = std::path::PathBuf::from(&w);
    if w.is_empty() || !p.is_dir() {
        return app.to_path_buf();
    }
    if p.starts_with(app) || crate::intent::all_files_access(false) == Some(true) {
        p
    } else {
        app.to_path_buf()
    }
}

/// 歌詞資料夾的網址 → 給人看的名稱（例：`…/tree/primary%3AMusic%2FLyrics` → `Music/Lyrics`）。
pub(crate) fn tree_label(uri: &str) -> String {
    let last = uri.rsplit('/').next().unwrap_or(uri);
    let text = String::from_utf8_lossy(&crate::uri::percent_decode(last)).into_owned();
    // 「primary:Music/Lyrics」：拿掉儲存空間的代號
    match text.split_once(':') {
        Some((_, rest)) if !rest.is_empty() => rest.to_string(),
        _ => text,
    }
}

/// 已唱色的色塊（第一個是 KTV 配色的預設 `karastella_view::style::KTV_SUNG`）。
pub(crate) const SUNG: &[&str] = &[
    "#40b0ff", "#ff5c9e", "#ffcc33", "#66dd88", "#ff7744", "#b388ff",
];
/// 未唱色的色塊（第一個是預設的白）。
pub(crate) const UNSUNG: &[&str] = &["#ffffff", "#ffeedd", "#ddeeff", "#c8c8c8"];
/// 合唱色的色塊（第一個是預設 `karastella_core::display::singers::CHORUS_DEFAULT`）。
pub(crate) const CHORUS: &[&str] = &[
    karastella_core::display::singers::CHORUS_DEFAULT,
    "#f05a8c",
    "#40b0ff",
    "#2bb673",
];

fn s(v: &str) -> Value {
    Value::Str(v.into())
}

/// 欄位表（順序就是畫面上的順序）。
pub(crate) fn fields() -> Vec<Field> {
    vec![
        Field {
            path: &["overlay", "font_scale"],
            label: "字級(&Z)：",
            kind: Kind::Step(50, 200, 10, " %"),
            default: Value::Int(100),
        },
        Field {
            path: &["overlay", "sweep_colors", "sung"],
            label: "已唱(&D)：",
            kind: Kind::Colors(SUNG),
            default: s(SUNG[0]),
        },
        Field {
            path: &["overlay", "sweep_colors", "unsung"],
            label: "未唱(&U)：",
            kind: Kind::Colors(UNSUNG),
            default: s(UNSUNG[0]),
        },
        Field {
            path: &["overlay", "align"],
            label: "對齊(&A)：",
            kind: Kind::Choice(vec![
                (s("center"), "置中"),
                (s("left"), "靠左"),
                (s("right"), "靠右"),
                (s("alternate"), "左右交錯（KTV）"),
            ]),
            default: s("center"),
        },
        Field {
            path: &["overlay", "line_flow"],
            label: "換句方式(&I)：",
            kind: Kind::Choice(vec![
                (s("scroll"), "捲動（目前行在最上面）"),
                (s("slots"), "固定位置輪替（KTV：唱完的那一格換成下一句）"),
            ]),
            default: s("scroll"),
        },
        Field {
            path: &["overlay", "lines_shown"],
            label: "顯示行數(&B)：",
            kind: Kind::Choice(vec![
                (Value::Int(2), "2"),
                (Value::Int(3), "3"),
                (Value::Int(4), "4"),
            ]),
            default: Value::Int(2),
        },
        Field {
            path: &["overlay", "reading_display"],
            label: "讀音顯示(&R)：",
            kind: Kind::Choice(vec![
                (s("ruby"), "ルビ"),
                (s("dual"), "雙行"),
                (s("none"), "不顯示"),
            ]),
            default: s("ruby"),
        },
        Field {
            path: &["overlay", "translation_visible"],
            label: "顯示翻譯(&T)",
            kind: Kind::Toggle,
            default: Value::Bool(true),
        },
        Field {
            path: &["overlay", "romaji"],
            label: "顯示羅馬字(&M)",
            kind: Kind::Toggle,
            default: Value::Bool(true),
        },
        Field {
            path: &["overlay", "simultaneous"],
            label: "顯示同時歌詞(&S)",
            kind: Kind::Toggle,
            default: Value::Bool(true),
        },
        // 標成伴唱、強調的字（PV-570）：和桌面歌詞設定的「顯示」頁同一組
        Field {
            path: &["overlay", "part_style"],
            label: "伴唱的字：",
            kind: Kind::Choice(vec![
                (s("dim"), "淡化"),
                (s("dim_small"), "淡化並縮小"),
                (s("plain"), "不區分"),
            ]),
            default: s("dim"),
        },
        Field {
            path: &["overlay", "emphasis_style"],
            label: "強調的字：",
            kind: Kind::Choice(vec![
                (s("line"), "下方加底線"),
                (s("large"), "放大"),
                (s("plain"), "不區分"),
            ]),
            default: s("line"),
        },
        // 演唱者的標示（singer-display §4）與製作資訊名牌：和桌面歌詞設定的「顯示」頁同一組
        Field {
            path: &["overlay", "singer_style"],
            label: "演唱者標示(&U)：",
            kind: Kind::Choice(vec![
                (s("plate_color"), "名牌＋顏色"),
                (s("plate"), "只有名牌"),
                (s("color"), "只用顏色"),
                (s("text"), "依原文字"),
            ]),
            default: s("plate_color"),
        },
        Field {
            path: &["overlay", "singer_single"],
            label: "只有一位演唱者時也標(&V)",
            kind: Kind::Toggle,
            default: Value::Bool(false),
        },
        Field {
            path: &["overlay", "singer_plates"],
            label: "多人同唱的名牌(&Z)：",
            kind: Kind::Choice(vec![
                (s("stack"), "各自一個（上下疊）"),
                (s("merged"), "合成一個（合唱色）"),
            ]),
            default: s("stack"),
        },
        Field {
            path: &["overlay", "credit_style"],
            label: "製作資訊的名牌(&Q)：",
            kind: Kind::Choice(vec![
                (s("plate"), "名牌式"),
                (s("caption"), "字幕式"),
                (s("text"), "依原文字"),
            ]),
            default: s("plate"),
        },
        // ── 以下照桌面歌詞設定補上（Android 和桌面功能相同；PV-503）──
        Field {
            path: &["conventions", "recognize_prefix"],
            label: "辨識演唱者前綴(&Y)",
            kind: Kind::Toggle,
            default: Value::Bool(true),
        },
        Field {
            path: &["overlay", "singer_chorus_color"],
            label: "合唱色(&C)：",
            kind: Kind::Colors(CHORUS),
            default: s(CHORUS[0]),
        },
        Field {
            path: &["overlay", "singer_colors"],
            label: "指定演唱者的顏色（未指定者：演唱最多句的使用已唱色，其餘依色盤）：",
            kind: Kind::SingerColors,
            default: Value::Table(std::collections::BTreeMap::new()),
        },
        Field {
            path: &["overlay", "intro_countdown_ms"],
            label: "前奏倒數(&C)：",
            kind: Kind::StepMs(0, 60, 1, " 秒以上的間隔"),
            default: Value::Int(5_000),
        },
        Field {
            path: &["overlay", "interlude_gap_ms"],
            label: "間奏的門檻(&G)：",
            kind: Kind::StepMs(1, 600, 1, " 秒以上的空白"),
            default: Value::Int(5_000),
        },
        Field {
            path: &["overlay", "interlude_hint"],
            label: "間奏的提示(&J)：",
            kind: Kind::Choice(vec![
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
            default: s("note"),
        },
        Field {
            path: &["overlay", "interlude_hint_text"],
            label: "自訂的提示(&X)：",
            kind: Kind::Text(karastella_view::shown::CUSTOM_MAX),
            default: s(""),
        },
        Field {
            path: &["overlay", "offset_ms"],
            label: "全域時間偏移(&O)：",
            kind: Kind::Step(-10_000, 10_000, 10, " ms"),
            default: Value::Int(0),
        },
        Field {
            path: &["overlay", "sweep_easing"],
            label: "掃光(&E)：",
            kind: Kind::Choice(vec![
                (s("linear"), "等速"),
                (s("ease"), "緩動（每個字慢—快—慢）"),
            ]),
            default: s("linear"),
        },
        Field {
            path: &["timing", "stall_untagged_safe_render"],
            label: "空格與標點的掃光(&K)：",
            kind: Kind::Choice(vec![
                (
                    Value::Bool(true),
                    "安全呈現（沒有時間的空格與標點只在最後一瞬掃過）",
                ),
                (Value::Bool(false), "依檔案原樣"),
            ]),
            default: Value::Bool(true),
        },
        Field {
            path: &["overlay", "cjk_default"],
            label: "中日漢字無法判定時當作(&J)：",
            kind: Kind::Choice(vec![
                (s("ja"), "日文"),
                (s("zh-Hant"), "繁體中文"),
                (s("zh-Hans"), "簡體中文"),
            ]),
            default: s("ja"),
        },
        Field {
            path: &["overlay", "translation_fallback"],
            label: "指定的翻譯軌找不到時(&F)：",
            kind: Kind::Choice(vec![
                (s("first"), "用第一條翻譯軌"),
                (s("none"), "不顯示翻譯"),
            ]),
            default: s("first"),
        },
        Field {
            path: &["overlay", "when_no_lyrics"],
            label: "找不到歌詞時(&N)：",
            kind: Kind::Choice(vec![(s("title"), "顯示曲名"), (s("blank"), "留空")]),
            default: s("title"),
        },
        // 浮動歌詞：浮在別的 App 上面的歌詞；每秒格數預設 60（PV-305）
        Field {
            path: FLOATING,
            label: "浮動歌詞",
            kind: Kind::Toggle,
            default: Value::Bool(false),
        },
        Field {
            path: FOLLOW_APPS,
            label: "跟隨其他音樂 App 的歌曲",
            kind: Kind::Toggle,
            default: Value::Bool(false),
        },
        Field {
            path: ALL_FILES,
            label: "直接讀音樂與歌詞（所有檔案存取權）",
            kind: Kind::Toggle,
            default: Value::Bool(false),
        },
        Field {
            path: WORKDIR,
            label: "工作資料夾",
            kind: Kind::Action(&["換資料夾…"]),
            default: Value::Str(String::new()),
        },
        Field {
            path: LYRICS_TREE,
            label: "歌詞資料夾",
            kind: Kind::Action(&["加資料夾…", "重新整理", "全部移除"]),
            default: Value::Str(String::new()),
        },
        Field {
            path: &["overlay", "android_passthrough"],
            label: "浮動歌詞可以點穿過去",
            kind: Kind::Toggle,
            default: Value::Bool(true),
        },
        Field {
            path: &["overlay", "android_fps"],
            label: "浮動歌詞每秒格數",
            kind: Kind::Choice(vec![
                (Value::Int(30), "30"),
                (Value::Int(60), "60"),
                (Value::Int(120), "120"),
            ]),
            default: Value::Int(60),
        },
        // 字型：照文字系統挑；候選是 fonts/ 放進來的與系統的 Noto CJK
        Field {
            path: &["overlay", "script_font_map", "ja"],
            label: "日文字型",
            kind: Kind::Font,
            default: Value::List(Vec::new()),
        },
        Field {
            path: &["overlay", "script_font_map", "zh-Hant"],
            label: "繁體中文字型",
            kind: Kind::Font,
            default: Value::List(Vec::new()),
        },
        Field {
            path: &["overlay", "script_font_map", "zh-Hans"],
            label: "簡體中文字型",
            kind: Kind::Font,
            default: Value::List(Vec::new()),
        },
        Field {
            path: &["overlay", "script_font_map", "ko"],
            label: "韓文字型",
            kind: Kind::Font,
            default: Value::List(Vec::new()),
        },
        // 樣式包（`[overlay] skin`；內建的兩個＋不用。App 資料夾 skins/ 的自己的樣式包寫設定檔用；PV-308）
        Field {
            path: &["overlay", "skin"],
            label: "樣式包(&K)：",
            kind: Kind::Choice(vec![
                (s(""), "不用"),
                (s("builtin:ktv-classic"), "KTV 經典"),
                (s("builtin:minimal-window"), "簡約視窗"),
            ]),
            default: s(""),
        },
        // 歌詞跟著哪一個來源（`[overlay] source`，和 PC 同一個鍵；名稱是兩個來源報給 Hub 的 player）
        Field {
            path: &["overlay", "source"],
            label: "歌詞跟隨的播放器(&S)：",
            kind: Kind::Choice(vec![
                (s("auto"), "自動（最近開始播放或換曲的播放器）"),
                (s("karastella"), "這個 App"),
                (s("android-media"), "其他音樂 App"),
            ]),
            default: s("auto"),
        },
    ]
}

/// 畫面上的一列（和 `TSRow` 一一對應；色塊是 `#rrggbb` 字串，接線時才換成 Slint 的顏色）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub label: String,
    pub kind: i32,
    pub options: Vec<String>,
    pub current: i32,
    pub on: bool,
    pub value_text: String,
    pub colors: Vec<String>,
    /// 種類 9（演唱者顏色表）：「移除」「加入」、名字欄的提示字
    pub extra: Vec<String>,
}

/// 按了什麼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// 第幾列的第幾個選項（色塊也是）
    Choose(usize, usize),
    Toggle(usize),
    /// 第幾列，往下（-1）或往上（+1）一步
    Step(usize, i32),
    /// 第幾列回到預設（拿掉這個鍵）
    Reset(usize),
}

/// 按的是第幾列。
fn row_of(act: Act) -> usize {
    let (Act::Choose(r, _) | Act::Toggle(r) | Act::Step(r, _) | Act::Reset(r)) = act;
    r
}

/// 設定裡某個鍵的值（`[overlay]` 在核心是一整張表：一層一層往下找；和 settings_ui 的 lookup 同一套）。
pub(crate) fn lookup(layer: &Layer, path: &[&str]) -> Option<Value> {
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

/// 標籤：拿掉助記符（「(&X)」「(X)」「&」）與結尾的冒號（平板的標籤自己一行，不必冒號）。
pub(crate) fn label_text(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '(' {
            let j = if cs.get(i + 1) == Some(&'&') {
                i + 2
            } else {
                i + 1
            };
            if cs.get(j).is_some_and(char::is_ascii_alphanumeric) && cs.get(j + 1) == Some(&')') {
                i = j + 2;
                continue;
            }
        }
        if cs[i] != '&' {
            out.push(cs[i]);
        }
        i += 1;
    }
    out.trim_end_matches(['：', ':', ' ']).to_string()
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => x.eq_ignore_ascii_case(y),
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => {
            (*x as f64 - y).abs() < 1e-9
        }
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ => false,
    }
}

fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Float(f) => Some(f.round() as i64),
        _ => None,
    }
}

/// 翻 TapTablet 情境的一句（按鈕列的字；測試時照原文）。
fn tr_tap(src: &str) -> String {
    #[cfg(target_os = "android")]
    {
        crate::tc("TapTablet", "", src)
    }
    #[cfg(not(target_os = "android"))]
    {
        src.to_string()
    }
}

/// 「改選歌詞」清單上一份候選的字（PC 版 `candidate_label` 的平板版：路徑太長，只寫檔名）。`lyrics` 翻 Lyrics 情境。
pub(crate) fn candidate_text(
    c: &karastella_core::discovery::Candidate,
    lyrics: &dyn Fn(&str) -> String,
) -> String {
    use karastella_core::discovery::Layer as L;
    let mut t = lyrics(match c.layer {
        L::Workdir => "工作目錄",
        L::Sidecar => "音檔旁",
        L::Folder => "歌詞資料夾",
        L::Embedded => "內嵌歌詞",
    });
    if let Some(name) = c.path.as_deref().and_then(|p| p.file_name()) {
        t.push('：');
        t.push_str(&name.to_string_lossy());
    }
    if c.fuzzy {
        t.push_str(&lyrics("（模糊比對）"));
    }
    t
}

/// 音樂資料夾（PV-322：預設內部儲存空間的 Music；「所有檔案存取權」開著時直接讀）。
#[cfg(target_os = "android")]
pub(crate) const MUSIC_DIR: &str = "/storage/emulated/0/Music";
/// 音樂資料夾裡的音檔（照路徑排）與音檔旁同主檔名的歌詞檔（有的話）。不限層數與首數；要讀整棵資料夾：在背景執行緒呼叫；
/// `stop` 回 true 就不列了（回 None）。純的：僅讀取資料夾的清單（Windows 測試也跑）。
pub(crate) fn scan_music(
    root: &std::path::Path,
    stop: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<Song>> {
    let mut out: Vec<Song> = Vec::new();
    let done = crate::player::walk(root, stop, |files| {
        let lyrics = crate::player::sidecars(files);
        out.extend(
            files
                .iter()
                .filter(|f| crate::player::is_audio(f))
                .map(|f| (f.clone(), lyrics.get(&crate::player::stem_key(f)).cloned())),
        );
    });
    out.sort();
    done.then_some(out)
}

/// 選歌清單的一首：音檔、旁邊同主檔名的歌詞。
type Song = (std::path::PathBuf, Option<std::path::PathBuf>);

/// 選歌清單上一首的字：音樂資料夾底下的相對路徑，有同名歌詞的加註。
pub(crate) fn music_text(
    root: &std::path::Path,
    audio: &std::path::Path,
    has_lyric: bool,
    mark: &str,
) -> String {
    let rel = audio
        .strip_prefix(root)
        .unwrap_or(audio)
        .to_string_lossy()
        .replace('\\', "/");
    if has_lyric {
        format!("{rel}{mark}")
    } else {
        rel
    }
}

/// 「改選歌詞」那一列（種類 6；永遠放在最後，畫在頁面最上面）：標題＋候選，第 0 份是現在用的那一份。
pub(crate) fn choose_row(label: String, options: Vec<String>) -> Row {
    Row {
        label,
        kind: 6,
        current: if options.is_empty() { -1 } else { 0 },
        options,
        on: false,
        value_text: String::new(),
        colors: Vec::new(),
        extra: Vec::new(),
    }
}

/// 單選的選項字數合計超過這個就一個選項一行（手機直向 380 px 左右放得下的量）。
const WIDE_CHOICE: usize = 18;

/// 照設定畫出各列。`tr` 翻 LyricsSettings 情境的一句。
pub(crate) fn rows(layer: &Layer, tr: &dyn Fn(&str) -> String, fonts: &[String]) -> Vec<Row> {
    fields()
        .into_iter()
        .map(|f| {
            let v = lookup(layer, f.path).unwrap_or_else(|| f.default.clone());
            let mut r = Row {
                label: label_text(&tr(f.label)),
                kind: 0,
                options: Vec::new(),
                current: -1,
                on: false,
                value_text: String::new(),
                colors: Vec::new(),
                extra: Vec::new(),
            };
            match &f.kind {
                Kind::Choice(opts) => {
                    // 「情境|原文」照那個情境翻（間奏提示的選項是 InterludeHint，同桌面歌詞設定）
                    r.options = opts
                        .iter()
                        .map(|(_, t)| match t.split_once('|') {
                            Some((ctx, src)) => label_text(&crate::tc(ctx, "", src)),
                            None => label_text(&tr(t)),
                        })
                        .collect();
                    r.current = opts
                        .iter()
                        .position(|(x, _)| same(x, &v))
                        .map_or(-1, |k| k as i32);
                    // 選項長、一排放不下時一個選項一行（種類 7；一排的會撐開整個捲動區、右邊被切掉）
                    if r.options.iter().map(|o| o.chars().count()).sum::<usize>() > WIDE_CHOICE {
                        r.kind = 7;
                    }
                }
                Kind::StepMs(_, _, _, unit) => {
                    r.kind = 2;
                    r.value_text = format!("{}{}", int_of(&v).unwrap_or(0) / 1000, tr(unit));
                }
                Kind::SingerColors => {
                    r.kind = 9;
                    let rows = singer_rows(&v);
                    r.options = rows.iter().map(|(n, _)| n.clone()).collect();
                    r.colors = rows.into_iter().map(|(_, c)| c).collect();
                    r.extra = vec![
                        tr_tap("移除"),
                        tr_tap("加入"),
                        tr_tap("名字"),
                        crate::tc("Options", "", "（無資料）"),
                    ];
                }
                Kind::Text(_) => {
                    r.kind = 8;
                    r.value_text = match &v {
                        Value::Str(s) => s.clone(),
                        _ => String::new(),
                    };
                }
                Kind::Toggle => {
                    r.kind = 1;
                    r.on = matches!(v, Value::Bool(true));
                    r.value_text = tr(if r.on { "開" } else { "關" });
                }
                Kind::Step(_, _, _, unit) => {
                    r.kind = 2;
                    r.value_text = format!("{}{unit}", int_of(&v).unwrap_or(0));
                }
                Kind::Colors(cs) => {
                    r.kind = 3;
                    r.colors = cs.iter().map(|c| (*c).to_string()).collect();
                    r.current = cs
                        .iter()
                        .position(|c| same(&s(c), &v))
                        .map_or(-1, |k| k as i32);
                }
                Kind::Font => {
                    r.kind = 5;
                    r.options = std::iter::once(tr_tap("系統預設"))
                        .chain(fonts.iter().cloned())
                        .collect();
                    let first = match &v {
                        Value::List(l) => l.iter().find_map(|x| match x {
                            Value::Str(s) => Some(s.clone()),
                            _ => None,
                        }),
                        _ => None,
                    };
                    r.current = match first {
                        None => 0,
                        Some(f) => fonts
                            .iter()
                            .position(|c| *c == f)
                            .map_or(-1, |k| k as i32 + 1),
                    };
                    // 設定裡的字型不在候選裡（例：fonts/ 拿掉了）：照樣寫出名稱
                    if r.current < 0
                        && let Value::List(l) = &v
                        && let Some(Value::Str(f)) = l.first()
                    {
                        r.options.push(f.clone());
                        r.current = r.options.len() as i32 - 1;
                    }
                    r.value_text = r.options[r.current.max(0) as usize].clone();
                }
                Kind::Action(buttons) => {
                    r.kind = 4;
                    r.options = buttons.iter().map(|b| tr_tap(b)).collect();
                    r.value_text = match &v {
                        // 歌詞資料夾：一個到多個（清單），名稱用「、」串起來
                        Value::List(l) if f.path == LYRICS_TREE && !l.is_empty() => l
                            .iter()
                            .filter_map(|x| match x {
                                Value::Str(u) => Some(tree_label(u)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("、"),
                        // 工作資料夾是路徑（不是 content:// 網址），整條寫出來
                        Value::Str(u) if !u.is_empty() && f.path == WORKDIR => u.clone(),
                        Value::Str(u) if !u.is_empty() => tree_label(u),
                        _ if f.path == WORKDIR => tr_tap("App 資料夾（預設）"),
                        _ => tr_tap("（未選取）"),
                    };
                }
            }
            r
        })
        .collect()
}

/// 按了什麼 → 要寫進設定檔的變更（不合的回 None）。選了預設值也照樣寫（使用者明確選的；「預設」鈕才拿掉鍵）。
pub(crate) fn change(layer: &Layer, act: Act, fonts: &[String]) -> Option<Change> {
    let all = fields();
    let f = all.get(row_of(act))?;
    let cur = lookup(layer, f.path).unwrap_or_else(|| f.default.clone());
    let value = match (act, &f.kind) {
        (Act::Reset(_), _) => return Some(Change::reset(f.path)),
        (Act::Choose(_, k), Kind::Choice(opts)) => opts.get(k)?.0.clone(),
        (Act::Choose(_, k), Kind::Colors(cs)) => s(cs.get(k)?),
        (Act::Toggle(_), Kind::Toggle) => Value::Bool(!matches!(cur, Value::Bool(true))),
        // 按鈕列不改設定（接線處理）
        (_, Kind::Action(_)) => return None,
        // 字型：0＝系統預設（拿掉這個鍵），其他＝那個字型家族
        (Act::Choose(_, 0), Kind::Font) => return Some(Change::reset(f.path)),
        (Act::Choose(_, k), Kind::Font) => Value::List(vec![Value::Str(fonts.get(k - 1)?.clone())]),
        (Act::Step(_, d), Kind::StepMs(min, max, step, _)) => {
            let now = int_of(&cur).unwrap_or(int_of(&f.default).unwrap_or(min * 1000)) / 1000;
            Value::Int((now + i64::from(d.signum()) * step).clamp(*min, *max) * 1000)
        }
        (Act::Step(_, d), Kind::Step(min, max, step, _)) => {
            let now = int_of(&cur).unwrap_or(int_of(&f.default).unwrap_or(*min));
            // 先對齊到一步的倍數再走（手寫成 105 時按 + 到 110）
            let base = if d > 0 {
                now.div_euclid(*step) * step
            } else {
                (now + step - 1).div_euclid(*step) * step
            };
            Value::Int((base + i64::from(d.signum()) * step).clamp(*min, *max))
        }
        _ => return None,
    };
    Some(Change::set(f.path, value))
}

/// 演唱者顏色表的內容：（名字, 色碼）照名字排；不是色碼的值略過。
fn singer_rows(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Table(t) => t
            .iter()
            .filter_map(|(k, v)| match v {
                Value::Str(c) if c.starts_with('#') && c.len() == 7 => {
                    Some((k.clone(), c.to_ascii_lowercase()))
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 演唱者顏色表的一個改動 → 要寫進設定檔的變更。`op`：0＝加入（名字；顏色照色盤輪下去，同桌面）、
/// 1＝第 `k` 位換色盤的下一個顏色、2＝移除第 `k` 位。名字空的、重複的、沒有那一位時回 None。
pub(crate) fn change_singer(
    layer: &Layer,
    row: usize,
    op: i32,
    k: usize,
    name: &str,
) -> Option<Change> {
    let all = fields();
    let f = all.get(row)?;
    if !matches!(f.kind, Kind::SingerColors) {
        return None;
    }
    let palette = karastella_core::display::singers::PALETTE;
    let mut rows = singer_rows(&lookup(layer, f.path).unwrap_or_else(|| f.default.clone()));
    match op {
        0 => {
            let name = name.trim();
            if name.is_empty() || rows.iter().any(|(n, _)| n == name) {
                return None;
            }
            let color = palette[rows.len() % palette.len()].to_ascii_lowercase();
            rows.push((name.to_string(), color));
        }
        1 => {
            let e = rows.get_mut(k)?;
            let at = palette.iter().position(|c| c.eq_ignore_ascii_case(&e.1));
            e.1 = palette[at.map_or(0, |i| (i + 1) % palette.len())].to_ascii_lowercase();
        }
        2 => {
            if k >= rows.len() {
                return None;
            }
            rows.remove(k);
        }
        _ => return None,
    }
    let table: std::collections::BTreeMap<String, Value> =
        rows.into_iter().map(|(n, c)| (n, Value::Str(c))).collect();
    Some(Change::set(f.path, Value::Table(table)))
}

/// 文字欄改了 → 要寫進設定檔的變更（太長的截掉；空的拿掉鍵＝用預設）。
pub(crate) fn change_text(row: usize, text: &str) -> Option<Change> {
    let all = fields();
    let f = all.get(row)?;
    let Kind::Text(max) = f.kind else {
        return None;
    };
    let v: String = text.trim().chars().take(max).collect();
    if v.is_empty() {
        return Some(Change::reset(f.path));
    }
    Some(Change::set(f.path, Value::Str(v)))
}

/// Slint 的接線（Android）：開設定頁、按了什麼就寫設定檔再重畫。`dir`＝設定檔所在的資料夾。
#[cfg(target_os = "android")]
pub(crate) fn wire(ui: &crate::LyricsView, dir: std::path::PathBuf) {
    use slint::{ComponentHandle, ModelRc, VecModel};
    use std::rc::Rc;

    let tr = |src: &str| crate::tc("LyricsSettings", "", src);
    let load = {
        let dir = dir.clone();
        move || -> Layer {
            karastella_core::sandbox::ConfigDir::open(&dir, false)
                .map(|cd| karastella_core::settings::store::load(&cd).layer)
                .unwrap_or_default()
        }
    };
    let color = |c: &str| {
        let h = c.trim_start_matches('#');
        let n = u32::from_str_radix(h, 16).unwrap_or(0xffffff);
        slint::Color::from_rgb_u8((n >> 16) as u8, (n >> 8) as u8, n as u8)
    };
    let to_model = move |rows: Vec<Row>| -> ModelRc<crate::TSRow> {
        ModelRc::new(VecModel::from(
            rows.into_iter()
                .map(|r| crate::TSRow {
                    label: r.label.into(),
                    kind: r.kind,
                    options: ModelRc::new(VecModel::from(
                        r.options
                            .into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    )),
                    current: r.current,
                    on: r.on,
                    value_text: r.value_text.into(),
                    colors: ModelRc::new(VecModel::from(
                        r.colors.iter().map(|c| color(c)).collect::<Vec<_>>(),
                    )),
                    extra: ModelRc::new(VecModel::from(
                        r.extra
                            .into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect::<Vec<_>>(),
        ))
    };
    // 改選歌詞（PC 的「改選歌詞…」）：浮動歌詞通知列交來的這首與它的候選。有的時候設定頁最後多一列
    let choosing: Rc<std::cell::RefCell<Option<Choosing>>> = Rc::new(std::cell::RefCell::new(None));
    // 選歌清單（音樂資料夾）：有的時候和改選歌詞一樣放在最後一列、畫在最上面（優先）
    let music: Rc<std::cell::RefCell<Option<MusicList>>> = Rc::new(std::cell::RefCell::new(None));
    let refresh: Rc<dyn Fn(&crate::LyricsView, Option<String>)> = {
        let (load, ch, mu) = (load.clone(), choosing.clone(), music.clone());
        Rc::new(move |u: &crate::LyricsView, status: Option<String>| {
            let mut v = rows(&load(), &tr, &crate::android::font_candidates());
            if let Some(m) = mu.borrow().as_ref() {
                let mark = crate::tc("TapTablet", "", "（有歌詞）");
                v.push(choose_row(
                    crate::tf(
                        "TapTablet",
                        "選歌：{0}（{1} 首）",
                        &[&m.title, &m.items.len().to_string()],
                    ),
                    m.items
                        .iter()
                        .map(|(a, l)| music_text(&m.root, a, l.is_some(), &mark))
                        .collect(),
                ));
                // 選歌清單沒有「現在用的」：不標
                if let Some(last) = v.last_mut() {
                    last.current = -1;
                }
            } else if let Some(c) = ch.borrow().as_ref() {
                let ltr = |s: &str| crate::tc("Lyrics", "", s);
                v.push(choose_row(
                    crate::tf("TapTablet", "這首的歌詞：{0}", &[&c.title]),
                    c.cands.iter().map(|x| candidate_text(x, &ltr)).collect(),
                ));
            }
            u.set_ts_rows(to_model(v));
            if let Some(s) = status {
                u.set_ts_status(s.into());
            }
        })
    };
    ui.set_ts_title(crate::tc("TapTablet", "", "設定").into());
    ui.set_ts_reset_text(crate::tc("TapTablet", "", "預設").into());
    {
        let (w, rf, ch, mu) = (
            ui.as_weak(),
            refresh.clone(),
            choosing.clone(),
            music.clone(),
        );
        ui.on_open_settings(move || {
            ch.borrow_mut().take();
            mu.borrow_mut().take();
            if let Some(u) = w.upgrade() {
                u.set_ts_loading(false);
                rf(&u, Some(String::new()));
                u.set_settings_mode(true);
                crate::say!("打開設定頁");
            }
        });
    }
    {
        let (w, ch, mu) = (ui.as_weak(), choosing.clone(), music.clone());
        ui.on_ts_back(move || {
            ch.borrow_mut().take();
            mu.borrow_mut().take();
            if let Some(u) = w.upgrade() {
                u.set_settings_mode(false);
                crate::say!("關掉設定頁");
            }
        });
    }
    // 歌詞資料夾的按鈕列也要讀設定（apply 會拿走 load）
    let load_tree = load.clone();
    // 演唱者顏色表也要讀設定
    let load_singer = load.clone();
    let apply: Rc<dyn Fn(Act)> = {
        let (w, rf, dir) = (ui.as_weak(), refresh.clone(), dir.clone());
        Rc::new(move |act: Act| {
            let Some(u) = w.upgrade() else { return };
            let layer = load();
            let Some(ch) = change(&layer, act, &crate::android::font_candidates()) else {
                return;
            };
            let msg = match karastella_core::sandbox::ConfigDir::open(&dir, false)
                .map_err(|e| format!("{e:?}"))
                .and_then(|cd| {
                    karastella_core::settings::store::save(&cd, &[ch]).map_err(|e| format!("{e:?}"))
                }) {
                Ok(()) => String::new(),
                Err(e) => crate::tf("TapTablet", "無法儲存設定：{0}", &[&e]),
            };
            crate::say!(
                "設定：{act:?}{}",
                if msg.is_empty() {
                    String::new()
                } else {
                    format!("（{msg}）")
                }
            );
            let mut msg = msg;
            // 浮動歌詞的開關：照新的值打開或關掉服務；還沒有權限時（已帶去系統設定）把開關改回關
            if msg.is_empty()
                && fields()
                    .get(row_of(act))
                    .is_some_and(|f| f.path == FLOATING)
            {
                let on = matches!(lookup(&load(), FLOATING), Some(Value::Bool(true)));
                // 新版播放器：還沒有權限就回到播放器出說明卡，允許了再存成開並打開
                #[cfg(feature = "app-next")]
                if on && crate::intent::overlay_granted() == Some(false) {
                    crate::android::set_floating(false);
                    if let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&dir, false) {
                        let _ = karastella_core::settings::store::save(
                            &cd,
                            &[Change::set(FLOATING, Value::Bool(false))],
                        );
                    }
                    u.invoke_ts_back();
                    crate::player_ui::overlay_card(&u, Some(dir.clone()));
                    return;
                }
                match crate::intent::overlay(on) {
                    Some(true) => crate::android::set_floating(on),
                    Some(false) => {
                        crate::android::set_floating(false);
                        if let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&dir, false) {
                            let _ = karastella_core::settings::store::save(
                                &cd,
                                &[Change::set(FLOATING, Value::Bool(false))],
                            );
                        }
                        msg = crate::tc(
                            "TapTablet",
                            "",
                            "請在系統設定中允許「顯示在其他應用程式上層」，然後再開啟一次",
                        );
                    }
                    None => {}
                }
            }
            // 直接讀音樂與歌詞：打開時沒有「所有檔案存取權」就帶去系統設定（開關留著；允許之後就直接讀）
            if msg.is_empty()
                && fields()
                    .get(row_of(act))
                    .is_some_and(|f| f.path == ALL_FILES)
                && matches!(lookup(&load(), ALL_FILES), Some(Value::Bool(true)))
                && crate::intent::all_files_access(true) == Some(false)
            {
                msg = crate::tc(
                    "TapTablet",
                    "",
                    "請在系統設定中允許 {app} 的「所有檔案存取權」；允許後將直接讀取 Music 與 karastella_lyrics",
                );
            }
            // 跟著別的音樂 App：打開時沒有通知存取就帶去系統設定（開關留著；開好之後就會跟）
            if msg.is_empty()
                && fields()
                    .get(row_of(act))
                    .is_some_and(|f| f.path == FOLLOW_APPS)
                && matches!(lookup(&load(), FOLLOW_APPS), Some(Value::Bool(true)))
                && crate::intent::media_access() == Some(false)
            {
                msg = crate::tc(
                    "TapTablet",
                    "",
                    "請在系統設定中允許 {app} 的「通知存取」（用於讀取其他 App 正在播放的歌曲）",
                );
            }
            rf(&u, Some(msg));
        })
    };
    // 歌詞資料夾：選資料夾→記進設定→在背景同步；重新整理＝再同步一次。結果寫在狀態列
    let sync_now: Rc<dyn Fn(String)> = {
        let (w, dir) = (ui.as_weak(), dir.clone());
        Rc::new(move |tree: String| {
            if let Some(u) = w.upgrade() {
                u.set_ts_status(crate::tc("TapTablet", "", "歌詞資料夾同步中…").into());
            }
            let (w2, dir2) = (w.clone(), dir.clone());
            std::thread::spawn(move || {
                let msg = match crate::intent::sync_lyrics(&tree, &dir2) {
                    Ok(r) => crate::tf(
                        "TapTablet",
                        "歌詞資料夾已同步：已複製 {0} 個、已存在 {1} 個、略過 {2} 個",
                        &[
                            &r.copied.to_string(),
                            &r.same.to_string(),
                            &r.skipped.to_string(),
                        ],
                    ),
                    Err(e) => e,
                };
                crate::say!("歌詞資料夾：{msg}");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(u) = w2.upgrade() {
                        u.set_ts_status(msg.into());
                    }
                });
            });
        })
    };
    let picking = Rc::new(slint::Timer::default());
    let a = apply.clone();
    let (load2, dir3, w3, rf3, sn) = (
        load_tree,
        dir.clone(),
        ui.as_weak(),
        refresh.clone(),
        sync_now.clone(),
    );
    let (ch_pick, dir_pick, w_pick, rf_pick, mu_pick) = (
        choosing.clone(),
        dir.clone(),
        ui.as_weak(),
        refresh.clone(),
        music.clone(),
    );
    ui.on_ts_choose(move |r, k| {
        let (r, k) = (r.max(0) as usize, k.max(0) as usize);
        // 選歌清單點了一首：交給換歌（音檔＋同名歌詞，真實路徑）、關掉設定頁
        if r == fields().len() && mu_pick.borrow().is_some() {
            let picked = mu_pick.borrow().as_ref().and_then(|m| m.items.get(k).cloned());
            if let Some((a, l)) = picked {
                let mut paths = vec![a];
                paths.extend(l);
                if let Ok(mut g) = crate::android::PENDING_OPEN.lock() {
                    *g = Some(paths);
                }
                mu_pick.borrow_mut().take();
                if let Some(u) = w_pick.upgrade() {
                    u.set_settings_mode(false);
                }
            }
            return;
        }
        // 改選歌詞那一列（在所有欄位之後）：記住這首用哪一份（records/audio.json，和 PC 同一筆）
        if r == fields().len() {
            let msg = pick_lyrics(&ch_pick, &dir_pick, k);
            if let Some(u) = w_pick.upgrade() {
                rf_pick(&u, Some(msg));
            }
            return;
        }
        // 工作資料夾：換到共用空間要先打開「所有檔案存取權」，還沒打開時說明
        if fields().get(r).is_some_and(|f| f.path == WORKDIR) {
            if let Some(u) = w3.upgrade() {
                u.set_ts_status(
                    crate::tc(
                        "TapTablet",
                        "",
                        "工作資料夾目前為 App 資料夾。若要改用共用儲存空間，請先開啟「所有檔案存取權」後再選取。",
                    )
                    .into(),
                );
            }
            return;
        }
        let is_tree = fields().get(r).is_some_and(|f| f.path == LYRICS_TREE);
        if !is_tree {
            a(Act::Choose(r, k));
            return;
        }
        if k == 1 {
            // 重新整理：每一個歌詞資料夾都同步一次
            let trees = lyrics_trees(&load2());
            if trees.is_empty() {
                if let Some(u) = w3.upgrade() {
                    u.set_ts_status(crate::tc("TapTablet", "", "尚未選取歌詞資料夾").into());
                }
            }
            for t in trees {
                sn(t);
            }
            return;
        }
        if k == 2 {
            // 全部移除：只拿掉清單（同步過的副本留在 App 資料夾，只加不刪，PV-307）
            if let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&dir3, false) {
                let _ = karastella_core::settings::store::save(&cd, &[Change::reset(LYRICS_TREE)]);
            }
            if let Some(u) = w3.upgrade() {
                rf3(
                    &u,
                    Some(crate::tc(
                        "TapTablet",
                        "",
                        "已清除歌詞資料夾的清單（先前同步的副本仍保留在 App 資料夾）",
                    )),
                );
            }
            return;
        }
        // 選資料夾：叫出系統的選資料夾，每 0.3 秒看一次結果
        crate::intent::pick_lyrics_folder();
        let (dir4, w4, rf4, sn4) = (dir3.clone(), w3.clone(), rf3.clone(), sn.clone());
        let tries = std::cell::Cell::new(0u32);
        let me = Rc::downgrade(&picking);
        picking.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || {
                tries.set(tries.get() + 1);
                let got = crate::intent::take_lyrics_folder();
                let stop = got.is_some() || tries.get() > 2000;
                if let Some(t) = got.filter(|t| !t.is_empty()) {
                    // 加進清單（已經有的不重複）
                    if let Ok(cd) = karastella_core::sandbox::ConfigDir::open(&dir4, false) {
                        let mut list = lyrics_trees(&karastella_core::settings::store::load(&cd).layer);
                        if !list.contains(&t) {
                            list.push(t.clone());
                        }
                        let _ = karastella_core::settings::store::save(
                            &cd,
                            &[Change::set(
                                LYRICS_TREE,
                                Value::List(list.into_iter().map(Value::Str).collect()),
                            )],
                        );
                    }
                    if let Some(u) = w4.upgrade() {
                        rf4(&u, None);
                    }
                    sn4(t);
                }
                if stop && let Some(tm) = me.upgrade() {
                    tm.stop();
                }
            },
        );
    });
    // 每 0.3 秒看一次通知列的「改選歌詞」：有就算候選、打開設定頁
    {
        let (w, rf, ch, dir, mu) = (
            ui.as_weak(),
            refresh.clone(),
            choosing.clone(),
            dir.clone(),
            music.clone(),
        );
        CHOOSE_POLL.with(|t| {
            t.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(300),
                move || {
                    use std::sync::atomic::Ordering::SeqCst;
                    // 選歌清單（音樂資料夾）與改選歌詞的候選都要讀整個資料夾，檔很多時要好幾秒：一律在背景準備
                    let job: Option<Prepare> = if MUSIC_REQ.with(|f| f.replace(false)) {
                        Some(Box::new(|stop| {
                            scan_music(std::path::Path::new(MUSIC_DIR), stop).map(Prepared::Music)
                        }))
                    } else {
                        CHOOSE_REQ
                            .with(|r| r.borrow_mut().take())
                            .or_else(crate::intent::take_choose)
                            .map(|j| -> Prepare {
                                let dir = dir.clone();
                                Box::new(move |_| {
                                    crate::shared_lyrics::SHARED.wait();
                                    let c = Choosing::find(&j, &dir);
                                    if c.is_none() {
                                        crate::say!("改選歌詞：這首讀不懂（{j}）");
                                    }
                                    Some(Prepared::Choose(c))
                                })
                            })
                    };
                    if let Some(job) = job {
                        prepare(job);
                        return;
                    }
                    let Some((since, shown)) = PREPARING.with(std::cell::Cell::get) else {
                        return;
                    };
                    let Some(u) = w.upgrade() else { return };
                    let ready = PREPARED.lock().ok().and_then(|mut g| g.take());
                    // 讀取中按了返回：不要了，背景也停下來
                    let left = shown && !u.get_settings_mode();
                    if left {
                        PREPARE_TURN.fetch_add(1, SeqCst);
                    }
                    if left || ready.is_some() {
                        PREPARING.with(|m| m.set(None));
                        u.set_ts_loading(false);
                    } else if !shown && since.elapsed().as_millis() >= 300 {
                        // 還沒好：先開這一頁，畫讀取中的圖案
                        PREPARING.with(|m| m.set(Some((since, true))));
                        rf(&u, Some(String::new()));
                        u.set_ts_loading(true);
                        u.set_settings_mode(true);
                    }
                    let msg = match ready.filter(|_| !left) {
                        None => return,
                        Some(Prepared::Music(items)) => {
                            let root = std::path::PathBuf::from(MUSIC_DIR);
                            crate::say!("選歌清單：{} 首", items.len());
                            let title = root
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            *mu.borrow_mut() = Some(MusicList { root, title, items });
                            String::new()
                        }
                        Some(Prepared::Choose(None)) => {
                            if shown {
                                u.set_settings_mode(false);
                            }
                            return;
                        }
                        Some(Prepared::Choose(Some(c))) => {
                            let n = c.cands.len();
                            crate::say!("改選歌詞：{}，{n} 份", c.title);
                            *ch.borrow_mut() = Some(c);
                            match n {
                                0 => crate::tc("TapTablet", "", "找不到此曲的歌詞"),
                                1 => crate::tc("TapTablet", "", "此歌曲僅找到 1 份歌詞"),
                                _ => crate::tf(
                                    "TapTablet",
                                    "此歌曲找到 {0} 份歌詞，點選其中一份即可改用",
                                    &[&n.to_string()],
                                ),
                            }
                        }
                    };
                    rf(&u, Some(msg));
                    u.set_settings_mode(true);
                },
            );
        });
    }
    let a = apply.clone();
    ui.on_ts_toggle(move |r| a(Act::Toggle(r.max(0) as usize)));
    let a = apply.clone();
    ui.on_ts_step(move |r, d| a(Act::Step(r.max(0) as usize, d)));
    let a = apply;
    ui.on_ts_reset(move |r| a(Act::Reset(r.max(0) as usize)));
    // 演唱者顏色表：加入、換色、移除各寫一次，之後重畫（清單變了）
    let (dir_s, rf_s, load_s, w_s) = (dir.clone(), refresh.clone(), load_singer, ui.as_weak());
    ui.on_ts_singer(move |r, op, k, name| {
        let Some(ch) = change_singer(&load_s(), r.max(0) as usize, op, k.max(0) as usize, &name)
        else {
            return;
        };
        let msg = match karastella_core::sandbox::ConfigDir::open(&dir_s, false)
            .map_err(|e| format!("{e:?}"))
            .and_then(|cd| {
                karastella_core::settings::store::save(&cd, &[ch]).map_err(|e| format!("{e:?}"))
            }) {
            Ok(()) => String::new(),
            Err(e) => crate::tf("TapTablet", "無法儲存設定：{0}", &[&e]),
        };
        if let Some(u) = w_s.upgrade() {
            rf_s(&u, Some(msg));
        }
    });
    // 文字欄：改一個字寫一次；不重畫（欄位裡的字就是剛打的，重畫會把焦點拿走）
    let dir_t = dir;
    ui.on_ts_edit(move |r, text| {
        let Some(ch) = change_text(r.max(0) as usize, &text) else {
            return;
        };
        if let Err(e) = karastella_core::sandbox::ConfigDir::open(&dir_t, false)
            .map_err(|e| format!("{e:?}"))
            .and_then(|cd| {
                karastella_core::settings::store::save(&cd, &[ch]).map_err(|e| format!("{e:?}"))
            })
        {
            crate::say!("設定：文字欄（{e}）");
        }
    });
}

#[cfg(target_os = "android")]
thread_local! {
    /// 看通知列「改選歌詞」的計時器（跟著畫面執行緒活著）。
    static CHOOSE_POLL: slint::Timer = slint::Timer::default();
    /// 開檔要選歌清單（`request_music_list` 設、輪詢的計時器拿走）。
    static MUSIC_REQ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 正在背景準備清單（[`prepare`]）：什麼時候開始、讀取中的那一頁開了沒。
    static PREPARING: std::cell::Cell<Option<(std::time::Instant, bool)>> = const { std::cell::Cell::new(None) };
    /// 播放器選單「改選歌詞…」交來的這首（JSON，格式同通知列交來的那一份）
    static CHOOSE_REQ: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// 設定頁上要先在背景準備好的清單。
#[cfg(target_os = "android")]
enum Prepared {
    /// 選歌清單
    Music(Vec<Song>),
    /// 改選歌詞的這首與候選（交來的內容讀不懂時 None）
    Choose(Option<Choosing>),
}

/// 準備的工作；參數問「還要不要」，回 true 就停下來、回 None。
#[cfg(target_os = "android")]
type Prepare = Box<dyn FnOnce(&(dyn Fn() -> bool + Sync)) -> Option<Prepared> + Send>;

/// 第幾次準備（換了就停掉背景那一輪）。
#[cfg(target_os = "android")]
static PREPARE_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 背景準備好的（輪詢的計時器拿走）。
#[cfg(target_os = "android")]
static PREPARED: std::sync::Mutex<Option<Prepared>> = std::sync::Mutex::new(None);

/// 開始在背景準備；前一次還沒好就不要了。
#[cfg(target_os = "android")]
fn prepare(job: Prepare) {
    use std::sync::atomic::Ordering::SeqCst;
    let turn = PREPARE_TURN.fetch_add(1, SeqCst) + 1;
    if let Ok(mut g) = PREPARED.lock() {
        *g = None;
    }
    PREPARING.with(|m| m.set(Some((std::time::Instant::now(), false))));
    std::thread::spawn(move || {
        let stale = || PREPARE_TURN.load(SeqCst) != turn;
        let r = job(&stale);
        if r.is_some()
            && !stale()
            && let Ok(mut g) = PREPARED.lock()
        {
            *g = r;
        }
    });
}

/// 選歌清單：音樂資料夾與裡面的音檔（＋同名歌詞）。
#[cfg(target_os = "android")]
pub(crate) struct MusicList {
    root: std::path::PathBuf,
    title: String,
    items: Vec<Song>,
}

/// 開檔時要不要用選歌清單：「所有檔案存取權」的開關開著、權限真的有、音樂資料夾讀得到（PV-322）。
#[cfg(target_os = "android")]
pub(crate) fn music_list_ready(dir: &std::path::Path) -> bool {
    let on = karastella_core::sandbox::ConfigDir::open(dir, false)
        .map(|cd| karastella_core::settings::store::load(&cd).layer)
        .ok()
        .and_then(|l| lookup(&l, ALL_FILES))
        .is_some_and(|v| matches!(v, Value::Bool(true)));
    on && crate::intent::all_files_access(false) == Some(true)
        && karastella_core::sandbox::list_any(std::path::Path::new(MUSIC_DIR)).is_ok()
}

/// 播放器選單「改選歌詞…」：這首（`{"path": …}`）交給設定頁的改選歌詞列（下一次輪詢時打開）。
#[cfg(all(target_os = "android", feature = "app-next"))]
pub(crate) fn request_choose(json: String) {
    CHOOSE_REQ.with(|r| *r.borrow_mut() = Some(json));
}

/// 要選歌清單（下一次輪詢時打開設定頁、列出音樂資料夾的歌）。
#[cfg(target_os = "android")]
pub(crate) fn request_music_list() {
    MUSIC_REQ.with(|f| f.set(true));
}

/// 改選歌詞：這首與它的候選（第 0 份是現在用的）。
#[cfg(target_os = "android")]
pub(crate) struct Choosing {
    song: karastella_core::discovery::Song,
    title: String,
    cands: Vec<karastella_core::discovery::Candidate>,
}

#[cfg(target_os = "android")]
impl Choosing {
    /// 照浮動歌詞交來的這首（JSON）與設定找候選（和浮動歌詞同一套歌詞探索的選項）。
    fn find(json: &str, dir: &std::path::Path) -> Option<Choosing> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let st = |k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let song = karastella_core::discovery::Song {
            path: st("path"),
            subsong: v
                .get("subsong")
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
            artist: st("artist"),
            title: st("title"),
        };
        let cd = karastella_core::sandbox::ConfigDir::open(dir, false).ok();
        let layer = cd
            .as_ref()
            .map(|d| karastella_core::settings::store::load(d).layer);
        let dopts = crate::android_overlay::discovery_for(dir, layer.as_ref());
        let index = crate::lyric_index::fresh(&dopts);
        let chosen = crate::songlyrics::chosen_of(cd.as_ref(), &song);
        let cands = crate::song::candidates(&song, &dopts, &index, chosen.as_ref());
        let title = song
            .title
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| {
                song.path.as_deref().and_then(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                })
            })
            .unwrap_or_default();
        Some(Choosing {
            song,
            title: karastella_view::idle::one_line(&title),
            cands,
        })
    }
}

/// 改選歌詞：選了第 `k` 份 → 記進 records/audio.json（和 PC 的「改選歌詞…」同一筆；浮動歌詞每秒重找時換上）。
/// 回狀態列的字。
#[cfg(target_os = "android")]
fn pick_lyrics(
    choosing: &std::cell::RefCell<Option<Choosing>>,
    dir: &std::path::Path,
    k: usize,
) -> String {
    let mut g = choosing.borrow_mut();
    let Some(c) = g.as_mut() else {
        return String::new();
    };
    let Some(cand) = c.cands.get(k).cloned() else {
        return String::new();
    };
    let ltr = |s: &str| crate::tc("Lyrics", "", s);
    let text = candidate_text(&cand, &ltr);
    let saved = karastella_core::sandbox::ConfigDir::open(dir, false)
        .map_err(|e| format!("{e:?}"))
        .and_then(|cd| {
            let chosen = crate::song::Chosen::of(&cand);
            crate::songlyrics::remember_lyrics(&cd, &c.song, &chosen)
        });
    match saved {
        Ok(()) => {
            // 選的那一份排到第一（現在用的）
            let x = c.cands.remove(k);
            c.cands.insert(0, x);
            crate::say!("改選歌詞：這首用 {text}");
            // 新版：改的是播放器正在播的這首 → 用新選的歌詞重開這首（播放器的歌詞區與浮動歌詞一起換上）
            #[cfg(feature = "app-next")]
            if let Some(p) = c.song.path.as_deref()
                && crate::android::audio().as_deref() == Some(p)
                && let Ok(mut g) = crate::android::PENDING_OPEN.lock()
            {
                *g = Some(vec![std::path::PathBuf::from(p)]);
            }
            crate::tf(
                "TapTablet",
                "已改用：{0}（浮動歌詞將在一秒內套用）",
                &[&text],
            )
        }
        Err(e) => {
            crate::say!("改選歌詞：記不住（{e}）");
            crate::tf("TapTablet", "無法記住：{0}", &[&e])
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn layer(pairs: &[(&[&str], Value)]) -> Layer {
        let mut l = Layer::default();
        for (p, v) in pairs {
            l.values
                .insert(p.iter().map(|s| (*s).to_string()).collect(), v.clone());
        }
        l
    }

    fn id(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn defaults_when_nothing_is_set() {
        let r = rows(&Layer::default(), &id, &[]);
        assert_eq!(r.len(), fields().len());
        assert_eq!(r[0].label, "字級");
        assert_eq!((r[0].kind, r[0].value_text.as_str()), (2, "100 %"));
        assert_eq!(
            (r[1].kind, r[1].current),
            (3, 0),
            "已唱色的預設是第一個色塊"
        );
        assert_eq!(r[3].options[0], "置中");
        assert_eq!(r[3].current, 0);
        assert_eq!(r[5].current, 0, "顯示行數 2");
        assert!(r[7].on && r[7].value_text == "開");
    }

    #[test]
    fn reads_nested_overlay_table() {
        // [overlay] 在核心是一整張表
        let mut t = BTreeMap::new();
        t.insert("align".to_string(), Value::Str("right".into()));
        let mut sc = BTreeMap::new();
        sc.insert("sung".to_string(), Value::Str("#FF5C9E".into()));
        t.insert("sweep_colors".to_string(), Value::Table(sc));
        t.insert("font_scale".to_string(), Value::Int(150));
        let l = layer(&[(&["overlay"], Value::Table(t))]);
        let r = rows(&l, &id, &[]);
        assert_eq!(r[0].value_text, "150 %");
        assert_eq!(r[1].current, 1, "大小寫不同也認得");
        assert_eq!(r[3].current, 2, "靠右");
    }

    #[test]
    fn acts_become_changes() {
        let l = layer(&[(&["overlay", "font_scale"], Value::Int(105))]);
        assert_eq!(
            change(&l, Act::Step(0, 1), &[]),
            Some(Change::set(&["overlay", "font_scale"], Value::Int(110)))
        );
        assert_eq!(
            change(&l, Act::Step(0, -1), &[]),
            Some(Change::set(&["overlay", "font_scale"], Value::Int(100)))
        );
        let top = layer(&[(&["overlay", "font_scale"], Value::Int(200))]);
        assert_eq!(
            change(&top, Act::Step(0, 1), &[]),
            Some(Change::set(&["overlay", "font_scale"], Value::Int(200)))
        );
        let none = Layer::default();
        assert_eq!(
            change(&none, Act::Choose(1, 2), &[]),
            Some(Change::set(
                &["overlay", "sweep_colors", "sung"],
                Value::Str(SUNG[2].into())
            ))
        );
        assert_eq!(
            change(&none, Act::Toggle(7), &[]),
            Some(Change::set(
                &["overlay", "translation_visible"],
                Value::Bool(false)
            ))
        );
        assert_eq!(
            change(&none, Act::Reset(1), &[]),
            Some(Change::reset(&["overlay", "sweep_colors", "sung"]))
        );
        assert_eq!(
            change(&none, Act::Choose(5, 2), &[]),
            Some(Change::set(&["overlay", "lines_shown"], Value::Int(4)))
        );
        assert_eq!(change(&none, Act::Choose(3, 99), &[]), None, "沒有的選項");
        assert_eq!(change(&none, Act::Toggle(0), &[]), None, "種類不合");
        assert_eq!(change(&none, Act::Step(99, 1), &[]), None, "沒有的列");
    }

    #[test]
    fn every_change_is_accepted_by_the_settings_module() {
        // 寫進去之前核心會再驗一次鍵與型別（store::valid_change）
        let none = Layer::default();
        for (i, f) in fields().iter().enumerate() {
            let act = match f.kind {
                Kind::Choice(_) | Kind::Colors(_) => Act::Choose(i, 0),
                Kind::Toggle => Act::Toggle(i),
                Kind::Step(..) | Kind::StepMs(..) => Act::Step(i, 1),
                Kind::SingerColors => {
                    // 加入兩位、第一位換色、移除第二位：每一步核心都收，寫回設定檔再讀一次
                    let mut text = String::new();
                    for (op, k, name) in [(0, 0, "甲"), (0, 0, "乙"), (1, 0, ""), (2, 1, "")] {
                        let layer = karastella_core::settings::parse_global(text.as_bytes()).layer;
                        let ch = change_singer(&layer, i, op, k, name).unwrap();
                        assert!(
                            karastella_core::settings::store::valid_change(&ch),
                            "{:?}",
                            f.path
                        );
                        text =
                            karastella_core::settings::edit::apply_changes(&text, &[ch]).unwrap();
                    }
                    let layer = karastella_core::settings::parse_global(text.as_bytes()).layer;
                    let left = singer_rows(&lookup(&layer, f.path).unwrap());
                    assert_eq!(left.len(), 1, "剩甲一位：{left:?}");
                    assert_ne!(
                        left[0].1,
                        karastella_core::display::singers::PALETTE[0].to_ascii_lowercase(),
                        "換過色"
                    );
                    // 照名字排（字碼）：乙在甲前面，移除第二位移除的是甲
                    assert_eq!(left[0].0, "乙");
                    assert_eq!(change_singer(&layer, i, 0, 0, "乙"), None, "名字重複");
                    assert_eq!(change_singer(&layer, i, 0, 0, "  "), None, "名字空的");
                    assert_eq!(change_singer(&layer, i, 2, 9, ""), None, "沒有那一位");
                    continue;
                }
                Kind::Text(_) => {
                    let ch = change_text(i, "請掌聲鼓勵").unwrap();
                    assert!(
                        karastella_core::settings::store::valid_change(&ch),
                        "{:?}",
                        f.path
                    );
                    assert_eq!(
                        change_text(i, "  "),
                        Some(Change::reset(f.path)),
                        "空的拿掉鍵"
                    );
                    continue;
                }
                // 按鈕列不改設定；它存的鍵（歌詞資料夾的網址）另外驗
                Kind::Font => {
                    // 0＝系統預設（拿掉鍵）；1＝候選的第一個
                    let fonts = vec!["Noto Sans CJK JP".to_string()];
                    assert_eq!(
                        change(&none, Act::Choose(i, 0), &fonts),
                        Some(Change::reset(f.path))
                    );
                    let ch = change(&none, Act::Choose(i, 1), &fonts).unwrap();
                    assert!(
                        karastella_core::settings::store::valid_change(&ch),
                        "{:?}",
                        f.path
                    );
                    continue;
                }
                Kind::Action(_) => {
                    assert_eq!(change(&none, Act::Choose(i, 0), &[]), None);
                    let ch = Change::set(
                        f.path,
                        Value::Str("content://x/tree/primary%3AMusic".into()),
                    );
                    assert!(
                        karastella_core::settings::store::valid_change(&ch),
                        "{:?}",
                        f.path
                    );
                    continue;
                }
            };
            let ch = change(&none, act, &[]).unwrap();
            assert!(
                karastella_core::settings::store::valid_change(&ch),
                "{:?}",
                f.path
            );
        }
    }

    #[test]
    fn font_rows_show_candidates_and_the_chosen_one() {
        let fonts = vec!["Noto Sans CJK JP".to_string(), "Genyo".to_string()];
        let ja = fields()
            .iter()
            .position(|f| f.path == ["overlay", "script_font_map", "ja"])
            .unwrap();
        let r = rows(&Layer::default(), &id, &fonts);
        assert_eq!(r[ja].options, vec!["系統預設", "Noto Sans CJK JP", "Genyo"]);
        assert_eq!(r[ja].current, 0, "沒設＝系統預設");
        assert_eq!((r[ja].kind, r[ja].value_text.as_str()), (5, "系統預設"));
        let l = layer(&[(
            &["overlay", "script_font_map", "ja"],
            Value::List(vec![Value::Str("Genyo".into())]),
        )]);
        assert_eq!(rows(&l, &id, &fonts)[ja].current, 2);
        // 設定裡的字型不在候選裡：照樣列出來
        let gone = layer(&[(
            &["overlay", "script_font_map", "ja"],
            Value::List(vec![Value::Str("Old".into())]),
        )]);
        let r = rows(&gone, &id, &fonts);
        assert_eq!(r[ja].options.last().unwrap(), "Old");
        assert_eq!(r[ja].current, 3);
        assert_eq!(
            change(&Layer::default(), Act::Choose(ja, 2), &fonts),
            Some(Change::set(
                &["overlay", "script_font_map", "ja"],
                Value::List(vec![Value::Str("Genyo".into())])
            ))
        );
    }

    #[test]
    fn candidate_text_names_the_layer_file_and_fuzzy() {
        use karastella_core::discovery::{Candidate, Layer as L};
        let c = Candidate {
            layer: L::Folder,
            path: Some(std::path::PathBuf::from("/x/lyrics/Artist - Song.lrc")),
            audio: None,
            fuzzy: true,
        };
        assert_eq!(
            candidate_text(&c, &id),
            "歌詞資料夾：Artist - Song.lrc（模糊比對）"
        );
        let e = Candidate {
            layer: L::Embedded,
            path: None,
            audio: Some(std::path::PathBuf::from("/x/a.mp3")),
            fuzzy: false,
        };
        assert_eq!(candidate_text(&e, &id), "內嵌歌詞");
        let r = choose_row("這首".into(), vec!["a".into(), "b".into()]);
        assert_eq!((r.kind, r.current), (6, 0));
        assert_eq!(choose_row("x".into(), Vec::new()).current, -1);
    }

    #[test]
    fn lyrics_trees_read_old_and_new_forms() {
        let one = layer(&[(
            LYRICS_TREE,
            s("content://x/tree/primary%3Akarastella_lyrics"),
        )]);
        assert_eq!(lyrics_trees(&one).len(), 1);
        let two = layer(&[(
            LYRICS_TREE,
            Value::List(vec![
                s("content://x/tree/primary%3Aa"),
                s("content://x/tree/primary%3AMusic%2FL"),
            ]),
        )]);
        let t = lyrics_trees(&two);
        assert_eq!(t.len(), 2);
        assert_eq!(tree_slot(&t[1]), "Music_L");
        // 整個儲存空間（primary: 後面沒有路徑）
        assert_eq!(tree_slot("content://x/tree/primary%3A"), "primary_");
        assert!(lyrics_trees(&Layer::default()).is_empty());
    }

    #[test]
    fn music_scan_lists_audio_and_same_name_lyrics() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("music-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let a = base.join("歌曲").join("01 X");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("01 X.flac"), b"x").unwrap();
        std::fs::write(a.join("01 X.lrc"), b"x").unwrap();
        std::fs::write(a.join("02 Y.m4a"), b"x").unwrap();
        std::fs::write(a.join("note.txt"), b"x").unwrap();
        assert!(scan_music(&base, &|| true).is_none());
        let got = scan_music(&base, &|| false).unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(got.len(), 2);
        assert!(
            got[0].0.ends_with("01 X.flac")
                && got[0].1.as_ref().is_some_and(|l| l.ends_with("01 X.lrc"))
        );
        assert!(got[1].0.ends_with("02 Y.m4a") && got[1].1.is_none());
        assert_eq!(
            music_text(&base, &got[0].0, true, "（有歌詞）"),
            "歌曲/01 X/01 X.flac（有歌詞）"
        );
    }

    #[test]
    fn tree_labels_are_readable() {
        assert_eq!(
            tree_label(
                "content://com.android.externalstorage.documents/tree/primary%3AMusic%2FLyrics"
            ),
            "Music/Lyrics"
        );
        assert_eq!(
            tree_label("content://x/tree/1234-ABCD%3A%E6%AD%8C%E8%A9%9E"),
            "歌詞"
        );
        assert_eq!(tree_label("plain"), "plain");
        // 沒編碼過的「%」照原樣，不可以當掉
        assert_eq!(tree_label("content://x/tree/a%3A100%日"), "100%日");
        assert_eq!(tree_label("content://x/tree/a%3A100%"), "100%");
    }

    #[test]
    fn labels_lose_mnemonics_and_colons() {
        assert_eq!(label_text("對齊(&A)："), "對齊");
        assert_eq!(label_text("Alignment(&A):"), "Alignment");
        assert_eq!(label_text("配置(A)："), "配置");
        assert_eq!(label_text("顯示翻譯(&T)"), "顯示翻譯");
    }
}
