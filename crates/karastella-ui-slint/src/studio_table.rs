//! Studio Rust 版的歌詞表（studio-ui §1.2、§1.9）：核心的編輯工作階段
//! （`karastella_core::edit::session::Session`，和 Qt 版同一份）的列換成 Slint 的列。
//! 欄位與寫法照 Qt 版 `apps/karastella_studio/lyrics_table.py`：#（非主軌寫「〈軌名〉 #K」、讀音列空白）、行頭（`mm:ss.mmm`，
//! 沒存是「—」）、演唱者（「、」接起來，沒有是「—」）、單位（ルビ在字上方；有時間的字照前景色、沒時間的淡色）；
//! 原樣行與讀音列照整行的文字。字照 Qt 版的翻譯（情境 `LyricsTable`）。

use karastella_core::edit::groups::RowKind;
use karastella_core::edit::session::{RowView, Session, TrackLabel};
use karastella_core::ir::TrackRole;

/// 秒數寫法的時間（檢視 ▸ 時間格式 ▸ 秒數；Qt 版 `texts.clock_text` 的 seconds）：`3.120`，負數帶 `-`。
#[must_use]
pub fn seconds_text(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let a = ms.unsigned_abs();
    format!("{sign}{}.{:03}", a / 1000, a % 1000)
}

/// 半形空白、全形空白、tab、不換行空白（Qt 版 `lyrics_table.WHITESPACE`）。
pub(crate) const SPACES: [char; 4] = [' ', '\u{3000}', '\t', '\u{a0}'];

/// 字尾是空白。
#[must_use]
pub fn trailing_space(t: &str) -> bool {
    t.ends_with(SPACES)
}

thread_local! {
    /// 量字寬（字型檔讀過就留著）
    static MEASURE: std::cell::RefCell<crate::Measurer> = std::cell::RefCell::default();
}

/// 字中間每一個空白的中心在哪裡（占整個字寬的比例，0～1；字尾的不算，字寬也不含字尾）。Slint 不說一段字裡每一個字的位置，
/// 所以自己量；用比例，量的字型和畫的差一點也不會跑太遠。只能在畫面那條執行緒叫（測試在 `tests/studio_table_ui.rs`）。
#[must_use]
pub fn inner_spaces(text: &str, family: &str) -> Vec<f32> {
    let body = text.trim_end_matches(SPACES);
    if !body.contains(SPACES) {
        return Vec::new();
    }
    MEASURE.with(|m| {
        let mut m = m.borrow_mut();
        let mut width = |s: &str| m.text_width(family, 400, s, 16.0, 0.0);
        let total = width(body).max(1.0);
        body.match_indices(SPACES)
            .map(|(i, s)| ((width(&body[..i]) + width(s) / 2.0) / total) as f32)
            .collect()
    })
}

/// 空白可視化的樣式（UnitBox 的 ws-style：1 點、2 方框、3 底線、0 不畫；`[editor] whitespace_style` 沒設＝點）。
#[must_use]
pub fn whitespace_style(layer: Option<&karastella_core::settings::Layer>) -> i32 {
    match layer.and_then(|l| l.get(&["editor", "whitespace_style"])) {
        Some(karastella_core::settings::Value::Str(s)) => match s.as_str() {
            "box" => 2,
            "underline" => 3,
            "none" => 0,
            _ => 1,
        },
        _ => 1,
    }
}

/// 介面狀態的 `sheet_columns`（行頭時間, 演唱者）；沒寫的都顯示（Qt 版 viewprefs，PV-56）。
#[must_use]
pub fn sheet_columns(state: &serde_json::Map<String, serde_json::Value>) -> (bool, bool) {
    let m = state
        .get("sheet_columns")
        .and_then(serde_json::Value::as_object);
    let on = |k: &str| {
        m.and_then(|m| m.get(k))
            .and_then(serde_json::Value::as_bool)
            != Some(false)
    };
    (on("lineTime"), on("singer"))
}

/// 寫回介面狀態的 `sheet_columns`（其他鍵照留）。
pub fn store_sheet_columns(
    state: &mut serde_json::Map<String, serde_json::Value>,
    cols: (bool, bool),
) {
    let mut m = serde_json::Map::new();
    m.insert("lineTime".into(), serde_json::Value::Bool(cols.0));
    m.insert("singer".into(), serde_json::Value::Bool(cols.1));
    state.insert("sheet_columns".into(), serde_json::Value::Object(m));
}

/// 介面狀態的 `tap_pad`（檢視 ▸ 面板 ▸ 打點區）：沒改過的觸控裝置打開、其他關。
#[must_use]
pub fn tap_pad_shown(state: &serde_json::Map<String, serde_json::Value>, touch: bool) -> bool {
    state
        .get("tap_pad")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(touch)
}

/// 時間的顯示（Qt 版 `karastella_qt.texts.time_text`）：`mm:ss.mmm`，一小時以上加小時；負的加負號。
#[must_use]
pub fn time_text(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let ms = ms.unsigned_abs();
    let (h, rest) = (ms / 3_600_000, ms % 3_600_000);
    let (m, rest) = (rest / 60_000, rest % 60_000);
    let (s, frac) = (rest / 1000, rest % 1000);
    if h > 0 {
        format!("{sign}{h}:{m:02}:{s:02}.{frac:03}")
    } else {
        format!("{sign}{m:02}:{s:02}.{frac:03}")
    }
}

fn t(src: &str) -> String {
    crate::tc("LyricsTable", "", src)
}

/// 時間動作被擋下的原因（Qt 版 `editing.refusal_text`）。
#[must_use]
pub fn edit_refusal_text(r: karastella_core::edit::actions::Refusal) -> String {
    use karastella_core::edit::actions::Refusal;
    let e = |s: &str| crate::tc("Editing", "", s);
    match r {
        Refusal::NoSelection => e("先選一個單位或行。"),
        Refusal::NoStation => e("此處沒有可設定時間的位置。"),
        Refusal::NoTime => e("此位置尚無時間，無法微調。"),
        Refusal::NegativeAfterOffset => e("扣除全曲偏移後將成為負的時間，未變更。"),
        Refusal::OutOfRange => e("時間超出可儲存的範圍，未變更。"),
        Refusal::ReadOnly => e("此文件僅供檢視，無法修改。"),
        Refusal::Unchanged => e("時間沒有變。"),
    }
}

/// 軌名（Qt 版 `track_name`）：自訂名稱，或種類加序號；名稱重複時加序號。
#[must_use]
pub fn track_name(l: &TrackLabel) -> String {
    let base = match (&l.name, l.role) {
        (Some(n), _) if !n.is_empty() => n.clone(),
        (_, TrackRole::Main) => t("主歌詞"),
        (_, TrackRole::Simultaneous) => t("同時歌詞 {0}").replace("{0}", &l.ordinal.to_string()),
        (_, TrackRole::Romanization) => t("羅馬字 {0}").replace("{0}", &l.ordinal.to_string()),
        _ => t("翻譯 {0}").replace("{0}", &l.ordinal.to_string()),
    };
    if l.dup > 0 {
        t("{0} {1}")
            .replace("{0}", &base)
            .replace("{1}", &l.dup.to_string())
    } else {
        base
    }
}

/// 一行在歌詞表上的叫法（影響預覽的「行」欄）：主歌詞是行號，其他軌是「〈軌名〉 #K」；不在歌詞表上的是「—」。
#[must_use]
pub fn line_label(s: &Session, line: karastella_core::ir::Id) -> String {
    s.row_of_line(line)
        .and_then(|r| s.row_view(r))
        .map_or_else(|| "—".to_string(), |v| row_of(&v, None).number.to_string())
}

/// 一列換成畫面的列。`cursor`：打點游標在這一列時的站（打點模式中）。
#[must_use]
pub fn row_of(
    v: &RowView,
    cursor: Option<karastella_core::edit::selection::Station>,
) -> crate::StudioRow {
    row_in(v, cursor, &[])
}

