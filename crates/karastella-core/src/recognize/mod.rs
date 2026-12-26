//! 讀完之後的辨識（ir-reference §9；authoring-conventions §6）。
//!
//! 順序照 §6.1：ASS 的效果疊層、資訊行與資訊區塊（含結尾標記）、清舊檔記號（Studio 的功能，這裡不做）、
//! 自動分軌（§6.2～§6.10）、演唱者前綴（§6.9）。辨識不清 raw（writer 只在照 raw 讀回來和 IR 相同時才用）。
//!
//! 辨識結果（§6.10）每一項都帶還原要用的資料；逐項還原、一鍵還原、手動重跑、「這首記住的設定」
//! 是 Studio 的功能，核心只負責算出結果。

pub(crate) mod align;
mod apply;
mod ass;
mod cues;
pub mod info;
mod layers;
mod prefix;
mod split;
mod syllable;
mod text;

pub(crate) use apply::{absorb_kana, basis, first_times, kana_spans, merge_kana, repair_pairs};
pub(crate) use cues::split_line as split_cue_line;
pub(crate) use prefix::{Written, everyone_names, loose_len, readback, same_people};

use serde::Serialize;

use crate::diag::{Diagnostic, Severity};
use crate::formats::read::LineOrigins;
use crate::ir::{CreditRole, Document, Id};

pub use info::END_WORDS;
pub use prefix::{ALL_NAMES, section_title};

/// 辨識的設定（CLI 的 `--recognize`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// 資訊行、結尾標記與資訊區塊（`info`；只加標記）。
    pub info: bool,
    /// 演唱者前綴（`prefix`；會改文字）。
    pub prefix: bool,
    /// 自動分軌（`split`）。
    pub split: bool,
    /// ASS 的效果疊層（`layers`，formats/ass §4.1）。
    pub layers: bool,
    /// 結尾標記的詞（`[conventions] end_marker_words`，settings §8.3）；沒有時用內建的 [`info::END_WORDS`]。
    pub end_words: Option<Vec<String>>,
    /// 「全員」的別名（`[conventions] all_names`，settings §8.3）；沒有時用內建的 [`ALL_NAMES`]。
    pub all_names: Option<Vec<String>>,
    /// 上限（§6.1）。
    pub budget: Budget,
    /// 文件裡已經有的翻譯、羅馬字軌當作成立的欄：分到的欄照同一種軌的順序用已有的軌，不夠時才新增
    /// （依慣例辨識目前歌詞；design/dialogs §9.3）。開檔時是 false（讀進來的文件還沒有這種軌）。
    pub existing_columns: bool,
    /// 不照位置補判（authoring-conventions §6.20；`[conventions] recognize_position_fill = false`）。預設＝補判。
    pub no_position_fill: bool,
}

/// 自動分軌的上限（authoring-conventions §6.1）。CLI、批次轉換與模擬讀回用總計算量（結果只由輸入決定）；
/// Studio 開檔、手動重跑與桌面歌詞另加時間上限（`time_limit_ms`，照 `[limits] split_time_ms`），到了就和總計算量用完一樣處理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// 所有對齊的字數相乘總和的上限。
    pub total: u64,
    /// 一對行的對齊計算量（兩行字數相乘）上限；超過時不對齊，當作對不上。
    pub pair: u64,
    /// 時間上限（毫秒；None＝不看時間，結果只由輸入決定）。從辨識開始算，各輪合計。
    pub time_limit_ms: Option<u64>,
}

/// 一輪用到的計算量還不到這麼多時不看時間：一首歌的量幾毫秒就做完，這時時間到了是電腦忙到程式停頓，不是內容太多。
const UNTIMED_WORK: u64 = 2_000_000;

impl Default for Budget {
    fn default() -> Self {
        Budget {
            total: 200_000_000,
            pair: 1_000_000,
            time_limit_ms: None,
        }
    }
}

/// 計算量的帳（authoring-conventions §6.1）。
#[derive(Clone, Debug)]
pub struct Meter {
    budget: Budget,
    used: u64,
    exhausted: bool,
    /// 時間上限到的時刻（有時間上限時）
    deadline: Option<std::time::Instant>,
    by_time: bool,
}

impl Meter {
    #[must_use]
    pub fn new(budget: Budget) -> Meter {
        Meter::starting(budget, std::time::Instant::now())
    }

    /// 時間從 `start` 起算（好幾輪共用同一個起點）。
    #[must_use]
    pub fn starting(budget: Budget, start: std::time::Instant) -> Meter {
        Meter {
            budget,
            used: 0,
            exhausted: false,
            deadline: budget
                .time_limit_ms
                .map(|ms| start + std::time::Duration::from_millis(ms)),
            by_time: false,
        }
    }

