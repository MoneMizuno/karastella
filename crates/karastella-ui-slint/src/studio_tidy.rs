//! 「時間標籤」選單的整理工具（design/dialogs §8；studio-ui §2.2、§2.4；Qt 版 `apps/karastella_studio/tidy.py`）。
//!
//! - 行頭對齊第一個單位…、修正零間隔重複標籤…、修復逆序…、行尾對齊下一行的行頭…、停留字元補完 ▸ 套用到全曲…：
//!   核心試算（`Session::tidy_plan`），開影響預覽（[`crate::studio_impact`]）列出每一處，逐項勾選或選修法，改一項就重算
//!   （前面的選擇會影響後面能不能修）；按「套用」才 `tidy_commit`，一步就能復原。
//! - 修復逆序每一處四選一：改這一個／改前一個（都改成前後兩個的中點）／清除這個時間／不處理。不能用的那一種不列出來
//!   （Qt 版是列出來但停用；Slint 的下拉不能停用單一項）。不排序。
//! - 停留字元補完 ▸ 套用到選取：不開預覽，直接補（只補完全沒有標籤的；既有一律不動），狀態列寫補了幾處。
//! - 全曲偏移（@Offset）…：只改偏移、不動任何標籤；一律用「正值＝延後」顯示，旁邊寫這個檔實際的寫法（`ui/offset.slint`）。
//! - 停留字元補完的設定照 `[timing] stall_*`（這份專案的覆寫優先）；`offset_ms` 也是修正零間隔回推的量。
//! - 打點模式中都停用（[`enabled`]）。
//!
//! 主視窗只要給 [`Host`]（文件、設定、音檔長度、畫面重畫、狀態列、留住影響預覽），其他都在這裡。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::session::{
    Fix, OffsetPreview, Session, StallOptions, TidyItem, TidyKind, TidyPlan, TidyRefusal, TidyScope,
};
use karastella_core::ir::Id;
use karastella_core::settings::Value;
use slint::ComponentHandle;

use crate::studio_impact::{Outcome, Pick, Row};

/// 這一塊的指令 ID（Qt 版 `IDS`）。
pub const IDS: [&str; 7] = [
    "tag.alignLineHead",
    "tag.fixDupZero",
    "tag.fixOrder",
    "tag.fixEndOverlap",
    "tag.fill.all",
    "tag.fill.selection",
    "tag.offset",
];

/// 驗證面板的快速修正（studio-ui §3.2 S14；Qt 版 `QUICK_FIX`）：診斷碼 → 指令 ID。驗證面板做的時候接。
pub const QUICK_FIX: [(&str, &str); 8] = [
    ("time.zero_gap", "tag.fixDupZero"),
    ("time.non_monotonic", "tag.fixOrder"),
    ("line.head_after_first_word", "tag.alignLineHead"),
    // 行尾蓋到下一行
    ("track.overlap", "tag.fixEndOverlap"),
    ("stall.untagged", "tag.fill.all"),
    ("meta.title_mismatch", "lyric.meta.syncTitle"),
    ("meta.missing_artist_album", "lyric.meta.fillArtistAlbum"),
    ("text.legacy_marker", "lyric.meta.clearLegacy"),
];

/// 行尾對齊下一行的行頭：重疊在這以內的預設勾（核心的 `END_OVERLAP_MAX_MS`；PV-165）——只用在說明。
pub const END_OVERLAP_MAX_MS: i64 = 300;

/// 診斷碼的快速修正（沒有時 None）。
#[must_use]
pub fn quick_fix(code: &str) -> Option<&'static str> {
    QUICK_FIX
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, id)| *id)
}

/// 指令 ID → 開預覽的那一種整理（套用到選取、全曲偏移不是）。
#[must_use]
pub fn kind_of(id: &str) -> Option<TidyKind> {
    Some(match id {
        "tag.alignLineHead" => TidyKind::AlignHeads,
        "tag.fixDupZero" => TidyKind::ZeroGap,
        "tag.fixOrder" => TidyKind::Order,
        "tag.fixEndOverlap" => TidyKind::EndOverlap,
        "tag.fill.all" => TidyKind::StallFill,
        _ => return None,
    })
}

/// 哪幾個指令能按（Qt 版 `update_enabled`）：有文件、不在打點模式；套用到選取另外要有選取。
#[must_use]
pub fn enabled(id: &str, has_session: bool, tapping: bool, has_selection: bool) -> bool {
    let on = has_session && !tapping;
    if id == "tag.fill.selection" {
        on && has_selection
    } else {
        on
    }
}

fn ts(s: &str) -> String {
    crate::tc("Tidy", "", s)
}

