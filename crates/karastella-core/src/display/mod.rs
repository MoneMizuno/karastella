//! 顯示時間軸與顯示視圖第 2 版（overlay-design §2、§8）。Studio 的即時預覽與桌面歌詞共用。
//!
//! - [`Display::build`]：歌詞一載入（或會影響顯示的設定改了）就整首建一次——組、同時歌詞的位置、讀音、字型分段、
//!   演唱者與樣式標記、前奏倒數，以及「內容會變的時刻」。有效時間照 ir-reference §5.2、§5.4（**含歌詞檔的偏移**；
//!   全域偏移、播放器預設偏移、本首微調由畫面端加）。
//! - [`Display::scene_at`]：某個時刻的顯示視圖；[`Display::next_change`]：下一次內容會變的時刻。
//! - **組**：主歌詞裡有文字、有開始的行；同時開始的併成一組（第一行是組長，其餘放在同時歌詞的位置）；
//!   沒有開始的主歌詞行跟著前一組。
//! - **同時歌詞軌的行**：從「它的組成為目前行」與「自己的有效開始」較早的時刻出現，到「換到下一組」與「自己的有效結束」
//!   較晚的時刻消失；屬於第一行之前、或配對到沒有時間的主歌詞行的，只照自己的時間（沒有時間就不顯示）。
//!   **位置**：整首模擬一次——出現時放進由上往下第一個空位；同一刻出現的，照軌的排序（主軌裡同時開始的第二行起
//!   排最前）、開始、軌裡的順序；出現後到消失前不移動。最多預留 [`MAX_SIM_SLOTS`] 列，放不下的不顯示（`overflow`）。
//! - **讀音**：ルビ（`ruby`，掛在第一個單位，位置以 UTF-16 碼元、以這一列的文字接起來為準）或雙行（另成
//!   `reading` 列）；雙行時對不齊的整行假名（`reading_unaligned`）照它的時間另成一列。
//! - **字型分段**：照 `fontrun`（中日判定一條軌一條軌；主軌整首判成中文時，有假名的行用日文字型）。
//! - **停留字元的渲染期處理**（space-pullback §2 (B)）：`stall` 有值時，照寫入補完 (A) 同一套規則在文件的複本上
//!   補好漏編的停留字元段再建（前一個發聲字維持、停留只在末段短暫掃；不改檔、既有標籤不動）。
//! - **前奏、間奏、尾奏**：前奏＝第一組的開始達到
//!   `interlude_gap_ms`；間奏＝兩組之間有空白行（有時間、沒有字的主歌詞行）而且空白達到門檻；尾奏＝最後一組之後有
//!   空白行（知道曲長、剩下不到門檻時不算）。`hints` 有文字時那段時間顯示一列 `hint`（捲動：佔目前行的位置；固定位置
//!   輪替：間奏佔唱完的那一格、前奏佔最後一格、尾奏佔下一格），沒有文字時照舊。固定位置輪替的「間奏一開始先擺好」
//!   用同一個判斷。
//! - **這一首的例外**：`interlude_marks` 照空白行的 id 標「是／不是」。
//!   兩組之間（或最後一組之後）的空白行有標記時照標記：「是」不看門檻（空白要大於 0、尾奏不看剩下多少）、「不是」不算；
//!   同一段有兩種標記時「不是」優先。沒有標記照上面的判斷。
//! - **單位開頭的空格與標點**（space-pullback §7.1 P-1；IR-13）：`stall` 有值時，單位開頭的停留字元在單位開始的那一刻
//!   直接亮（顯示時切成一段開始＝結束的單位），從第一個發聲字開始掃；半形的 `[` `]` `<` `>` 不算。
//! - **上限**（robustness-and-safety §4）：整首超過 [`MAX_GROUPS`] 組、[`MAX_TOTAL_UNITS`] 個單位或
//!   [`MAX_TOTAL_CHARS`] 個字時不建（`too_large`，顯示視圖的 `state` 是 `message`，畫面寫「歌詞超過上限」）；
//!   個別過長的列、單位、讀音在建的時候截短或合併，顯示視圖一定在渲染模組的檢查範圍內（host.py）。

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::edit::groups::{Owner, owners};
use crate::fontrun::{self, Cjk, CjkInputs, Font};
use crate::ir::{Document, Id, Line, LineKind, Part, Reading, Track, TrackRole, Word};
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// 同時歌詞最多預留幾列（暫定，PV-73）。
pub const MAX_SIM_SLOTS: usize = 4;

/// 讀音顯示（`reading_display`；和專案的 `reading.display` 同一個型別）。
pub use crate::project::ReadingDisplay;

/// 製作資訊名牌：一行製作資訊拆成名牌（種類、標籤字、人名）
pub mod credits;
pub mod singers;
pub use singers::{Plate, Singers, Style as SingerStyle};

/// 要顯示哪些翻譯軌。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Translations {
    /// 全部（沒有隱藏的；Studio 的預覽照「顯示翻譯軌」）。
    #[default]
    All,
    /// 不顯示。
    None,
    /// 選一條（桌面歌詞：`translation_track` 解析後的軌 id）。
    One(Id),
}

/// 換句方式（`[overlay] line_flow`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Flow {
    /// 捲動：目前那一組在最上面，下面是之後幾組的預告；換組時整頁往上捲。
    #[default]
    Scroll,
    /// 固定位置輪替（KTV）：第 k 組住在第 `k mod 格子數` 格；下一組開始時，唱完的那一格換成後面的一組，其他格不動；
    /// 間奏（行前的空白超過倒數的門檻）一開始就換成接下來的幾組。
    Slots,
}

impl Flow {
    #[must_use]
    pub fn parse_setting(s: &str) -> Option<Flow> {
        match s {
            "scroll" => Some(Flow::Scroll),
            "slots" => Some(Flow::Slots),
            _ => None,
        }
    }
}

/// 顯示行數（目前行＋之後幾行；`[overlay] lines_shown`）的範圍與預設。
pub const LINES_MIN: usize = 2;
pub const LINES_MAX: usize = 4;
pub const LINES_DEFAULT: usize = 2;
/// 間奏的門檻（毫秒；`[overlay] interlude_gap_ms` 的預設）。
pub const INTERLUDE_GAP_DEFAULT_MS: i64 = 5000;

/// 前奏、間奏、尾奏的提示文字（畫面端照語言與設定組好；第 k 次間奏用 `interlude[k mod 長度]`）。都是空的＝不顯示提示。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Hints {
    pub intro: Vec<String>,
    pub interlude: Vec<String>,
    pub outro: Vec<String>,
}

/// 換句方式與前奏、間奏、尾奏的設定（Studio 的預覽跟著桌面歌詞的設定）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub flow: Flow,
    pub lines: usize,
    pub interlude_gap_ms: i64,
    pub hints: Hints,
    /// 演唱者的標示（singer-display §4；None＝不標）
    pub singers: Option<Singers>,
    /// 製作資訊名牌（`credit_style` 不是 `text` 時開）
    pub credits: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            flow: Flow::Scroll,
            lines: LINES_DEFAULT,
            interlude_gap_ms: INTERLUDE_GAP_DEFAULT_MS,
            hints: Hints::default(),
            singers: None,
            credits: false,
        }
    }
}

/// 這一首另外設的間奏門檻的範圍（毫秒；和桌面歌詞設定的範圍相同）。
pub const INTERLUDE_GAP_RANGE: (i64, i64) = (1000, 600_000);

/// 這一首的間奏設定（專案檔的 `work.interlude`、這首記住的設定）：另外設的門檻與空白行的標記
/// （行 id → 是不是間奏）。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SongInterlude {
    pub gap_ms: Option<i64>,
    pub marks: BTreeMap<Id, bool>,
}

impl SongInterlude {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.gap_ms.is_none() && self.marks.is_empty()
    }

    /// 門檻在範圍內才收（範圍外當作沒有設）。
    #[must_use]
    pub fn valid_gap(ms: i64) -> Option<i64> {
        (INTERLUDE_GAP_RANGE.0..=INTERLUDE_GAP_RANGE.1)
            .contains(&ms)
            .then_some(ms)
    }
}

/// 提示的一行最多幾個字（自訂文字的上限；PV-108）。
pub const MAX_HINT_CHARS: usize = 40;

/// 哪一種空檔。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BreakKind {
    Intro,
    Interlude,
    Outro,
}

/// 一段前奏、間奏或尾奏：[from, until)；`after`＝它前面那一組（前奏沒有）；`hint`＝要顯示的那一列（沒有文字時 None）。
#[derive(Clone, Debug)]
struct Break {
    kind: BreakKind,
    from: i64,
    until: i64,
    after: Option<usize>,
    hint: Option<Row>,
}