    /// 是時間上限到了（不是總計算量用完）。
    #[must_use]
    pub fn by_time(&self) -> bool {
        self.by_time
    }

    /// 要做一次 `a × b` 的對齊：一對超過上限時回 false（當作對不上）；總量超過時記下用完，也回 false。
    pub fn charge(&mut self, a: usize, b: usize) -> bool {
        let cost = (a as u64).saturating_mul(b as u64);
        if cost > self.budget.pair {
            return false;
        }
        self.used = self.used.saturating_add(cost);
        if self.used > self.budget.total {
            self.exhausted = true;
            return false;
        }
        if self.used > UNTIMED_WORK
            && self
                .deadline
                .is_some_and(|d| std::time::Instant::now() >= d)
        {
            self.exhausted = true;
            self.by_time = true;
            return false;
        }
        true
    }

    /// 一對行的實際步數上限（轉移數的上界，authoring-conventions §6.1、§6.17 AS-5）：一對上限的 4 倍。只由輸入決定。
    #[must_use]
    pub fn work_cap(&self) -> u64 {
        self.budget.pair.saturating_mul(4)
    }

    #[must_use]
    pub fn exhausted(&self) -> bool {
        self.exhausted
    }
}

/// 辨識的結果（authoring-conventions §6.10）。
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// 照發生的順序。
    pub items: Vec<Item>,
    /// `recognize.*` 的診斷（diagnostics §5.1）。
    pub diagnostics: Vec<Diagnostic>,
}

/// 辨識結果的一項。`line` 都是讀入時那一行的識別碼。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "item", rename_all = "snake_case")]
pub enum Item {
    /// 分到翻譯或羅馬字軌（pair 指向主行）。
    Moved {
        line: Id,
        track: Id,
        pair: Option<Id>,
    },
    /// 併進讀音的假名行：掛在 `host`；`basis` 是認定的依據強弱。`unresolved`：部分對齊時對不上的那幾段
    /// （主行裡的文字；沒建讀音。authoring-conventions §6.6 第 5 步）。
    Reading {
        line: Id,
        host: Id,
        basis: Basis,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        unresolved: Vec<String>,
    },
    /// 整行放進 reading_unaligned（§6.6 第 5 步）。
    Unaligned { line: Id, host: Id },
    /// 整組不分。
    GroupSkipped { lines: Vec<Id>, why: SkipWhy },
    /// 一行多個時間的重排（§6.2）。
    Reordered { lines: Vec<Id> },
    /// 存不下的時間（§6.5）。
    LostTimes { line: Id, count: usize },
    /// 搬進翻譯、羅馬字軌時拿掉的讀音（§6.8）。
    ReadingsRemoved { line: Id, count: usize },
    /// 原本就有的讀音改成 independent（§6.5）。
    MadeIndependent { line: Id },
    /// 改錨的檔頭標籤（標籤在 Meta.tags 的索引）。
    Reanchored { tag: usize, from: Id, to: Id },
    /// 沒有原文可以照寫的假名行（§6.5）。
    NoRaw { line: Id },
    /// 可能分錯的提示（§6.7 第 10 點）；整首沒有分出軌時 track 是 None。
    MaybeWrong { kind: Doubt, track: Option<Id> },
    /// 辨識搬走的行原本的配對改了（§6.7 第 7 點）。
    Repaired { line: Id, from: Id, to: Id },
    /// 自動分軌沒做完（`recognize.incomplete`），這次整首不分。
    Incomplete,
    /// 字幕格式 cue 內的一行拆出來、分到某條軌或讀音（README §10.2）。`row` 是它在 cue 的文字裡是第幾行（從 0 起）。
    CueLine { cue: Id, line: Id, row: u32 },
    /// ASS 的效果疊層：留作歌詞的那一行，與改成原樣行的其他層（formats/ass §4.1）。
    LayerCopy { line: Id, copies: Vec<Id> },
    /// 資訊行（資訊區塊裡的行；metadata-and-info-block §2）。
    InfoLine { line: Id },
    /// 資訊區塊的曲名行填進空的 title_display。
    TitleDisplay { line: Id },
    /// 資訊區塊的製作資訊樣式行補進 credits。
    CreditAdded { line: Id, role: CreditRole },
    /// 結尾標記（authoring-conventions §1）。
    EndMark { line: Id },
    /// 演唱者前綴拿掉、變成這一行的演唱者（§6.9）；`prefix` 是存進 singer_prefix 的原文。
    Prefix {
        line: Id,
        prefix: String,
        singers: Vec<Id>,
    },
    /// 男女合唱前綴延續到這一行（沒有前綴的行沿用前一個）。
    Continued { line: Id, singers: Vec<Id> },
    /// 新增的演唱者（演唱者表裡沒有同名的）。
    SingerAdded { singer: Id },
    /// 前綴上的讀音填進演唱者的讀音。
    SingerReading { singer: Id },
}

