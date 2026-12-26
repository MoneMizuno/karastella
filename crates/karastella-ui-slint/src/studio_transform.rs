//! 整段平移、比例縮放（design/dialogs §8；studio-ui §2.2「時間標籤」；Qt 版 `apps/karastella_studio/transform.py`）。
//!
//! - 範圍：選取（有範圍時才列）／本行／全曲。位移（毫秒，正值＝延後）或比例／目標結束時間（固定點是範圍裡最早的時間）。
//! - 會動哪些時間：單位、行頭、行尾、讀音的逐字時間、翻譯軌、羅馬字軌、同時歌詞軌（預設全勾，PV-135；選取在非主軌時後三項停用）。
//! - 每改一個欄位就請核心重新試算（`transform_plan`）：寫明動到幾行、幾個時間、最早與最晚改前改後；變成負值或超出曲長時寫原因、
//!   套用停用；新出現的逆序或零間隔列出來、照樣可以套用。套用＝`transform_commit`（照修訂號），一步復原。
//! - 範圍下面寫明是第幾行、幾個單位；清單列出每個時間的改前改後（右鍵選單 D19：複製、複製清單）。

use karastella_core::diag::Location;
use karastella_core::edit::session::{
    Session, TransformChange, TransformOp, TransformParts, TransformRefusal, TransformScope,
    TransformWhat,
};
use karastella_core::ir::Id;

fn tt(s: &str) -> String {
    crate::tc("Transform", "", s)
}

/// 拿掉助記符：「(&X)」整段拿掉（中日文的寫法），單獨的 & 拿掉（英文寫在字中間，例：Rea&ding）；`&&` 留一個 &。
pub fn plain(s: String) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = crate::drop_lead(&s).chars().peekable();
    while let Some(c) = it.next() {
        if c == '(' && it.peek() == Some(&'&') {
            let rest: String = it.clone().take(3).collect();
            if rest.chars().nth(2) == Some(')') {
                it.nth(2);
                continue;
            }
        }
        if c == '&' {
            if it.peek() == Some(&'&') {
                it.next();
                out.push('&');
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// 輸入的時間 → 毫秒（Qt 版 `texts.parse_time`：`mm:ss.mmm`、`h:mm:ss.mmm`、`ss.mmm`，可以帶負號；小數不足三位補零）。
#[must_use]
pub fn parse_time(text: &str) -> Option<i64> {
    let t = text
        .trim()
        .replace('−', "-")
        .replace('：', ":")
        .replace('．', ".");
    if t.is_empty() {
        return None;
    }
    let sign = if t.starts_with('-') { -1 } else { 1 };
    let t = t.trim_start_matches(['+', '-']);
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if !frac.is_empty() && (!frac.chars().all(|c| c.is_ascii_digit()) || frac.len() > 3) {
        return None;
    }
    let parts: Vec<&str> = whole.split(':').collect();
    if !(1..=3).contains(&parts.len())
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let nums: Vec<i64> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    if nums.len() > 1 && nums[1..].iter().any(|&n| n >= 60) {
        return None;
    }
    let mut hms = vec![0i64; 3 - nums.len()];
    hms.extend(nums);
    let f: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<3}").parse().unwrap_or(0)
    };
    Some(sign * (((hms[0] * 60 + hms[1]) * 60 + hms[2]) * 1000 + f))
}

/// 不做的原因（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: TransformRefusal) -> String {
    match r {
        TransformRefusal::NothingToMove => tt("範圍內沒有需要變更的時間。"),
        TransformRefusal::Negative => tt("部分時間將成為負值（扣除全曲偏移後），無法套用。"),
        TransformRefusal::BeyondEnd => tt("部分時間將超出音檔的長度，無法套用。"),
        TransformRefusal::BadRatio => tt(
            "比例要大於 0；縮放到目標結束時間時，範圍裡要有兩個以上不同的時間，而且目標要晚於最早的時間。",
        ),
        TransformRefusal::NoSelection => tt("先選一行或一段。"),
        TransformRefusal::Stale => tt("文件已變更，請重新執行。"),
        TransformRefusal::ReadOnly => tt("此文件僅供檢視，無法修改。"),
    }
}

