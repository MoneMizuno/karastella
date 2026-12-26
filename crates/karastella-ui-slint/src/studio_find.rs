//! 尋找、取代、移至（design/dialogs §4；studio-ui §2.2「編輯」；Qt 版 `apps/karastella_studio/finding.py`）。
//!
//! - 尋找／取代是同一個不強制回應的視窗（取代多一列「取代為」與兩顆按鈕）。選項：區分大小寫、全半形視為相同（預設都不勾）、
//!   範圍（全部／主歌詞／同時歌詞／讀音／翻譯（含羅馬字），預設全部，PV-30）。F3／Shift+F3 在視窗上與主視窗都能用。
//! - 接著找：上一次找到的那一處之後；你自己改了選取時，從選取的位置找起（[`Finder::after`]）。
//! - 取代：目前選取就是上一次找到的那一處時取代它（走原地改字：會丟時間時先開影響預覽）再找下一處；不是時先找。
//!   讀音的那一處：沒有丟時間就直接套用，會丟時間時先開影響預覽。全部取代…：文字與讀音一起，一律先開影響預覽。
//! - 移至：時間（`mm:ss.mmm` 或秒數）→ 那個時間所在的主歌詞行；或軌＋行號（其他軌是那條軌裡的第幾行）。看不懂時當場寫明、不能按「移至」。
//!
//! 這裡是和畫面無關的部分（文字、選項、找到之後的說明、移至的目標）；接線在 `studio_app.rs`。

use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{FindHit, FindOptions, FindScope, Session};
use karastella_core::ir::Id;

use crate::studio_transform::plain;

fn t(s: &str) -> String {
    crate::tc("Finding", "", s)
}

/// 範圍（第一個是預設，PV-30）。
pub const SCOPES: [FindScope; 5] = [
    FindScope::All,
    FindScope::Main,
    FindScope::Simultaneous,
    FindScope::Reading,
    FindScope::Translation,
];

/// 範圍的名稱（照 [`SCOPES`] 的順序）。
#[must_use]
pub fn scope_texts() -> Vec<String> {
    SCOPES
        .iter()
        .map(|s| {
            t(match s {
                FindScope::All => "全部",
                FindScope::Main => "主歌詞",
                FindScope::Simultaneous => "同時歌詞",
                FindScope::Reading => "讀音",
                FindScope::Translation => "翻譯（含羅馬字）",
            })
        })
        .collect()
}

/// 畫面上的選項 → 核心的尋找選項。
#[must_use]
pub fn options(case_sensitive: bool, width_insensitive: bool, scope_index: i32) -> FindOptions {
    FindOptions {
        case_sensitive,
        width_insensitive,
        scope: usize::try_from(scope_index)
            .ok()
            .and_then(|i| SCOPES.get(i).copied())
            .unwrap_or(FindScope::All),
    }
}

/// 尋找／取代視窗的字（標題照模式）。助記符都留著：勾選框與按鈕（kit 的 KCheck／KButton）Alt＋字母按下去，
/// 欄位前面的標籤（KBuddy）Alt＋字母把焦點移到欄位（同 Qt 的 setBuddy）。
pub fn texts(dlg: &crate::StudioFindDialog, replace: bool) {
    dlg.set_window_title(t(if replace { "取代" } else { "尋找" }).into());
    dlg.set_replace_mode(replace);
    let labels: Vec<slint::SharedString> = [
        "尋找(&N)：",
        "取代為(&W)：",
        "範圍(&S)：",
        "區分大小寫(&C)",
        "全半形視為相同(&I)",
    ]
    .iter()
    .map(|s| t(s).into())
    .collect();
    dlg.set_labels(slint::ModelRc::from(labels.as_slice()));
    let buttons: Vec<slint::SharedString> = [
        "找下一個(&F)",
        "找上一個(&P)",
        "取代(&R)",
        "全部取代…(&A)",
        "關閉",
    ]
    .iter()
    .map(|s| t(s).into())
    .collect();
    dlg.set_buttons(slint::ModelRc::from(buttons.as_slice()));
    let scopes: Vec<slint::SharedString> = scope_texts().into_iter().map(Into::into).collect();
    dlg.set_scopes(slint::ModelRc::from(scopes.as_slice()));
}