/// 假名行認定的依據強弱（authoring-conventions §6.5）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// 表裡要雙行檔才成立的（含「(c)，而且雙行檔」）。
    DualOnly,
    /// 只有 (c)。
    C,
    /// 有 (a) 或 (b)。
    AOrB,
    /// (a) 與 (b) 都有。
    AAndB,
    /// 和主行文字相同的行（§6.7 第 4、9 點；不看依據）。
    Same,
}

/// 整組不分的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipWhy {
    /// 太大的組（§6.2）。
    TooBig,
    /// 組裡第一行是中性（§6.2）。
    NeutralFirst,
    /// 整組都是中性。
    AllNeutral,
}

/// 可能分錯的提示（§6.7 第 10 點）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Doubt {
    /// 可能主客對調。
    Swapped,
    /// 可能是讀音（非日文歌的片假名讀法欄）。
    MaybeReading,
}

/// 讀完之後的辨識（§6.1 的順序）。`origins` 是 reader 交給辨識的行來源。
pub fn run(doc: &mut Document, origins: &LineOrigins, opts: &Options) -> Outcome {
    let mut out = Outcome::default();
    // §6.1 的順序：效果疊層、資訊行與資訊區塊、自動分軌、演唱者前綴
    if opts.layers {
        layers::effect_layers(doc, &mut out);
    }
    if opts.info {
        info::recognize(doc, &mut out, opts.end_words.as_deref());
    }
    if opts.split {
        auto_split(doc, origins, opts, &mut out);
    }
    if opts.prefix {
        prefix::recognize(doc, &mut out, opts.all_names.as_deref());
    }
    out
}

/// 計算量或時間用完：這次整首不分。
fn incomplete(out: &mut Outcome, meter: &Meter) {
    out.items.push(Item::Incomplete);
    out.diagnostics.push(
        Diagnostic::new(
            Severity::Info,
            "recognize.incomplete",
            "auto-split stopped at its limit before finishing the first pass; nothing was split",
        )
        .arg("cap", if meter.by_time() { "time" } else { "compute" }),
    );
}

/// 自動分軌（§6.2～§6.10）；字幕格式先照 §6.16 拆 cue 內的多行。
fn auto_split(doc: &mut Document, origins: &LineOrigins, opts: &Options, out: &mut Outcome) {
    let subtitle = matches!(
        doc.source.as_ref().map(|s| s.format.as_str()),
        Some("srt" | "vtt" | "ass")
    );
    // 時間上限（有設時）從這裡起算，各輪合計（§6.1）
    let started = std::time::Instant::now();
    let mut picks = Vec::new();
    if subtitle {
        let mut meter = Meter::starting(opts.budget, started);
        match cues::picks(doc, origins, &mut meter) {
            Ok(p) => picks = p,
            Err(split::Exhausted) => {
                incomplete(out, &meter);
                return;
            }
        }
    }
    // 拆出來卻只得到建議或認不出的行接回原位置：每一次只拆上一次有真正去處的行，直到不再改變
    // （最多 4 次；沒有收斂就整份不拆）
    let pre = if opts.existing_columns {
        existing_columns(doc)
    } else {
        std::collections::BTreeSet::new()
    };
    for round in 0..5 {
        if round == 4 {
            picks.clear();
        }
        let mut work = doc.clone();
        let mut wo = origins.clone();
        let made = cues::apply_picks(&mut work, &mut wo, &picks);
        let mut meter = Meter::starting(opts.budget, started);
        let mut plan = match split::analyze(&work, &wo, &pre, &mut meter) {
            Ok(Some(plan)) => plan,
            Ok(None) => return,
            Err(split::Exhausted) => {
                incomplete(out, &meter);
                return;
            }
        };
        if !opts.no_position_fill {
            let main = plan.main;
            split::fill_by_position(&mut plan, &work.tracks[main].lines);
        }
        let real = plan.real_destinations();
        let keep: Vec<cues::Pick> = picks
            .iter()
            .copied()
            .filter(|p| {
                made.made
                    .get(&(p.0, p.2))
                    .is_some_and(|id| real.contains(id))
            })
            .collect();
        if keep.len() != picks.len() && round < 4 {
            picks = keep;
            continue;
        }
        apply::apply(&mut work, &wo, &plan, opts.existing_columns, out);
        finish_cues(&mut work, &made, out);
        *doc = work;
        return;
    }
}