/// 同 [`row_of`]，`ranges`：這一行在選取範圍裡的單位（每一段的第一個, 最後一個；多段選取時同一行可以有好幾段）。
#[must_use]
pub fn row_in(
    v: &RowView,
    cursor: Option<karastella_core::edit::selection::Station>,
    ranges: &[(usize, usize)],
) -> crate::StudioRow {
    use karastella_core::edit::selection::Station;
    let reading = v.kind == RowKind::Reading;
    let number = if reading {
        String::new()
    } else {
        match &v.label {
            None => v.number.to_string(),
            Some(l) => t("〈{0}〉 #{1}")
                .replace("{0}", &track_name(l))
                .replace("{1}", &v.number.to_string()),
        }
    };
    let head = match (reading, v.head) {
        (true, _) => String::new(),
        (false, Some(ms)) => time_text(ms),
        (false, None) => "—".into(),
    };
    let singer = if !v.singers.is_empty() {
        v.singers.join(&t("、"))
    } else if reading || v.raw.is_some() {
        String::new()
    } else {
        "—".into()
    };
    // 原樣行照原文、讀音列照整行的讀音；其他照單位
    let plain = v
        .raw
        .clone()
        .or_else(|| reading.then(|| v.reading_text.clone().unwrap_or_default()))
        .unwrap_or_default();
    let units: Vec<crate::StudioUnit> = if v.raw.is_some() || reading {
        Vec::new()
    } else {
        v.units
            .iter()
            .enumerate()
            .map(|(k, u)| crate::StudioUnit {
                text: u.text.as_str().into(),
                ruby: u.reading.clone().unwrap_or_default().into(),
                timed: u.start.is_some(),
                // 單位的開始（藍圖：方塊底下一行等寬字；沒有＝「—」）與唱過的判斷（-1＝沒有時間）
                time: u.start.map_or_else(|| "—".to_string(), time_text).into(),
                start_ms: u.start.map_or(-1.0, |ms| ms as f32),
                cursor: cursor == Some(Station::Unit(k)),
                in_range: ranges.iter().any(|&(a, b)| a <= k && k <= b),
                trail: trailing_space(&u.text),
                spaces: slint::ModelRc::default(),
                ..Default::default()
            })
            .collect()
    };
    crate::StudioRow {
        kind: kind_code(v.kind),
        mark: 0,
        number: number.into(),
        head: head.into(),
        singer: singer.into(),
        plain: plain.into(),
        reading,
        units: slint::ModelRc::new(slint::VecModel::from(units)),
        head_cursor: !reading && cursor == Some(Station::Head),
        end: v.end.map_or_else(|| "—".to_string(), time_text).into(),
        end_timed: v.end.is_some(),
        end_cursor: !reading && cursor == Some(Station::End),
        plain_cursor: reading && matches!(cursor, Some(Station::Reading(_) | Station::ReadingEnd)),
        font: slint::SharedString::default(),
        in_seg: false,
        ..Default::default()
    }
}

/// 一行的驗證問題（即時驗證的錯誤與警告；studio-ui §1.2）：行號旁的圖示、單位底下的線。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineProblems {
    /// 最重的：1＝警告、2＝錯誤
    pub worst: i32,
    /// 說明，一項一句
    pub tips: Vec<String>,
    /// 單位 → 1＝警告、2＝錯誤（行尾用 [`END_UNIT`]）
    pub units: std::collections::BTreeMap<usize, i32>,
}

/// [`LineProblems::units`] 裡的行尾。
pub const END_UNIT: usize = usize::MAX;

/// （軌, 行）→ 這一行的驗證問題。
pub type Problems =
    std::collections::HashMap<(karastella_core::ir::Id, karastella_core::ir::Id), LineProblems>;

/// 說明最多列幾項（其餘寫「另有幾項」）。
const TIPS_MAX: usize = 6;

/// 一行的問題寫成幾行字（工具提示、狀態列）。
#[must_use]
pub fn problem_tip(p: &LineProblems) -> String {
    let mut lines: Vec<String> = p.tips.iter().take(TIPS_MAX).cloned().collect();
    if p.tips.len() > TIPS_MAX {
        lines.push(t("（另有 {0} 項）").replace("{0}", &(p.tips.len() - TIPS_MAX).to_string()));
    }
    lines.join("\n")
}

/// 打點時剛蓋的那一站：`tip`＝比前一站早或同值的說明（馬上標出；驗證在離開打點後才重跑），None＝正常、拿掉先前標的
/// （tap-flow §2.3、§7）。有變才回 true。
pub fn mark_stamp(
    s: &Session,
    problems: &mut Problems,
    at: karastella_core::edit::selection::Selection,
    tip: Option<String>,
) -> bool {
    use karastella_core::edit::selection::Station;
    let Some((track, line)) = at.line else {
        return false;
    };
    let word = |list: Option<Option<usize>>| list.flatten();
    let unit = match at.station {
        Station::Head => None,
        Station::Unit(i) => Some(i),
        Station::End | Station::ReadingEnd | Station::KanaEnd => Some(END_UNIT),
        Station::Kana(k) => word(
            s.kana_stations(track, line)
                .and_then(|(l, _)| l.get(k).map(|x| x.0)),
        ),
        Station::Reading(k) => word(
            s.reading_stations(track, line)
                .and_then(|(l, _)| l.get(k).map(|x| x.0)),
        ),
    };
    let old = problems.get(&(track, line)).cloned();
    let mut p = old.clone().unwrap_or_default();
    match tip {
        Some(tip) => {
            p.worst = p.worst.max(1);
            if !p.tips.contains(&tip) {
                p.tips.push(tip);
            }
            if let Some(u) = unit {
                p.units.insert(u, 1);
            }
        }
        None => {
            if unit.is_none_or(|u| p.units.remove(&u).is_none()) {
                return false;
            }
            if p.units.is_empty() {
                p = LineProblems::default();
            }
        }
    }
    let new = (p.worst > 0).then_some(p);
    if new == old {
        return false;
    }
    match new {
        Some(p) => problems.insert((track, line), p),
        None => problems.remove(&(track, line)),
    };
    true
}

/// 選到讀音的第 `k` 站（打點停在那裡、或點了那一段）：（在第幾個單位, 標在讀音那一條〔否＝原文〕, 前面, 那一段, 後面）。
/// 單位只有一站、又沒有讀音時 None（標整格就好）。
fn kana_split(s: &Session, v: &RowView, k: usize) -> Option<(usize, bool, String, String, String)> {
    let (list, _) = s.kana_stations(v.track, v.line)?;
    let unit = list.get(k)?.0?;
    let parts: Vec<(usize, &str)> = list
        .iter()
        .enumerate()
        .filter(|(_, x)| x.0 == Some(unit))
        .map(|(i, x)| (i, x.1.as_str()))
        .collect();
    let ruby = v
        .units
        .get(unit)
        .is_some_and(|u| u.reading.as_deref().is_some_and(|r| !r.is_empty()));
    if parts.len() < 2 && !ruby {
        return None;
    }
    let of = |f: &dyn Fn(usize) -> bool| {
        parts
            .iter()
            .filter(|(i, _)| f(*i))
            .map(|(_, t)| *t)
            .collect::<String>()
    };
    Some((unit, ruby, of(&|i| i < k), of(&|i| i == k), of(&|i| i > k)))
}