/// 預覽的標題（Qt 版 `title_text`）。
#[must_use]
pub fn title(kind: TidyKind) -> String {
    ts(match kind {
        TidyKind::AlignHeads => "行頭對齊第一個單位",
        TidyKind::ZeroGap => "修正零間隔重複標籤",
        TidyKind::Order => "修復逆序",
        TidyKind::StallFill => "停留字元補完（全曲）",
        TidyKind::EndOverlap => "行尾對齊下一行的行頭",
    })
}

/// 不做的原因（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: TidyRefusal) -> String {
    ts(match r {
        TidyRefusal::Nothing => "沒有需要整理之處。",
        TidyRefusal::OutOfRange => "偏移超出範圍（±24 小時）。",
        TidyRefusal::NoSelection => "先選一行或一段。",
        TidyRefusal::Stale => "文件已變更，請重新執行。",
        TidyRefusal::ReadOnly => "此文件僅供檢視，無法修改。",
    })
}

/// 跳過的原因（Qt 版 `reason_text`）。
#[must_use]
pub fn reason_text(why: Option<&str>) -> String {
    match why {
        Some("not_later") => ts("回推後不晚於前一個標籤：跳過"),
        Some("resolved") => ts("前面的修正已經解決"),
        Some("unfixable") => {
            ts("無法自動修正（缺少前後的時間、前後本身為逆序，或中點將成為零間隔）")
        }
        Some("too_close") => ts("前後間隔過小，無法補上：略過"),
        Some("reading") => ts("讀音涵蓋此處（目前版本不補）"),
        Some("explicit_end") => ts("這個單位有明寫的結束：不動"),
        Some("not_line_end") => ts("此行的結束並非明確寫出的行尾（推算或依配對的行）：不變更"),
        Some(other) => other.to_string(),
        None => "—".into(),
    }
}

/// 停留字元段的顯示：空白看得見（只是顯示輔助，不寫進檔案；editor-design §3）。
#[must_use]
pub fn visible(text: &str) -> String {
    text.replace(' ', "␣").replace('\u{3000}', "□")
}

/// `[timing] stall_*` 的值（`get(鍵)`：全域疊上這份專案的覆寫；沒寫時用預設；Qt 版 `stall_options`）。
#[must_use]
pub fn stall_options(get: impl Fn(&str) -> Option<Value>) -> StallOptions {
    let d = StallOptions::default();
    let b = |k: &str, dv: bool| match get(k) {
        Some(Value::Bool(x)) => x,
        _ => dv,
    };
    StallOptions {
        offset_ms: match get("stall_autofill_offset_ms") {
            Some(Value::Int(x)) => x,
            _ => d.offset_ms,
        },
        space: b("stall_autofill_include_space", d.space),
        symbol: b("stall_autofill_include_symbol", d.symbol),
        sokuon: b("stall_include_sokuon", d.sokuon),
    }
}

fn t_or_dash(v: Option<i64>) -> String {
    v.map_or_else(|| "—".into(), crate::studio_table::time_text)
}

/// 行的編號（歌詞表的 #；非主軌寫「〈軌名〉 #K」；不在表上時「—」）。
fn number(s: &Session, it: &TidyItem) -> String {
    s.row_of(it.track, it.line)
        .and_then(|i| s.row_view(i))
        .map(|v| crate::studio_table::row_of(&v, None).number.to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "—".into())
}

/// 位置欄（Qt 版 `_where`）。
fn place(kind: TidyKind, it: &TidyItem) -> String {
    match kind {
        TidyKind::AlignHeads => return ts("行頭"),
        TidyKind::EndOverlap => return ts("行尾"),
        TidyKind::StallFill => {
            return ts("第 {0} 個單位後的「{1}」")
                .replace("{0}", &(it.word.unwrap_or(0) + 1).to_string())
                .replace("{1}", &visible(&it.text));
        }
        TidyKind::ZeroGap | TidyKind::Order => {}
    }
    let Some(word) = it.word else {
        return if it.reading {
            ts("讀音")
        } else {
            ts("行頭或行尾")
        };
    };
    let mut text = ts("第 {0} 個單位「{1}」")
        .replace("{0}", &(word + 1).to_string())
        .replace("{1}", &it.text);
    if it.reading {
        text = ts("{0}的讀音").replace("{0}", &text);
    }
    if it.head {
        text = ts("{0}（連同行頭）").replace("{0}", &text);
    }
    text
}

/// 跳至位置的目標：（軌, 行, 單位；行頭、行尾是 None）。
pub type Jump = (Id, Id, Option<usize>);