/// 已有的翻譯、羅馬字軌當作成立的欄（依慣例辨識）：每一條軌照它的行最多的文字類別，同一類的照軌的順序編第幾欄（從 1 起）。
fn existing_columns(
    doc: &Document,
) -> std::collections::BTreeSet<(crate::chars::TextClass, usize)> {
    let mut out = std::collections::BTreeSet::new();
    let mut seen: std::collections::BTreeMap<crate::chars::TextClass, usize> =
        std::collections::BTreeMap::new();
    for t in doc.tracks.iter().filter(|t| {
        matches!(
            t.role,
            crate::ir::TrackRole::Translation | crate::ir::TrackRole::Romanization
        )
    }) {
        let mut by: std::collections::BTreeMap<crate::chars::TextClass, usize> =
            std::collections::BTreeMap::new();
        for l in &t.lines {
            let (class, _) = crate::chars::text_class(&text::line_text(l));
            if class != crate::chars::TextClass::Neutral {
                *by.entry(class).or_insert(0) += 1;
            }
        }
        if let Some((&class, _)) = by.iter().max_by_key(|(_, n)| **n) {
            let k = seen.entry(class).or_insert(0);
            *k += 1;
            out.insert((class, *k));
        }
    }
    out
}

/// cue 內拆出來的行收尾（README §10.2 第 5、9 點；§10.2「記下原檔的排法」）。
fn finish_cues(doc: &mut Document, made: &cues::Split, out: &mut Outcome) {
    // 搬出去的行：和主行在同一個 cue 的不存開始與結束；片段只用來存 `reading_raw`，搬出去的行沒有 raw
    for t in doc
        .tracks
        .iter_mut()
        .filter(|t| t.role != crate::ir::TrackRole::Main)
    {
        for l in &mut t.lines {
            if let Some(cue) = made.from.get(&l.id) {
                if l.pair == Some(*cue) {
                    l.start = None;
                    l.end = None;
                }
                l.raw = None;
            }
        }
    }
    for ((cue, row), line) in &made.made {
        out.items.push(Item::CueLine {
            cue: *cue,
            line: *line,
            row: *row,
        });
    }
    // 分到別的軌或併進讀音的行，一半以上（含一半）來自 cue 內的行 → same；其餘 → separate
    let gone: Vec<Id> = out
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Moved { line, .. }
            | Item::Reading { line, .. }
            | Item::Unaligned { line, .. } => Some(*line),
            _ => None,
        })
        .collect();
    if !gone.is_empty()
        && let Some(src) = doc.source.as_mut()
    {
        let from_cue = gone.iter().filter(|l| made.from.contains_key(l)).count();
        let v = if from_cue * 2 >= gone.len() {
            "same"
        } else {
            "separate"
        };
        src.options
            .insert("recognize.subtitle_layout".into(), v.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::FormatId;
    use crate::formats::lrc_read::read;
    use crate::formats::read::ReadOptions;

    const SAMPLE: &str = "[00:01.00]海を見る\n[00:01.00]うみをみる\n[00:01.00]看見大海\n\
        [00:04.00]山に登る\n[00:04.00]やまにのぼる\n[00:04.00]攀登高山\n\
        [00:07.00]空が青い\n[00:07.00]そらがあおい\n[00:07.00]天空很藍\n";

    fn split(budget: Budget) -> (Document, Outcome) {
        let mut r =
            read(SAMPLE.as_bytes(), FormatId::Simple, &ReadOptions::default()).expect("讀得出");
        let opts = Options {
            split: true,
            budget,
            ..Options::default()
        };
        let out = run(&mut r.document, &r.origins, &opts);
        (r.document, out)
    }

    /// 兩行（主行、假名行）讀成文件，照 §6 自動分軌。
    fn split_text(src: &str) -> (Document, Outcome) {
        let mut r = read(src.as_bytes(), FormatId::Dot, &ReadOptions::default()).expect("讀得出");
        let opts = Options {
            split: true,
            ..Options::default()
        };
        let out = run(&mut r.document, &r.origins, &opts);
        (r.document, out)
    }

    #[test]
    fn kana_line_copying_a_bracket_in_the_lyrics_keeps_every_time() {
        // 主行自己用括號寫了讀音（括號是歌詞內容），假名行照抄那一段、時間共用主行：
        // 括號上的標籤在假名行被算到下一個假名上，但主行在同一個括號上存了同一個時間——不是存不下的時間
        let (d, out) = split_text(
            "[00:01.000][00:01.100]海[00:01.200]を[00:01.300]渡[00:01.400]（[00:01.500]わ[00:01.600]た）[00:01.700]る[00:01.800]
             [00:01.000][00:01.100]うみ[00:01.200]を[00:01.300]わた[00:01.400]（[00:01.500]わ[00:01.600]た）[00:01.700]る[00:01.800]
",
        );
        assert!(
            out.items.iter().any(|i| matches!(i, Item::Reading { .. })),
            "假名行併成讀音：{:?}",
            out.items
        );
        assert!(
            !out.items
                .iter()
                .any(|i| matches!(i, Item::LostTimes { .. })),
            "沒有存不下的時間：{:?}",
            out.items
        );
        let starts: Vec<Option<u32>> = d.tracks[0].lines[0]
            .words
            .iter()
            .map(|w| w.start.map(crate::ir::Ms::get))
            .collect();
        assert_eq!(
            starts,
            vec![
                Some(1100),
                Some(1200),
                Some(1300),
                Some(1400),
                Some(1500),
                Some(1600),
                Some(1700)
            ]
        );
    }

    #[test]
    fn independent_kana_line_still_reports_a_time_on_a_bracket() {
        // 假名行的時間和主行不同（獨立）：括號上被蓋掉的那個時間照舊算存不下
        let (_d, out) = split_text(
            "[00:01.000][00:01.100]海[00:01.200]を[00:01.300]渡[00:01.400]（[00:01.500]わ[00:01.600]た）[00:01.700]る[00:01.800]
             [00:01.000][00:01.150]うみ[00:01.250]を[00:01.350]わた[00:01.450]（[00:01.550]わ[00:01.650]た）[00:01.750]る[00:01.850]
",
        );
        assert!(
            out.items
                .iter()
                .any(|i| matches!(i, Item::LostTimes { .. })),
            "{:?}",
            out.items
        );
    }

    #[test]
    fn budget_exhausted_splits_nothing() {
        let before = read(SAMPLE.as_bytes(), FormatId::Simple, &ReadOptions::default())
            .expect("讀得出")
            .document;
        let (doc, out) = split(Budget {
            total: 10,
            pair: 1_000_000,
            time_limit_ms: None,
        });
        assert_eq!(out.items, vec![Item::Incomplete]);
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].code, "recognize.incomplete");
        assert_eq!(doc, before, "沒做完就整首不分");
    }

    #[test]
    fn pair_cap_counts_as_mismatch() {
        // 一對超過上限：當作對不上，不是沒做完
        let (doc, out) = split(Budget {
            total: 200_000_000,
            pair: 4,
            time_limit_ms: None,
        });
        assert!(!out.items.contains(&Item::Incomplete));
        assert!(!out.items.iter().any(|i| matches!(i, Item::Reading { .. })));
        assert_eq!(doc.tracks.len(), 2, "翻譯照樣分");
    }

    #[test]
    fn time_limit_stops_with_cap_time() {
        let expired = Budget {
            time_limit_ms: Some(0),
            ..Budget::default()
        };
        // 一首歌的量不看時間：電腦再忙，結果也一樣
        let (doc, out) = split(expired);
        let (same, all) = split(Budget::default());
        assert_eq!((doc, out.items), (same, all.items));
        // 很多行：做到一定的量之後時間到了，整首不分，`cap`＝`time`
        let mut big = String::new();
        for k in 0..3_000u32 {
            let t = format!("[{:02}:{:02}.00]", k / 60, k % 60);
            big += &format!(
                "{t}{}\n{t}{}\n",
                "花が咲く春の道を".repeat(4),
                "はながさくはるのみちを".repeat(4)
            );
        }
        let mut r =
            read(big.as_bytes(), FormatId::Simple, &ReadOptions::default()).expect("讀得出");
        let before = r.document.clone();
        let opts = Options {
            split: true,
            budget: expired,
            ..Options::default()
        };
        let out = run(&mut r.document, &r.origins, &opts);
        assert_eq!(out.items, vec![Item::Incomplete]);
        assert_eq!(
            out.diagnostics[0].args.get("cap"),
            Some(&crate::diag::ArgValue::from("time"))
        );
        assert_eq!(r.document, before);
    }

    #[test]
    fn deterministic() {
        let a = split(Budget::default());
        let b = split(Budget::default());
        assert_eq!(a.0, b.0);
        assert_eq!(a.1.items, b.1.items);
    }
}