/// 單位上面的讀音點在 `at`（0～1，占整份讀音的寬）時是第幾站（各段照字數分；假名等寬）。這個單位沒有讀音的站時 None。
#[must_use]
pub fn ruby_station(
    s: &Session,
    track: karastella_core::ir::Id,
    line: karastella_core::ir::Id,
    unit: usize,
    at: f32,
) -> Option<karastella_core::edit::selection::Station> {
    let (list, _) = s.kana_stations(track, line)?;
    let parts: Vec<(usize, usize)> = list
        .iter()
        .enumerate()
        .filter(|(_, x)| x.0 == Some(unit))
        .map(|(i, x)| (i, x.1.chars().count()))
        .collect();
    let all: usize = parts.iter().map(|p| p.1).sum();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let x = ((at.clamp(0.0, 1.0) * all as f32) as usize).min(all.saturating_sub(1));
    let mut sum = 0;
    for (i, n) in &parts {
        sum += n;
        if x < sum {
            return Some(karastella_core::edit::selection::Station::Kana(*i));
        }
    }
    parts
        .last()
        .map(|(i, _)| karastella_core::edit::selection::Station::Kana(*i))
}

/// 滑鼠停在有讀音的單位上時的提示：每一段讀音一行「假名　時間」（沒有時間寫「—」）。
#[must_use]
pub fn reading_tip(
    s: &Session,
    track: karastella_core::ir::Id,
    line: karastella_core::ir::Id,
    unit: usize,
) -> String {
    let list = s
        .kana_stations(track, line)
        .map(|x| x.0)
        .unwrap_or_default();
    let mut out = vec![t("讀音的時間：")];
    out.extend(list.into_iter().filter(|x| x.0 == Some(unit)).map(|x| {
        let time = x.2.map_or_else(|| "—".to_string(), time_text);
        format!("{}　{time}", x.1)
    }));
    out.join("\n")
}

/// 填好每個單位「字中間的空白在哪裡」（要先知道字型）。
fn mark_spaces(row: &crate::StudioRow, family: &str) {
    use slint::Model;
    for (i, mut u) in row.units.iter().enumerate() {
        let at = inner_spaces(&u.text, family);
        if !at.is_empty() {
            u.spaces = slint::ModelRc::new(slint::VecModel::from(at));
            row.units.set_row_data(i, u);
        }
    }
}

/// 編輯區（歌詞表、右欄分頁）給一種文字用的字型（PV-408）。正體中文的 Windows 上介面預設字型
/// 缺日文字時退回微軟正黑體，日文漢字變成中文字形）。用各平台內建、編輯用的無襯線字型；Slint 的 font-family 只收一個名稱，
/// 所以整格一個字型（不逐段）。認不出（`None`）＝空字串＝介面預設。
#[must_use]
pub fn edit_family(c: Option<karastella_core::fontrun::Cjk>) -> &'static str {
    use karastella_core::fontrun::Cjk;
    let Some(c) = c else { return "" };
    // （日, 繁中, 簡中, 韓）
    let [ja, hant, hans, ko] = if cfg!(windows) {
        [
            "Yu Gothic UI",
            "Microsoft JhengHei UI",
            "Microsoft YaHei UI",
            "Malgun Gothic",
        ]
    } else if cfg!(target_os = "macos") {
        [
            "Hiragino Sans",
            "PingFang TC",
            "PingFang SC",
            "Apple SD Gothic Neo",
        ]
    } else {
        [
            "Noto Sans CJK JP",
            "Noto Sans CJK TC",
            "Noto Sans CJK SC",
            "Noto Sans CJK KR",
        ]
    };
    match c {
        Cjk::Ja => ja,
        Cjk::ZhHant | Cjk::Zh => hant,
        Cjk::ZhHans => hans,
        Cjk::Ko => ko,
    }
}

/// 每條軌的歌詞字型（PV-408）：照這條軌的語言提示（主歌詞與同時歌詞用主軌的 `lang`，翻譯、羅馬字用自己的），
/// 沒有就照內容判斷（`fontrun::judge_track`，和桌面歌詞同一套）；都認不出＝介面預設。這首記住的「漢字當作」還沒接。
#[must_use]
pub fn track_families(
    doc: &karastella_core::ir::Document,
) -> std::collections::HashMap<karastella_core::ir::Id, &'static str> {
    use karastella_core::fontrun::{Cjk, judge_track};
    use karastella_core::ir::{LineKind, TrackRole};
    let main_lang = doc
        .tracks
        .iter()
        .find(|t| t.role == TrackRole::Main)
        .and_then(|t| t.lang.as_deref());
    doc.tracks
        .iter()
        .map(|t| {
            let lang = match t.role {
                TrackRole::Main => main_lang,
                TrackRole::Simultaneous => t.lang.as_deref().or(main_lang),
                _ => t.lang.as_deref(),
            };
            let texts: Vec<String> = t
                .lines
                .iter()
                .filter(|l| l.kind == LineKind::Lyric)
                .map(|l| l.words.iter().map(|w| w.text.as_str()).collect())
                .collect();
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let c = lang.and_then(Cjk::from_lang).or_else(|| judge_track(&refs));
            (t.id, edit_family(c))
        })
        .collect()
}

/// 一列的高（像素；和 `ui/studio.slint` 的歌詞表一樣：讀音列 26、其他 48）。
#[must_use]
pub fn row_height(kind: RowKind) -> f32 {
    effective_scale() * (kind_height(kind) + DENSITY.with(std::cell::Cell::get).deltas().0)
}

/// 各種列的高（像素，100% 時；主行 64、同時歌詞 56〔小一號方塊〕、翻譯與羅馬字等配對行 40、
/// 讀音列 32）。要和 `ui/studio.slint` 的歌詞表一樣（自動捲動照它算位置）。
#[must_use]
pub fn kind_height(kind: RowKind) -> f32 {
    match kind {
        RowKind::Main => 64.0,
        RowKind::Simultaneous => 56.0,
        RowKind::Translation | RowKind::Romanization => 40.0,
        RowKind::Reading => 32.0,
    }
}

/// 畫面的列種類（`StudioRow.kind`）：0＝主歌詞、1＝讀音列、2＝同時歌詞、3＝翻譯與羅馬字。
#[must_use]
pub fn kind_code(kind: RowKind) -> i32 {
    match kind {
        RowKind::Main => 0,
        RowKind::Reading => 1,
        RowKind::Simultaneous => 2,
        RowKind::Translation | RowKind::Romanization => 3,
    }
}

thread_local! {
    // 檢視 ▸ 文字大小（歌詞表的字與列高一起縮放；Slint 那邊是 StudioTable.text-scale＝它×基準字級的倍率）
    static TEXT_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    // 選項「編輯」頁的基準字級換成的倍率（`[editor] table_font_size` ÷ 9 pt；沒設＝1）
    static BASE_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    // 選項「編輯」頁的密度（`[editor] table_density`）
    static DENSITY: std::cell::Cell<Density> = const { std::cell::Cell::new(Density::Standard) };
}

/// 基準字級的 100%（pt；Qt 版的系統預設字級）：設成 9 pt＝倍率 1。
pub const BASE_POINT: f32 = 9.0;

/// 歌詞表的密度（studio-ergonomics §3；Qt 版 lyrics_table.DENSITIES）：只改間距、不改字級。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Compact,
    Standard,
    Loose,
}

impl Density {
    /// 設定值（`compact`、`standard`、`loose`；其他＝標準）。
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s {
            "compact" => Self::Compact,
            "loose" => Self::Loose,
            _ => Self::Standard,
        }
    }

    /// 和標準比（100% 時的像素）：（列高, 方塊左右的留白, 方塊之間）。照 Qt 版三組值的差
    /// （標準 (4, 3, 2, 8)、精簡 (2, 2, 1, 2)、寬鬆 (6, 5, 3, 16)：列高看最後一項、留白看第一項、之間看第二項）。
    #[must_use]
    pub fn deltas(self) -> (f32, f32, f32) {
        match self {
            Self::Compact => (-6.0, -2.0, -1.0),
            Self::Standard => (0.0, 0.0, 0.0),
            Self::Loose => (8.0, 2.0, 2.0),
        }
    }
}

