//! 開檔時的辨識結果（studio-ui §1.7、§2.2「工具 ▸ 慣例 ▸ 開檔時的辨識結果…」與提示列的「檢視…」；design/dialogs §9.3；
//! Qt 版 `apps/karastella_studio/recognition.py` 的 `entries`、`section_of`、`describe` 與 `ResultsDialog`）。
//! 畫面是 `ui/recog.slint` 的 `StudioRecogDialog`。
//!
//! - 照分區列出開檔時辨識做了什麼（分區的順序同 Qt 版 `SECTIONS`）；「分到哪條軌的行」再依目標軌分小區；沒有內容的區不顯示。
//! - 有改動的項目各有一個勾選——勾著的是還原著的。同一組（碰到同一行）一起勾；附帶的項目跟著同一組；只是提示的只列出。
//!   之後被改過的項目停用並寫原因。分區與小區的勾選＝底下能勾的全部（Slint 沒有三態：全部勾著才勾，PV-405）。
//! - 「套用（還原 N 項、重新套用 M 項）」：核心 `recognition_plan(還原, 重新套用)` → `revert_commit`，一個復原步驟；
//!   套用後照目前的狀態整份重寫這首記住的設定（主視窗交進來的 [`Forget`]）。
//! - 「這首不自動分軌」：勾了，自動分軌的組全部還原並停用；取消勾選回到打開時的樣子。只改這一項時只寫紀錄。
//!
//! - 按兩下一項＝跳至那一行（主視窗換選取、捲到那一列；同 Qt 版按兩下）。
//!
//! - 鍵盤同 Qt 版：↑↓ 移動、Enter 跳至位置、Space 切換勾選、Shift+F10／選單鍵＝這一列的選單（右鍵同一份）。
//!
//! 和 Qt 版不同（簡化，PV-405）：沒有樹（扁平清單＋縮排）、分區勾選沒有「部分」、選單沒有收合／展開這一區。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::session::{ItemRole, Session, UnitState, item_role};
use karastella_core::edit::songrecord::family_of_item;
use karastella_core::ir::Id;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::studio_recog::{Forget, Host};
use crate::studio_transform::plain;

fn t(s: &str) -> String {
    plain(crate::tc("Recognition", "", s))
}

/// 分區的順序（Qt 版 `SECTIONS`；效果疊層排在最前面——它在所有辨識之前跑）。
pub const SECTIONS: &[&str] = &[
    "layers",
    "moved",
    "reading_ab",
    "reading_c",
    "reading_same",
    "unaligned",
    "suggested",
    "unclassified",
    "too_big",
    "incomplete",
    "reordered",
    "lost_times",
    "readings_removed",
    "independent",
    "reanchored",
    "no_raw",
    "doubts",
    "neutral_first",
    "all_neutral",
    "repaired",
    "info",
    "title_display",
    "credits",
    "end_mark",
    "prefix",
    "singers",
];

/// 分區的標題（Qt 版 `section_text`）。
#[must_use]
pub fn section_text(key: &str) -> String {
    t(match key {
        "layers" => "效果疊層（ASS）",
        "moved" => "分到哪條軌的行",
        "reading_ab" => "變成讀音的行（有依據 (a) 或 (b)）",
        "reading_c" => "變成讀音的行（只靠 (c) 或雙行檔）",
        "reading_same" => "變成讀音的行（和主行文字相同）",
        "unaligned" => "未對齊的整行假名",
        "suggested" => "建議改為同時歌詞軌的行",
        "unclassified" => "無法辨識的",
        "too_big" => "未分軌的同時間行組（組過大）",
        "incomplete" => "未處理完成",
        "reordered" => "多時間行的重新排列",
        "lost_times" => "捨棄的時間",
        "readings_removed" => "移動行時移除的讀音",
        "independent" => "改為 independent 的行",
        "reanchored" => "變更錨點的檔頭標籤",
        "no_raw" => "無原文可保持原樣寫出的假名行",
        "doubts" => "可能分軌錯誤的提示",
        "neutral_first" => "第一行為中性、整組未分軌的同時間行組",
        "all_neutral" => "整組皆為中性、未分軌的同時間行組",
        "repaired" => "辨識移動之行的原有配對",
        "info" => "資訊行",
        "title_display" => "顯示標題",
        "credits" => "補上的製作資訊",
        "end_mark" => "結尾標記",
        "prefix" => "演唱者前綴",
        "singers" => "新增的演唱者",
        other => other,
    })
}

/// 這一項放在哪一區（Qt 版 `section_of`）；cue 內的一行併進它去處的那一列（不另列）時 None。
#[must_use]
pub fn section_of(kind: &str, data: &serde_json::Value) -> Option<&'static str> {
    let s = |k: &str| data.get(k).and_then(serde_json::Value::as_str);
    Some(match kind {
        "reading" => match s("basis") {
            Some("a_or_b" | "a_and_b") => "reading_ab",
            Some("same") => "reading_same",
            _ => "reading_c",
        },
        "group_skipped" => match s("why") {
            Some("too_big") => "too_big",
            Some("neutral_first") => "neutral_first",
            _ => "all_neutral",
        },
        "layer_copy" => "layers",
        "moved" => "moved",
        "unaligned" => "unaligned",
        "incomplete" => "incomplete",
        "reordered" => "reordered",
        "lost_times" => "lost_times",
        "readings_removed" => "readings_removed",
        "made_independent" => "independent",
        "reanchored" => "reanchored",
        "no_raw" => "no_raw",
        "maybe_wrong" => "doubts",
        "repaired" => "repaired",
        "info_line" => "info",
        "title_display" => "title_display",
        "credit_added" => "credits",
        "end_mark" => "end_mark",
        "prefix" | "continued" => "prefix",
        "singer_added" | "singer_reading" => "singers",
        _ => return None,
    })
}

/// 清單的一項（Qt 版 `entries` 的一個 dict）。
#[derive(Clone, Debug)]
pub struct Entry {
    pub section: &'static str,
    /// 有改動的、附帶的、只是提示的
    pub role: ItemRole,
    /// 一起還原的那一組（`revert_units` 的索引；只是提示的 None）
    pub unit: Option<usize>,
    /// 自動分軌的項目（「這首不自動分軌」一起還原）
    pub split: bool,
    /// 小區（只有「分到哪條軌的行」：目標軌的名稱）
    pub sub: Option<String>,
    /// 歌詞表上的行號（不在文件裡時 None）
    pub number: Option<String>,
    pub text: String,
    pub describe: String,
    /// 跳至的位置：目前文件裡的（軌, 行）；不在文件裡時 None
    pub jump: Option<(Id, Id)>,
    /// 認不出的成對行（依慣例辨識的預覽可以逐行選分類；Qt 版 `choice_line`）
    pub choice_line: Option<Id>,
}

/// 跳至某一軌的某一行（主視窗換選取、捲到那一列）。
pub type Jump = Rc<dyn Fn(Id, Id)>;

/// 辨識結果逐項＋開檔時診斷來的建議與認不出的（只列出）。
#[must_use]
pub fn entries(s: &Session) -> Vec<Entry> {
    let rec = s.recognition();
    entries_from(
        s,
        &rec.items,
        &rec.diagnostics,
        &s.revert_units(),
        s.recognized_document(),
        s.baseline_document(),
    )
}