/// 對話框的狀態。
#[derive(Clone, Debug)]
pub struct Transform {
    pub scale: bool,
    /// 能選的範圍（照下拉的順序）
    pub scopes: Vec<TransformScope>,
    pub scope: usize,
    pub delta: i64,
    /// 0＝比例、1＝目標結束時間
    pub mode: usize,
    pub value: String,
    pub parts: [bool; 7],
    pub audio_ms: Option<i64>,
    /// 最近一次試算成功的修訂號
    pub revision: Option<u64>,
}

/// 時間清單的一列：第幾行、位置、改前、改後。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub line: String,
    pub place: String,
    pub before: String,
    pub after: String,
}

/// 試算後畫面要的東西。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub summary: String,
    pub issues: String,
    pub others_off: bool,
    pub can_apply: bool,
    /// 範圍是第幾行、幾個單位
    pub range: String,
    /// 每個時間的改前改後
    pub rows: Vec<Row>,
    /// 清單沒有列完時的說明
    pub more: String,
}

/// 行的稱呼：（軌名，主軌是空的；第幾行）。
fn line_number(s: &Session, track: Option<Id>, line: Id) -> (Option<String>, String) {
    let p = s.place(&Location {
        track,
        line: Some(line),
        ..Location::default()
    });
    (
        p.label.as_ref().map(crate::studio_table::track_name),
        p.number.map_or_else(|| "—".to_string(), |n| n.to_string()),
    )
}

/// 位置欄：行頭、第幾個單位（它的結尾、它的讀音）、行尾（Qt 版 `what_text`）。
#[must_use]
pub fn what_text(what: TransformWhat, word: Option<usize>, text: &str) -> String {
    let ts = |s: &str| crate::tc("Tidy", "", s);
    match (what, word) {
        (TransformWhat::Head, _) => return ts("行頭"),
        (TransformWhat::End, _) => return ts("行尾"),
        (TransformWhat::ReadingEnd, _) => return tt("假名行的行尾"),
        _ => {}
    }
    let Some(word) = word else {
        return ts("讀音");
    };
    let unit = ts("第 {0} 個單位「{1}」")
        .replace("{0}", &(word + 1).to_string())
        .replace("{1}", text);
    match what {
        TransformWhat::UnitEnd => tt("{0}的結尾").replace("{0}", &unit),
        TransformWhat::Reading => ts("{0}的讀音").replace("{0}", &unit),
        _ => unit,
    }
}

/// 時間清單的列（同一行只查一次行號）。
fn rows_of(s: &Session, changes: &[TransformChange]) -> Vec<Row> {
    let time = crate::studio_table::time_text;
    let mut at: Option<(Id, String)> = None;
    changes
        .iter()
        .map(|c| {
            if at.as_ref().is_none_or(|x| x.0 != c.line) {
                let text = match line_number(s, Some(c.track), c.line) {
                    (None, n) => n,
                    (Some(track), n) => crate::tc("LyricsTable", "", "〈{0}〉 #{1}")
                        .replace("{0}", &track)
                        .replace("{1}", &n),
                };
                at = Some((c.line, text));
            }
            Row {
                line: at.as_ref().map(|x| x.1.clone()).unwrap_or_default(),
                place: what_text(c.what, c.word, &c.text),
                before: time(c.before),
                after: time(c.after),
            }
        })
        .collect()
}