/// 畫面上實際的縮放＝文字大小×基準字級的倍率（Slint 的 StudioTable.text-scale 設這個）。
#[must_use]
pub fn effective_scale() -> f32 {
    TEXT_SCALE.with(std::cell::Cell::get) * BASE_SCALE.with(std::cell::Cell::get)
}

/// 換選項的基準字級（pt；None＝系統預設）與密度。
pub fn set_table_look(point: Option<f32>, density: Density) {
    BASE_SCALE.with(|s| {
        s.set(point.map_or(1.0, |p| {
            (p / BASE_POINT).clamp(6.0 / BASE_POINT, 72.0 / BASE_POINT)
        }))
    });
    DENSITY.with(|d| d.set(density));
}

/// 目前的密度。
#[must_use]
pub fn density() -> Density {
    DENSITY.with(std::cell::Cell::get)
}

/// 換文字大小（1.0＝100%；範圍與記憶在 [`crate::studio_zoom`]）。
pub fn set_text_scale(scale: f32) {
    TEXT_SCALE.with(|s| s.set(scale));
}

/// 一列在哪裡：哪一軌哪一行、是不是讀音列、從表頂端算起的位置與高。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowPlace {
    pub track: karastella_core::ir::Id,
    pub line: karastella_core::ir::Id,
    pub reading: bool,
    pub top: f32,
    pub height: f32,
}

/// 每一列在哪裡（選取、捲動用）。
#[must_use]
pub fn row_places(s: &Session) -> Vec<RowPlace> {
    let mut out = Vec::new();
    let mut top = 0.0;
    for i in 0..s.row_count() {
        let Some(v) = s.row_view(i) else { continue };
        let reading = v.kind == RowKind::Reading;
        let height = row_height(v.kind);
        out.push(RowPlace {
            track: v.track,
            line: v.line,
            reading,
            top,
            height,
        });
        top += height;
    }
    out
}

/// 歌詞表上第 `row` 列的第 `k` 格是哪一站：單位之後的那一格是行尾。
#[must_use]
pub fn station_of_cell(
    s: &Session,
    row: usize,
    k: usize,
) -> karastella_core::edit::selection::Station {
    use karastella_core::edit::selection::Station;
    if s.row_view(row).is_some_and(|v| k >= v.units.len()) {
        Station::End
    } else {
        Station::Unit(k)
    }
}

/// 延伸選取的指令（`tag.extend.*`；studio-ui §1.9、§4.3）：錨點不動，另一端移一個單位、一行，或跳到行首、行尾、上下一頁、
/// 這條軌的開頭與結尾；只在同一條軌裡。`page`＝一頁幾行。不是這一類的指令、沒有選取時回 false。
pub fn extend(s: &mut Session, id: &str, page: usize) -> bool {
    use karastella_core::edit::selection::{Selection, Station};
    use karastella_core::edit::session::Move;
    let Some(what) = id.strip_prefix("tag.extend.") else {
        return false;
    };
    let dir = match what {
        "left" => Some(Move::Left),
        "right" => Some(Move::Right),
        "up" => Some(Move::Up),
        "down" => Some(Move::Down),
        _ => None,
    };
    if let Some(dir) = dir {
        s.extend_selection(dir);
        return true;
    }
    let sel = s.selection();
    let Some((track, line)) = sel.line else {
        return false;
    };
    // 這條軌的每一行與它有幾個單位
    let lines: Vec<(karastella_core::ir::Id, usize)> = (0..s.row_count())
        .filter_map(|i| s.row_view(i))
        .filter(|v| v.track == track && v.kind != RowKind::Reading)
        .map(|v| (v.line, v.units.len()))
        .collect();
    let Some(at) = lines.iter().position(|x| x.0 == line) else {
        return false;
    };
    let last = lines.len() - 1;
    let here = match sel.station {
        Station::Unit(k) => k,
        _ => 0,
    };
    let (row, unit) = match what {
        "home" => (at, 0),
        "end" => (at, usize::MAX),
        "pageUp" => (at.saturating_sub(page), here),
        "pageDown" => ((at + page).min(last), here),
        "trackStart" => (0, 0),
        "trackEnd" => (last, usize::MAX),
        _ => return false,
    };
    let st = match lines[row].1 {
        0 => Station::Head,
        n => Station::Unit(unit.min(n - 1)),
    };
    s.select_to(Selection::at(track, lines[row].0, st));
    true
}

/// 播放時跟著的位置：主歌詞每一列的（列號, 行頭, 從表頂端算起的位置, 高）。行頭沒有時間的不列。
#[must_use]
pub fn follow_points(s: &Session) -> Vec<(usize, i64, f32, f32)> {
    let mut out = Vec::new();
    let mut top = 0.0;
    for i in 0..s.row_count() {
        let Some(v) = s.row_view(i) else { continue };
        let h = row_height(v.kind);
        if v.kind == RowKind::Main
            && let Some(head) = v.head
        {
            out.push((i, head, top, h));
        }
        top += h;
    }
    out
}

/// 播放位置所在的那一列（行頭不晚於位置的最後一列；都還沒到時 None）。
#[must_use]
pub fn current_point(points: &[(usize, i64, f32, f32)], pos_ms: f64) -> Option<(usize, f32, f32)> {
    points
        .iter()
        .take_while(|(_, head, ..)| (*head as f64) <= pos_ms)
        .last()
        .map(|(i, _, top, h)| (*i, *top, *h))
}

/// 把畫面上的歌詞表換成 `new` 這一份，只動有變的格子：畫面上的元件留著，方向鍵移動、蓋章時不必整頁重建，按住滑鼠拖曳選取也不會斷。
/// 列數不同、或畫面上的不是這裡建的清單（[`rows_marked`]）時不動、把 `new` 還給呼叫端整份換上。
pub fn update_rows(
    now: &slint::ModelRc<crate::StudioRow>,
    new: slint::ModelRc<crate::StudioRow>,
) -> Result<usize, slint::ModelRc<crate::StudioRow>> {
    use slint::{Model, VecModel};
    let Some(rows) = now.as_any().downcast_ref::<VecModel<crate::StudioRow>>() else {
        return Err(new);
    };
    if rows.row_count() != new.row_count() {
        return Err(new);
    }
    let mut touched = 0;
    for (i, mut n) in new.iter().enumerate() {
        let Some(o) = rows.row_data(i) else { continue };
        if let Some(units) = o
            .units
            .as_any()
            .downcast_ref::<VecModel<crate::StudioUnit>>()
            && units.row_count() == n.units.row_count()
        {
            for (k, mut b) in n.units.iter().enumerate() {
                let Some(a) = units.row_data(k) else { continue };
                // 空白記號的位置一樣時沿用原本的那一份（清單比的是同不同一份，不是內容）
                if a.spaces.iter().eq(b.spaces.iter()) {
                    b.spaces = a.spaces.clone();
                }
                if a != b {
                    units.set_row_data(k, b);
                    touched += 1;
                }
            }
            n.units = o.units.clone();
        }
        if o != n {
            rows.set_row_data(i, n);
            touched += 1;
        }
    }
    Ok(touched)
}

/// 整份的列（2,000 行約 2 ms）。
#[must_use]
pub fn rows(s: &Session) -> slint::ModelRc<crate::StudioRow> {
    rows_marked(s, &std::collections::HashSet::new(), &Problems::new())
}

/// 行號旁的記號（studio-ui §1.2；Qt 版 lyrics_table.py 的行號欄圖示）：（軌, 行）→ 2＝假名對不上原文、
/// 1＝讀進來已切好、比切分規則粗（PV-170；`seg_info` 是 `Session::seg_differs` 的結果）。警示優先。
#[must_use]
pub fn row_marks(
    s: &Session,
    seg_info: &std::collections::HashSet<(karastella_core::ir::Id, karastella_core::ir::Id)>,
) -> std::collections::HashMap<(karastella_core::ir::Id, karastella_core::ir::Id), i32> {
    let mut m: std::collections::HashMap<_, i32> = seg_info.iter().map(|k| (*k, 1)).collect();
    for (t, l, _, _) in s.kana_misaligned() {
        m.insert((t, l), 2);
    }
    m
}