/// 建時間軸的選項。
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub ctx: TimeContext,
    /// 不顯示的軌（Studio 的「顯示同時歌詞軌／翻譯軌」取消勾選的）。
    pub hidden: BTreeSet<Id>,
    pub reading: ReadingDisplay,
    /// 同時歌詞（含主軌裡同時開始的第二行起）。
    pub simultaneous: bool,
    pub romanization: bool,
    pub translations: Translations,
    /// 這首的指定（「這首的漢字當作 ▸」）。
    pub song_cjk: Option<Cjk>,
    /// 全域預設（`cjk_default`）。
    pub cjk_default: Cjk,
    /// 前奏倒數：行前的空白超過幾毫秒才顯示；`None`＝不顯示。
    pub countdown_gap_ms: Option<i64>,
    /// 停留字元的渲染期安全呈現（`[timing] stall_untagged_safe_render`）：補完的提前量與促音；`None`＝關。
    pub stall: Option<crate::edit::session::StallOptions>,
    /// 換句方式。
    pub flow: Flow,
    /// 顯示行數（目前行＋之後幾行；`LINES_MIN`～`LINES_MAX`，超出的夾進範圍）。
    pub lines: usize,
    /// 間奏的門檻（毫秒；前奏、間奏、尾奏的判斷）。
    pub interlude_gap_ms: i64,
    /// 前奏、間奏、尾奏的提示文字。
    pub hints: Hints,
    /// 這一首的空白行標記（行 id → 是不是間奏）。
    pub interlude_marks: BTreeMap<Id, bool>,
    /// 演唱者的標示（singer-display §4；None＝不標，畫面照舊只看 `singer`）。
    pub singers: Option<Singers>,
    /// 製作資訊名牌：資訊行附上名牌資料（`Row::credits`）。
    pub credits: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            ctx: TimeContext {
                cap_ms: TimeContext::DEFAULT_CAP_MS,
                duration_ms: None,
                audio_ms: None,
            },
            hidden: BTreeSet::new(),
            reading: ReadingDisplay::None,
            simultaneous: true,
            romanization: true,
            translations: Translations::All,
            song_cjk: None,
            cjk_default: Cjk::Ja,
            countdown_gap_ms: None,
            stall: Some(crate::edit::session::StallOptions::default()),
            flow: Flow::Scroll,
            lines: LINES_DEFAULT,
            interlude_gap_ms: INTERLUDE_GAP_DEFAULT_MS,
            hints: Hints::default(),
            interlude_marks: BTreeMap::new(),
            singers: None,
            credits: false,
        }
    }
}

/// 整首的上限（暫定，PV-73；以下各項上限同）。
pub const MAX_GROUPS: usize = 20_000;
pub const MAX_TOTAL_UNITS: usize = 200_000;
pub const MAX_TOTAL_CHARS: usize = 1_000_000;
/// 顯示視圖的上限（和渲染模組的檢查同一組數字，host.py）。
pub const MAX_ROW_UNITS: usize = 4_096;
pub const MAX_RUN_CHARS: usize = 1_000;
pub const MAX_UNIT_RUNS: usize = 16;
pub const MAX_UNIT_RUBY: usize = 8;
pub const MAX_RUBY_SEGS: usize = 64;
/// 一份顯示視圖最多幾列（渲染模組的檢查）；一組的翻譯、羅馬字各最多幾行。
pub const MAX_SCENE_ROWS: usize = 64;
pub const MAX_GROUP_EXTRA: usize = 8;