/// 移至視窗的字。
pub fn goto_texts(dlg: &crate::StudioGotoDialog) {
    dlg.set_window_title(t("移至").into());
    let labels: Vec<slint::SharedString> = [
        "時間(&T)",
        "行(&L)",
        "例：01:23.456 或 83.5",
        "取消",
        "移至(&G)",
    ]
    .iter()
    .enumerate()
    // 第 3 個是提示字（輸入框裡的灰字），其餘是圓形選項與按鈕：留著助記符
    .map(|(i, s)| {
        if i == 2 {
            plain(t(s)).into()
        } else {
            t(s).into()
        }
    })
    .collect();
    dlg.set_labels(slint::ModelRc::from(labels.as_slice()));
}

/// 接著找的狀態：上一次找到的那一處，與那時的選取。
#[derive(Clone, Debug, Default)]
pub struct Finder {
    pub last: Option<(FindHit, Selection)>,
}

impl Finder {
    /// 從哪裡接著找：選取還是上一次找到時的那個 → 那一處之後；你自己改了選取 → 從選取找起（None）。
    #[must_use]
    pub fn after(&self, current: Selection) -> Option<(usize, usize, usize)> {
        self.last
            .as_ref()
            .filter(|(_, sel)| *sel == current)
            .map(|(h, _)| h.key)
    }

    /// 目前選取就是上一次找到的那一處時，回傳那一處（取代用）。
    #[must_use]
    pub fn current(&self, current: Selection) -> Option<&FindHit> {
        self.last
            .as_ref()
            .filter(|(_, sel)| *sel == current)
            .map(|(h, _)| h)
    }
}

/// 找到的那一處要選的站：單位（讀音選它所屬的單位），沒有單位時選行頭。
#[must_use]
pub fn station_of(hit: &FindHit) -> Selection {
    Selection::at(
        hit.track,
        hit.line,
        hit.word.map_or(Station::Head, Station::Unit),
    )
}

/// 那一行在哪裡：主軌「第 N 行」，其他軌「〈軌名〉 #K」（Qt 版 `_where`）。
#[must_use]
pub fn where_text(s: &Session, track: Id, line: Id) -> String {
    let Some(v) = s.row_of(track, line).and_then(|r| s.row_view(r)) else {
        return String::new();
    };
    match &v.label {
        None => t("第 {0} 行").replace("{0}", &v.number.to_string()),
        Some(l) => crate::tc("LyricsTable", "", "〈{0}〉 #{1}")
            .replace("{0}", &crate::studio_table::track_name(l))
            .replace("{1}", &v.number.to_string()),
    }
}

/// 找到之後的說明（Qt 版 `find`）：位置（共 N 處）、讀音、繞回。
#[must_use]
pub fn hit_text(s: &Session, hit: &FindHit, total: usize, wrapped: bool, forward: bool) -> String {
    let mut text = t("{0}（共 {1} 處）")
        .replace("{0}", &where_text(s, hit.track, hit.line))
        .replace("{1}", &total.to_string());
    if hit.reading {
        text = t("{0}：讀音").replace("{0}", &text);
    }
    if wrapped {
        text = t(if forward {
            "{0}；已從開頭繞回"
        } else {
            "{0}；已從結尾繞回"
        })
        .replace("{0}", &text);
    }
    text
}

/// 原始碼裡的每一處（位元組）：（開頭, 結尾）。
#[must_use]
pub fn source_spans(text: &str, query: &str, o: &FindOptions) -> Vec<(usize, usize)> {
    let mut at: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    at.push(text.len());
    karastella_core::edit::session::find_in_text(text, query, o)
        .into_iter()
        .map(|(a, b)| (at[a], at[b]))
        .collect()
}