impl Transform {
    /// `has_range`：有選取範圍（「選取」才列出來、預設選它）。
    #[must_use]
    pub fn new(scale: bool, has_range: bool, audio_ms: Option<i64>) -> Transform {
        let mut scopes = Vec::new();
        if has_range {
            scopes.push(TransformScope::Selection);
        }
        scopes.extend([TransformScope::Line, TransformScope::All]);
        Transform {
            scale,
            scopes,
            scope: 0,
            delta: 0,
            mode: 0,
            value: "1.0".into(),
            parts: [true; 7],
            audio_ms,
            revision: None,
        }
    }

    /// 下拉裡的字。
    #[must_use]
    pub fn scope_texts(&self) -> Vec<String> {
        self.scopes
            .iter()
            .map(|s| {
                // 圓形選項：助記符留著（KRadio 畫面拿掉「&」、Alt＋字母可以按）
                tt(match s {
                    TransformScope::Selection => "選取(&S)",
                    TransformScope::Line => "本行(&L)",
                    TransformScope::All => "全曲(&W)",
                })
            })
            .collect()
    }

    fn op(&self) -> Option<TransformOp> {
        if !self.scale {
            return Some(TransformOp::Shift(self.delta));
        }
        if self.mode == 0 {
            self.value
                .trim()
                .parse::<f64>()
                .ok()
                .map(TransformOp::Scale)
        } else {
            parse_time(&self.value).map(TransformOp::ScaleTo)
        }
    }

    fn parts(&self) -> TransformParts {
        let p = self.parts;
        TransformParts {
            units: p[0],
            heads: p[1],
            ends: p[2],
            readings: p[3],
            translation: p[4],
            romanization: p[5],
            simultaneous: p[6],
        }
    }

    /// 範圍是第幾行、幾個單位；全曲與多段選取只寫共幾行（Qt 版 `range_text`）。
    fn range_text(&self, s: &Session) -> String {
        let scope = self
            .scopes
            .get(self.scope)
            .copied()
            .unwrap_or(TransformScope::Line);
        let Some((lines, units)) = s.transform_range(scope) else {
            return String::new();
        };
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return String::new();
        };
        let (n, units) = (lines.len().to_string(), units.to_string());
        if scope == TransformScope::All
            || (scope == TransformScope::Selection && s.segment_count() > 1)
        {
            return tt("共 {0} 行、{1} 個單位")
                .replace("{0}", &n)
                .replace("{1}", &units);
        }
        let (track, a) = line_number(s, None, first);
        let text = if lines.len() == 1 {
            tt("第 {0} 行，{1} 個單位")
                .replace("{0}", &a)
                .replace("{1}", &units)
        } else {
            tt("第 {0}～{1} 行，共 {2} 行、{3} 個單位")
                .replace("{0}", &a)
                .replace("{1}", &line_number(s, None, last).1)
                .replace("{2}", &n)
                .replace("{3}", &units)
        };
        match track {
            None => text,
            Some(t) => crate::tc("Validation", "", "〈{0}〉").replace("{0}", &t) + " " + &text,
        }
    }

    /// 照目前的欄位試算（Qt 版 `replan`）。
    pub fn replan(&mut self, s: &mut Session) -> View {
        let mut v = self.plan_view(s);
        v.range = self.range_text(s);
        v
    }

    fn plan_view(&mut self, s: &mut Session) -> View {
        self.revision = None;
        let Some(op) = self.op() else {
            return View {
                summary: tt(if self.mode == 0 {
                    "比例要大於 0；縮放到目標結束時間時，範圍裡要有兩個以上不同的時間，而且目標要晚於最早的時間。"
                } else {
                    "目標結束時間無效（例：01:23.456）。"
                }),
                ..View::default()
            };
        };
        if op == TransformOp::Shift(0) {
            return View {
                summary: tt("位移為 0：無需變更。"),
                ..View::default()
            };
        }
        let scope = self
            .scopes
            .get(self.scope)
            .copied()
            .unwrap_or(TransformScope::Line);
        match s.transform_plan(scope, op, self.parts(), self.audio_ms) {
            Err(e) => View {
                summary: refusal_text(e),
                ..View::default()
            },
            Ok(p) => {
                self.revision = Some(p.revision);
                let time = crate::studio_table::time_text;
                let summary = tt("動到 {0} 行、{1} 個時間；最早 {2} → {3}，最晚 {4} → {5}")
                    .replace("{0}", &p.lines.to_string())
                    .replace("{1}", &p.times.to_string())
                    .replace("{2}", &time(p.first.0))
                    .replace("{3}", &time(p.first.1))
                    .replace("{4}", &time(p.last.0))
                    .replace("{5}", &time(p.last.1));
                let issues = if p.issues.is_empty() {
                    String::new()
                } else {
                    let rows: Vec<String> = p
                        .issues
                        .iter()
                        .take(5)
                        .filter_map(|d| d.at.as_ref().and_then(|a| a.line))
                        .filter_map(|l| s.row_of_line(l))
                        .filter_map(|r| s.row_view(r))
                        .map(|v| crate::studio_table::row_of(&v, None).number.to_string())
                        .collect();
                    tt("⚠ 變更後將新增 {0} 處逆序或零間隔（第 {1} 行…）；仍可套用，驗證面板將列出這些項目。")
                        .trim_start_matches(['⚠', ' '])
                        .replace("{0}", &p.issues.len().to_string())
                        .replace("{1}", &if rows.is_empty() { "—".to_string() } else { rows.join(&tt("、")) })
                };
                View {
                    summary,
                    issues,
                    others_off: p.other_tracks_off,
                    can_apply: true,
                    range: String::new(),
                    rows: rows_of(s, &p.changes),
                    more: if p.times > p.changes.len() {
                        tt("只列出前 {0} 個時間。").replace("{0}", &p.changes.len().to_string())
                    } else {
                        String::new()
                    },
                }
            }
        }
    }
}