/// 倒數點顯示的長度（行開始前的最後幾毫秒）。
pub const COUNTDOWN_MS: i64 = 3_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Run {
    pub text: String,
    pub font: Font,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RubySeg {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ruby {
    /// 這一列的文字接起來的 UTF-16 碼元位置（含頭不含尾）。
    pub from: usize,
    pub to: usize,
    pub runs: Vec<Run>,
    pub segs: Vec<RubySeg>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
    pub runs: Vec<Run>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ruby: Vec<Ruby>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub emphasis: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Singer {
    pub color: String,
    pub index: usize,
}

/// 製作資訊名牌的一位。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditPerson {
    pub runs: Vec<Run>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cv: String,
}

/// 製作資訊名牌：圖示代號、標籤字（照原文；合併標籤拆出的第二張是空字串）、人名。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditPlate {
    pub icon: &'static str,
    pub label: String,
    pub names: Vec<CreditPerson>,
}

/// 一行資訊行 → 名牌（認不出時空的：畫面照原文顯示）。
/// 顯示時：連起來的標籤（作曲・編曲）同一組人名只畫一張（標籤照原文）；角色與聲優每一位一張（上角色、下聲優）。
fn credit_plates(text: &str, cjk: Option<Cjk>, cjk_default: Cjk) -> Vec<CreditPlate> {
    let person = |n: credits::CreditName| CreditPerson {
        runs: make_runs(&n.name, cjk, cjk_default),
        note: n.note,
        cv: n.cv,
    };
    let mut out: Vec<CreditPlate> = Vec::new();
    let mut prev_names: Option<Vec<credits::CreditName>> = None;
    let parts = credits::parse_line(text).or_else(|| credits::parse_loose(text));
    for p in parts.unwrap_or_default() {
        if p.label.is_empty() && prev_names.as_ref() == Some(&p.names) {
            continue;
        }
        prev_names = Some(p.names.clone());
        if p.kind == credits::CreditKind::Cast {
            for (k, n) in p.names.into_iter().enumerate() {
                out.push(CreditPlate {
                    icon: p.kind.icon(),
                    label: if k == 0 {
                        p.label.clone()
                    } else {
                        String::new()
                    },
                    names: vec![person(n)],
                });
            }
        } else {
            out.push(CreditPlate {
                icon: p.kind.icon(),
                label: p.label,
                names: p.names.into_iter().map(person).collect(),
            });
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub singer: Option<Singer>,
    /// 名牌（singer-display §3.1、V-4；顯示視圖第 2 版的選填欄位，舊的畫面端略過）：照順序，各自一個時上下疊。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plates: Vec<Plate>,
    /// 製作資訊名牌（顯示視圖第 2 版的選填欄位）：資訊行才有。畫面端有它時畫名牌、不畫 `units`；
    /// 舊的畫面端略過它，照 `units` 顯示原文。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub credits: Vec<CreditPlate>,
    /// 這一句的已唱色（演唱者的顏色或合唱色；None＝照角色的已唱色）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sung: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub end_marker: bool,
    pub units: Vec<Unit>,
    /// 這一列屬於第奇數組（第 2、4、6…個主歌詞行與它的讀音、羅馬字、翻譯；同時歌詞跟著目前那一行）：
    /// 對齊選「左右交錯」時畫面照它靠右，其他的靠左（顯示視圖第 2 版的選填欄位，舊的畫面端略過）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
    /// 固定位置輪替時這一列在第幾格（捲動時沒有；同時歌詞沒有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<usize>,
    /// 這一列是哪一行（畫面不用；測試與之後的點選用）。
    #[serde(skip)]
    pub line: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Default)]
pub struct Reserve {
    pub main_reading: usize,
    /// 這首有ルビ（讀音顯示＝ルビ）：每一行都預留ルビ的那一條，有沒有ルビ的行高度一樣、換行時不跳。
    pub ruby: usize,
    pub simultaneous: usize,
    pub simultaneous_reading: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Countdown {
    pub start: i64,
    pub end: i64,
    /// 固定位置輪替時：倒數給哪一格（要開始唱的那一組所在的格子；畫面把點畫在那一格上方）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<usize>,
    /// 倒數給第幾組（畫面不用）。
    #[serde(skip)]
    pub group: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Scene {
    pub v: u32,
    pub state: &'static str,
    pub reserve: Reserve,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub countdown: Option<Countdown>,
    pub rows: Vec<Row>,
    /// 這份視圖適用的時間範圍 [valid_from, valid_until)。
    #[serde(skip)]
    pub valid_from: i64,
    #[serde(skip)]
    pub valid_until: i64,
}

/// 一組：主歌詞行（組長）與它的列。
#[derive(Clone, Debug)]
struct Group {
    start: i64,
    /// 組長那一行的有效結束（間奏的判斷）。
    end: i64,
    /// 組長那一列（含讀音列）。
    main: Vec<Row>,
    /// 下一行預告用的列（組長，含ルビ，不含雙行的讀音列與同時歌詞）。
    next: Row,
    romanization: Vec<Row>,
    translation: Vec<Row>,
}

/// 一行同時歌詞（含主軌裡同時開始的第二行起）與它出現的時間與位置。
#[derive(Clone, Debug)]
struct Sim {
    appear: i64,
    vanish: i64,
    slot: Option<usize>,
    rows: Vec<Row>,
}

/// 整首的顯示時間軸。
#[derive(Clone, Debug)]
pub struct Display {
    groups: Vec<Group>,
    flow: Flow,
    lines: usize,
    /// 固定位置輪替：第 j 組後面是間奏時，從這個時刻起就換成第 j+1 組開始的那幾組（`early[j]`；沒有間奏是 None）。
    early: Vec<Option<i64>>,
    /// 固定位置輪替：每一格的主歌詞列（含雙行的讀音列）、羅馬字、翻譯各預留幾列（格子的高度照這首最高的一組）。
    cell_rows: (usize, usize, usize),
    /// 補位用的空白列的字型（照這首第一個出現的那種列）。
    pad_fonts: (Font, Font, Font),
    sims: Vec<Sim>,
    countdowns: Vec<Countdown>,
    /// 前奏、間奏、尾奏（照時間排）。
    breaks: Vec<Break>,
    reserve: Reserve,
    /// 內容會變的時刻（排好、去重）。
    changes: Vec<i64>,
    /// 有同時歌詞放不下（超過預留的列數）。
    pub overflow: bool,
    /// 整首超過上限，沒有建（顯示視圖只有 `state: message`）。
    pub too_large: bool,
    /// 歌詞裡有沒有標演唱者（任何一軌的任何一行；singer-display §4 S-1：沒有時設定頁寫一句提示）。
    pub singers_marked: bool,
}

/// 單位文字開頭的停留字元（空白、標點、符號、看不見的字）有幾個位元組；後面沒有發聲字（整個單位都是停留字元）、
/// 或碰到半形的 `[` `]` `<` `>`（和時間標籤同一組字）時是 0。
fn stall_head(text: &str) -> usize {
    use crate::segment::{Sound, sounds};
    let mut head = 0;
    for (at, k) in sounds(text) {
        match k {
            Sound::Space | Sound::Symbol | Sound::Invisible => {}
            Sound::Voiced | Sound::Sokuon => return if head > 0 { at } else { 0 },
            Sound::TagLike => return 0,
        }
        head = at + 1;
    }
    0
}

/// 有時間、沒有字的主歌詞行（LRC 常見的空白行；ir-reference §4.4）。
/// 空白行：有文字的單位都沒有（`kind` 是歌詞）。
pub(crate) fn is_blank(l: &Line) -> bool {
    l.kind == LineKind::Lyric && !l.words.iter().any(|w| !w.text.trim().is_empty())
}

/// 主軌的一行要不要顯示：有字，而且不是寫了演唱者的段落標題（`[Verse 1: 甲]`；演唱者已經套到後面的行）。
fn shown(l: &Line) -> bool {
    has_text(l) && !(l.marks.info && crate::recognize::section_title(&line_text(l)).is_some())
}

fn has_text(l: &Line) -> bool {
    l.kind == LineKind::Lyric && l.words.iter().any(|w| !w.text.trim().is_empty())
}

fn line_text(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 前 n 個純量值的 UTF-16 長度。
fn utf16_prefix(s: &str, n: u32) -> usize {
    s.chars()
        .take(usize::try_from(n).unwrap_or(usize::MAX))
        .map(char::len_utf16)
        .sum()
}

fn part_name(p: Part) -> &'static str {
    match p {
        Part::Lead => "lead",
        Part::Backing => "backing",
        Part::Adlib => "adlib",
        Part::Chorus => "chorus",
    }
}

/// 這個單位顯示時的聲部：自己標的，沒標時照這條軌的預設聲部（ir-reference §4.4）。
fn part_in(times: &TrackTimes<'_>, w: &Word) -> Option<&'static str> {
    w.part.or(times.track.default_part).map(part_name)
}

/// 整行當一段時的（聲部, 強調）：每個單位都一樣才算（一段只能有一種樣子）。
fn whole_marks(times: &TrackTimes<'_>, line: &Line) -> (Option<&'static str>, bool) {
    let mut parts = line.words.iter().map(|w| part_in(times, w));
    let first = parts.next().flatten();
    let part = first.filter(|_| parts.all(|p| p == first));
    (
        part,
        !line.words.is_empty() && line.words.iter().all(|w| w.emphasis),
    )
}

/// 字型分段（`zh` 照全域預設的去處）。
fn make_runs(text: &str, cjk: Option<Cjk>, default: Cjk) -> Vec<Run> {
    fontrun::runs(text, cjk)
        .into_iter()
        .map(|(r, f)| Run {
            text: text[r].to_owned(),
            font: fontrun::settle_zh(f, default),
        })
        .collect()
}

/// 整行分好的字型段切出位元組 `[from, to)` 那一段（相鄰、代號相同的合併）。單位的字型照整行分：
/// 只有空格或標點的單位跟著前後的字（逐單位分時，英文行裡自己一個單位的空格被分到「其他」字型，
/// 量寬與畫的都是別的字型的空格，空隙忽大忽小）。
fn runs_in(
    text: &str,
    line_runs: &[(std::ops::Range<usize>, Font)],
    from: usize,
    to: usize,
    default: Cjk,
) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (r, f) in line_runs {
        let (a, b) = (r.start.max(from), r.end.min(to));
        if a >= b {
            continue;
        }
        let font = fontrun::settle_zh(*f, default);
        match out.last_mut() {
            Some(last) if last.font == font => last.text.push_str(&text[a..b]),
            _ => out.push(Run {
                text: text[a..b].to_owned(),
                font,
            }),
        }
    }
    out
}

struct Ctx<'a> {
    doc: &'a Document,
    opts: &'a Options,
    /// 整首算一次的演唱者順序與顏色
    singers: singers::Resolved,
}

impl Ctx<'_> {
    fn singer(&self, line: &Line) -> Option<Singer> {
        let id = line.singers.first()?;
        let index = self.doc.singers.iter().position(|s| s.id == *id)?;
        let color = self.doc.singers[index].color.clone()?;
        Some(Singer { color, index })
    }

    /// 一行的單位（有效開始與結束；推不出開始的併進前一個單位的結束；整行都推不出時整行一段）。
    fn units(
        &self,
        times: &TrackTimes<'_>,
        li: usize,
        line: &Line,
        cjk: Option<Cjk>,
        ruby: bool,
    ) -> Vec<Unit> {
        let d = self.opts.cjk_default;
        let any_start = (0..line.words.len()).any(|wi| times.word_start(li, wi).is_some());
        if !any_start {
            let s = times.line_start(li);
            let e = times.line_end(li).or(s).zip(s).map(|(e, s)| e.max(s));
            let (part, emphasis) = whole_marks(times, line);
            return vec![Unit {
                start: s.filter(|_| e.is_some()),
                end: e.filter(|_| s.is_some()),
                runs: make_runs(&line_text(line), cjk, d),
                ruby: Vec::new(),
                part,
                emphasis,
            }];
        }
        // 每個單位開頭的 UTF-16 位置（ルビ用）
        let mut offs = Vec::with_capacity(line.words.len() + 1);
        let mut at = 0usize;
        for w in &line.words {
            offs.push(at);
            at += utf16_len(&w.text);
        }
        offs.push(at);
        let mut out = Vec::with_capacity(line.words.len());
        let mut prev_end: Option<i64> = None;
        // 字型照整行分，再照單位切（見 runs_in）
        let full = line_text(line);
        let line_runs = fontrun::runs(&full, cjk);
        let mut byte = 0usize;
        for (wi, w) in line.words.iter().enumerate() {
            let wb = byte;
            byte += w.text.len();
            let s = times.word_start(li, wi).or(prev_end);
            let e = s.map(|s| times.word_end(li, wi).unwrap_or(s).max(s));
            prev_end = e.or(prev_end);
            let rubies = if ruby {
                // 只存時間的讀音（讀音文字和親文字相同）只替假名行存時間，不顯示成ルビ（ir-reference §4.7；
                // 否則假名行時間獨立的行上，假名單位頭上會又寫一次同一個假名）
                w.readings
                    .iter()
                    .filter(|r| !crate::formats::lrc_write::time_only(line, wi, r))
                    .filter_map(|r| self.ruby(times, li, line, wi, r, &offs))
                    .collect()
            } else {
                Vec::new()
            };
            let (start, end) = (s.filter(|_| e.is_some()), e.filter(|_| s.is_some()));
            // 單位開頭的空格與標點：開始的那一刻直接亮，從第一個發聲字開始掃（照 IR-13，不動任何時間）
            let head = if self.opts.stall.is_some() && start.is_some() {
                stall_head(&w.text)
            } else {
                0
            };
            if head > 0 {
                out.push(Unit {
                    start,
                    end: start,
                    runs: runs_in(&full, &line_runs, wb, wb + head, d),
                    ruby: Vec::new(),
                    part: part_in(times, w),
                    emphasis: w.emphasis,
                });
            }
            out.push(Unit {
                start,
                end,
                runs: runs_in(&full, &line_runs, wb + head, byte, d),
                ruby: rubies,
                part: part_in(times, w),
                emphasis: w.emphasis,
            });
        }
        out
    }

    /// 一份讀音的ルビ：親文字的位置與每一段的時間。
    fn ruby(
        &self,
        times: &TrackTimes<'_>,
        li: usize,
        line: &Line,
        wi: usize,
        r: &Reading,
        offs: &[usize],
    ) -> Option<Ruby> {
        let span = usize::try_from(r.span.max(1)).unwrap_or(1);
        let last = (wi + span - 1).min(line.words.len().checked_sub(1)?);
        let first = &line.words[wi];
        let (from, to) = match r.base {
            None => (offs[wi], offs[last + 1]),
            Some(b) if span == 1 => (
                offs[wi] + utf16_prefix(&first.text, b.from),
                offs[wi] + utf16_prefix(&first.text, b.to),
            ),
            Some(b) => (
                offs[wi] + utf16_prefix(&first.text, b.from),
                offs[last] + utf16_prefix(&line.words[last].text, b.to),
            ),
        };
        let mut s = times.word_start(li, wi);
        let mut e = times.word_end(li, last).or(s);
        // 讀音沒有自己的時間、親文字只是單位的一部分時：照親文字在單位裡的位置（字數比例）取那一段時間，
        // 和主歌詞掃過親文字的時候一致。原本用整個單位的時間，只有整行時間的行（例：曲名、製作資訊）
        // 主歌詞才掃到開頭、ルビ已經掃了一大段
        if r.segments.iter().all(|g| g.start.is_none()) {
            let at = |k: usize, off: usize| -> Option<i64> {
                let ws = times.word_start(li, k)?;
                let we = times.word_end(li, k).unwrap_or(ws).max(ws);
                let text = &line.words[k].text;
                let n = text.chars().count().max(1);
                // 開頭的空格與標點在開始的那一刻就亮：掃光從第一個發聲字開始，ルビ照同樣的範圍分
                let h = if self.opts.stall.is_some() {
                    text[..stall_head(text)].chars().count().min(n - 1)
                } else {
                    0
                };
                let off = i64::try_from(off.min(n).saturating_sub(h)).unwrap_or(0);
                let n = i64::try_from(n - h).unwrap_or(1).max(1);
                Some(ws + (we - ws) * off / n)
            };
            let (bf, bt) = match r.base {
                None => (0, line.words[last].text.chars().count()),
                Some(b) => (
                    usize::try_from(b.from).unwrap_or(0),
                    usize::try_from(b.to).unwrap_or(0),
                ),
            };
            if let (Some(a), Some(b)) = (at(wi, bf), at(last, bt)) {
                s = Some(a);
                e = Some(b.max(a));
            }
        }
        Some(Ruby {
            from,
            to: to.max(from),
            runs: make_runs(&r.text, Some(Cjk::Ja), self.opts.cjk_default),
            segs: segs(times, &r.segments, &r.text, s, e),
        })
    }

    /// 雙行的讀音列：有讀音的單位用讀音（段各自的時間），沒有的用原文（單位的時間）。聲部照那個單位的（伴唱跟著淡化），
    /// 強調只標在本文那一列。
    fn reading_row(
        &self,
        times: &TrackTimes<'_>,
        li: usize,
        line: &Line,
        role: &'static str,
    ) -> Option<Row> {
        let d = self.opts.cjk_default;
        if let Some(u) = &line.reading_unaligned {
            let s = times.line_start(li);
            let e = times.line_end(li).or(s);
            let units = segs(times, &u.segments, &u.text, s, e)
                .into_iter()
                .map(|g| Unit {
                    start: g.start,
                    end: g.end,
                    runs: make_runs(&g.text, Some(Cjk::Ja), d),
                    ruby: Vec::new(),
                    part: whole_marks(times, line).0,
                    emphasis: false,
                })
                .collect();
            return Some(Row {
                role,
                slot: None,
                singer: None,
                plates: Vec::new(),
                credits: Vec::new(),
                sung: None,
                end_marker: false,
                units,
                alt: false,
                cell: None,
                line: line.id,
            });
        }
        if !line.words.iter().any(|w| !w.readings.is_empty()) {
            return None;
        }
        let mut units = Vec::new();
        let mut wi = 0;
        while wi < line.words.len() {
            let w = &line.words[wi];
            let s = times.word_start(li, wi);
            if let Some(r) = w.readings.first() {
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                let last = (wi + span - 1).min(line.words.len() - 1);
                let e = times.word_end(li, last).or(s);
                for g in segs(times, &r.segments, &r.text, s, e) {
                    units.push(Unit {
                        start: g.start,
                        end: g.end,
                        runs: make_runs(&g.text, Some(Cjk::Ja), d),
                        ruby: Vec::new(),
                        part: part_in(times, w),
                        emphasis: false,
                    });
                }
                wi = last + 1;
            } else {
                let e = s.map(|s| times.word_end(li, wi).unwrap_or(s).max(s));
                units.push(Unit {
                    start: s.filter(|_| e.is_some()),
                    end: e.filter(|_| s.is_some()),
                    runs: make_runs(&w.text, Some(Cjk::Ja), d),
                    ruby: Vec::new(),
                    part: part_in(times, w),
                    emphasis: false,
                });
                wi += 1;
            }
        }
        Some(Row {
            role,
            slot: None,
            singer: None,
            plates: Vec::new(),
            credits: Vec::new(),
            sung: None,
            end_marker: false,
            units,
            alt: false,
            cell: None,
            line: line.id,
        })
    }

    /// 一行的列：本身＋（雙行時）讀音列。
    fn line_rows(
        &self,
        times: &TrackTimes<'_>,
        li: usize,
        line: &Line,
        role: &'static str,
        cjk: Option<Cjk>,
    ) -> Vec<Row> {
        let ruby = self.opts.reading == ReadingDisplay::Ruby;
        let (mut plates, sung, prefix) = match &self.opts.singers {
            Some(o) => self.singers.row(&line.singers, o),
            None => (Vec::new(), None, None),
        };
        for p in &mut plates {
            p.runs = make_runs(&p.name, cjk, self.opts.cjk_default);
        }
        let mut units = self.units(times, li, line, cjk, ruby);
        if let Some(text) = prefix {
            // 照原文字：「名字：」跟著第一個單位一起掃（開始時就唱過）
            let at = units.first().and_then(|u| u.start);
            units.insert(
                0,
                Unit {
                    start: at,
                    end: at,
                    runs: make_runs(&text, cjk, self.opts.cjk_default),
                    ruby: Vec::new(),
                    part: None,
                    emphasis: false,
                },
            );
        }
        let credits = if self.opts.credits && line.marks.info {
            credit_plates(&line_text(line), cjk, self.opts.cjk_default)
        } else {
            Vec::new()
        };
        let mut rows = vec![Row {
            role,
            slot: None,
            singer: self.singer(line),
            plates,
            credits,
            sung,
            end_marker: line.marks.end,
            units,
            alt: false,
            cell: None,
            line: line.id,
        }];
        if self.opts.reading == ReadingDisplay::DualLine
            && let Some(r) = self.reading_row(times, li, line, "reading")
        {
            rows.push(r);
        }
        rows
    }

    /// 一整行當一段（翻譯、羅馬字）。
    fn whole(
        &self,
        times: &TrackTimes<'_>,
        li: usize,
        line: &Line,
        role: &'static str,
        cjk: Option<Cjk>,
    ) -> Row {
        let s = times.line_start(li);
        let e = s.and_then(|s| times.line_end(li).map(|e| e.max(s)));
        Row {
            role,
            slot: None,
            singer: None,
            plates: Vec::new(),
            credits: Vec::new(),
            sung: None,
            end_marker: false,
            units: vec![Unit {
                start: s.filter(|_| e.is_some()),
                end: e,
                runs: make_runs(&line_text(line), cjk, self.opts.cjk_default),
                ruby: Vec::new(),
                part: None,
                emphasis: false,
            }],
            alt: false,
            cell: None,
            line: line.id,
        }
    }
}

/// 截在 `max` 個字以內（在字的邊界）。
fn truncate_chars(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}

/// 字型段：每段最多 [`MAX_RUN_CHARS`] 個字（過長的切成好幾段）；最多 [`MAX_UNIT_RUNS`] 段（多的接到最後一段、再截短）。
fn clamp_runs(runs: &mut Vec<Run>) {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs.drain(..) {
        let chars: Vec<char> = r.text.chars().collect();
        for chunk in chars.chunks(MAX_RUN_CHARS) {
            out.push(Run {
                text: chunk.iter().collect(),
                font: r.font,
            });
        }
    }
    if out.len() > MAX_UNIT_RUNS {
        let tail: String = out.drain(MAX_UNIT_RUNS - 1..).map(|r| r.text).collect();
        let mut last = Run {
            text: tail,
            font: Font::Other,
        };
        truncate_chars(&mut last.text, MAX_RUN_CHARS);
        out.push(last);
    }
    if out.is_empty() {
        out.push(Run {
            text: String::new(),
            font: Font::Other,
        });
    }
    *runs = out;
}

/// 一列在顯示視圖的上限以內：單位最多 [`MAX_ROW_UNITS`] 個（多的併進最後一個）；每個單位的字型段、讀音、讀音段照上限。
fn clamp_row(row: &mut Row) {
    if row.units.len() > MAX_ROW_UNITS {
        let tail: Vec<Unit> = row.units.drain(MAX_ROW_UNITS - 1..).collect();
        let start = tail.iter().find_map(|u| u.start);
        let end = tail.iter().rev().find_map(|u| u.end);
        let runs = tail.into_iter().flat_map(|u| u.runs).collect();
        row.units.push(Unit {
            start: start.filter(|_| end.is_some()),
            end: end.filter(|_| start.is_some()),
            runs,
            ruby: Vec::new(),
            part: None,
            emphasis: false,
        });
    }
    for u in &mut row.units {
        clamp_runs(&mut u.runs);
        u.ruby.truncate(MAX_UNIT_RUBY);
        for r in &mut u.ruby {
            clamp_runs(&mut r.runs);
            if r.segs.len() > MAX_RUBY_SEGS {
                let tail: Vec<RubySeg> = r.segs.drain(MAX_RUBY_SEGS - 1..).collect();
                let end = tail.iter().rev().find_map(|g| g.end);
                let start = tail.first().and_then(|g| g.start);
                r.segs.push(RubySeg {
                    text: tail.into_iter().map(|g| g.text).collect(),
                    start: start.filter(|_| end.is_some()),
                    end: end.filter(|_| start.is_some()),
                });
            }
            for g in &mut r.segs {
                truncate_chars(&mut g.text, MAX_RUN_CHARS);
            }
            if r.segs.is_empty() {
                r.segs.push(RubySeg {
                    text: String::new(),
                    start: None,
                    end: None,
                });
            }
        }
    }
}

/// 讀音段的時間：有時間的段到下一個有時間的段為止；沒有時間的段併進前一段；都沒有時整份一段。
fn segs(
    times: &TrackTimes<'_>,
    segments: &[crate::ir::Segment],
    text: &str,
    s: Option<i64>,
    e: Option<i64>,
) -> Vec<RubySeg> {
    let whole = || {
        vec![RubySeg {
            text: text.to_owned(),
            start: s.filter(|_| e.is_some()),
            end: e.zip(s).map(|(e, s)| e.max(s)),
        }]
    };
    if segments.is_empty() || segments.iter().all(|g| g.start.is_none()) {
        return whole();
    }
    let mut out: Vec<RubySeg> = Vec::new();
    for (k, g) in segments.iter().enumerate() {
        let start = if k == 0 {
            g.start.map(|x| times.eff(x)).or(s)
        } else {
            g.start.map(|x| times.eff(x))
        };
        match (start, out.last_mut()) {
            (None, Some(prev)) => prev.text.push_str(&g.text),
            _ => out.push(RubySeg {
                text: g.text.clone(),
                start,
                end: None,
            }),
        }
    }
    let n = out.len();
    for k in 0..n {
        let end = if k + 1 < n { out[k + 1].start } else { e };
        let st = out[k].start;
        out[k].end = end.zip(st).map(|(e, s)| e.max(s));
        if out[k].end.is_none() {
            out[k].start = None;
        }
    }
    out
}

/// 一條軌的中日判定的輸入（主軌與沒有語言的同時歌詞軌用主軌的語言提示與這首的指定）。
fn track_cjk(doc: &Document, main: &Track, track: &Track, opts: &Options) -> Option<Cjk> {
    let texts: Vec<String> = track
        .lines
        .iter()
        .filter(|l| has_text(l))
        .map(line_text)
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let _ = doc;
    match track.role {
        TrackRole::Main => Some(fontrun::resolve(
            CjkInputs {
                song: opts.song_cjk,
                lang: main.lang.as_deref(),
                default: opts.cjk_default,
            },
            || fontrun::judge_track(&refs),
        )),
        TrackRole::Translation | TrackRole::Romanization => Some(fontrun::resolve(
            CjkInputs {
                song: None,
                lang: track.lang.as_deref(),
                default: opts.cjk_default,
            },
            || fontrun::judge_track(&refs),
        )),
        // 同時歌詞軌：一行一行（line_cjk）
        TrackRole::Simultaneous => None,
    }
}

/// 同時歌詞的一行：有自己的語言就用；沒有就照主軌的順序、依內容看這一行。
fn sim_line_cjk(main: &Track, track: &Track, line: &Line, opts: &Options) -> Cjk {
    if let Some(c) = track.lang.as_deref().and_then(Cjk::from_lang) {
        return c;
    }
    let text = line_text(line);
    fontrun::resolve(
        CjkInputs {
            song: opts.song_cjk,
            lang: main.lang.as_deref(),
            default: opts.cjk_default,
        },
        || fontrun::judge_line(&text),
    )
}

/// 主軌的一行用的判定：整首判成中文時，有假名的行用日文。
fn main_line_cjk(track: Cjk, line: &Line) -> Cjk {
    if matches!(track, Cjk::Zh | Cjk::ZhHant | Cjk::ZhHans) && fontrun::has_kana(&line_text(line)) {
        Cjk::Ja
    } else {
        track
    }
}

impl Display {
    /// 整首建一次。
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn build(doc: &Document, opts: &Options) -> Display {
        let filled = opts
            .stall
            .as_ref()
            .and_then(|o| crate::edit::session::render_filled(doc, o));
        let doc = filled.as_ref().unwrap_or(doc);
        let singers_marked = doc
            .tracks
            .iter()
            .any(|t| t.lines.iter().any(|l| !l.singers.is_empty()));
        let cx = Ctx {
            doc,
            opts,
            singers: opts
                .singers
                .as_ref()
                .map(|o| singers::Resolved::build(doc, o))
                .unwrap_or_default(),
        };
        let mut groups: Vec<Group> = Vec::new();
        let mut sims: Vec<Sim> = Vec::new();
        let mut countdowns = Vec::new();
        let Some(mi) = doc.tracks.iter().position(|x| x.role == TrackRole::Main) else {
            return Display {
                groups,
                flow: opts.flow,
                lines: LINES_DEFAULT,
                early: Vec::new(),
                cell_rows: (0, 0, 0),
                pad_fonts: (Font::Latin, Font::Latin, Font::Latin),
                sims,
                countdowns,
                breaks: Vec::new(),
                reserve: Reserve::default(),
                changes: Vec::new(),
                overflow: false,
                too_large: false,
                singers_marked,
            };
        };
        // 整首的上限：先數，超過就不建（計算量的上限，不用牆鐘）
        let (mut units, mut chars) = (0usize, 0usize);
        for t in &doc.tracks {
            for l in &t.lines {
                units += l.words.len().max(1);
                chars += l
                    .words
                    .iter()
                    .map(|w| w.text.chars().count())
                    .sum::<usize>();
            }
        }
        if units > MAX_TOTAL_UNITS
            || chars > MAX_TOTAL_CHARS
            || doc.tracks[mi].lines.len() > MAX_GROUPS
        {
            return Display {
                groups,
                flow: opts.flow,
                lines: LINES_DEFAULT,
                early: Vec::new(),
                cell_rows: (0, 0, 0),
                pad_fonts: (Font::Latin, Font::Latin, Font::Latin),
                sims,
                countdowns,
                breaks: Vec::new(),
                reserve: Reserve::default(),
                changes: Vec::new(),
                overflow: false,
                too_large: true,
                singers_marked,
            };
        }
        let main = &doc.tracks[mi];
        let index = TimeIndex::new(doc);
        let mt = TrackTimes::new(doc, main, opts.ctx).indexed(&index);
        let main_cjk = track_cjk(doc, main, main, opts).unwrap_or(opts.cjk_default);
        // 組
        let starts: Vec<Option<i64>> = (0..main.lines.len())
            .map(|i| shown(&main.lines[i]).then(|| mt.line_start(i)).flatten())
            .collect();
        let mut leaders: Vec<usize> = Vec::new();
        let mut group_of: Vec<Option<usize>> = vec![None; main.lines.len()];
        for i in 0..main.lines.len() {
            let Some(s) = starts[i] else { continue };
            match leaders.last() {
                Some(&l) if starts[l] == Some(s) => group_of[i] = Some(leaders.len() - 1),
                _ => {
                    leaders.push(i);
                    group_of[i] = Some(leaders.len() - 1);
                }
            }
        }
        let mut last = None;
        for g in &mut group_of {
            match g {
                Some(v) => last = Some(*v),
                None => *g = last,
            }
        }
        let group_start = |k: usize| starts[leaders[k]].unwrap_or(i64::MIN);
        let group_end = |k: usize| {
            leaders
                .get(k + 1)
                .map_or(i64::MAX, |&n| starts[n].unwrap_or(i64::MAX))
        };
        for (k, &l) in leaders.iter().enumerate() {
            let line = &main.lines[l];
            let cjk = Some(main_line_cjk(main_cjk, line));
            let rows = cx.line_rows(&mt, l, line, "main", cjk);
            let next = Row {
                role: "next",
                ..rows[0].clone()
            };
            groups.push(Group {
                start: group_start(k),
                end: mt.line_end(l).unwrap_or(group_start(k)).max(group_start(k)),
                main: rows,
                next,
                romanization: Vec::new(),
                translation: Vec::new(),
            });
        }
        // 前奏倒數：行前的空白（上一組的結束到這一組的開始）超過門檻
        if let Some(gap) = opts.countdown_gap_ms {
            let mut prev_end = 0i64;
            for (k, &l) in leaders.iter().enumerate() {
                let s = group_start(k);
                if s - prev_end > gap {
                    countdowns.push(Countdown {
                        start: (s - COUNTDOWN_MS).max(prev_end),
                        end: s,
                        cell: None,
                        group: k,
                    });
                }
                prev_end = mt.line_end(l).unwrap_or(s).max(s);
            }
        }
        // 同時歌詞：主軌裡同時開始的第二行起（排最前），再來是同時歌詞軌（照軌的排序）
        let mut order: Vec<(i64, usize, i64, usize, Sim)> = Vec::new();
        if opts.simultaneous {
            for i in 0..main.lines.len() {
                let (Some(k), Some(s)) = (group_of[i], starts[i]) else {
                    continue;
                };
                if leaders[k] == i || starts[leaders[k]] != Some(s) || !has_text(&main.lines[i]) {
                    continue;
                }
                let line = &main.lines[i];
                // 對照檔裡照抄的製作資訊（「歌手：甲」寫兩次）只顯示一次
                let first = &main.lines[leaders[k]];
                if first.marks.info && line_text(first).trim() == line_text(line).trim() {
                    continue;
                }
                let rows = cx.line_rows(
                    &mt,
                    i,
                    line,
                    "simultaneous",
                    Some(main_line_cjk(main_cjk, line)),
                );
                let own_end = mt.line_end(i).unwrap_or(s);
                let sim = Sim {
                    appear: s,
                    vanish: group_end(k).max(own_end.max(s + 1)),
                    slot: None,
                    rows,
                };
                order.push((sim.appear, 0, s, i, sim));
            }
        }
        for (ti, tr) in doc.tracks.iter().enumerate() {
            if ti == mi || opts.hidden.contains(&tr.id) {
                continue;
            }
            let tt = TrackTimes::new(doc, tr, opts.ctx).indexed(&index);
            let own = owners(Some(main), tr);
            match tr.role {
                TrackRole::Simultaneous if opts.simultaneous => {
                    for (li, line) in tr.lines.iter().enumerate() {
                        if !has_text(line) {
                            continue;
                        }
                        // 配對到沒有時間的主歌詞行：那一組永遠不會成為目前行，只照自己的時間
                        let group = match own.get(li) {
                            Some(Owner::Main(m)) if starts.get(*m).copied().flatten().is_some() => {
                                group_of.get(*m).copied().flatten()
                            }
                            _ => None,
                        };
                        let span = tt
                            .line_start(li)
                            .zip(tt.line_end(li))
                            .map(|(s, e)| (s, e.max(s + 1)));
                        let (appear, vanish) = match (group, span) {
                            (Some(k), Some((s, e))) => (group_start(k).min(s), group_end(k).max(e)),
                            (Some(k), None) => (group_start(k), group_end(k)),
                            (None, Some((s, e))) => (s, e),
                            (None, None) => continue,
                        };
                        let cjk = Some(sim_line_cjk(main, tr, line, opts));
                        let rows = cx.line_rows(&tt, li, line, "simultaneous", cjk);
                        let st = tt.line_start(li).unwrap_or(appear);
                        order.push((
                            appear,
                            1 + ti,
                            st,
                            li,
                            Sim {
                                appear,
                                vanish,
                                slot: None,
                                rows,
                            },
                        ));
                    }
                }
                TrackRole::Translation | TrackRole::Romanization => {
                    let shown = match (tr.role, &opts.translations) {
                        (TrackRole::Romanization, _) => opts.romanization,
                        (_, Translations::All) => true,
                        (_, Translations::None) => false,
                        (_, Translations::One(id)) => *id == tr.id,
                    };
                    if !shown {
                        continue;
                    }
                    let cjk = track_cjk(doc, main, tr, opts);
                    for (li, line) in tr.lines.iter().enumerate() {
                        let group = match own.get(li) {
                            Some(Owner::Main(m)) => group_of.get(*m).copied().flatten(),
                            _ => None,
                        };
                        let Some(k) = group else { continue };
                        if !has_text(line) {
                            continue;
                        }
                        let (list, role) = if tr.role == TrackRole::Romanization {
                            (&mut groups[k].romanization, "romanization")
                        } else {
                            (&mut groups[k].translation, "translation")
                        };
                        if list.len() < MAX_GROUP_EXTRA {
                            list.push(cx.whole(&tt, li, line, role, cjk));
                        }
                    }
                }
                _ => {}
            }
        }
        // 位置：整首模擬一次
        order.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        let mut overflow = false;
        let mut busy: Vec<(usize, i64)> = Vec::new(); // (列, 空出來的時刻)
        let mut max_slots = 0usize;
        let mut reading_slots = 0usize;
        for (_, _, _, _, mut sim) in order {
            busy.retain(|&(_, until)| until > sim.appear);
            let height = sim.rows.len();
            // 由上往下第一個連續空位（雙行時一行佔兩列）
            let used: BTreeSet<usize> = busy.iter().map(|&(s, _)| s).collect();
            let slot = (0..)
                .find(|&s| (s..s + height).all(|x| !used.contains(&x)))
                .unwrap_or(0);
            if slot + height > MAX_SIM_SLOTS {
                overflow = true;
                continue;
            }
            for x in slot..slot + height {
                busy.push((x, sim.vanish));
            }
            max_slots = max_slots.max(slot + height);
            if height > 1 {
                reading_slots = reading_slots.max(1);
            }
            sim.slot = Some(slot);
            for (n, r) in sim.rows.iter_mut().enumerate() {
                r.slot = Some(slot + n);
            }
            sims.push(sim);
        }
        let has_ruby = |rows: &[Row]| {
            rows.iter()
                .any(|r| r.units.iter().any(|u| !u.ruby.is_empty()))
        };
        let reserve = Reserve {
            main_reading: usize::from(groups.iter().any(|g| g.main.len() > 1)),
            ruby: usize::from(
                groups.iter().any(|g| has_ruby(&g.main)) || sims.iter().any(|s| has_ruby(&s.rows)),
            ),
            simultaneous: max_slots,
            simultaneous_reading: reading_slots,
        };
        let lines = opts.lines.clamp(LINES_MIN, LINES_MAX);
        let gap = opts.interlude_gap_ms.max(0);
        // 兩組之間（組長那一行之後、下一組的組長之前）有沒有空白行；最後一組之後有沒有。
        // 標記（這一首的例外）：那一段的空白行有標「不是」→ Some(false)，有標「是」→ Some(true)，都沒有 → None
        let between = |k: usize| {
            let to = leaders.get(k + 1).copied().unwrap_or(main.lines.len());
            (leaders[k] + 1..to).filter(|&i| is_blank(&main.lines[i]) && mt.line_start(i).is_some())
        };
        let blank_after: Vec<bool> = (0..leaders.len())
            .map(|k| between(k).next().is_some())
            .collect();
        let marked: Vec<Option<bool>> = (0..leaders.len())
            .map(|k| {
                let marks: Vec<bool> = between(k)
                    .filter_map(|i| opts.interlude_marks.get(&main.lines[i].id).copied())
                    .collect();
                if marks.contains(&false) {
                    Some(false)
                } else if marks.contains(&true) {
                    Some(true)
                } else {
                    None
                }
            })
            .collect();
        let mut breaks: Vec<Break> = Vec::new();
        if let Some(first) = groups.first()
            && first.start != i64::MIN
            && first.start >= gap
        {
            breaks.push(Break {
                kind: BreakKind::Intro,
                from: i64::MIN,
                until: first.start,
                after: None,
                hint: None,
            });
        }
        for j in 0..groups.len() {
            let Some(next) = groups.get(j + 1) else {
                // 尾奏：最後一組之後有空白行；知道曲長、剩下不到門檻時不算
                let end = groups[j].end;
                let room = marked[j] == Some(true)
                    || opts
                        .ctx
                        .duration_ms
                        .or(opts.ctx.audio_ms)
                        .is_none_or(|d| d - end >= gap);
                if blank_after[j] && marked[j] != Some(false) && groups[j].start != i64::MIN && room
                {
                    breaks.push(Break {
                        kind: BreakKind::Outro,
                        from: end,
                        until: i64::MAX,
                        after: Some(j),
                        hint: None,
                    });
                }
                continue;
            };
            if blank_after[j]
                && marked[j] != Some(false)
                && groups[j].start != i64::MIN
                && next.start != i64::MAX
                && (marked[j] == Some(true) || next.start - groups[j].end >= gap)
                && next.start > groups[j].end
            {
                breaks.push(Break {
                    kind: BreakKind::Interlude,
                    from: groups[j].end,
                    until: next.start,
                    after: Some(j),
                    hint: None,
                });
            }
        }
        // 提示的文字（第 k 次間奏用第 k 句）
        let mut nth = 0usize;
        for b in &mut breaks {
            let list = match b.kind {
                BreakKind::Intro => &opts.hints.intro,
                BreakKind::Interlude => &opts.hints.interlude,
                BreakKind::Outro => &opts.hints.outro,
            };
            let pick = if b.kind == BreakKind::Interlude {
                let k = nth;
                nth += 1;
                list.get(k % list.len().max(1))
            } else {
                list.first()
            };
            let Some(text) = pick.map(|t| {
                let mut t: String = t.chars().filter(|c| !c.is_control()).collect();
                truncate_chars(&mut t, MAX_HINT_CHARS);
                t
            }) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            let near = b
                .after
                .map_or(0, |j| (j + 1).min(groups.len().saturating_sub(1)));
            let line = groups
                .get(near)
                .and_then(|g| g.main.first())
                .map_or(main.id, |r| r.line);
            let mut row = Self::pad_row("hint", Font::Latin, line);
            row.units[0].runs = make_runs(&text, Some(main_cjk), opts.cjk_default);
            b.hint = Some(row);
        }
        let early: Vec<Option<i64>> = (0..groups.len())
            .map(|j| {
                if opts.flow != Flow::Slots {
                    return None;
                }
                breaks
                    .iter()
                    .find(|b| b.kind == BreakKind::Interlude && b.after == Some(j))
                    .map(|b| b.from)
            })
            .collect();
        let cell_rows = groups.iter().fold((0, 0, 0), |(m, r, t), g| {
            (
                m.max(g.main.len()),
                r.max(g.romanization.len()),
                t.max(g.translation.len()),
            )
        });
        let font_of = |rows: &mut dyn Iterator<Item = &Row>| {
            rows.flat_map(|r| r.units.iter())
                .flat_map(|u| u.runs.iter())
                .map(|r| r.font)
                .next()
        };
        let main_font =
            font_of(&mut groups.iter().flat_map(|g| g.main.iter())).unwrap_or(Font::Latin);
        let pad_fonts = (
            font_of(&mut groups.iter().flat_map(|g| g.main.iter().skip(1))).unwrap_or(main_font),
            font_of(&mut groups.iter().flat_map(|g| g.romanization.iter())).unwrap_or(main_font),
            font_of(&mut groups.iter().flat_map(|g| g.translation.iter())).unwrap_or(main_font),
        );
        let mut changes: Vec<i64> = groups.iter().map(|g| g.start).collect();
        changes.extend(early.iter().flatten().copied());
        for s in &sims {
            changes.push(s.appear);
            changes.push(s.vanish);
        }
        for c in &countdowns {
            changes.push(c.start);
            changes.push(c.end);
        }
        for b in &breaks {
            changes.push(b.from);
            changes.push(b.until);
        }
        changes.retain(|&t| t != i64::MIN && t != i64::MAX);
        changes.sort_unstable();
        changes.dedup();
        for g in &mut groups {
            g.main
                .iter_mut()
                .chain(std::iter::once(&mut g.next))
                .chain(&mut g.romanization)
                .chain(&mut g.translation)
                .for_each(clamp_row);
        }
        for sim in &mut sims {
            sim.rows.iter_mut().for_each(clamp_row);
        }
        Display {
            groups,
            flow: opts.flow,
            lines,
            early,
            cell_rows,
            pad_fonts,
            sims,
            countdowns,
            breaks,
            reserve,
            changes,
            overflow,
            too_large: false,
            singers_marked,
        }
    }

    /// 這一刻是前奏、間奏或尾奏、而且有提示（`hint` 有值）的那一段。
    fn break_at(&self, t: i64) -> Option<&Break> {
        self.breaks
            .iter()
            .find(|b| b.hint.is_some() && b.from <= t && t < b.until)
    }

    /// 提示補到和格子一樣高（固定位置輪替）。
    fn hint_block(&self, row: &Row, cell: usize) -> Vec<Row> {
        let (rm, rr, rt) = self.cell_rows;
        let mut block = vec![row.clone()];
        while block.len() < rm {
            block.push(Self::pad_row("reading", self.pad_fonts.0, row.line));
        }
        for _ in 0..rr {
            block.push(Self::pad_row("romanization", self.pad_fonts.1, row.line));
        }
        for _ in 0..rt {
            block.push(Self::pad_row("translation", self.pad_fonts.2, row.line));
        }
        for r in &mut block {
            r.cell = Some(cell);
            r.alt = cell % 2 == 1;
        }
        block
    }

    /// 補位用的空白列（固定位置輪替時每一格的列數一樣，換句時其他格不跳動）。
    fn pad_row(role: &'static str, font: Font, line: Id) -> Row {
        Row {
            role,
            slot: None,
            singer: None,
            plates: Vec::new(),
            credits: Vec::new(),
            sung: None,
            end_marker: false,
            units: vec![Unit {
                start: None,
                end: None,
                runs: vec![Run {
                    text: " ".to_owned(),
                    font,
                }],
                ruby: Vec::new(),
                part: None,
                emphasis: false,
            }],
            alt: false,
            cell: None,
            line,
        }
    }

    /// 固定位置輪替：這一刻每一格是哪一組（`base`＝第一個顯示的組）與它們的列；`hint`＝換成提示的那一格。
    fn slot_rows(&self, base: usize, hint: Option<(usize, &Row)>) -> Vec<Row> {
        let n = self.lines;
        let (rm, rr, rt) = self.cell_rows;
        let mut cells: Vec<(usize, Vec<Row>)> = Vec::new();
        if let Some((cell, row)) = hint {
            cells.push((cell, self.hint_block(row, cell)));
        }
        for k in base..(base + n).min(self.groups.len()) {
            let g = &self.groups[k];
            let cell = k % n;
            if hint.is_some_and(|(c, _)| c == cell) {
                continue;
            }
            let Some(line) = g.main.first().map(|r| r.line) else {
                continue;
            };
            let mut block: Vec<Row> = g.main.clone();
            while block.len() < rm {
                block.push(Self::pad_row(
                    if block.is_empty() { "main" } else { "reading" },
                    self.pad_fonts.0,
                    line,
                ));
            }
            block.extend(g.romanization.iter().cloned());
            for _ in g.romanization.len()..rr {
                block.push(Self::pad_row("romanization", self.pad_fonts.1, line));
            }
            block.extend(g.translation.iter().cloned());
            for _ in g.translation.len()..rt {
                block.push(Self::pad_row("translation", self.pad_fonts.2, line));
            }
            for r in &mut block {
                r.cell = Some(cell);
                r.alt = cell % 2 == 1;
            }
            cells.push((cell, block));
        }
        cells.sort_by_key(|(c, _)| *c);
        cells.into_iter().flat_map(|(_, b)| b).collect()
    }

    /// 某個時刻的顯示視圖。
    #[must_use]
    pub fn scene_at(&self, t: i64) -> Scene {
        if self.too_large {
            return Scene {
                v: 2,
                state: "message",
                reserve: Reserve::default(),
                countdown: None,
                rows: Vec::new(),
                valid_from: i64::MIN,
                valid_until: i64::MAX,
            };
        }
        let cur = self.groups.iter().rposition(|g| g.start <= t);
        if self.flow == Flow::Slots {
            return self.slots_scene(t, cur);
        }
        // 第一組開始之前：照第一組開始時的版面擺好（第一組在最上面、還沒唱），開始時只開始掃、不重排
        // （第一句的倒數之後整個版面往下擠）
        let shown = cur.or(if self.groups.is_empty() {
            None
        } else {
            Some(0)
        });
        // 前奏、間奏、尾奏有提示：提示佔目前行的位置，下面照舊是接下來幾句的預告
        if let Some(b) = self.break_at(t) {
            return self.scroll_break(t, b);
        }
        let mut rows = Vec::new();
        if let Some(k) = shown {
            rows.extend(self.groups[k].main.iter().cloned());
        }
        let odd = shown.is_some_and(|k| k % 2 == 1);
        let mut sims: Vec<&Sim> = self
            .sims
            .iter()
            .filter(|s| s.appear <= t && t < s.vanish)
            .collect();
        sims.sort_by_key(|s| s.slot);
        for s in sims {
            rows.extend(s.rows.iter().cloned());
        }
        if let Some(k) = shown {
            rows.extend(self.groups[k].romanization.iter().cloned());
            rows.extend(self.groups[k].translation.iter().cloned());
        }
        for r in &mut rows {
            r.alt = odd;
        }
        // 之後幾組的預告（顯示行數－1 行）
        if let Some(k) = shown {
            for j in (k + 1)..(k + self.lines).min(self.groups.len()) {
                let mut r = self.groups[j].next.clone();
                r.alt = j % 2 == 1;
                rows.push(r);
            }
        }
        rows.truncate(MAX_SCENE_ROWS);
        self.finish_scene(t, rows)
    }

    /// 捲動、提示的那一段：提示在最上面（交錯時靠前一句那一邊；前奏靠右），下面是接下來的幾組；同時歌詞照舊。
    fn scroll_break(&self, t: i64, b: &Break) -> Scene {
        let Some(hint) = &b.hint else {
            return self.finish_scene(t, Vec::new());
        };
        let mut rows = Vec::new();
        let mut h = hint.clone();
        h.alt = b.after.is_none_or(|j| j % 2 == 1);
        rows.push(h);
        let mut sims: Vec<&Sim> = self
            .sims
            .iter()
            .filter(|s| s.appear <= t && t < s.vanish)
            .collect();
        sims.sort_by_key(|s| s.slot);
        for s in sims {
            rows.extend(s.rows.iter().cloned());
        }
        let next = b.after.map_or(0, |j| j + 1);
        for j in next..(next + self.lines - 1).min(self.groups.len()) {
            let mut r = self.groups[j].next.clone();
            r.alt = j % 2 == 1;
            rows.push(r);
        }
        rows.truncate(MAX_SCENE_ROWS);
        self.finish_scene(t, rows)
    }

    fn slots_scene(&self, t: i64, cur: Option<usize>) -> Scene {
        // 第一組開始之前從第 0 組擺起；間奏開始之後換成下一組開始的那幾組
        let base = match cur {
            None => 0,
            Some(j) => match self.early.get(j).copied().flatten() {
                Some(e) if t >= e => j + 1,
                _ => j,
            },
        };
        // 提示：間奏佔唱完的那一格（下一句開始時才換成後面那一句）、前奏佔最後一格、尾奏佔下一格
        let n = self.lines;
        let hint = self.break_at(t).and_then(|b| {
            let cell = match (b.kind, b.after) {
                (BreakKind::Intro, _) => n - 1,
                (_, Some(j)) if b.kind == BreakKind::Interlude => j % n,
                (_, Some(j)) => (j + 1) % n,
                _ => return None,
            };
            b.hint.as_ref().map(|r| (cell, r))
        });
        let mut rows = self.slot_rows(base, hint);
        let mut sims: Vec<&Sim> = self
            .sims
            .iter()
            .filter(|s| s.appear <= t && t < s.vanish)
            .collect();
        sims.sort_by_key(|s| s.slot);
        for s in sims {
            rows.extend(s.rows.iter().cloned());
        }
        rows.truncate(MAX_SCENE_ROWS);
        self.finish_scene(t, rows)
    }

    fn finish_scene(&self, t: i64, rows: Vec<Row>) -> Scene {
        let countdown = self
            .countdowns
            .iter()
            .find(|c| c.start <= t && t < c.end)
            .copied()
            .map(|mut c| {
                // 固定位置輪替：倒數畫在要開始唱的那一格上方（看不出是哪一行要開唱）
                if self.flow == Flow::Slots {
                    c.cell = Some(c.group % self.lines);
                }
                c
            });
        let i = self.changes.partition_point(|&c| c <= t);
        Scene {
            v: 2,
            state: "lyrics",
            reserve: self.reserve,
            countdown,
            rows,
            valid_from: if i == 0 {
                i64::MIN
            } else {
                self.changes[i - 1]
            },
            valid_until: self.changes.get(i).copied().unwrap_or(i64::MAX),
        }
    }

    /// 下一次內容會變的時刻（`t` 之後）。
    #[must_use]
    pub fn next_change(&self, t: i64) -> Option<i64> {
        let i = self.changes.partition_point(|&c| c <= t);
        self.changes.get(i).copied()
    }

    /// 點一下對齊（design/offset-nudge §4.1 的 2）：在一句開始唱的那一刻按下去時，歌曲的位置是
    /// `song_pos`、按下前的總偏移是 `offset`（正值＝歌詞延後；歌詞的時間＝歌曲的位置－偏移）。找畫面上的時間
    /// （`song_pos - offset`）前後 [`ALIGN_WINDOW_MS`] 內開頭最近的一句，回（那一句的開頭, 對齊之後的總偏移＝`song_pos`－開頭）；
    /// 附近沒有一句的開頭（前奏中、間奏太長、按得太偏）回 None。同樣近時取後面那一句（「在下一句開始唱時按」）。
    #[must_use]
    pub fn align_offset(&self, song_pos: i64, offset: i64) -> Option<(i64, i64)> {
        let t = song_pos.saturating_sub(offset);
        let start = self
            .groups
            .iter()
            .map(|g| g.start)
            .filter(|&s| (s - t).abs() <= ALIGN_WINDOW_MS)
            .min_by_key(|&s| ((s - t).abs(), std::cmp::Reverse(s)))?;
        Some((start, song_pos - start))
    }
}

/// 點一下對齊時，按下那一刻前後多遠以內的句子開頭才算（毫秒；PV-480）。
pub const ALIGN_WINDOW_MS: i64 = 8_000;

/// 桌面歌詞顯示哪一條翻譯軌（settings §8.14）：`visible`＝「顯示翻譯」的開關；`track`＝
/// `auto`（第一條）｜`lang:<語言>`｜`name:<軌名>`；指定的找不到時照 `fallback_first`（`first`）用第一條，否則不顯示。
/// 語言照 BCP 47 不分大小寫比，`lang:zh` 也對得到 `zh-Hant`（主標籤相同）；看不懂的 `track` 當作 `auto`。
#[must_use]
pub fn pick_translation(
    doc: &Document,
    visible: bool,
    track: &str,
    fallback_first: bool,
) -> Translations {
    let tracks: Vec<&Track> = doc
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Translation)
        .collect();
    let first = || {
        tracks
            .first()
            .map_or(Translations::None, |t| Translations::One(t.id))
    };
    if !visible {
        return Translations::None;
    }
    let found = if let Some(want) = track.strip_prefix("lang:") {
        let want = want.to_ascii_lowercase();
        let prefix = format!("{want}-");
        let lang = |t: &&&Track| t.lang.as_deref().map(str::to_ascii_lowercase);
        tracks
            .iter()
            .find(|t| lang(t).as_deref() == Some(want.as_str()))
            .or_else(|| {
                tracks
                    .iter()
                    .find(|t| lang(t).is_some_and(|l| l.starts_with(&prefix)))
            })
    } else if let Some(want) = track.strip_prefix("name:") {
        tracks.iter().find(|t| t.name.as_deref() == Some(want))
    } else {
        return first();
    };
    match found {
        Some(t) => Translations::One(t.id),
        None if fallback_first => first(),
        None => Translations::None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