/// 同 [`entries`]，資料來源由呼叫端給：開檔時的辨識（`recognition`、`revert_units`、辨識後與讀入時的文件），
/// 或依慣例辨識的試算（`convention_result`：項目、組、辨識後、辨識前）。
#[must_use]
pub fn entries_from(
    s: &Session,
    items: &[karastella_core::recognize::Item],
    diagnostics: &[karastella_core::diag::Diagnostic],
    units: &[karastella_core::edit::session::RevertUnit],
    r0: Option<&karastella_core::ir::Document>,
    base: Option<&karastella_core::ir::Document>,
) -> Vec<Entry> {
    use karastella_core::recognize::Item;
    let doc = s.document();
    let docs: Vec<&karastella_core::ir::Document> =
        std::iter::once(doc).chain(r0).chain(base).collect();
    let text_of = |id: Id| -> Option<String> {
        docs.iter().find_map(|d| {
            d.tracks.iter().find_map(|t| {
                t.lines
                    .iter()
                    .find(|l| l.id == id)
                    .map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<String>())
            })
        })
    };
    // 歌詞表上的行號（目前的文件裡那一行；讀音列不算）
    let at = |id: Id| -> Option<(Id, Id)> {
        doc.tracks
            .iter()
            .find(|t| t.lines.iter().any(|l| l.id == id))
            .map(|t| (t.id, id))
    };
    let numbers: std::collections::HashMap<Id, String> = (0..s.row_count())
        .filter_map(|i| s.row_view(i))
        .filter(|v| v.kind != karastella_core::edit::groups::RowKind::Reading)
        .map(|v| (v.line, v.number.to_string()))
        .collect();
    let label_in_r0 = |track: Id| -> Option<String> {
        let d = r0?;
        let i = d.tracks.iter().position(|x| x.id == track)?;
        karastella_core::edit::session::track_labels(&d.tracks)
            .get(i)
            .map(crate::studio_table::track_name)
    };
    // cue 內的一行：它去處的那一列加註（不另列）
    let cue_lines: std::collections::HashSet<Id> = items
        .iter()
        .filter_map(|it| match it {
            Item::CueLine { line, .. } => Some(*line),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let data = serde_json::to_value(it).unwrap_or_default();
        let kind = data
            .get("item")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let Some(section) = section_of(kind, &data) else {
            continue;
        };
        let (line, host): (Option<Id>, Option<Id>) = match it {
            Item::Moved { line, .. }
            | Item::LostTimes { line, .. }
            | Item::ReadingsRemoved { line, .. }
            | Item::MadeIndependent { line }
            | Item::NoRaw { line }
            | Item::Repaired { line, .. }
            | Item::CueLine { line, .. }
            | Item::LayerCopy { line, .. }
            | Item::InfoLine { line }
            | Item::TitleDisplay { line }
            | Item::CreditAdded { line, .. }
            | Item::EndMark { line }
            | Item::Prefix { line, .. }
            | Item::Continued { line, .. } => (Some(*line), None),
            Item::Reading { line, host, .. } | Item::Unaligned { line, host } => {
                (Some(*line), Some(*host))
            }
            Item::GroupSkipped { lines, .. } | Item::Reordered { lines } => {
                (lines.first().copied(), None)
            }
            Item::Reanchored { to, .. } => (Some(*to), None),
            Item::MaybeWrong { .. }
            | Item::Incomplete
            | Item::SingerAdded { .. }
            | Item::SingerReading { .. } => (None, None),
        };
        let track = match it {
            Item::Moved { track, .. }
            | Item::MaybeWrong {
                track: Some(track), ..
            } => label_in_r0(*track),
            _ => None,
        };
        let singer = match it {
            Item::SingerAdded { singer } | Item::SingerReading { singer } => docs
                .iter()
                .find_map(|d| d.singers.iter().find(|x| x.id == *singer))
                .map(|x| x.name.clone()),
            _ => None,
        };
        let host_text = host.and_then(text_of).unwrap_or_else(|| "—".into());
        let mut describe = describe(kind, &data, &host_text, track.as_deref());
        if line.is_some_and(|l| cue_lines.contains(&l))
            && matches!(kind, "moved" | "reading" | "unaligned")
        {
            describe = t("{0}（cue 內的一行）").replace("{0}", &describe);
        }
        out.push(Entry {
            section,
            role: item_role(it),
            unit: units.iter().position(|u| u.items.contains(&i)),
            split: family_of_item(it) == "split",
            sub: (kind == "moved").then(|| {
                track
                    .as_deref()
                    .map_or_else(String::new, |n| t("分到「{0}」").replace("{0}", n))
            }),
            number: line.or(host).and_then(|l| numbers.get(&l).cloned()),
            text: singer
                .or_else(|| line.and_then(text_of))
                .unwrap_or_default(),
            describe,
            jump: line.and_then(at).or_else(|| host.and_then(at)),
            choice_line: None,
        });
    }
    // 開檔時的診斷：建議改成同時歌詞軌、認不出的（只列出）
    for d in diagnostics {
        let section = match d.code.as_str() {
            "recognize.suggest_simultaneous" => "suggested",
            "recognize.unclassified" => "unclassified",
            _ => continue,
        };
        let line = d.at.as_ref().and_then(|a| a.line);
        out.push(Entry {
            section,
            role: ItemRole::Note,
            unit: None,
            split: false,
            sub: None,
            number: line.and_then(|l| numbers.get(&l).cloned()),
            text: line.and_then(text_of).unwrap_or_default(),
            describe: if section == "suggested" {
                t("保留在主軌；可使用「移到軌」")
            } else {
                t("無法區分是翻譯、讀音或另一部；保留在主軌")
            },
            jump: line.and_then(at),
            choice_line: if section == "unclassified" {
                line
            } else {
                None
            },
        });
    }
    out
}