/// 修復逆序的一列（下拉列出能用的修法）。
fn order_row(it: &TidyItem, line: String, place: String) -> (Row, Vec<Fix>) {
    let tt = crate::studio_table::time_text;
    let around = ts("前 {0}／這個 {1}／後 {2}")
        .replace("{0}", &t_or_dash(it.before1))
        .replace("{1}", &t_or_dash(it.time))
        .replace("{2}", &t_or_dash(it.after1));
    let after = match it.choice {
        Fix::This | Fix::Apply => t_or_dash(it.to),
        Fix::Prev => it
            .to
            .map_or_else(|| "—".into(), |v| ts("前一個 → {0}").replace("{0}", &tt(v))),
        Fix::Clear => ts("（沒有時間）"),
        Fix::Skip => "—".into(),
    };
    if it.reason == Some("resolved") {
        let row = Row {
            line,
            place,
            before: around,
            after,
            result: Outcome::Skipped,
            lost: "—".into(),
            choice: reason_text(it.reason),
            pick: Pick::None,
            jump: None,
            readings: 0,
        };
        return (row, Vec::new());
    }
    // 能用的修法（不能用的不列）
    let mut opts: Vec<(Fix, String)> = Vec::new();
    if let Some(v) = it.this_to {
        opts.push((Fix::This, ts("修改此時間 → {0}").replace("{0}", &tt(v))));
    }
    if let Some(v) = it.prev_to {
        opts.push((Fix::Prev, ts("修改前一個時間 → {0}").replace("{0}", &tt(v))));
    }
    opts.push((Fix::Clear, ts("清除此時間")));
    opts.push((Fix::Skip, ts("不處理")));
    let chosen = opts
        .iter()
        .position(|(f, _)| *f == it.choice)
        .unwrap_or(opts.len() - 1);
    let row = Row {
        line,
        place,
        before: around,
        after,
        result: if it.choice == Fix::Clear {
            Outcome::Loses
        } else {
            Outcome::Choose
        },
        lost: match (it.choice, it.time) {
            (Fix::Clear, Some(v)) => ts("時間 {0}").replace("{0}", &tt(v)),
            _ => "—".into(),
        },
        // 不能自動修的寫原因（兩種中點都不能用時預設不處理）
        choice: if it.reason.is_some() {
            reason_text(it.reason)
        } else {
            String::new()
        },
        pick: Pick::Options(opts.iter().map(|(_, t)| t.clone()).collect(), chosen),
        jump: None,
        readings: 0,
    };
    (row, opts.into_iter().map(|(f, _)| f).collect())
}

/// 預覽的列、每一列能選的修法（修復逆序的下拉；其他是空的）、跳至位置的目標（Qt 版 `rows`）。
#[must_use]
pub fn rows(s: &Session, plan: &TidyPlan) -> (Vec<Row>, Vec<Vec<Fix>>, Vec<Jump>) {
    let kind = plan.kind;
    let (mut out, mut fixes, mut jumps) = (Vec::new(), Vec::new(), Vec::new());
    for it in &plan.items {
        jumps.push((it.track, it.line, it.word));
        let line = number(s, it);
        let place = place(kind, it);
        if kind == TidyKind::Order {
            let (row, f) = order_row(it, line, place);
            out.push(row);
            fixes.push(f);
            continue;
        }
        let before = match kind {
            TidyKind::StallFill => ts("（沒有）；前 {0}／後 {1}")
                .replace("{0}", &t_or_dash(it.before1))
                .replace("{1}", &t_or_dash(it.after1)),
            _ if it.time.is_none() => ts("（沒有）"),
            TidyKind::ZeroGap => ts("{0}（和下一個同值）").replace("{0}", &t_or_dash(it.time)),
            _ => t_or_dash(it.time),
        };
        fixes.push(Vec::new());
        if it.reason.is_some() {
            out.push(Row {
                line,
                place,
                before,
                after: "—".into(),
                result: Outcome::Skipped,
                lost: "—".into(),
                choice: reason_text(it.reason),
                pick: Pick::None,
                jump: None,
                readings: 0,
            });
            continue;
        }
        let on = it.choice == Fix::Apply;
        let target = match (it.to, kind) {
            (None, TidyKind::AlignHeads) => it.after1,
            (t, _) => t,
        };
        out.push(Row {
            line,
            place,
            before,
            after: if on { t_or_dash(target) } else { "—".into() },
            result: if on {
                Outcome::Modified
            } else {
                Outcome::Skipped
            },
            lost: "—".into(),
            choice: ts("套用"),
            pick: Pick::Check(on),
            jump: None,
            readings: 0,
        });
    }
    (out, fixes, jumps)
}