/// 固定的字。
pub fn texts(dlg: &crate::StudioTransformDialog, t: &Transform) {
    use slint::{ModelRc, SharedString, VecModel};
    let vm = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    dlg.set_window_title(
        tt(if t.scale {
            "比例縮放"
        } else {
            "整段平移"
        })
        .into(),
    );
    dlg.set_scale(t.scale);
    dlg.set_labels(vm(vec![
        tt("範圍"),
        // 欄位標籤留著助記符：Alt＋D 把焦點移到位移的數字框（KBuddy，PV-502）
        crate::tc("Transform", "", "位移（正值＝延後）(&D)："),
        // 單位不翻（每種語言都一樣）
        " ms".to_string(),
        tt("會動哪些時間"),
        // 縮放方式那一列不放標籤：右邊的圓形選項就是「比例(R)」「目標結束時間(N)」（Qt 版也沒有這一格的字；
        // 寫「比例」會和選項重複）
        String::new(),
        tt("固定點：範圍裡最早的時間（不動）。"),
    ]));
    dlg.set_scopes(vm(t.scope_texts()));
    dlg.set_modes(vm(vec![tt("比例(&R)"), tt("目標結束時間(&N)")]));
    dlg.set_value_text(t.value.as_str().into());
    dlg.set_value_hint(tt("例：01:23.456").into());
    let mut note = String::new();
    if t.audio_ms.is_none() {
        note.push_str(&tt("未載入音訊：不檢查是否超出曲長。"));
        note.push('\n');
    }
    note.push_str(&tt("套用後可用 Ctrl+Z 復原"));
    dlg.set_note(note.into());
    dlg.set_apply_text(tt(if t.scale { "縮放(&A)" } else { "平移(&A)" }).into());
    dlg.set_cancel_text(tt("取消").into());
    let im = |s: &str| plain(crate::tc("Impact", "", s));
    dlg.set_headers(vm(vec![im("行"), im("位置"), im("改前"), im("改後")]));
    dlg.set_menu_text(vm(vec![im("複製(&C)"), im("複製清單(&T)")]));
    let wk = slint::ComponentHandle::as_weak(dlg);
    dlg.on_copy(move |row| {
        if let Some(d) = wk.upgrade() {
            let _ = crate::shell::set_clipboard_text(&copy_text(&d, row));
        }
    });
}