/// 從目前的選取（位元組）往後或往前的下一處：（第幾處, 有沒有繞回）。
#[must_use]
pub fn source_next(
    spans: &[(usize, usize)],
    (from, to): (usize, usize),
    forward: bool,
) -> Option<(usize, bool)> {
    if spans.is_empty() {
        return None;
    }
    let hit = if forward {
        spans.iter().position(|s| s.0 >= to)
    } else {
        spans.iter().rposition(|s| s.1 <= from)
    };
    Some(hit.map_or_else(
        || (if forward { 0 } else { spans.len() - 1 }, true),
        |i| (i, false),
    ))
}

/// 原始碼裡找到之後的說明：第幾行（共 N 處）、繞回（Qt 版 `_find_in_source`）。
#[must_use]
pub fn source_hit_text(line: usize, total: usize, wrapped: bool, forward: bool) -> String {
    let text = t("{0}（共 {1} 處）")
        .replace("{0}", &t("第 {0} 行").replace("{0}", &line.to_string()))
        .replace("{1}", &total.to_string());
    if !wrapped {
        return text;
    }
    t(if forward {
        "{0}；已從開頭繞回"
    } else {
        "{0}；已從結尾繞回"
    })
    .replace("{0}", &text)
}

/// 找不到時的說明。
#[must_use]
pub fn not_found_text(query: &str) -> String {
    t("找不到「{0}」。").replace("{0}", query)
}

/// 取代一處之後那一行的新文字（`start`、`end` 是那一行文字裡的純量值索引）；讀音或索引不對時 None。
#[must_use]
pub fn replaced_line(s: &Session, hit: &FindHit, replacement: &str) -> Option<String> {
    if hit.reading {
        return None;
    }
    let v = s.row_of(hit.track, hit.line).and_then(|r| s.row_view(r))?;
    let text: String = v.units.iter().map(|u| u.text.as_str()).collect();
    let chars: Vec<char> = text.chars().collect();
    if hit.start > hit.end || hit.end > chars.len() {
        return None;
    }
    let mut out: String = chars[..hit.start].iter().collect();
    out.push_str(replacement);
    out.extend(&chars[hit.end..]);
    Some(out)
}

/// 取代一處讀音的預覽標題。
#[must_use]
pub fn reading_title() -> String {
    t("取代讀音")
}

/// 沒有可以取代的時的說明。
#[must_use]
pub fn nothing_text() -> String {
    t("沒有可取代的項目。")
}

/// 全部取代的預覽標題。
#[must_use]
pub fn replace_all_title(count: usize) -> String {
    t("全部取代（{0} 處）").replace("{0}", &count.to_string())
}

/// 全部取代套用之後的說明。
#[must_use]
pub fn replaced_text(count: usize) -> String {
    t("取代了 {0} 處（Ctrl+Z 復原）").replace("{0}", &count.to_string())
}

/// 原始碼模式的全部取代之後的說明：像打字一樣一處一處進去，復原也是一處一處。
#[must_use]
pub fn source_replaced_text(count: usize) -> String {
    t("取代了 {0} 處（每按一次 Ctrl+Z 復原一處）").replace("{0}", &count.to_string())
}

/// 移至的軌清單：(軌 id, 名稱)，照文件裡的順序（第一條是主歌詞）。
#[must_use]
pub fn goto_tracks(s: &Session) -> Vec<(Id, String)> {
    s.document()
        .tracks
        .iter()
        .enumerate()
        .map(|(i, tr)| (tr.id, crate::studio_table::track_name(&s.track_label(i))))
        .collect()
}

/// 移至的目標。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// 時間（毫秒，有效時間）
    Time(i64),
    /// 軌與行
    Line(Id, Id),
}

/// 輸入的時間 → 毫秒：`mm:ss.mmm` 之類，或秒數（可以有小數）；負的不算。
#[must_use]
pub fn parse_goto_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let ms = crate::studio_transform::parse_time(text).or_else(|| {
        text.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| (v * 1000.0).round() as i64)
    })?;
    (ms >= 0).then_some(ms)
}