/// 記號的說明（Qt 版 `misaligned_tip` 與資訊圖示的提示；選到那一列時寫在狀態列）。沒有記號時 None。
#[must_use]
pub fn mark_tip(
    s: &Session,
    seg_info: &std::collections::HashSet<(karastella_core::ir::Id, karastella_core::ir::Id)>,
    track: karastella_core::ir::Id,
    line: karastella_core::ir::Id,
) -> Option<String> {
    if let Some((_, _, partial, gaps)) = s
        .kana_misaligned()
        .into_iter()
        .find(|(t, l, _, _)| *t == track && *l == line)
    {
        let wh = gaps.join(&t("、"));
        let head = match (partial, gaps.is_empty()) {
            (true, false) => t("部分對齊：「{0}」沒有讀音。").replace("{0}", &wh),
            (true, true) => t("部分對齊：部分假名與原文不一致。"),
            (false, false) => t("假名與原文不一致（「{0}」）。").replace("{0}", &wh),
            (false, true) => t("假名與原文不一致。"),
        };
        return Some(format!(
            "{head} {} {}",
            t("打點對象 4（假名）在這一行只蓋整行假名，不寫原文的時間。"),
            t("修改原文或假名後，請使用右鍵選單的「自動對齊假名」重新對齊。")
        ));
    }
    seg_info.contains(&(track, line)).then(|| {
        format!(
            "{} {}",
            t("此行讀入時已完成切分，與目前的切分規則不同：打點時依現有的單位停留。"),
            t("可按右鍵「依規則重切本行…」依目前的規則重切（將捨棄的時間會先列出）。")
        )
    })
}

/// 歌詞表畫的和核心現在的一樣嗎：選到的行看得見（有列號）、整列的底色在那一列；每一列的字與時間、框起來的那一站、
/// 選取範圍、多段都和重新算的相同。不一樣時回說明。測試在每個指令之後問；接著的指令照核心的選取做，畫在別處就會改錯。
#[cfg(kt_studio)]
pub fn mark_differs(s: &Session, table: &crate::StudioTable) -> Option<String> {
    use slint::Model;
    let row = s.selection().line.and_then(|(t, l)| s.row_of(t, l));
    if s.selection().line.is_some() && row.is_none() {
        return Some("選取在看不見的行".into());
    }
    let got = table.get_selected_row();
    if row.map_or(-1, |r| i32::try_from(r).unwrap_or(-1)) != got {
        return Some(format!("選取在 {row:?}、底色在第 {got} 列"));
    }
    // 一列裡和選取、內容有關的：（字、開始、框、在範圍裡）…，行頭、行尾
    let look = |r: crate::StudioRow| {
        let units: Vec<_> = (r.units.iter())
            .map(|u| (u.text, u.time, u.cursor, u.in_range))
            .collect();
        (
            (r.kind, r.head, r.plain, units),
            (r.end, r.end_cursor, r.head_cursor, r.plain_cursor, r.in_seg),
        )
    };
    let want = rows_marked(s, &std::collections::HashSet::new(), &Problems::new());
    let now = table.get_rows();
    if want.row_count() != now.row_count() {
        return Some(format!(
            "應該有 {} 列、畫了 {} 列",
            want.row_count(),
            now.row_count()
        ));
    }
    want.iter()
        .map(look)
        .zip(now.iter().map(look))
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| format!("第 {i} 列應該是 {a:?}、畫的是 {b:?}"))
}