/// 預覽上方的摘要（Qt 版 `summary`）。
#[must_use]
pub fn summary(plan: &TidyPlan, stall: &StallOptions) -> String {
    let n = |v: usize| v.to_string();
    let mut parts = vec![
        ts("找到 {0} 處").replace("{0}", &n(plan.items.len())),
        ts("會改 {0} 處").replace("{0}", &n(plan.changes)),
    ];
    let skipped = plan.items.iter().filter(|it| it.reason.is_some()).count();
    if skipped > 0 {
        parts.push(ts("{0} 處無法自動處理").replace("{0}", &n(skipped)));
    }
    let off = stall.offset_ms.to_string();
    match plan.kind {
        TidyKind::ZeroGap => parts.push(ts("前一個回推 {0} ms").replace("{0}", &off)),
        TidyKind::StallFill => {
            parts.push(ts("補在下一個字前 {0} ms；既有的時間一律不動").replace("{0}", &off))
        }
        TidyKind::AlignHeads => {
            parts.push(ts("行頭早於第一個單位的可能是刻意的，預設不勾"));
        }
        TidyKind::EndOverlap => parts.push(
            ts("僅變更明確標記的行尾；重疊超過 {0} ms 者可能為刻意安排，預設不勾選")
                .replace("{0}", &END_OVERLAP_MAX_MS.to_string()),
        ),
        TidyKind::Order => {}
    }
    if !plan.issues.is_empty() {
        // 警示的符號畫在影響預覽上（不靠字型）；這裡只留字
        parts.push(
            ts("⚠ 變更後將新增 {0} 處時間問題")
                .replace("{0}", &n(plan.issues.len()))
                .trim_start_matches(['⚠', ' '])
                .to_string(),
        );
    }
    parts.join(&ts("；"))
}

/// 會丟的時間（清除這個時間）有幾個。
#[must_use]
pub fn losses(plan: &TidyPlan) -> usize {
    plan.items
        .iter()
        .filter(|it| it.choice == Fix::Clear)
        .count()
}

/// 全曲偏移：「檔案裡寫成…」與警告（Qt 版 `OffsetDialog.refresh`；警示圖示畫在畫面上，字裡不留 ⚠）。
#[must_use]
pub fn offset_texts(new: i64, p: &OffsetPreview) -> (String, String) {
    let written = if new == 0 {
        ts("檔案裡：不寫偏移標籤")
    } else {
        match &p.written {
            None => ts("此格式沒有偏移標籤：匯出時僅能換算至時間"),
            Some(w) => ts("檔案裡寫成 {0}").replace("{0}", w),
        }
    };
    let mut warn = Vec::new();
    if p.negative > 0 {
        warn.push(ts("⚠ {0} 個時間套用偏移後是負值").replace("{0}", &p.negative.to_string()));
    }
    if p.beyond > 0 {
        warn.push(ts("⚠ {0} 個時間套用偏移後超出音檔的長度").replace("{0}", &p.beyond.to_string()));
    }
    let warn: Vec<String> = warn
        .iter()
        .map(|w| w.trim_start_matches(['⚠', ' ']).to_string())
        .collect();
    (written, warn.join(&ts("；")))
}

/// 偏移值的寫法（`+500 ms`、`0 ms`）。
#[must_use]
pub fn offset_value_text(v: i64) -> String {
    let n = if v == 0 { "0".into() } else { format!("{v:+}") };
    ts("{0} ms").replace("{0}", &n)
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 設定值（全域疊上這份專案的覆寫）。
pub type Setting = Rc<dyn Fn(&Session, &[&str]) -> Option<Value>>;

/// 主視窗交給整理工具的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 設定值（全域疊上這份專案的覆寫；主視窗的 `effective_value`）
    pub setting: Setting,
    /// 音檔的長度（有效時間；沒載入時 None）
    pub audio_ms: Rc<dyn Fn() -> Option<i64>>,
    /// 打點模式中
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 文件改了（或選取換了）：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 留住開著的影響預覽（主視窗的 `impact_dlg`，測試的 impact.* 也照它按）
    pub keep_impact: Rc<dyn Fn(crate::StudioImpactDialog)>,
}

/// 一次試算換好的東西：（試算, 列, 每列的修法, 跳至位置, 摘要）。
type Planned = (TidyPlan, Vec<Row>, Vec<Vec<Fix>>, Vec<Jump>, String);

/// 預覽開著時的狀態：修訂號、每列的修法、跳至位置、你的選擇。
struct Open {
    revision: u64,
    fixes: Vec<Vec<Fix>>,
    jumps: Vec<Jump>,
    desired: Vec<Fix>,
}

/// 整理工具（主視窗開一個，指令都交給 [`Tidy::run`]）。
pub struct Tidy {
    host: Host,
    offset: RefCell<Option<crate::StudioOffsetDialog>>,
    /// 最近開的影響預覽
    last: RefCell<Option<slint::Weak<crate::StudioImpactDialog>>>,
}

impl Tidy {
    #[must_use]
    pub fn new(host: Host) -> Rc<Tidy> {
        Rc::new(Tidy {
            host,
            offset: RefCell::new(None),
            last: RefCell::new(None),
        })
    }