/// 「說明」欄（Qt 版 `describe`）。
#[must_use]
pub fn describe(kind: &str, data: &serde_json::Value, host: &str, track: Option<&str>) -> String {
    let n = |k: &str| {
        data.get(k)
            .map(|v| {
                v.as_array()
                    .map_or_else(|| v.as_u64().unwrap_or(0), |a| a.len() as u64)
            })
            .unwrap_or(0)
            .to_string()
    };
    let st = |k: &str| {
        data.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    match kind {
        "moved" => track.map_or_else(String::new, |x| t("分到「{0}」").replace("{0}", x)),
        "reading" => {
            let unresolved: Vec<&str> = data
                .get("unresolved")
                .and_then(serde_json::Value::as_array)
                .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
                .unwrap_or_default();
            if unresolved.is_empty() {
                t("併入「{0}」的讀音").replace("{0}", host)
            } else {
                t("併入「{0}」的讀音（部分對齊，未對上：{1}）")
                    .replace("{0}", host)
                    .replace("{1}", &unresolved.join("、"))
            }
        }
        "unaligned" => t("放入「{0}」的未對齊整行假名").replace("{0}", host),
        "group_skipped" => t("{0} 行同時開始，整組未分軌").replace("{0}", &n("lines")),
        "reordered" => t("{0} 行已變更位置").replace("{0}", &n("lines")),
        "lost_times" => t("{0} 個時間無法保存").replace("{0}", &n("count")),
        "readings_removed" => t("移除 {0} 個讀音").replace("{0}", &n("count")),
        "made_independent" => t("原有的讀音改為獨立的時間"),
        "reanchored" => t("檔頭標籤的錨點改至此行"),
        "no_raw" => t("寫出時無原文可保持原樣"),
        "maybe_wrong" => {
            let mut what = if st("kind") == "swapped" {
                t("可能主客對調")
            } else {
                t("可能是讀音")
            };
            if let Some(x) = track {
                what = t("{0}（{1}）").replace("{0}", &what).replace("{1}", x);
            }
            t("{0}：可使用「移到軌」或還原").replace("{0}", &what)
        }
        "repaired" => t("配對已改至另一行"),
        "incomplete" => t("自動分軌超過上限，本次整首未分軌"),
        "layer_copy" => t("{0} 層改為原樣行").replace("{0}", &n("copies")),
        "info_line" => t("標記為資訊行"),
        "title_display" => t("填入顯示標題"),
        "credit_added" => t("補入製作資訊（{0}）").replace("{0}", &st("role")),
        "end_mark" => t("標成結尾標記"),
        "prefix" => t("移除前綴「{0}」，設為此行的演唱者").replace("{0}", &st("prefix")),
        "continued" => t("沿用前一行的演唱者"),
        "singer_added" => t("新增演唱者"),
        "singer_reading" => t("前綴的讀音填進演唱者的讀音"),
        _ => String::new(),
    }
}

/// 對話框的狀態（勾選、這首不自動分軌）。
pub struct Results {
    pub entries: Vec<Entry>,
    /// 每一組：（項目, 狀態）
    pub units: Vec<(Vec<usize>, UnitState)>,
    /// 每一組勾著沒（＝還原著）
    pub want: Vec<bool>,
    initial: Vec<bool>,
    /// 「這首不自動分軌」打開時的值；None＝記不了（不顯示）
    pub no_split_start: Option<bool>,
    pub no_split: bool,
    /// 畫面上的每一列對到什麼：分區（區名）、小區（區名, 小區名）、項目（entries 的索引）
    rows: Vec<RowOf>,
    /// 依慣例辨識的預覽（Qt 版 ResultsDialog 的 preview）：勾著的是會套用的，預設全部勾
    pub preview: bool,
    /// 預覽裡認不出的成對行可以選的分類（字, 值；None＝留在主軌）；空的＝沒有下拉
    choice_opts: Vec<(String, Option<karastella_core::edit::session::LineChoice>)>,
    /// 認不出的那一項（entries 的索引）選了第幾個分類（沒有＝留在主軌）
    choices: std::collections::HashMap<usize, usize>,
}

#[derive(Clone, Debug)]
enum RowOf {
    Section(&'static str),
    Sub(&'static str, String),
    Item(usize),
}

impl Results {
    #[must_use]
    pub fn new(s: &Session, no_split: Option<bool>) -> Results {
        let units: Vec<(Vec<usize>, UnitState)> = s
            .revert_units()
            .into_iter()
            .map(|u| (u.items, u.state))
            .collect();
        let want: Vec<bool> = units
            .iter()
            .map(|(_, st)| *st == UnitState::Reverted)
            .collect();
        let mut r = Results {
            entries: entries(s),
            initial: want.clone(),
            want,
            units,
            no_split_start: no_split,
            no_split: no_split.unwrap_or(false),
            rows: Vec::new(),
            preview: false,
            choice_opts: Vec::new(),
            choices: std::collections::HashMap::new(),
        };
        r.layout();
        r
    }

    /// 依慣例辨識的預覽（`convention_run` 之後）：項目與組照試算，預設全部勾（＝套用）。沒有試算時 None。
    #[must_use]
    pub fn convention(s: &Session) -> Option<Results> {
        let (outcome, units, before, after) = s.convention_result()?;
        // 預覽只列認不出的成對行（Qt 版預覽不列「建議改成同時歌詞軌的」）
        let diags: Vec<_> = outcome
            .diagnostics
            .iter()
            .filter(|d| d.code == "recognize.unclassified")
            .cloned()
            .collect();
        let entries = entries_from(s, &outcome.items, &diags, units, Some(after), Some(before));
        let units: Vec<(Vec<usize>, UnitState)> =
            units.iter().map(|u| (u.items.clone(), u.state)).collect();
        let want = vec![true; units.len()];
        let mut r = Results {
            entries,
            initial: want.clone(),
            want,
            units,
            no_split_start: None,
            no_split: false,
            rows: Vec::new(),
            preview: true,
            choice_opts: choice_options(s),
            choices: std::collections::HashMap::new(),
        };
        r.layout();
        Some(r)
    }

    /// 第 `row` 列是不是有分類下拉的那一項（回 entries 的索引）。
    fn choice_entry(&self, row: usize) -> Option<usize> {
        match self.rows.get(row)? {
            RowOf::Item(i)
                if self.preview
                    && !self.choice_opts.is_empty()
                    && self.entries[*i].choice_line.is_some() =>
            {
                Some(*i)
            }
            _ => None,
        }
    }

    /// 第 `row` 列的分類下拉選了第 `idx` 個（0＝留在主軌）。
    pub fn set_choice(&mut self, row: usize, idx: usize) {
        if let Some(i) = self.choice_entry(row)
            && idx < self.choice_opts.len()
        {
            if idx == 0 {
                self.choices.remove(&i);
            } else {
                self.choices.insert(i, idx);
            }
        }
    }

    /// `convention_plan_with` 的 choices：（那一行, 分類）；留在主軌的不列（Qt 版 `line_choices`）。
    #[must_use]
    pub fn line_choices(&self) -> Vec<(Id, karastella_core::edit::session::LineChoice)> {
        let mut ks: Vec<usize> = self.choices.keys().copied().collect();
        ks.sort_unstable();
        ks.into_iter()
            .filter_map(|i| {
                let k = *self.choices.get(&i)?;
                Some((
                    self.entries[i].choice_line?,
                    self.choice_opts.get(k)?.1.clone()?,
                ))
            })
            .collect()
    }

    /// 預覽裡取消勾選的組裡的項目（`convention_plan` 的 skip 是**項目**的索引；Qt 版 `skipped`）。
    #[must_use]
    pub fn skipped(&self) -> Vec<usize> {
        self.units
            .iter()
            .enumerate()
            .filter(|(u, _)| !self.want[*u])
            .flat_map(|(_, (items, _))| items.iter().copied())
            .collect()
    }

    fn layout(&mut self) {
        let mut rows = Vec::new();
        for &sec in SECTIONS {
            let idx: Vec<usize> = (0..self.entries.len())
                .filter(|&i| self.entries[i].section == sec)
                .collect();
            if idx.is_empty() {
                continue;
            }
            rows.push(RowOf::Section(sec));
            if sec == "moved" {
                let mut subs: Vec<String> = Vec::new();
                for &i in &idx {
                    let s = self.entries[i].sub.clone().unwrap_or_default();
                    if !subs.contains(&s) {
                        subs.push(s);
                    }
                }
                for s in subs {
                    rows.push(RowOf::Sub(sec, s.clone()));
                    rows.extend(
                        idx.iter()
                            .filter(|&&i| self.entries[i].sub.as_deref().unwrap_or("") == s)
                            .map(|&i| RowOf::Item(i)),
                    );
                }
            } else {
                rows.extend(idx.into_iter().map(RowOf::Item));
            }
        }
        self.rows = rows;
    }

    fn state(&self, u: Option<usize>) -> Option<UnitState> {
        u.and_then(|u| self.units.get(u)).map(|(_, st)| *st)
    }

    fn split_unit(&self, u: usize) -> bool {
        self.entries
            .iter()
            .any(|e| e.split && e.role == ItemRole::Change && e.unit == Some(u))
    }

    /// 這一項能不能勾。
    fn checkable(&self, e: &Entry) -> bool {
        e.role == ItemRole::Change
            && matches!(
                self.state(e.unit),
                Some(UnitState::Recognized | UnitState::Reverted)
            )
            && !(self.no_split && e.unit.is_some_and(|u| self.split_unit(u)))
    }

    /// 同一組有幾項有改動的。
    fn linked(&self, u: usize) -> usize {
        self.entries
            .iter()
            .filter(|e| e.unit == Some(u) && e.role == ItemRole::Change)
            .count()
    }

    fn status(&self, e: &Entry) -> String {
        let st = self.state(e.unit);
        let on = e.unit.is_some_and(|u| self.want[u]);
        if st == Some(UnitState::Edited) {
            t("之後已被修改，無法還原（復原該次編輯後即可還原）")
        } else if self.no_split
            && e.role == ItemRole::Change
            && e.unit.is_some_and(|u| self.split_unit(u))
        {
            t("這首歌不自動分軌，將一併還原")
        } else if self.preview && e.role == ItemRole::Change && st.is_some() {
            let s = if on { t("套用") } else { t("不套用") };
            let n = e.unit.map_or(0, |u| self.linked(u));
            if n > 1 {
                t("{0}；同組 {1} 項一併處理")
                    .replace("{0}", &s)
                    .replace("{1}", &n.to_string())
            } else {
                s
            }
        } else if e.role == ItemRole::Change && st.is_some() {
            let s = if on {
                t("已還原")
            } else {
                t("依辨識結果")
            };
            let n = e.unit.map_or(0, |u| self.linked(u));
            if n > 1 {
                t("{0}；連帶還原同組 {1} 項")
                    .replace("{0}", &s)
                    .replace("{1}", &n.to_string())
            } else {
                s
            }
        } else if e.role == ItemRole::Dependent && st.is_some() {
            if on {
                t("已隨同組還原")
            } else {
                t("隨同組還原")
            }
        } else {
            t("僅列出")
        }
    }

    /// 某一列底下能勾的項目（分區、小區＝底下全部；項目＝自己）。
    fn items_under(&self, row: usize) -> Vec<usize> {
        match self.rows.get(row) {
            Some(RowOf::Item(i)) => vec![*i],
            Some(RowOf::Section(sec)) => (0..self.entries.len())
                .filter(|&i| self.entries[i].section == *sec)
                .collect(),
            Some(RowOf::Sub(sec, sub)) => (0..self.entries.len())
                .filter(|&i| {
                    self.entries[i].section == *sec
                        && self.entries[i].sub.as_deref().unwrap_or("") == sub
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// 畫面的列。
    #[must_use]
    pub fn rows(&self) -> Vec<crate::RecogRow> {
        let count = |sec: &str| self.entries.iter().filter(|e| e.section == sec).count();
        (0..self.rows.len())
            .map(|k| {
                let under: Vec<&Entry> = self
                    .items_under(k)
                    .into_iter()
                    .map(|i| &self.entries[i])
                    .filter(|e| self.checkable(e))
                    .collect();
                let all_on =
                    !under.is_empty() && under.iter().all(|e| e.unit.is_some_and(|u| self.want[u]));
                let (level, line, text, note, state, checked, enabled) = match &self.rows[k] {
                    RowOf::Section(sec) => (
                        0,
                        format!("{}（{}）", section_text(sec), count(sec)),
                        String::new(),
                        String::new(),
                        String::new(),
                        all_on,
                        !under.is_empty(),
                    ),
                    RowOf::Sub(_, sub) => (
                        1,
                        sub.clone(),
                        String::new(),
                        String::new(),
                        String::new(),
                        all_on,
                        !under.is_empty(),
                    ),
                    RowOf::Item(i) => {
                        let e = &self.entries[*i];
                        (
                            2,
                            e.number.clone().unwrap_or_else(|| "—".into()),
                            e.text.clone(),
                            e.describe.clone(),
                            self.status(e),
                            e.unit.is_some_and(|u| self.want[u]),
                            self.checkable(e),
                        )
                    }
                };
                // 認不出的成對行（預覽）：狀態欄是分類下拉、說明欄照寫（同 Qt 版）
                let choice = self.choice_entry(k);
                crate::RecogRow {
                    level,
                    line: line.into(),
                    text: text.into(),
                    note: note.into(),
                    state: if choice.is_some() {
                        SharedString::new()
                    } else {
                        state.into()
                    },
                    checked,
                    enabled,
                    options: if choice.is_some() {
                        ModelRc::new(VecModel::from(
                            self.choice_opts
                                .iter()
                                .map(|(x, _)| SharedString::from(x.as_str()))
                                .collect::<Vec<_>>(),
                        ))
                    } else {
                        ModelRc::default()
                    },
                    option_index: choice
                        .and_then(|i| self.choices.get(&i))
                        .and_then(|&k| i32::try_from(k).ok())
                        .unwrap_or(0),
                    jump: self.jump_of(k).is_some(),
                    check_too: false,
                    tip: slint::SharedString::default(),
                    ..Default::default()
                }
            })
            .collect()
    }

    /// 第 `row` 列所在的分區那一列（往上找第一個分區）。
    #[must_use]
    pub fn section_row(&self, row: usize) -> Option<usize> {
        (0..=row.min(self.rows.len().checked_sub(1)?))
            .rev()
            .find(|&k| matches!(self.rows[k], RowOf::Section(_)))
    }

    /// 「複製清單」的文字（Qt 版 `copy_list`）：分區一行、底下每層多一個 Tab，項目的各欄用 Tab 隔開（空的欄不寫）。
    #[must_use]
    pub fn copy_text(&self) -> String {
        self.rows()
            .iter()
            .map(|r| {
                let cols: Vec<&str> = [
                    r.line.as_str(),
                    r.text.as_str(),
                    r.note.as_str(),
                    r.state.as_str(),
                ]
                .into_iter()
                .filter(|c| !c.is_empty())
                .collect();
                "\t".repeat(usize::try_from(r.level).unwrap_or(0)) + &cols.join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 勾或取消第 `row` 列（分區、小區＝底下能勾的全部）。
    pub fn toggle(&mut self, row: usize, on: bool) {
        for i in self.items_under(row) {
            let e = &self.entries[i];
            if self.checkable(e)
                && let Some(u) = e.unit
            {
                self.want[u] = on;
            }
        }
    }

    /// 「這首不自動分軌」：勾了，自動分軌的組全部還原；取消回到打開時的樣子。
    pub fn set_no_split(&mut self, on: bool) {
        self.no_split = on;
        for u in 0..self.units.len() {
            if self.split_unit(u)
                && matches!(self.units[u].1, UnitState::Recognized | UnitState::Reverted)
            {
                self.want[u] = if on { true } else { self.initial[u] };
            }
        }
    }

    pub fn no_split_changed(&self) -> bool {
        self.no_split_start.is_some_and(|s| s != self.no_split)
    }

    /// （要還原的項數, 要重新套用的項數）：有改動的項目才算。
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let (mut back, mut again) = (0, 0);
        for e in &self.entries {
            let Some(u) = e.unit else { continue };
            if e.role != ItemRole::Change {
                continue;
            }
            match self.units[u].1 {
                UnitState::Recognized if self.want[u] => back += 1,
                UnitState::Reverted if !self.want[u] => again += 1,
                _ => {}
            }
        }
        (back, again)
    }

    /// （要還原的項目, 要重新套用的項目）：整組的索引。
    #[must_use]
    pub fn chosen(&self) -> (Vec<usize>, Vec<usize>) {
        let (mut back, mut again) = (Vec::new(), Vec::new());
        for (u, (items, st)) in self.units.iter().enumerate() {
            match st {
                UnitState::Recognized if self.want[u] => back.extend(items),
                UnitState::Reverted if !self.want[u] => again.extend(items),
                _ => {}
            }
        }
        (back, again)
    }

    /// 講這一行的那一列（沒有時 None）。
    #[must_use]
    pub fn row_of_line(&self, line: Id) -> Option<usize> {
        (0..self.rows.len()).find(|r| self.jump_of(*r).is_some_and(|(_, l)| l == line))
    }

    /// 第 `row` 列跳至的位置（項目才有）。
    #[must_use]
    pub fn jump_of(&self, row: usize) -> Option<(Id, Id)> {
        match self.rows.get(row) {
            Some(RowOf::Item(i)) => self.entries[*i].jump,
            _ => None,
        }
    }

    fn apply_text(&self) -> String {
        let (back, again) = self.counts();
        if self.preview {
            let n = back + self.line_choices().len();
            return t("套用（{0} 項）(&A)").replace("{0}", &n.to_string());
        }
        t("套用（還原 {0} 項、重新套用 {1} 項）(&A)")
            .replace("{0}", &back.to_string())
            .replace("{1}", &again.to_string())
    }

    fn can_apply(&self) -> bool {
        let (back, again) = self.counts();
        if self.preview {
            return back > 0 || !self.line_choices().is_empty();
        }
        back > 0 || again > 0 || self.no_split_changed()
    }
}

/// 開著的辨識結果對話框（主視窗留著它；測試掛鉤照它做）。
pub struct Dialog {
    pub dlg: crate::StudioRecogDialog,
    pub state: Rc<RefCell<Results>>,
}

impl Dialog {
    fn sync(&self) {
        let st = self.state.borrow();
        self.dlg.set_rows(ModelRc::new(VecModel::from(st.rows())));
        let mut text = self.dlg.get_text();
        text.apply = st.apply_text().into();
        self.dlg.set_text(text);
        self.dlg.set_can_apply(st.can_apply());
        self.dlg.set_no_split(st.no_split);
    }

    /// 測試用：`recog.toggle:<列>=<0|1>`、`recog.jump:<列>`、`recog.noSplit:<0|1>`、`recog.apply`、`recog.close`、`recog.dump`、
    /// `recog.key:<Up|Down|Home|End|Return|Space>`（清單拿到焦點後照按鍵送進去）、`recog.section:<列>=<0|1>`（選單的整區勾選／取消）、
    /// `recog.copy`（選單的複製清單會放進剪貼簿的文字；不碰真的剪貼簿）。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(k) = cmd.strip_prefix("recog.key:") {
            use slint::platform::{Key, WindowEvent};
            let key: SharedString = match k {
                "Up" => Key::UpArrow.into(),
                "Down" => Key::DownArrow.into(),
                "Home" => Key::Home.into(),
                "End" => Key::End.into(),
                "Return" => Key::Return.into(),
                "Space" => Key::Space.into(),
                _ => return false,
            };
            self.dlg.invoke_focus_list();
            let w = self.dlg.window();
            w.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text: key });
            println!(
                "測試：辨識結果 目前第 {} 列、清單有焦點 {}",
                self.dlg.get_current(),
                self.dlg.get_list_focused()
            );
        } else if let Some(v) = cmd.strip_prefix("recog.section:") {
            let (r, on) = v.split_once('=').unwrap_or((v, "1"));
            self.dlg
                .invoke_section_set(r.parse().unwrap_or(-1), on == "1");
        } else if cmd == "recog.copy" {
            // 不碰真的剪貼簿：印出選單「複製清單」會放進去的文字
            for ln in self.state.borrow().copy_text().lines() {
                println!("測試：辨識結果 複製｜{}", ln.replace('\t', "→"));
            }
        } else if let Some(v) = cmd.strip_prefix("recog.jump:") {
            self.dlg.invoke_activated(v.parse().unwrap_or(-1));
        } else if let Some(v) = cmd.strip_prefix("recog.toggle:") {
            let (r, on) = v.split_once('=').unwrap_or((v, "1"));
            self.dlg.invoke_toggled(r.parse().unwrap_or(-1), on == "1");
        } else if let Some(v) = cmd.strip_prefix("recog.noSplit:") {
            self.dlg.invoke_no_split_toggled(v == "1");
        } else if cmd == "recog.apply" {
            self.dlg.invoke_apply();
        } else if cmd == "recog.close" {
            self.dlg.invoke_cancel();
        } else if cmd == "recog.dump" {
            use slint::Model;
            for r in self.dlg.get_rows().iter() {
                println!(
                    "測試：辨識結果 {}｜{}｜{}｜{}｜{}｜{}｜{}",
                    r.level,
                    r.line,
                    r.text,
                    r.note,
                    r.state,
                    if r.checked { "勾" } else { "不勾" },
                    if r.enabled { "可動" } else { "停用" }
                );
            }
            // 勾選框的字照畫面上的（拿掉助記符）：介面用語改了測試跟著
            println!(
                "測試：辨識結果 按鈕「{}」{}、{} {}",
                self.dlg.get_text().apply,
                if self.dlg.get_can_apply() {
                    "可以按"
                } else {
                    "不能按"
                },
                crate::plain(&self.dlg.get_no_split_text()),
                if self.dlg.get_no_split_shown() {
                    if self.dlg.get_no_split() {
                        "勾選"
                    } else {
                        "不勾選"
                    }
                } else {
                    "不顯示"
                }
            );
        } else {
            return false;
        }
        true
    }
}

/// 清單選單的字（跳至位置、還原、套用、整區勾選、整區取消、複製清單；Qt 版 `build_context_menu`）。
#[must_use]
pub fn menu_text() -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        [
            "跳至位置(&J)",
            "還原(&R)",
            "套用(&P)",
            "整區勾選(&A)",
            "整區取消(&N)",
            "複製清單(&C)",
        ]
        .map(|s| SharedString::from(crate::menu_label(&crate::tc("Recognition", "", s))))
        .to_vec(),
    ))
}

/// 打開辨識結果。`forget`：照目前的狀態整份重寫這首記住的設定（沒有設定資料夾＝None：「這首不自動分軌」不顯示）。
/// 沒有辨識結果、或開檔時的辨識沒做任何事時寫在狀態列、回 None。
pub fn open(host: &Host, forget: Option<Forget>, jump: Option<Jump>) -> Option<Rc<Dialog>> {
    use karastella_core::edit::session::RecognitionStatus;
    let mut got = None;
    (host.with_session)(&mut |s: &mut Session| {
        let status = s.recognition_status();
        if status != RecognitionStatus::Ready {
            got = Some(Err(crate::studio_recog::status_text(status)));
            return;
        }
        let writable = forget.is_some() && s.song_record_key().is_some();
        let r = Results::new(s, writable.then(|| s.no_split()));
        // 照紀錄不自動分軌、其他辨識也沒做事時，對話框還是要開——「這首不自動分軌」要能取消
        if r.entries.is_empty() && !(s.no_split() && writable) {
            got = Some(Err(t("開檔時的辨識未做任何變更。")));
            return;
        }
        got = Some(Ok(r));
    });
    let r = match got? {
        Ok(r) => r,
        Err(msg) => {
            (host.status)(&msg);
            return None;
        }
    };
    let dlg = crate::StudioRecogDialog::new().ok()?;
    dlg.set_text(crate::RecogText {
        title: t("開檔時的辨識結果").into(),
        summary: if r.entries.is_empty() {
            t("開檔時的辨識未做任何變更（此曲依記住的設定不自動分軌）。")
        } else {
            t("勾選的項目即為已還原：勾選＝還原為讀入時的狀態，取消勾選已還原的項目＝依開檔時的結果重新套用。涉及同一行的項目將一併還原。之後已修改的項目無法還原。")
        }
        .into(),
        hint: t("↑↓ 移動　Enter 跳至位置　Space 切換勾選　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原").into(),
        cancel: t("關閉").into(),
        apply: SharedString::new(),
        headers: ModelRc::new(VecModel::from(
            ["行", "文字", "說明", "狀態"]
                .map(|h| SharedString::from(t(h)))
                .to_vec(),
        )),
    });
    // 勾選框的字留著助記符（KCheck 畫面拿掉「&」、Alt＋字母按得到）
    dlg.set_no_split_text(crate::tc("Recognition", "", "此曲不自動分軌(&N)").into());
    dlg.set_no_split_tip(
        t("勾選時：自動分軌的項目全部還原，並記住此曲之後不執行自動分軌（其他辨識照常）。取消勾選僅表示不再記住。").into(),
    );
    dlg.set_menu_text(menu_text());
    dlg.set_no_split_shown(r.no_split_start.is_some());
    let d = Rc::new(Dialog {
        dlg,
        state: Rc::new(RefCell::new(r)),
    });
    let w = Rc::downgrade(&d);
    d.dlg.on_toggled(move |row, on| {
        if let (Some(d), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
            d.state.borrow_mut().toggle(row, on);
            d.sync();
        }
    });
    let w = Rc::downgrade(&d);
    d.dlg.on_no_split_toggled(move |on| {
        if let Some(d) = w.upgrade() {
            d.state.borrow_mut().set_no_split(on);
            d.sync();
        }
    });
    let st = d.state.clone();
    d.dlg.on_section_of(move |row| {
        usize::try_from(row)
            .ok()
            .and_then(|r| st.borrow().section_row(r))
            .and_then(|k| i32::try_from(k).ok())
            .unwrap_or(-1)
    });
    let w = Rc::downgrade(&d);
    d.dlg.on_section_set(move |row, on| {
        if let Some(d) = w.upgrade() {
            let sec = usize::try_from(row)
                .ok()
                .and_then(|r| d.state.borrow().section_row(r));
            if let Some(k) = sec {
                d.state.borrow_mut().toggle(k, on);
                d.sync();
            }
        }
    });
    let (st, status) = (d.state.clone(), host.status.clone());
    d.dlg.on_copy_list(move || {
        let text = st.borrow().copy_text();
        println!("辨識結果：複製清單 {} 行", text.lines().count());
        let ok = crate::shell::set_clipboard_text(&text);
        if !ok {
            status(&crate::tc("Welcome", "", "沒有複製到剪貼簿。"));
        }
    });
    let st = d.state.clone();
    d.dlg.on_activated(move |row| {
        let target = usize::try_from(row)
            .ok()
            .and_then(|r| st.borrow().jump_of(r));
        if let (Some((track, line)), Some(j)) = (target, jump.as_ref()) {
            j(track, line);
        }
    });
    let w = d.dlg.as_weak();
    d.dlg.on_cancel(move || {
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
    });
    let (w, host2, st) = (d.dlg.as_weak(), host.clone(), d.state.clone());
    d.dlg.on_apply(move || {
        let (back, again, no_split, changed) = {
            let s = st.borrow();
            let (b, a) = s.chosen();
            (b, a, s.no_split, s.no_split_changed())
        };
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
        apply(&host2, forget.as_ref(), &back, &again, no_split, changed);
    });
    d.sync();
    let _ = crate::window_stack::show(&d.dlg);
    Some(d)
}

thread_local! {
    /// 下一次打開依慣例辨識的預覽時先定位到哪一行（驗證面板的快速修正）。
    static FOCUS: std::cell::Cell<Option<Id>> = const { std::cell::Cell::new(None) };
}

/// 下一次打開依慣例辨識的預覽時，先選到講這一行的那一列。
pub fn focus_next(line: Option<Id>) {
    FOCUS.with(|f| f.set(line));
}

/// 依慣例辨識目前歌詞（Qt 版 `recognize_by_convention`）：在目前文件的複本上辨識（`opts`＝和開檔時同一份
/// 辨識設定），沒有要改的地方時寫在狀態列、回 None；有的話開預覽（沿用辨識結果對話框）。套用＝一個復原步驟，
/// 不改開檔時的辨識結果、不寫紀錄。
pub fn open_convention(
    host: &Host,
    opts: &karastella_core::recognize::Options,
    jump: Option<Jump>,
) -> Option<Rc<Dialog>> {
    use karastella_core::edit::session::ConventionRefusal;
    let focus = FOCUS.with(std::cell::Cell::take);
    let mut got: Option<Result<Results, String>> = None;
    (host.with_session)(&mut |s: &mut Session| {
        got = Some(match s.convention_run(opts) {
            Err(ConventionRefusal::Nothing) => Err(t("依慣例辨識未找到需要變更之處。")),
            Err(e) => Err(convention_refusal_text(e)),
            Ok(()) => Results::convention(s).ok_or_else(|| t("依慣例辨識未找到需要變更之處。")),
        });
    });
    let r = match got? {
        Ok(r) => r,
        Err(msg) => {
            println!("依慣例辨識：{msg}");
            (host.status)(&msg);
            return None;
        }
    };
    let d = convention_dialog(r)?;
    wire_convention(&d, host, jump);
    let _ = crate::window_stack::show(&d.dlg);
    let row = focus.and_then(|line| d.state.borrow().row_of_line(line));
    if let Some(row) = row.and_then(|r| i32::try_from(r).ok()) {
        d.dlg.invoke_go(row);
    }
    Some(d)
}

/// 依慣例辨識的預覽對話框（字、清單；還沒接按鈕、還沒顯示）。截圖與 [`open_convention`] 共用。
#[must_use]
pub fn convention_dialog(r: Results) -> Option<Rc<Dialog>> {
    let dlg = crate::StudioRecogDialog::new().ok()?;
    dlg.set_text(crate::RecogText {
        title: t("依慣例辨識目前歌詞（預覽）").into(),
        summary: t("勾選的項目將會套用：取消勾選的項目不套用（涉及同一行的項目一併處理）。既有的翻譯、羅馬字軌視為成立的欄。").into(),
        hint: t("↑↓ 移動　Enter 跳至位置　Space 切換勾選　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原").into(),
        cancel: t("關閉").into(),
        apply: SharedString::new(),
        headers: ModelRc::new(VecModel::from(
            ["行", "文字", "說明", "狀態"]
                .map(|h| SharedString::from(t(h)))
                .to_vec(),
        )),
    });
    dlg.set_no_split_text(SharedString::new());
    dlg.set_menu_text(menu_text());
    dlg.set_no_split_shown(false);
    // 右鍵選單的切換項寫「套用」（Qt 版預覽）
    dlg.set_preview(true);
    let d = Rc::new(Dialog {
        dlg,
        state: Rc::new(RefCell::new(r)),
    });
    d.sync();
    Some(d)
}

/// 接上預覽的勾選、選單、跳至、關閉與套用。
fn wire_convention(d: &Rc<Dialog>, host: &Host, jump: Option<Jump>) {
    let w = Rc::downgrade(d);
    d.dlg.on_option_picked(move |row, idx| {
        if let (Some(d), Ok(row), Ok(idx)) =
            (w.upgrade(), usize::try_from(row), usize::try_from(idx))
        {
            d.state.borrow_mut().set_choice(row, idx);
            d.sync();
        }
    });
    let w = Rc::downgrade(d);
    d.dlg.on_toggled(move |row, on| {
        if let (Some(d), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
            d.state.borrow_mut().toggle(row, on);
            d.sync();
        }
    });
    let st = d.state.clone();
    d.dlg.on_section_of(move |row| {
        usize::try_from(row)
            .ok()
            .and_then(|r| st.borrow().section_row(r))
            .and_then(|k| i32::try_from(k).ok())
            .unwrap_or(-1)
    });
    let w = Rc::downgrade(d);
    d.dlg.on_section_set(move |row, on| {
        if let Some(d) = w.upgrade() {
            let sec = usize::try_from(row)
                .ok()
                .and_then(|r| d.state.borrow().section_row(r));
            if let Some(k) = sec {
                d.state.borrow_mut().toggle(k, on);
                d.sync();
            }
        }
    });
    let (st, status) = (d.state.clone(), host.status.clone());
    d.dlg.on_copy_list(move || {
        let text = st.borrow().copy_text();
        let ok = crate::shell::set_clipboard_text(&text);
        if !ok {
            status(&crate::tc("Welcome", "", "沒有複製到剪貼簿。"));
        }
    });
    let st = d.state.clone();
    d.dlg.on_activated(move |row| {
        let target = usize::try_from(row)
            .ok()
            .and_then(|r| st.borrow().jump_of(r));
        if let (Some((track, line)), Some(j)) = (target, jump.as_ref()) {
            j(track, line);
        }
    });
    let w = d.dlg.as_weak();
    d.dlg.on_cancel(move || {
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
    });
    let (w, host2, st) = (d.dlg.as_weak(), host.clone(), d.state.clone());
    d.dlg.on_apply(move || {
        let (skip, choices, n) = {
            let s = st.borrow();
            let choices = s.line_choices();
            let n = s.counts().0 + choices.len();
            (s.skipped(), choices, n)
        };
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
        let mut result: Option<Result<(), String>> = None;
        (host2.with_session)(&mut |s: &mut Session| {
            result = Some(
                s.convention_plan_with(&skip, &choices)
                    .and_then(|p| s.convention_commit(p.revision).map(|_| ()))
                    .map_err(|e| choice_refusal_text(s, e)),
            );
        });
        match result {
            Some(Ok(())) => {
                (host2.changed)();
                let msg = t("依慣例辨識：套用了 {0} 項。").replace("{0}", &n.to_string());
                println!("依慣例辨識：{msg}");
                (host2.status)(&msg);
            }
            Some(Err(msg)) => {
                println!("依慣例辨識：{msg}");
                (host2.status)(&msg);
            }
            None => {}
        }
    });
}

/// 截圖用：照 recog_results_e2e 的樣本開一份文件、一鍵還原開檔時的辨識，再依慣例辨識，回預覽對話框。
#[must_use]
pub fn convention_shot() -> Option<Rc<Dialog>> {
    convention_dialog(convention_sample()?)
}

/// 截圖用：認不出的成對行的分類下拉（PV-451；樣本同 Qt 版 test_convention_lets_you_classify_unrecognized_lines）。
#[must_use]
pub fn convention_choice_shot() -> Option<Rc<Dialog>> {
    let text = "[ti:sample]\n[00:01.00]海を見る\n[00:04.00]山に登る\n[00:04.00]climb\n[00:07.00]空が青い\n[00:10.00]風が吹く\n";
    let mut s = crate::studio_tidy::session_of(text)?;
    let opts = karastella_core::settings::Settings::resolve(&[]).recognize_options();
    s.convention_run(&opts).ok()?;
    convention_dialog(Results::convention(&s)?)
}

/// 同 [`convention_shot`]，只要清單的資料（單元測試用；不建視窗）。
#[must_use]
pub fn convention_sample() -> Option<Results> {
    let text = "[ti:sample]\n[00:01.00]海を見る\n[00:01.00]看見大海\n[00:04.00]山に登る\n[00:04.00]攀登高山\n\
                [00:07.00]空が青い\n[00:07.00]天空很藍\n[00:10.00]風が吹く\n";
    let mut s = crate::studio_tidy::session_of(text)?;
    let p = s.revert_all_plan().ok()?;
    s.revert_commit(p.revision).ok()?;
    // 和正式流程同一份辨識設定（設定檔的預設值）
    let opts = karastella_core::settings::Settings::resolve(&[]).recognize_options();
    s.convention_run(&opts).ok()?;
    Results::convention(&s)
}

/// 認不出的成對行可以選的分類（Qt 版 `choice_options`）：留在主軌、各條翻譯／羅馬字／同時歌詞軌與新的軌、假名行。
fn choice_options(
    s: &Session,
) -> Vec<(String, Option<karastella_core::edit::session::LineChoice>)> {
    use karastella_core::edit::session::{LineChoice, MoveTarget, TrackSpec};
    use karastella_core::ir::TrackRole;
    let mut v = vec![(t("留在主軌"), None)];
    for (role, name) in [
        (TrackRole::Translation, t("翻譯")),
        (TrackRole::Romanization, t("羅馬字")),
        (TrackRole::Simultaneous, t("同時歌詞")),
    ] {
        for (i, tr) in s.document().tracks.iter().enumerate() {
            if tr.role == role {
                v.push((
                    t("{0}：{1}")
                        .replace("{0}", &name)
                        .replace("{1}", &crate::studio_table::track_name(&s.track_label(i))),
                    Some(LineChoice::Track(MoveTarget::Track(tr.id))),
                ));
            }
        }
        v.push((
            t("{0}：新的軌").replace("{0}", &name),
            Some(LineChoice::Track(MoveTarget::New(TrackSpec {
                role,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                order: None,
            }))),
        ));
    }
    v.push((t("假名行"), Some(LineChoice::Kana)));
    v
}

/// 依慣例辨識套用時做不了的原因，選的分類做不了時寫明是第幾行（Qt 版 `_choice_refusal`）。
fn choice_refusal_text(
    s: &Session,
    r: karastella_core::edit::session::ConventionRefusal,
) -> String {
    use karastella_core::edit::session::ConventionRefusal;
    let ConventionRefusal::Choice(line, why) = r else {
        return convention_refusal_text(r);
    };
    let number = s
        .document()
        .tracks
        .iter()
        .find_map(|tr| tr.lines.iter().position(|l| l.id == line))
        .map_or_else(|| "—".to_string(), |k| (k + 1).to_string());
    let text = match why {
        "kana_has_reading" => t("第 {0} 行的主行已有讀音或假名行，無法再作為假名行；未套用。"),
        "kana_no_host" => t("第 {0} 行之前找不到同時開始的主行，無法作為假名行；未套用。"),
        "move_failed" => t("第 {0} 行無法移至選取的軌；未套用。"),
        "not_found" => t("第 {0} 行已不存在；未套用。"),
        _ => return t("文件已變更，請重新執行。"),
    };
    text.replace("{0}", &number)
}

/// 依慣例辨識做不了的原因（Qt 版 `refusal_text`、`_choice_refusal`）。
#[must_use]
pub fn convention_refusal_text(r: karastella_core::edit::session::ConventionRefusal) -> String {
    use karastella_core::edit::session::ConventionRefusal;
    match r {
        ConventionRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        ConventionRefusal::Nothing => t("依慣例辨識未找到需要變更之處。"),
        ConventionRefusal::NoneChosen => t("已全部取消勾選，未套用。"),
        ConventionRefusal::Stale | ConventionRefusal::Choice(..) => t("文件已變更，請重新執行。"),
    }
}

/// 套用：先改「這首不自動分軌」，再一次還原與重新套用（一個復原步驟），最後照目前的狀態寫紀錄。
fn apply(
    host: &Host,
    forget: Option<&Forget>,
    back: &[usize],
    again: &[usize],
    no_split: bool,
    no_split_changed: bool,
) {
    let mut result: Option<Result<(usize, usize), String>> = None;
    (host.with_session)(&mut |s: &mut Session| {
        if forget.is_some() {
            s.set_no_split(no_split);
        }
        if back.is_empty() && again.is_empty() {
            result = Some(Ok((0, 0)));
            return;
        }
        result = Some(
            s.recognition_plan(back, again)
                .and_then(|p| {
                    let changes = |idx: &[usize]| {
                        let items = &s.recognition().items;
                        idx.iter()
                            .filter(|&&i| {
                                items.get(i).is_some_and(|it| {
                                    item_role(it) == ItemRole::Change
                                        && !matches!(
                                            it,
                                            karastella_core::recognize::Item::CueLine { .. }
                                        )
                                })
                            })
                            .count()
                    };
                    let counts = (changes(&p.items), changes(&p.reapplied));
                    s.revert_commit(p.revision).map(|_| counts)
                })
                .map_err(crate::studio_recog::refusal_text),
        );
    });
    let msg = match result {
        Some(Ok((0, 0))) if back.is_empty() && again.is_empty() => {
            if !no_split_changed {
                return;
            }
            t("已更新這首記住的設定。")
        }
        Some(Ok((b, a))) => {
            (host.changed)();
            t("還原 {0} 項、重新套用 {1} 項。")
                .replace("{0}", &b.to_string())
                .replace("{1}", &a.to_string())
        }
        Some(Err(e)) => {
            (host.status)(&e);
            return;
        }
        None => return,
    };
    // 這首記住的設定照目前的狀態整份重寫
    if let Some(f) = forget {
        let mut out = None;
        (host.with_session)(&mut |s: &mut Session| out = Some(f(s)));
        if let Some(Err(e)) = out {
            (host.status)(&e);
            return;
        }
    }
    (host.status)(&msg);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sections_follow_qt() {
        let v = |j: &str| serde_json::from_str::<serde_json::Value>(j).unwrap();
        assert_eq!(
            section_of("reading", &v(r#"{"basis":"a_or_b"}"#)),
            Some("reading_ab")
        );
        assert_eq!(
            section_of("reading", &v(r#"{"basis":"same"}"#)),
            Some("reading_same")
        );
        assert_eq!(section_of("reading", &v("{}")), Some("reading_c"));
        assert_eq!(
            section_of("group_skipped", &v(r#"{"why":"too_big"}"#)),
            Some("too_big")
        );
        assert_eq!(section_of("continued", &v("{}")), Some("prefix"));
        assert_eq!(section_of("cue_line", &v("{}")), None);
        for s in SECTIONS {
            assert!(!section_text(s).is_empty());
        }
        assert_eq!(
            describe("lost_times", &v(r#"{"count":3}"#), "—", None),
            "3 個時間無法保存"
        );
        assert_eq!(
            describe("reordered", &v(r#"{"lines":[1,2]}"#), "—", None),
            "2 行已變更位置"
        );
    }

    /// 依慣例辨識的預覽：一鍵還原後再辨識＝三項，預設全勾、狀態「套用」、按鈕「套用（3 項）」；全取消＝不能按。
    #[test]
    fn convention_preview() {
        let mut r = convention_sample().expect("有預覽");
        assert!(r.preview);
        assert_eq!(r.rows.len(), 5, "一個分區、一個小區、三項");
        let rows = r.rows();
        assert!(
            rows[2..]
                .iter()
                .all(|x| x.checked && x.state.as_str() == t("套用"))
        );
        assert_eq!(r.counts().0, 3);
        assert!(r.can_apply());
        assert!(r.apply_text().contains('3'));
        r.toggle(0, false);
        assert_eq!(r.counts().0, 0);
        assert!(!r.can_apply());
        let items: usize = r.units.iter().map(|u| u.0.len()).sum();
        assert_eq!(r.skipped().len(), items, "取消的是整組裡的每一項");
    }

    /// skip 是項目的索引：組號和項目號不同時（例：第 0 項是只列出的提示），取消第二組＝略過它的項目，不是略過第 1 項。
    #[test]
    fn skipped_lists_items_not_units() {
        let r = Results {
            entries: Vec::new(),
            units: vec![
                (vec![1], UnitState::Recognized),
                (vec![2, 3], UnitState::Recognized),
            ],
            want: vec![true, false],
            initial: vec![true, true],
            no_split_start: None,
            no_split: false,
            rows: Vec::new(),
            preview: true,
            choice_opts: Vec::new(),
            choices: std::collections::HashMap::new(),
        };
        assert_eq!(r.skipped(), vec![2, 3]);
    }

    /// 認不出的成對行（預覽）：狀態欄是分類下拉、選了就算進套用的項數（PV-451 收掉）。
    #[test]
    fn unclassified_lines_get_a_choice() {
        use slint::Model;
        // 同 Qt 版 test_convention_lets_you_classify_unrecognized_lines：只有一組同時開始的行、另一種文字＝認不出（合成的文字）
        let text = "[ti:sample]\n[00:01.00]海を見る\n[00:04.00]山に登る\n[00:04.00]climb\n[00:07.00]空が青い\n[00:10.00]風が吹く\n";
        let Some(mut s) = crate::studio_tidy::session_of(text) else {
            panic!("開得起來");
        };
        let opts = karastella_core::settings::Settings::resolve(&[]).recognize_options();
        s.convention_run(&opts).expect("有認不出的行可以選");
        let Some(mut r) = Results::convention(&s) else {
            panic!("有預覽");
        };
        let rows: Vec<usize> = (0..r.rows.len())
            .filter(|&k| r.choice_entry(k).is_some())
            .collect();
        assert_eq!(rows.len(), 1, "一個下拉");
        let k = rows[0];
        let row = &r.rows()[k];
        let labels: Vec<String> = row.options.iter().map(|x| x.to_string()).collect();
        assert_eq!(labels.first().map(String::as_str), Some("留在主軌"));
        assert_eq!(labels.last().map(String::as_str), Some("假名行"));
        assert!(labels.iter().any(|x| x == "翻譯：新的軌"));
        assert!(row.state.is_empty());
        assert!(!r.can_apply(), "還沒選＝不能套用");
        let new_translation = labels.iter().position(|x| x == "翻譯：新的軌").expect("有");
        r.set_choice(k, new_translation);
        assert_eq!(r.line_choices().len(), 1);
        assert!(r.can_apply());
        assert!(r.apply_text().starts_with("套用（1 項）"));
        r.set_choice(k, 0);
        assert!(r.line_choices().is_empty(), "選回留在主軌＝不列");
    }

    /// 選單用的：每一列往上找到的分區、複製清單照層數縮排（Qt 版 copy_list）。
    #[test]
    fn section_row_and_copy_text() {
        // 同 recog_results_e2e 的樣本：三組成對行＝一個分區、一個小區、三項
        let text = "[ti:sample]\n[00:01.00]海を見る\n[00:01.00]看見大海\n[00:04.00]山に登る\n[00:04.00]攀登高山\n\
                    [00:07.00]空が青い\n[00:07.00]天空很藍\n[00:10.00]風が吹く\n";
        let s = crate::studio_tidy::session_of(text).expect("開得起來");
        let r = Results::new(&s, None);
        assert_eq!(r.rows.len(), 5, "一個分區、一個小區、三項");
        assert_eq!(
            (0..5).map(|k| r.section_row(k)).collect::<Vec<_>>(),
            vec![Some(0); 5]
        );
        assert_eq!(r.section_row(99), Some(0), "超出範圍時照最後一列");
        assert!(r.jump_of(2).is_some() && r.jump_of(0).is_none(), "項目才跳");
        let copied = r.copy_text();
        let lines: Vec<&str> = copied.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(!lines[0].starts_with('\t'));
        assert!(lines[1].starts_with('\t') && !lines[1].starts_with("\t\t"));
        assert!(lines[2].starts_with("\t\t") && lines[2].contains("看見大海"));
    }
}