/// 移至的目標與說明（看不懂或沒有那一行時目標是 None，說明寫原因）。
#[must_use]
pub fn goto_target(
    s: &Session,
    by_time: bool,
    time_text: &str,
    track: Option<Id>,
    number: i32,
) -> (Option<Target>, String) {
    if by_time {
        return match parse_goto_time(time_text) {
            Some(ms) => (Some(Target::Time(ms)), String::new()),
            None => (None, t("不是有效的時間（例：01:23.456 或 83.5）。")),
        };
    }
    let got = usize::try_from(number)
        .ok()
        .filter(|&n| n >= 1)
        .and_then(|n| s.goto_line(track, n));
    match got {
        Some((tr, l)) => (Some(Target::Line(tr, l)), String::new()),
        None => (
            None,
            t("這條軌沒有第 {0} 行。").replace("{0}", &number.to_string()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::session::Session;
    use karastella_core::plugins::host::{Host, NoCalls};
    use karastella_core::settings::Settings;

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .expect("讀得進來");
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    #[test]
    fn goto_time_accepts_clock_and_seconds() {
        assert_eq!(parse_goto_time("01:23.456"), Some(83_456));
        assert_eq!(parse_goto_time("83.5"), Some(83_500));
        assert_eq!(parse_goto_time(" 2 "), Some(2_000));
        assert_eq!(parse_goto_time("-1"), None);
        assert_eq!(parse_goto_time("abc"), None);
        assert_eq!(parse_goto_time(""), None);
    }

    #[test]
    fn options_default_scope_is_all() {
        assert_eq!(options(false, false, 0).scope, FindScope::All);
        assert_eq!(options(false, false, 3).scope, FindScope::Reading);
        assert_eq!(options(false, false, 99).scope, FindScope::All);
        assert_eq!(options(false, false, -1).scope, FindScope::All);
    }

    #[test]
    fn find_then_replace_text_and_resume() {
        let mut s = session(
            "[00:01.00]<00:01.00>一<00:01.50>行<00:02.00>\n[00:03.00]<00:03.00>二<00:03.50>行<00:04.00>\n",
        );
        let o = options(false, false, 0);
        let (h, wrapped) = s.find_next("行", &o, None, true).expect("找得到");
        assert!(!wrapped);
        assert_eq!(h.word, Some(1));
        assert_eq!(replaced_line(&s, &h, "列").as_deref(), Some("一列"));
        assert_eq!(
            where_text(&s, h.track, h.line),
            t("第 {0} 行").replace("{0}", "1")
        );
        // 選到它之後接著找：從那一處之後
        let sel = station_of(&h);
        s.select(sel);
        let f = Finder {
            last: Some((h.clone(), sel)),
        };
        assert_eq!(f.after(s.selection()), Some(h.key));
        assert!(f.current(s.selection()).is_some());
        let (h2, _) = s
            .find_next("行", &o, f.after(s.selection()), true)
            .expect("下一處");
        assert_ne!(h2.line, h.line);
        // 你自己改了選取：從選取找起
        s.select(Selection::at(h.track, h.line, Station::Head));
        assert_eq!(f.after(s.selection()), None);
        assert!(f.current(s.selection()).is_none());
        assert_eq!(s.find_all("行", &o).len(), 2);
    }

    #[test]
    fn goto_line_and_bad_number() {
        let s = session("[00:01.00]一\n[00:03.00]二\n");
        let (got, why) = goto_target(&s, false, "", None, 2);
        assert!(matches!(got, Some(Target::Line(_, _))) && why.is_empty());
        let (got, why) = goto_target(&s, false, "", None, 9);
        assert!(got.is_none() && why.contains('9'));
        let (got, _) = goto_target(&s, true, "00:03.00", None, 1);
        assert_eq!(got, Some(Target::Time(3_000)));
        assert_eq!(goto_tracks(&s).len(), 1);
    }
}