    fn stall(&self, s: &Session) -> StallOptions {
        let set = self.host.setting.clone();
        stall_options(|k| set(s, &["timing", k]))
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 選取的單位後面接著能補的停留字元有幾處（右鍵選單的「停留字元補完 ▸」只在這時出現；Qt 版 `fillable_here`）。
    #[must_use]
    pub fn fillable_here(&self) -> usize {
        let mut n = 0;
        (self.host.with_session)(&mut |s| n = s.stall_fillable(&self.stall(s)));
        n
    }

    /// 按了這一塊的指令：回 false＝不是這一塊的。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if !IDS.contains(&id) {
            return false;
        }
        if (self.host.tapping)() {
            self.say(&crate::tc(
                "TapTablet",
                "",
                "打點模式中無法變更行；請先離開打點模式（Esc）。",
            ));
            return true;
        }
        match id {
            "tag.fill.selection" => self.fill_selection(),
            "tag.offset" => self.open_offset(),
            _ => {
                if let Some(k) = kind_of(id) {
                    self.open(k, TidyScope::All, false);
                }
            }
        }
        true
    }

    /// 照選擇試算一次（`want` 空的＝預設）。
    fn plan(
        &self,
        kind: TidyKind,
        scope: TidyScope,
        want: &[Fix],
    ) -> Option<Result<Planned, TidyRefusal>> {
        let audio = (self.host.audio_ms)();
        let mut got = None;
        (self.host.with_session)(&mut |s| {
            let stall = self.stall(s);
            got = Some(s.tidy_plan(kind, scope, want, stall, audio).map(|plan| {
                let (rows, fixes, jumps) = rows(s, &plan);
                let summ = summary(&plan, &stall);
                (plan, rows, fixes, jumps, summ)
            }));
        });
        got
    }

    /// 開一種整理的預覽。`scope`：全曲，或這一次打點蓋過的行（離開打點時；space-pullback §7.1 P-2 的 B）；
    /// `quiet`＝沒有要整理的地方時不說、不開。
    /// 同 [`Self::open`]（沒有要改的地方時安靜），預覽關掉之後（套用、取消都算）才做 `then`；沒有開預覽時馬上做。
    pub fn open_then(self: &Rc<Self>, kind: TidyKind, scope: TidyScope, then: Box<dyn FnOnce()>) {
        *self.last.borrow_mut() = None;
        self.open(kind, scope, true);
        if !self.preview_open() {
            then();
            return;
        }
        let (me, then) = (Rc::downgrade(self), RefCell::new(Some(then)));
        let timer = Rc::new(slint::Timer::default());
        let stop = timer.clone();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(50),
            move || {
                if me.upgrade().is_some_and(|m| m.preview_open()) {
                    return;
                }
                stop.stop();
                if let Some(f) = then.borrow_mut().take() {
                    f();
                }
            },
        );
    }

    /// 最近開的那一個影響預覽還開著嗎。
    fn preview_open(&self) -> bool {
        self.last
            .borrow()
            .as_ref()
            .and_then(slint::Weak::upgrade)
            .is_some_and(|d| crate::window_stack::is_visible(&d))
    }

    pub fn open(self: &Rc<Self>, kind: TidyKind, scope: TidyScope, quiet: bool) {
        let (plan, rows, fixes, jumps, summ) = match self.plan(kind, scope, &[]) {
            None => return,
            Some(Err(why)) => {
                println!("整理：{kind:?} 不做（{why:?}）");
                if !(quiet && why == TidyRefusal::Nothing) {
                    self.say(&refusal_text(why));
                }
                return;
            }
            Some(Ok(x)) => x,
        };
        if quiet && plan.changes == 0 {
            return;
        }
        println!(
            "整理：{kind:?} 先預覽（{} 處、會改 {}、會丟 {}）",
            plan.items.len(),
            plan.changes,
            losses(&plan)
        );
        let state = Rc::new(RefCell::new(Open {
            revision: plan.revision,
            fixes,
            jumps,
            desired: plan.items.iter().map(|it| it.choice).collect(),
        }));
        let commit = {
            let (me, state) = (self.clone(), state.clone());
            move || {
                let rev = state.borrow().revision;
                me.commit(kind, rev);
            }
        };
        let jump = {
            let state = state.clone();
            move |i: usize| {
                let to = state.borrow().jumps.get(i).copied();
                if let Some((_, l, u)) = to {
                    crate::studio_impact::jump_to(l, u);
                }
            }
        };
        let dlg = match crate::studio_impact::open(
            &title(kind),
            &rows,
            &summ,
            losses(&plan),
            Some(plan.changes),
            commit,
            jump,
        ) {
            Ok(d) => d,
            Err(e) => {
                println!("影響預覽：畫面打不開（{e}）");
                return;
            }
        };
        // 改一處就照新的選擇重算（Qt 版 `changed`）
        let replan = {
            let (me, state) = (Rc::downgrade(self), state.clone());
            Rc::new(move |d: &crate::StudioImpactDialog| {
                let Some(me) = me.upgrade() else { return };
                let want = state.borrow().desired.clone();
                match me.plan(kind, scope, &want) {
                    Some(Ok((plan, rows, fixes, jumps, summ))) => {
                        let n = losses(&plan);
                        *state.borrow_mut() = Open {
                            revision: plan.revision,
                            fixes,
                            jumps,
                            desired: plan.items.iter().map(|it| it.choice).collect(),
                        };
                        crate::studio_impact::fill(d, &rows, &summ, n, Some(plan.changes));
                        println!("整理：重算（會改 {}、會丟 {n}）", plan.changes);
                    }
                    Some(Err(why)) => me.say(&refusal_text(why)),
                    None => {}
                }
            })
        };
        let on_check = {
            let (replan, state) = (replan.clone(), state.clone());
            move |d: &crate::StudioImpactDialog, rows: &[usize], on: bool| {
                {
                    let mut st = state.borrow_mut();
                    for &i in rows {
                        if let Some(x) = st.desired.get_mut(i) {
                            *x = if on { Fix::Apply } else { Fix::Skip };
                        }
                    }
                }
                replan(d);
            }
        };
        let on_option = move |d: &crate::StudioImpactDialog, i: usize, k: usize| {
            {
                let mut st = state.borrow_mut();
                let f = st.fixes.get(i).and_then(|v| v.get(k).copied());
                if let (Some(f), Some(x)) = (f, st.desired.get_mut(i)) {
                    *x = f;
                }
            }
            replan(d);
        };
        crate::studio_impact::with_choices(&dlg, on_check, on_option);
        *self.last.borrow_mut() = Some(dlg.as_weak());
        (self.host.keep_impact)(dlg);
    }

    fn commit(&self, kind: TidyKind, rev: u64) {
        let mut res = None;
        (self.host.with_session)(&mut |s| res = Some(s.tidy_commit(rev)));
        match res {
            Some(Ok(_)) => {
                println!("整理：{kind:?} 套用");
                (self.host.changed)();
                self.say(&crate::tf(
                    "TapTablet",
                    "{0}：已套用（Ctrl+Z 復原）",
                    &[&title(kind)],
                ));
            }
            Some(Err(why)) => self.say(&refusal_text(why)),
            None => {}
        }
    }

    /// 停留字元補完 ▸ 套用到選取：不開預覽，直接補（Qt 版 `fill_selection`）。
    pub fn fill_selection(&self) {
        let audio = (self.host.audio_ms)();
        let mut msg: Option<String> = None;
        let mut changed = false;
        (self.host.with_session)(&mut |s| {
            let stall = self.stall(s);
            let plan = s.tidy_plan(TidyKind::StallFill, TidyScope::Selection, &[], stall, audio);
            msg = Some(match plan {
                Err(why) => refusal_text(why),
                Ok(plan) if plan.changes == 0 => {
                    ts("選取範圍內沒有可補的停留字元（{0} 處間隔過小或無法變更）。")
                        .replace("{0}", &plan.items.len().to_string())
                }
                Ok(plan) => match s.tidy_commit(plan.revision) {
                    Ok(_) => {
                        changed = true;
                        ts("補了 {0} 處停留字元的時間（Ctrl+Z 復原）")
                            .replace("{0}", &plan.changes.to_string())
                    }
                    Err(why) => refusal_text(why),
                },
            });
        });
        if changed {
            (self.host.changed)();
        }
        if let Some(m) = msg {
            println!("整理：套用到選取（{m}）");
            self.say(&m);
        }
    }

    /// 全曲偏移（@Offset）…（Qt 版 `OffsetDialog`）。
    pub fn open_offset(self: &Rc<Self>) {
        if let Some(d) = self.offset.borrow().as_ref()
            && crate::window_stack::is_visible(d)
        {
            crate::raise(d.window());
            return;
        }
        let audio = (self.host.audio_ms)();
        let mut old = None;
        (self.host.with_session)(&mut |s| old = s.offset_preview(0, audio).ok().map(|p| p.old));
        let Some(old) = old else { return };
        let Ok(dlg) = crate::StudioOffsetDialog::new() else {
            return;
        };
        dlg.set_text(crate::OffsetText {
            title: ts("全曲偏移（@Offset）").into(),
            current: ts("目前值：").into(),
            // 標籤與按鈕的字留著助記符（KBuddy、KButton 畫面拿掉「&」）
            value: ts("新值（正值＝歌詞延後）(&N)：").into(),
            unit: ts(" ms").trim().to_string().into(),
            note: ts(
                "僅變更偏移值，不變更任何時間標籤；畫面顯示、輸入與打點的時間一律為套用偏移後的時間（即您聽到的時間）。是否將偏移寫入標籤，為匯出時的選項。設為 0 即移除偏移。",
            )
            .into(),
            hint: ts("套用後可用 Ctrl+Z 復原").into(),
            cancel: ts("取消").into(),
            apply: ts("套用(&A)").into(),
        });
        dlg.set_current(offset_value_text(old).into());
        self.offset_set(&dlg, old, old);
        {
            let (me, w) = (Rc::downgrade(self), dlg.as_weak());
            dlg.on_edited(move |v| {
                if let (Some(me), Some(d)) = (me.upgrade(), w.upgrade()) {
                    me.offset_set(&d, old, i64::from(v));
                }
            });
        }
        {
            let w = dlg.as_weak();
            dlg.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
            });
        }
        {
            let (me, w) = (Rc::downgrade(self), dlg.as_weak());
            dlg.on_apply(move || {
                let (Some(me), Some(d)) = (me.upgrade(), w.upgrade()) else {
                    return;
                };
                let v = i64::from(d.get_value());
                let _ = crate::window_stack::hide(&d);
                me.apply_offset(v);
            });
        }
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.offset.borrow_mut() = Some(dlg);
    }

    fn apply_offset(&self, v: i64) {
        let mut res = None;
        (self.host.with_session)(&mut |s| res = Some(s.set_offset(v)));
        match res {
            Some(Ok(_)) => {
                println!("整理：全曲偏移改成 {v}");
                (self.host.changed)();
                self.say(&crate::tf(
                    "TapTablet",
                    "{0}：已套用（Ctrl+Z 復原）",
                    &[&ts("全曲偏移（@Offset）")],
                ));
            }
            Some(Err(why)) => self.say(&refusal_text(why)),
            None => {}
        }
    }

    fn offset_set(&self, d: &crate::StudioOffsetDialog, old: i64, v: i64) {
        let audio = (self.host.audio_ms)();
        let mut prev = None;
        (self.host.with_session)(&mut |s| prev = Some(s.offset_preview(v, audio)));
        d.set_value(i32::try_from(v).unwrap_or(0));
        d.set_can_apply(v != old);
        match prev {
            Some(Ok(p)) => {
                let (written, warn) = offset_texts(v, &p);
                d.set_written(written.into());
                d.set_warn(warn.into());
            }
            Some(Err(why)) => {
                d.set_written(refusal_text(why).into());
                d.set_warn("".into());
                d.set_can_apply(false);
            }
            None => {}
        }
    }

    /// 測試用：印出文件每一行的時間（標籤的值，不含偏移）：`測試：整理 第 1 行 [行頭~行尾] 字@時間 …`，和偏移。
    fn dump(&self) {
        let ms = |m: Option<karastella_core::ir::Ms>| m.map_or("-".into(), |m| m.get().to_string());
        (self.host.with_session)(&mut |s| {
            let doc = s.document();
            println!("測試：整理 偏移 {}", karastella_core::time::offset_of(doc));
            for (ti, t) in doc.tracks.iter().enumerate() {
                for (li, l) in t.lines.iter().enumerate() {
                    let words: Vec<String> = l
                        .words
                        .iter()
                        .map(|w| format!("{}@{}~{}", w.text, ms(w.start), ms(w.end)))
                        .collect();
                    println!(
                        "測試：整理 軌 {ti} 第 {} 行 [{}~{}] {}",
                        li + 1,
                        ms(l.start),
                        ms(l.end),
                        words.join(" ")
                    );
                }
            }
        });
    }

    /// 測試指令（`studio --command`）：`offset.value:<毫秒>`、`offset.apply`、`offset.cancel`、`offset.dump`
    /// （印出目前值、新值、寫法、警告）、`tidy.dump`（印出每一行的時間）。影響預覽照主視窗的 `impact.*`。
    /// 回 false＝不是這一塊的。
    pub fn test_command(&self, cmd: &str) -> bool {
        if cmd == "tidy.dump" {
            self.dump();
            return true;
        }
        let Some(rest) = cmd.strip_prefix("offset.") else {
            return false;
        };
        let d = self
            .offset
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else {
            println!("測試：沒有開著的全曲偏移");
            return true;
        };
        if let Some(v) = rest.strip_prefix("value:") {
            match v.parse::<i32>() {
                Ok(v) => d.invoke_edited(v),
                Err(_) => println!("測試：全曲偏移看不懂 {v}"),
            }
        } else {
            match rest {
                "apply" => d.invoke_apply(),
                "cancel" => d.invoke_cancel(),
                "dump" => {}
                _ => {
                    println!("測試：全曲偏移看不懂 {cmd}");
                    return true;
                }
            }
        }
        println!(
            "測試：全曲偏移 目前「{}」、新值 {}、「{}」、警告「{}」（套用：{}）",
            d.get_current(),
            d.get_value(),
            d.get_written(),
            d.get_warn(),
            d.get_can_apply()
        );
        true
    }
}