/// 同 [`rows`]，另外標行號旁的記號（[`row_marks`]）、即時驗證的問題，打點模式中加上下一站、將覆寫的標示。
#[must_use]
pub fn rows_marked(
    s: &Session,
    seg_info: &std::collections::HashSet<(karastella_core::ir::Id, karastella_core::ir::Id)>,
    problems: &Problems,
) -> slint::ModelRc<crate::StudioRow> {
    let (info, next) = (s.tap_info(), s.tap_next());
    let marks = row_marks(s, seg_info);
    let fonts = track_families(s.document());
    // 打點模式中：游標那一站標出來（行頭、單位、行尾；照全假名打點的站框住它所在的單位；假名行的站框住讀音列）。
    // 平常：選到的單位（或讀音段所在的單位）、行尾那一格加框（行頭的選取是整列的底色）
    use karastella_core::edit::selection::Station;
    let tapping = s.tap().is_some();
    let sel = Some(s.selection());
    // 選取範圍（studio-ui §1.9；打點模式中沒有）：這條軌裡每一行範圍內的單位
    // 多段選取（Qt 版 multisel.py）：每一段都畫選取色
    let segments = if tapping { None } else { s.segment_spans() };
    // 同一行可以有兩段以上：分開記，中間沒選到的不塗
    let mut range: std::collections::HashMap<karastella_core::ir::Id, Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    let spans = match &segments {
        _ if tapping => Vec::new(),
        Some((_, segs)) => segs.clone(),
        None => s
            .range_lines()
            .map(|(_, lines)| vec![lines])
            .unwrap_or_default(),
    };
    for (l, u) in spans.into_iter().flatten() {
        if let Some(u) = u {
            range.entry(l).or_default().push(u);
        }
    }
    let range_track = if tapping {
        None
    } else if let Some((t, _)) = &segments {
        Some(*t)
    } else {
        s.range_lines().map(|(t, _)| t)
    };
    let all: Vec<crate::StudioRow> = (0..s.row_count())
        .filter_map(|i| s.row_view(i))
        .map(|v| {
            let st = sel
                .filter(|x| x.line == Some((v.track, v.line)))
                .map(|x| x.station);
            let reading = v.kind == RowKind::Reading;
            let c = match (reading, st) {
                (false, Some(Station::Kana(k))) => s
                    .kana_stations(v.track, v.line)
                    .and_then(|(list, _)| list.get(k).and_then(|e| e.0))
                    .map(Station::Unit),
                (false, Some(Station::KanaEnd)) => Some(Station::End),
                (false, Some(x @ (Station::Head | Station::Unit(_) | Station::End))) => Some(x),
                (true, Some(x @ (Station::Reading(_) | Station::ReadingEnd))) => Some(x),
                _ => None,
            };
            let c = if tapping {
                c
            } else {
                c.filter(|x| matches!(x, Station::Unit(_) | Station::End))
            };
            let r = (!reading && range_track == Some(v.track))
                .then(|| range.get(&v.line))
                .flatten();
            let mut row = row_in(&v, c, r.map_or(&[], Vec::as_slice));
            row.in_seg = !reading
                && segments.as_ref().is_some_and(|(t, segs)| {
                    *t == v.track && segs.iter().flatten().any(|(l, _)| *l == v.line)
                });
            let family = fonts.get(&v.track).copied().unwrap_or("");
            row.font = family.into();
            mark_spaces(&row, family);
            if !reading {
                row.mark = marks.get(&(v.track, v.line)).copied().unwrap_or(0);
                if let Some(p) = problems.get(&(v.track, v.line)) {
                    row.problem = p.worst;
                    row.problem_tip = problem_tip(p).into();
                    row.end_problem = p.units.get(&END_UNIT).copied().unwrap_or(0);
                    for (k, level) in &p.units {
                        with_unit(&row, *k, |u| u.problem = *level);
                    }
                }
                tap_face(s, &v, &mut row, st, info.as_ref(), next);
            } else if let Some(x) = st {
                reading_face(s, &v, &mut row, x);
            }
            // 空白行標了是／不是間奏（歌詞 ▸ 標註 ▸ 間奏 ▸；Qt 版 lyrics_table.py、PV-111）：演唱者欄看得到
            if v.kind == RowKind::Main && v.singers.is_empty() {
                match s.song_interlude().marks.get(&v.line) {
                    Some(true) => row.singer = t("♪ 間奏").into(),
                    Some(false) => row.singer = t("不是間奏").into(),
                    None => {}
                }
            }
            row
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(all))
}

/// 改一格（不在的格子不動）。
fn with_unit(row: &crate::StudioRow, k: usize, f: impl FnOnce(&mut crate::StudioUnit)) {
    use slint::Model;
    if let Some(mut u) = row.units.row_data(k) {
        f(&mut u);
        row.units.set_row_data(k, u);
    }
}

/// 打點模式的標示（tap-flow §2.1、§7；Qt 版 lyrics_table.set_tap_face）：下一站淡色預告、會被覆寫的時間加刪除線、
/// 照全假名打點時一起寫的單位淡色、沒有讀音的漢字註明；選到讀音的某一段時反白那一段（打點模式外也是）。
fn tap_face(
    s: &Session,
    v: &RowView,
    row: &mut crate::StudioRow,
    station: Option<karastella_core::edit::selection::Station>,
    info: Option<&karastella_core::edit::session::StationInfo>,
    next: Option<karastella_core::edit::selection::Selection>,
) {
    use karastella_core::edit::selection::Station;
    if let Some(Station::Kana(k)) = station
        && let Some((unit, ruby, lead, now, rest)) = kana_split(s, v, k)
    {
        with_unit(row, unit, |u| {
            let (a, b, c) = (lead.into(), now.into(), rest.into());
            if ruby {
                (u.ruby_lead, u.ruby_now, u.ruby_rest) = (a, b, c);
            } else {
                (u.text_lead, u.text_now, u.text_rest) = (a, b, c);
            }
        });
    }
    if let Some(i) = info.filter(|i| i.at.line == Some((v.track, v.line))) {
        match (i.at.station, i.coupled) {
            (Station::Kana(_), Some(Station::Unit(w))) => with_unit(row, w, |u| {
                u.pale = true;
                u.strike = i.coupled_existing.is_some();
                if i.no_reading {
                    u.note = t("沒有讀音").into();
                }
            }),
            (Station::Unit(w), _) if i.existing.is_some() => {
                with_unit(row, w, |u| u.strike = true);
            }
            (Station::End, _) => row.end_strike = i.existing.is_some(),
            _ => {}
        }
    }
    if let Some(n) = next.filter(|n| n.line == Some((v.track, v.line))) {
        let unit = |list: Option<(Option<usize>, bool)>| list.and_then(|x| x.0);
        match n.station {
            Station::Head => row.head_pale = true,
            Station::Unit(k) => with_unit(row, k, |u| u.pale = true),
            Station::End | Station::KanaEnd | Station::ReadingEnd => row.end_pale = true,
            Station::Kana(k) => {
                let w = unit(
                    s.kana_stations(v.track, v.line)
                        .and_then(|(l, _)| l.get(k).map(|x| (x.0, true))),
                );
                if let Some(w) = w {
                    with_unit(row, w, |u| u.pale = true);
                }
            }
            Station::Reading(k) => {
                let w = unit(
                    s.reading_stations(v.track, v.line)
                        .and_then(|(l, _)| l.get(k).map(|x| (x.0, true))),
                );
                if let Some(w) = w {
                    with_unit(row, w, |u| u.pale = true);
                }
            }
        }
    }
}

/// 讀音行打點：讀音列反白停在的那一段（行尾＝最後寫「行尾」）。
fn reading_face(
    s: &Session,
    v: &RowView,
    row: &mut crate::StudioRow,
    station: karastella_core::edit::selection::Station,
) {
    use karastella_core::edit::selection::Station;
    let Some((list, _)) = s.reading_stations(v.track, v.line) else {
        return;
    };
    let of = |r: std::ops::Range<usize>| {
        list.get(r)
            .unwrap_or_default()
            .iter()
            .map(|x| x.1.as_str())
            .collect::<String>()
    };
    match station {
        Station::Reading(k) if k < list.len() => {
            row.plain_lead = of(0..k).into();
            row.plain_now = of(k..k + 1).into();
            row.plain_rest = of(k + 1..list.len()).into();
        }
        Station::ReadingEnd => {
            row.plain_lead = format!("{} ", of(0..list.len())).into();
            row.plain_now = t("行尾").into();
        }
        _ => {}
    }
}

/// 開一個歌詞檔或專案檔（Qt 版 `Session.open` 的同一條路：讀檔有上限 `[limits] file_bytes`、專案檔照內容或副檔名認、
/// 歌詞檔經偵測、讀檔、讀完之後的辨識、這首記住的設定）。外掛格式照 [`crate::ext`]。失敗回給人看的原因。
pub fn open(
    path: &std::path::Path,
    layer: Option<&karastella_core::settings::Layer>,
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
) -> Result<Session, String> {
    use karastella_core::edit::open::{
        OpenFailure, OpenRequest, open_lyrics_with, open_project_with,
    };
    use karastella_core::edit::songrecord::SongRecord;
    use karastella_core::sandbox::{ReadFailure, read_any};
    use karastella_core::settings::files::{RecordKind, load_records};
    let settings =
        karastella_core::settings::Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    let bytes = read_any(path, settings.limits.file_bytes).map_err(|e| match e {
        ReadFailure::TooLarge { limit, .. } => format!("limit.file_size（{limit} bytes）"),
        ReadFailure::Io(e) => e.to_string(),
    })?;
    let records = cfg.map(|d| load_records(d, RecordKind::Lyrics));
    let lookup = |key: &serde_json::Map<String, serde_json::Value>| {
        records
            .as_ref()
            .and_then(|r| r.get(key))
            .and_then(|e| SongRecord::from_value(&e.value))
    };
    let failure = |e: OpenFailure| match e {
        OpenFailure::Unknown(_) => "format.unknown".to_string(),
        OpenFailure::Read(e) => format!("{}：{}", e.code, e.message),
        OpenFailure::Unavailable { format, .. } => format!("format.unavailable（{format}）"),
    };
    let is_project = karastella_core::project::is_project_path(path)
        || karastella_core::project::looks_like_project(&bytes);
    if is_project {
        return crate::ext::with_host(|host| open_project_with(host, &settings, &bytes, &lookup))
            .map(Session::from_project)
            .map_err(failure);
    }
    let req = OpenRequest {
        bytes,
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
        ext: path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default(),
        ..OpenRequest::default()
    };
    let opened = crate::ext::with_host(|host| open_lyrics_with(host, &settings, &req, &lookup))
        .map_err(failure)?;
    Ok(Session::from_opened(opened, req.bytes))
}

/// 開檔後提示列的文字（studio-ui §1.7；Qt 版 `document.summary_text`）；沒有要說的時候回空字串。
#[must_use]
pub fn summary_text(s: &Session) -> String {
    let r = s.recognition_summary();
    let n = |x: usize| i64::try_from(x).unwrap_or(i64::MAX);
    let d = |src: &str, x: usize| crate::tn("Document", src, n(x));
    let mut done = Vec::new();
    let mut attention = Vec::new();
    if r.translation > 0 {
        done.push(d("%n 行分到翻譯軌", r.translation));
    }
    if r.romanization > 0 {
        done.push(d("%n 行分到羅馬字軌", r.romanization));
    }
    if r.reading > 0 {
        done.push(d("%n 行變成讀音", r.reading));
    }
    if r.other > 0 {
        done.push(d("%n 項其他辨識（資訊行、結尾標記等）", r.other));
    }
    if r.suggested > 0 {
        attention.push(d("%n 行可能是同時歌詞", r.suggested));
    }
    if r.unclassified > 0 {
        attention.push(d("%n 行無法辨識", r.unclassified));
    }
    if r.doubts > 0 {
        attention.push(d("%n 處可能分軌錯誤", r.doubts));
    }
    if r.incomplete {
        attention.push(crate::tc("Document", "", "自動分軌未完成，本次整首未分軌"));
    }
    // 開頭像「名字：」、前綴辨識沒有拿掉的行很多（3 行以上、至少三分之一）：建議打開前綴辨識
    if r.prefix_like >= 3 && r.prefix_like * 3 >= r.lyric_lines {
        attention.push(d(
            "%n 行開頭類似「名字：」（如需視為演唱者，請在「選項 ▸ 慣例」中開啟「辨識演唱者前綴」，再重新開啟檔案）",
            r.prefix_like,
        ));
    }
    let sep = crate::tc("Document", "", "、");
    let mut parts = Vec::new();
    if !done.is_empty() {
        parts.push(crate::tf(
            "Document",
            "開檔時已辨識：{0}。",
            &[&done.join(&sep)],
        ));
    }
    if !attention.is_empty() {
        parts.push(crate::tf(
            "Document",
            "請留意：{0}。",
            &[&attention.join(&sep)],
        ));
    }
    parts.join(" ")
}

/// 欄名（Qt 版 `headerData`）。
#[must_use]
pub fn headers() -> [String; 4] {
    [t("#"), t("行頭"), t("演唱者"), t("單位")]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 多段選取、兩段在同一行：每一段各塗各的，中間沒選到的不塗；只有一段時照一般的範圍。
    #[test]
    fn two_sections_on_one_line_are_painted_apart() {
        use karastella_core::edit::selection::{Selection, Station};
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/001-basic.lrc");
        let mut s = open(&p, None, None).expect("開得起來");
        let row = (0..s.row_count())
            .filter_map(|i| s.row_view(i))
            .find(|v| v.units.len() >= 3)
            .expect("有三個單位以上的一行");
        let (n, last) = (
            s.row_of(row.track, row.line).expect("在第幾列"),
            row.units.len() - 1,
        );
        let at = |k| Selection::at(row.track, row.line, Station::Unit(k));
        let painted = |s: &Session| -> Vec<usize> {
            let r = rows(s).row_data(n).expect("那一列");
            r.units
                .iter()
                .enumerate()
                .filter(|(_, u)| u.in_range)
                .map(|(k, _)| k)
                .collect()
        };
        s.select(at(0));
        s.add_segment(at(last));
        assert_eq!(s.segment_count(), 2);
        assert_eq!(painted(&s), [0, last]);
        s.clear_segments();
        s.select(at(0));
        s.select_to(at(last));
        assert_eq!(painted(&s), (0..=last).collect::<Vec<_>>());
    }

    /// 打點區：沒改過的觸控裝置打開、其他關；改過的照介面狀態。
    #[test]
    fn tap_pad_follows_the_state_then_the_device() {
        let mut state = serde_json::Map::new();
        assert!(tap_pad_shown(&state, true));
        assert!(!tap_pad_shown(&state, false));
        state.insert("tap_pad".into(), false.into());
        assert!(!tap_pad_shown(&state, true));
        state.insert("tap_pad".into(), true.into());
        assert!(tap_pad_shown(&state, false));
    }

    /// 合成樣本（tests/fixtures/formats/a2/016-ruby.lrc，四行、第一行「漢字」有讀音）：開得起來、列數和工作階段一樣、
    /// 第一列的行號與行頭、單位與讀音（跨單位的讀音掛在第一個）；不存在的檔回錯誤。
    #[test]
    fn open_and_rows() {
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = open(&p, None, None).expect("開得起來");
        assert_eq!(s.row_count(), 4);
        let rows = rows(&s);
        assert_eq!(rows.row_count(), 4);
        let r0 = rows.row_data(0).expect("第一列");
        assert_eq!(r0.number, "1");
        assert_eq!(r0.head, "00:01.000");
        assert!(!r0.reading);
        let units: Vec<(String, String)> = r0
            .units
            .iter()
            .map(|u| (u.text.to_string(), u.ruby.to_string()))
            .collect();
        assert_eq!(
            units.iter().map(|u| u.0.as_str()).collect::<Vec<_>>(),
            ["漢", "字"]
        );
        // 跨兩個單位的一份讀音掛在第一個單位（核心的 UnitView；Qt 版同一份資料）
        assert_eq!(units[0].1, "かんじ");
        assert_eq!(units[1].1, "");
        assert!(open(&p.with_file_name("沒有這個檔.lrc"), None, None).is_err());
    }

    /// 打點中的標示：下一站淡色、會覆寫的時間加刪除線；照全假名打點停在讀音的哪一段反白哪一段、一起寫的單位淡色。
    #[test]
    fn tapping_marks_the_next_station_and_what_it_overwrites() {
        use karastella_core::edit::session::{TapMove, TapTarget};
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let mut s = open(&p, None, None).expect("開得起來");
        s.tap_enter(TapTarget::Word, true).expect("進得去");
        let r = rows(&s).row_data(0).expect("第一列");
        let u: Vec<crate::StudioUnit> = r.units.iter().collect();
        assert!(u[0].cursor && u[0].strike, "第一個單位已經有時間：會覆寫");
        assert!(u[1].pale && !u[0].pale, "下一站是第二個單位");
        s.tap_move(TapMove::Next).expect("往後一站");
        let r = rows(&s).row_data(0).expect("第一列");
        assert!(r.end_pale, "再下一站是行尾");
        // 照全假名打點：游標在「かんじ」上，一起寫第一個單位
        s.tap_exit();
        s.tap_enter(TapTarget::Kana, true).expect("進得去");
        s.tap_move(TapMove::PrevLine).ok();
        let r = rows(&s).row_data(0).expect("第一列");
        let u = r.units.row_data(0).expect("第一個單位");
        assert!(u.pale && !u.ruby_now.is_empty(), "{u:?}");
        assert_eq!(
            format!("{}{}{}", u.ruby_lead, u.ruby_now, u.ruby_rest),
            "かんじ"
        );
    }

    #[test]
    fn a_click_on_the_reading_finds_its_segment() {
        use karastella_core::edit::selection::Station;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = open(&p, None, None).expect("開得起來");
        let v = s.row_view(0).expect("第一列");
        let n = s.kana_stations(v.track, v.line).expect("有站").0;
        let of_first = n.iter().filter(|x| x.0 == Some(0)).count();
        assert_eq!(
            ruby_station(&s, v.track, v.line, 0, 0.0),
            Some(Station::Kana(0))
        );
        assert_eq!(
            ruby_station(&s, v.track, v.line, 0, 1.0),
            Some(Station::Kana(of_first - 1))
        );
        assert_eq!(ruby_station(&s, v.track, v.line, 99, 0.5), None);
    }

    #[test]
    fn a_stamp_before_the_previous_one_is_marked_at_once() {
        use karastella_core::edit::selection::{Selection, Station};
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = open(&p, None, None).expect("開得起來");
        let v = s.row_view(0).expect("第一列");
        let at = Selection::at(v.track, v.line, Station::Unit(1));
        let mut m = Problems::new();
        assert!(mark_stamp(&s, &mut m, at, Some("比前一個早".into())));
        assert!(
            !mark_stamp(&s, &mut m, at, Some("比前一個早".into())),
            "沒變"
        );
        let r = rows_marked(&s, &std::collections::HashSet::new(), &m)
            .row_data(0)
            .expect("第一列");
        assert_eq!((r.problem, r.problem_tip.as_str()), (1, "比前一個早"));
        assert_eq!(r.units.row_data(1).expect("第二個單位").problem, 1);
        // 重蓋成正常的：拿掉
        assert!(mark_stamp(&s, &mut m, at, None));
        assert!(m.is_empty());
    }

    #[test]
    fn follows_the_playhead() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = open(&p, None, None).expect("開得起來");
        let pts = follow_points(&s);
        assert_eq!(pts.len(), 4);
        assert_eq!(current_point(&pts, 500.0), None, "第一行之前沒有目前行");
        assert_eq!(current_point(&pts, 1_000.0).map(|c| c.0), Some(0));
        assert_eq!(current_point(&pts, 2_500.0).map(|c| c.0), Some(1));
        assert_eq!(current_point(&pts, 99_000.0).map(|c| c.0), Some(3));
        // 位置照列高累加
        assert_eq!(pts[1].2, 64.0);
    }

    /// 打點游標在照全假名打點的站時框住它所在的單位；走到行尾時最後一個單位後面畫線（行頭、單位以外的站也看得到）。
    #[test]
    fn cursor_on_kana_and_end_stations() {
        use karastella_core::edit::selection::Station;
        use karastella_core::edit::session::{TapMove, TapTarget};
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let mut s = open(&p, None, None).expect("開得起來");
        s.tap_set_whole_readings(true);
        s.tap_enter(TapTarget::Word, true).expect("進得了打點模式");
        s.tap_set_target(TapTarget::Kana).expect("換得了假名");
        assert!(matches!(s.selection().station, Station::Kana(_)));
        let r0 = rows(&s).row_data(0).expect("第一列");
        let framed: Vec<bool> = r0.units.iter().map(|u| u.cursor).collect();
        assert_eq!(framed, [true, false], "假名的第一站框住「漢」");
        assert!(!r0.end_cursor);
        // 往後走到這一行的行尾
        let first = s.selection().line;
        for _ in 0..10 {
            if s.selection().station == Station::KanaEnd {
                break;
            }
            s.tap_move(TapMove::Next).expect("走得動");
            assert_eq!(s.selection().line, first, "還在第一行");
        }
        assert_eq!(s.selection().station, Station::KanaEnd);
        let r0 = rows(&s).row_data(0).expect("第一列");
        assert!(r0.end_cursor, "行尾畫線");
        assert!(r0.units.iter().all(|u| !u.cursor));
    }

    /// 歌詞的字型（PV-408）：日文給日文字型（不吃介面預設、不退回微軟正黑體）、中文給中文字型、認不出＝空；
    /// 每一列帶著它那條軌的字型。
    #[test]
    fn lyric_fonts_follow_the_track() {
        use karastella_core::fontrun::{Cjk, judge_track};
        use slint::Model;
        assert_eq!(edit_family(None), "");
        assert_ne!(edit_family(Some(Cjk::Ja)), edit_family(Some(Cjk::ZhHant)));
        assert_eq!(edit_family(Some(Cjk::Zh)), edit_family(Some(Cjk::ZhHant)));
        if cfg!(windows) {
            assert_eq!(edit_family(Some(Cjk::Ja)), "Yu Gothic UI");
            assert_eq!(edit_family(Some(Cjk::ZhHant)), "Microsoft JhengHei UI");
        }
        assert_eq!(judge_track(&["海をみる", "空があおい"]), Some(Cjk::Ja));
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = open(&p, None, None).expect("開得起來");
        let fonts = track_families(s.document());
        assert_eq!(fonts.len(), s.document().tracks.len());
        let rows = rows(&s);
        for i in 0..rows.row_count() {
            let v = s.row_view(i).expect("這一列");
            assert_eq!(rows.row_data(i).expect("這一列").font, fonts[&v.track]);
        }
    }

    /// 只更新有變的格子：移一格選取只動兩個單位，清單還是同一份；列數變了、不是同一種清單時整份換。
    #[test]
    fn only_changed_cells_are_updated() {
        use karastella_core::edit::selection::{Selection, Station};
        use slint::Model;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let mut s = open(&p, None, None).expect("開得起來");
        let v = s.row_view(1).expect("第二列");
        s.select(Selection::at(v.track, v.line, Station::Unit(0)));
        let shown = rows(&s);
        let units = shown.row_data(1).expect("第二列").units;
        assert_eq!(update_rows(&shown, rows(&s)).ok(), Some(0), "沒變就不動");
        s.select(Selection::at(v.track, v.line, Station::Unit(1)));
        assert_eq!(
            update_rows(&shown, rows(&s)).ok(),
            Some(2),
            "舊的框與新的框"
        );
        let now = shown.row_data(1).expect("第二列").units;
        assert!(now == units, "單位的清單還是原本那一份");
        let framed: Vec<bool> = now.iter().map(|u| u.cursor).collect();
        assert_eq!(framed, [false, true]);
        // 和重新建一份的內容一樣
        for i in 0..shown.row_count() {
            let (a, b) = (shown.row_data(i).unwrap(), rows(&s).row_data(i).unwrap());
            assert_eq!(a.units.row_count(), b.units.row_count());
            assert_eq!((a.head, a.number, a.end), (b.head, b.number, b.end));
            for (x, y) in a.units.iter().zip(b.units.iter()) {
                assert_eq!(
                    (x.text, x.ruby, x.time, x.cursor),
                    (y.text, y.ruby, y.time, y.cursor)
                );
            }
        }
        // 行數不同：還給呼叫端
        s.select(Selection::at(v.track, v.line, Station::Head));
        let short = slint::ModelRc::new(slint::VecModel::from(vec![shown.row_data(0).unwrap()]));
        assert!(update_rows(&short, rows(&s)).is_err());
    }

    /// 延伸選取的每一個指令（正式版 ranges.py 的 extend、extend_jump）：行首、行尾、一頁、這條軌的頭尾；
    /// 沒有選取時不動。行尾那一格是最後一個單位的下一格。
    #[test]
    fn extending_the_selection() {
        use karastella_core::edit::selection::{Selection, Station};
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let mut s = open(&p, None, None).expect("開得起來");
        assert_eq!(row_places(&s).len(), 4);
        let v = s.row_view(1).expect("第二列");
        let n = v.units.len();
        assert!(n >= 2, "樣本的第二行要有兩個以上的單位");
        assert_eq!(station_of_cell(&s, 1, n - 1), Station::Unit(n - 1));
        assert_eq!(station_of_cell(&s, 1, n), Station::End);
        let lines: Vec<_> = (0..4).map(|i| s.row_view(i).expect("一列").line).collect();
        let at = |s: &Session| {
            let x = s.selection();
            (
                x.line.and_then(|(_, l)| lines.iter().position(|y| *y == l)),
                x.station,
            )
        };
        s.select(Selection::at(v.track, v.line, Station::Unit(1)));
        for (id, row, st) in [
            ("tag.extend.home", 1, Station::Unit(0)),
            ("tag.extend.end", 1, Station::Unit(n - 1)),
            ("tag.extend.trackStart", 0, Station::Unit(0)),
            ("tag.extend.pageDown", 2, Station::Unit(0)),
            ("tag.extend.pageUp", 0, Station::Unit(0)),
            ("tag.extend.left", 0, Station::Unit(0)),
        ] {
            assert!(extend(&mut s, id, 2), "{id}");
            assert_eq!(at(&s), (Some(row), st), "{id}");
        }
        assert!(extend(&mut s, "tag.extend.trackEnd", 2));
        assert_eq!(at(&s).0, Some(3), "到這條軌的最後一行");
        assert!(s.range().is_some(), "錨點還在第二行，中間都選到");
        assert!(!extend(&mut s, "edit.copy", 2), "不是延伸選取的指令");
    }

    #[test]
    fn time_text_like_qt() {
        assert_eq!(time_text(0), "00:00.000");
        assert_eq!(time_text(62_500), "01:02.500");
        assert_eq!(time_text(3_723_004), "1:02:03.004");
        assert_eq!(time_text(-1_500), "-00:01.500");
    }
}