/// 複製到剪貼簿的字（欄之間是 Tab）：`row`＝第幾列；-1＝全部，第一行是欄名。
#[must_use]
pub fn copy_text(dlg: &crate::StudioTransformDialog, row: i32) -> String {
    use slint::Model;
    let line = |r: &crate::TransformRow| {
        [&r.line, &r.place, &r.before, &r.after]
            .map(slint::SharedString::as_str)
            .join("\t")
    };
    let rows = dlg.get_rows();
    if let Ok(i) = usize::try_from(row) {
        return rows.row_data(i).as_ref().map(line).unwrap_or_default();
    }
    let head: Vec<String> = dlg.get_headers().iter().map(|h| h.to_string()).collect();
    std::iter::once(head.join("\t"))
        .chain(rows.iter().map(|r| line(&r)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 把狀態與試算結果填進畫面。
pub fn fill(dlg: &crate::StudioTransformDialog, t: &Transform, v: &View) {
    use slint::{ModelRc, VecModel};
    let names = [
        "單位(&U)",
        "行頭(&H)",
        "行尾(&E)",
        "讀音的逐字時間(&K)",
        "翻譯軌(&T)",
        "羅馬字軌(&O)",
        "同時歌詞軌(&I)",
    ];
    let parts: Vec<crate::TransformPart> = names
        .iter()
        .enumerate()
        .map(|(i, n)| crate::TransformPart {
            text: tt(n).into(),
            checked: t.parts[i],
            enabled: !(i >= 4 && v.others_off),
        })
        .collect();
    // 兩列：前四個（單位、行頭、行尾、讀音）、後三個（其他軌）
    dlg.set_parts_a(ModelRc::new(VecModel::from(parts[..4].to_vec())));
    dlg.set_parts_b(ModelRc::new(VecModel::from(parts[4..].to_vec())));
    dlg.set_delta(i32::try_from(t.delta).unwrap_or(0));
    dlg.set_summary(v.summary.as_str().into());
    dlg.set_issues(v.issues.as_str().into());
    dlg.set_can_apply(v.can_apply);
    dlg.set_range_text(v.range.as_str().into());
    dlg.set_more_text(v.more.as_str().into());
    let rows: Vec<crate::TransformRow> = v
        .rows
        .iter()
        .map(|r| crate::TransformRow {
            line: r.line.as_str().into(),
            place: r.place.as_str().into(),
            before: r.before.as_str().into(),
            after: r.after.as_str().into(),
        })
        .collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_time_like_the_qt_version() {
        assert_eq!(parse_time("01:23.456"), Some(83_456));
        assert_eq!(parse_time("1:02.5"), Some(62_500));
        assert_eq!(parse_time("-0.25"), Some(-250));
        assert_eq!(parse_time("1:00:00"), Some(3_600_000));
        assert_eq!(parse_time("1:60"), None);
        assert_eq!(parse_time("abc"), None);
        assert_eq!(parse_time("1.2345"), None);
    }

    #[test]
    fn mnemonics_are_dropped_in_every_language() {
        assert_eq!(plain("單位(&U)".into()), "單位");
        assert_eq!(plain("Rea&ding Times".into()), "Reading Times");
        assert_eq!(plain("A && B".into()), "A & B");
        assert_eq!(plain("&3  1.0×".into()), "1.0×");
    }

    #[test]
    fn selection_scope_is_listed_only_with_a_range() {
        assert_eq!(Transform::new(false, false, None).scopes.len(), 2);
        let t = Transform::new(true, true, Some(1000));
        assert_eq!(t.scopes[0], TransformScope::Selection);
        assert_eq!(t.op(), Some(TransformOp::Scale(1.0)));
    }
}