/// 從 LRC 文字開一份工作階段（樣本與測試用；沒有外掛）。
pub(crate) fn session_of(text: &str) -> Option<Session> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::plugins::host::{Host as PluginHost, NoCalls};
    let calls = NoCalls;
    let host = PluginHost::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &karastella_core::settings::Settings::default(),
        &OpenRequest {
            bytes: text.as_bytes().to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    Some(Session::from_opened(opened, text.as_bytes().to_vec()))
}

/// 用一份工作階段做的整理工具（樣本與測試用；什麼都不畫到主視窗）。
fn standalone(s: Session) -> Rc<Tidy> {
    let s = Rc::new(RefCell::new(s));
    Tidy::new(Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        setting: Rc::new(|_: &Session, _: &[&str]| None),
        audio_ms: Rc::new(|| Some(180_000)),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|_: &str| {}),
        keep_impact: Rc::new(|_| {}),
    })
}

/// ui-shots 用的樣本：全曲偏移（目前值 +500、新值 −1500：有時間會變負的）。對話框已經顯示，呼叫端截圖後關掉。
#[must_use]
pub fn offset_sample() -> Option<crate::StudioOffsetDialog> {
    let tidy = standalone(session_of(
        "[offset:-500]\n[00:01.00]<00:01.00>一<00:01.50>行<00:02.00>\n",
    )?);
    tidy.open_offset();
    let d = tidy
        .offset
        .borrow()
        .as_ref()
        .map(ComponentHandle::clone_strong)?;
    d.invoke_edited(-1500);
    Some(d)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn ids_kinds_and_quick_fixes_line_up() {
        for id in IDS {
            assert!(
                kind_of(id).is_some() || matches!(id, "tag.fill.selection" | "tag.offset"),
                "{id}"
            );
        }
        assert_eq!(quick_fix("time.non_monotonic"), Some("tag.fixOrder"));
        assert_eq!(quick_fix("nope"), None);
        assert!(!enabled("tag.fixOrder", true, true, true));
        assert!(!enabled("tag.fill.selection", true, false, false));
        assert!(enabled("tag.fill.selection", true, false, true));
    }

    #[test]
    fn stall_options_follow_settings_and_fall_back_to_defaults() {
        let o = stall_options(|k| match k {
            "stall_autofill_offset_ms" => Some(Value::Int(40)),
            "stall_include_sokuon" => Some(Value::Bool(true)),
            _ => None,
        });
        assert_eq!(o.offset_ms, 40);
        assert!(o.sokuon && o.space && o.symbol);
        assert_eq!(visible("a b\u{3000}"), "a␣b□");
        assert_eq!(offset_value_text(500), "+500 ms");
        assert_eq!(offset_value_text(0), "0 ms");
    }

    #[test]
    fn order_rows_list_only_usable_fixes_and_choices_map_back() {
        // 第二個單位比第一個早：逆序
        let mut s =
            session_of("[00:01.00]<00:01.00>あ<00:03.00>い<00:02.00>う<00:04.00>え<00:05.00>\n")
                .unwrap();
        let plan = s
            .tidy_plan(
                TidyKind::Order,
                TidyScope::All,
                &[],
                StallOptions::default(),
                None,
            )
            .unwrap();
        assert!(!plan.items.is_empty());
        let (rows1, fixes, jumps) = rows(&s, &plan);
        assert_eq!(rows1.len(), plan.items.len());
        assert_eq!(fixes.len(), rows1.len());
        assert_eq!(jumps.len(), rows1.len());
        let Pick::Options(texts, k) = &rows1[0].pick else {
            panic!("修復逆序要有下拉：{:?}", rows1[0].pick)
        };
        assert_eq!(texts.len(), fixes[0].len());
        assert_eq!(fixes[0][*k], plan.items[0].choice);
        // 選「清除這個時間」：會丟一個
        let clear = fixes[0].iter().position(|f| *f == Fix::Clear).unwrap();
        let mut want: Vec<Fix> = plan.items.iter().map(|it| it.choice).collect();
        want[0] = fixes[0][clear];
        let plan = s
            .tidy_plan(
                TidyKind::Order,
                TidyScope::All,
                &want,
                StallOptions::default(),
                None,
            )
            .unwrap();
        assert_eq!(losses(&plan), 1);
        let (rows2, _, _) = rows(&s, &plan);
        assert_eq!(rows2[0].result, Outcome::Loses);
    }

    #[test]
    fn offset_texts_say_how_the_file_writes_it() {
        let s = session_of("[00:01.00]<00:01.00>一<00:02.00>\n").unwrap();
        let p = s.offset_preview(-1500, Some(180_000)).unwrap();
        let (written, warn) = offset_texts(-1500, &p);
        assert!(written.contains("[offset:+1500]"), "{written}");
        // 行頭與第一個字都是 1.000：兩個時間變負
        assert!(warn.starts_with('2') && !warn.contains('⚠'), "{warn}");
        let (written, warn) = offset_texts(0, &s.offset_preview(0, None).unwrap());
        assert_eq!(written, "檔案裡：不寫偏移標籤");
        assert!(warn.is_empty());
    }
}
