//! Studio Rust 版的時間軸（studio-ui §1.3、§1.7、§1.8；Qt 版 `apps/karastella_studio/timeline.py`）：
//! 時間尺、波形、單位方塊、播放頭。只畫看得到的範圍（tech-stack §3）：波形是 `karastella-audio` 的峰值金字塔畫成的
//! 遮罩影像（顏色由 Slint 照系統的文字色上色，不寫死顏色）；方塊是核心給的「看得到的方塊」（`Session::timeline_spans`，
//! 有效時間、推算與上限、重疊時的子列都是核心算的）。縮放的範圍、跟隨播放頭的翻頁比例、刻度的候選和 Qt 版一樣。

use karastella_audio::peaks::Peaks;
use karastella_core::edit::selection::Station;
use karastella_core::edit::session::Session;
use karastella_core::ir::Id;

/// 縮放再細、再粗都不超過這兩個（每像素幾毫秒）；平常的範圍是 [`mpp_range`]
pub const MIN_MPP: f64 = 0.01;
pub const MAX_MPP: f64 = 100_000.0;
/// 滾輪一格、按一次「放大」「縮小」的倍率（studio-ergonomics §1）
pub const ZOOM_STEP: f64 = 1.25;
/// 放到最大時整個寬是幾毫秒
pub const FINEST_MS: f64 = 1000.0;
/// 滾輪一格是幾像素（Slint 的滾動量）：高解析度的滾輪、觸控板每次只送一小段，照比例算
pub const WHEEL_NOTCH: f64 = 60.0;
/// 波形的高度最多放大幾倍（Alt＋滾輪；同 Qt 版 `WAVE_GAIN_MAX`）。
pub const WAVE_GAIN_MAX: f64 = 16.0;

/// 波形的高度捲了 `notches` 格之後放大幾倍：一格 ×1.25，1～16 倍（studio-ergonomics §1）。
#[must_use]
pub fn wave_gain(now: f64, notches: f64) -> f64 {
    (now.max(1.0) * ZOOM_STEP.powf(notches)).clamp(1.0, WAVE_GAIN_MAX)
}
/// 跟隨播放頭：走到這個比例就翻頁，翻到這個比例
pub const FOLLOW_AT: f64 = 0.85;
pub const FOLLOW_TO: f64 = 0.10;
/// 自己捲過之後，跟隨播放頭先停這麼久（Qt 版 `FOLLOW_IDLE_S`）。
pub const FOLLOW_IDLE: std::time::Duration = std::time::Duration::from_secs(3);
/// 時間尺大刻度的候選（毫秒，和 Qt 版同一組），與兩個大刻度之間分成幾格小刻度（1 秒分 5 格＝每 0.2 秒）
pub const STEPS: [(i64, i64); 19] = [
    (1, 1),
    (2, 2),
    (5, 5),
    (10, 5),
    (20, 4),
    (50, 5),
    (100, 5),
    (200, 4),
    (500, 5),
    (1000, 5),
    (2000, 4),
    (5000, 5),
    (10_000, 5),
    (15_000, 3),
    (30_000, 3),
    (60_000, 6),
    (120_000, 4),
    (300_000, 5),
    (600_000, 5),
];
/// 大刻度之間至少幾像素：整秒的只寫到秒（`mm:ss`），不到一秒的要寫到毫秒、字比較長
pub const TICK_MIN_PX: f64 = 60.0;
pub const TICK_MIN_PX_FINE: f64 = 90.0;
/// 拖曳的把手（距離方塊邊緣幾像素內）與拖了幾像素才算拖曳（以下當作點一下）
pub const EDGE_PX: f64 = 4.0;
pub const DRAG_PX: f64 = 3.0;

/// 「吸附 ▸ 波形零交越」找前後多遠（毫秒；Qt 版 `SNAP_MS`，PV-66）。
pub const SNAP_MS: f64 = 10.0;
/// 開檔時的縮放（每像素 10 ms＝1,000 像素看 10 秒）
pub const DEFAULT_MPP: f64 = 10.0;
/// 鍵盤左右捲動一次捲幾成寬（Qt 版 timeline.py 的 SCROLL_FRACTION）
pub const SCROLL_FRACTION: f64 = 0.10;

/// 看得到的範圍：左緣的時間與每像素幾毫秒。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub start_ms: f64,
    pub mpp: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            start_ms: 0.0,
            mpp: DEFAULT_MPP,
        }
    }
}

/// 縮放的範圍：（最細, 最粗）的每像素毫秒＝1 秒佔滿整個寬～整首符合視窗（很短的檔兩者取大；不知道多長時只限最細）。
#[must_use]
pub fn mpp_range(width: f64, duration_ms: Option<f64>) -> (f64, f64) {
    let width = width.max(50.0);
    let lo = (FINEST_MS / width).max(MIN_MPP);
    let hi = duration_ms.map_or(MAX_MPP, |d| (d / width).max(lo).min(MAX_MPP));
    (lo, hi)
}

/// 縮放列的刻度滑桿：每像素毫秒 → 位置（0＝整首、1＝放到最大；照對數走，每一段的倍率一樣）。
#[must_use]
pub fn slider_of(mpp: f64, (lo, hi): (f64, f64)) -> f64 {
    if hi <= lo || lo <= 0.0 {
        return 0.0;
    }
    (hi.ln() - mpp.clamp(lo, hi).ln()) / (hi.ln() - lo.ln())
}

/// [`slider_of`] 的反向。
#[must_use]
pub fn mpp_of_slider(at: f64, (lo, hi): (f64, f64)) -> f64 {
    if hi <= lo || lo <= 0.0 {
        return lo;
    }
    (hi.ln() - at.clamp(0.0, 1.0) * (hi.ln() - lo.ln())).exp()
}

/// 時間軸有多長（毫秒）：有音檔照音檔；沒有時是最後一個時間再多 2 秒，一個時間都沒有時一分鐘（Qt 版 `duration`）。
#[must_use]
pub fn length_ms(s: &Session, audio_ms: Option<f64>, show: Lanes) -> f64 {
    audio_ms.unwrap_or_else(|| {
        let ctx = karastella_core::time::TimeContext::without_audio(s.document());
        s.timeline_extent(show.simultaneous, show.translation, ctx)
            .map_or(60_000.0, |(_, end)| end as f64 + 2_000.0)
    })
}

impl View {
    #[must_use]
    pub fn x_of(&self, ms: f64) -> f64 {
        (ms - self.start_ms) / self.mpp
    }

    #[must_use]
    pub fn ms_of(&self, x: f64) -> f64 {
        self.start_ms + x * self.mpp
    }

    #[must_use]
    pub fn end_ms(&self, width: f64) -> f64 {
        self.start_ms + width * self.mpp
    }

    /// 左緣夾在 0～（曲長−看得到的寬，至少 0）。
    pub fn clamp(&mut self, width: f64, duration_ms: Option<f64>) {
        let max = duration_ms.map_or(f64::MAX, |d| (d - width * self.mpp).max(0.0));
        self.start_ms = self.start_ms.clamp(0.0, max);
    }

    /// 跟隨播放頭（Qt 版 `follow`）：走到右邊 85% 或跑到左邊外面時翻頁，讓播放頭在 10% 的地方。回傳有沒有動。
    pub fn follow(&mut self, head_ms: f64, width: f64, duration_ms: Option<f64>) -> bool {
        let span = width * self.mpp;
        if span <= 0.0 {
            return false;
        }
        if head_ms < self.start_ms || head_ms > self.start_ms + span * FOLLOW_AT {
            let before = self.start_ms;
            self.start_ms = head_ms - span * FOLLOW_TO;
            self.clamp(width, duration_ms);
            return (self.start_ms - before).abs() > f64::EPSILON;
        }
        false
    }

    /// 跟隨播放頭、置中：播放頭一直在中間（頭尾夾住）。
    pub fn center(&mut self, head_ms: f64, width: f64, duration_ms: Option<f64>) {
        self.start_ms = head_ms - width * self.mpp / 2.0;
        self.clamp(width, duration_ms);
    }

    /// 縮放到每像素 `mpp` 毫秒（照 [`mpp_range`] 夾住），畫面上 `x` 那一點的時間不動。
    /// 想超過上下限時回 `Some(true)`（已經放到最大）、`Some(false)`（已經縮到整首）。
    pub fn set_mpp(
        &mut self,
        mpp: f64,
        x: f64,
        width: f64,
        duration_ms: Option<f64>,
    ) -> Option<bool> {
        if !(mpp.is_finite() && mpp > 0.0) {
            return None;
        }
        let (lo, hi) = mpp_range(width, duration_ms);
        let at = self.ms_of(x);
        self.mpp = mpp.clamp(lo, hi);
        self.start_ms = at - x * self.mpp;
        self.clamp(width, duration_ms);
        if mpp < lo * 0.999 {
            Some(true)
        } else if mpp > hi * 1.001 {
            Some(false)
        } else {
            None
        }
    }

    /// 照倍率縮放、`x` 那一點的時間不動（滾輪；雙指縮放，design/tablet-adaptation §4、§9 A-4；PV-442）：
    /// `factor` 大於 1＝放大（每像素的毫秒變少）。回傳同 [`View::set_mpp`]。
    pub fn zoom_by(
        &mut self,
        factor: f64,
        x: f64,
        width: f64,
        duration_ms: Option<f64>,
    ) -> Option<bool> {
        if !(factor.is_finite() && factor > 0.0) {
            return None;
        }
        self.set_mpp(self.mpp / factor, x, width, duration_ms)
    }

    /// 整首符合視窗（「檢視 ▸ 時間軸 ▸ 整首符合視窗」）。
    pub fn fit(&mut self, width: f64, duration_ms: f64) {
        if width > 0.0 && duration_ms > 0.0 {
            self.mpp = mpp_range(width, Some(duration_ms)).1;
            self.start_ms = 0.0;
        }
    }
}

/// 時間尺的刻度：（x, 文字）。大刻度（有字）排在前面、小刻度（字是空的）接在後面；間隔取候選裡第一個寫得下字的。
#[must_use]
pub fn ticks(view: &View, width: f64) -> Vec<(f64, String)> {
    let fits = |step: i64| {
        let need = if step % 1000 == 0 {
            TICK_MIN_PX
        } else {
            TICK_MIN_PX_FINE
        };
        step as f64 / view.mpp >= need
    };
    let (step, parts) = STEPS
        .iter()
        .copied()
        .find(|s| fits(s.0))
        .unwrap_or(STEPS[STEPS.len() - 1]);
    let end = view.end_ms(width);
    let from = |every: i64| (view.start_ms / every as f64).ceil() as i64 * every;
    let mut out = Vec::new();
    let mut t = from(step);
    while t as f64 <= end && out.len() < 400 {
        out.push((view.x_of(t as f64), tick_text(t, step)));
        t += step;
    }
    let small = step / parts.max(1);
    let mut t = from(small);
    while parts > 1 && t as f64 <= end && out.len() < 2400 {
        if t % step != 0 {
            out.push((view.x_of(t as f64), String::new()));
        }
        t += small;
    }
    out
}

/// 大刻度的字：間隔是整秒時只寫到秒（`mm:ss`，一小時以上加小時），不到一秒時寫到毫秒。
fn tick_text(ms: i64, step: i64) -> String {
    let mut text = crate::studio_table::time_text(ms);
    if step % 1000 == 0
        && let Some(dot) = text.find('.')
    {
        text.truncate(dot);
    }
    text
}

/// 一塊方塊（畫面座標）。`row`：第幾條子列（各軌依序往下排）。
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub x: f64,
    pub w: f64,
    pub row: usize,
    pub text: String,
    /// 開始是自己存的（借來的、推算來的淡色）
    pub own: bool,
    /// 在選取範圍裡（Shift、拖曳、多段；同 Qt 版的 `range_units`）
    pub selected: bool,
    /// 選到（打點模式中是打點游標）的那一站就是這塊的開始；選到行頭時是第一個單位（同 Qt 版）
    pub focus: bool,
    /// 選到行尾那一站：這一行的最後一塊
    pub tail: bool,
    /// 淡底：讀音列、翻譯與羅馬字列、同時歌詞列（主歌詞是一般的底）
    pub quiet: bool,
    /// 點下去選到的：（軌, 行, 第幾個單位；一行一塊時 None＝行頭）
    pub hit: (Id, Id, Option<usize>),
    /// 左緣可以拖（單位的開始）、右緣可以拖（明寫的結束：最後一個單位另含行尾）
    pub drag_left: bool,
    pub drag_right: bool,
    /// 右緣是這個單位自己的結束（行中的停頓）：拖它改單位的結束，不是行尾
    pub unit_end: bool,
    /// 開始與結束（有效時間的毫秒；拖曳從這裡起算）
    pub start_ms: i64,
    pub end_ms: i64,
    /// 讀音列的方塊：開頭那一段是照全假名打點的第幾站（點它選到那一段、拖左緣改那一段的時間）
    pub kana: Option<usize>,
    /// 是讀音列的方塊
    pub reading: bool,
}

/// 「檢視 ▸ 時間軸 ▸ 軌道 ▸」要顯示的列（Qt 版 timeline.py 的 `show_simultaneous`、`show_translation`、`show_reading`；
/// 一開始照 `[editor] track_lanes`，沒寫的都顯示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lanes {
    /// 同時歌詞軌
    pub simultaneous: bool,
    /// 翻譯、羅馬字軌
    pub translation: bool,
    /// 主軌與同時歌詞軌有讀音時，它下面多一列讀音
    pub reading: bool,
}

impl Lanes {
    /// 全部顯示（Qt 版的預設）。
    pub const ALL: Lanes = Lanes {
        simultaneous: true,
        translation: true,
        reading: true,
    };
}

impl Default for Lanes {
    fn default() -> Self {
        Self::ALL
    }
}

/// 看得到的方塊與總列數。主歌詞在最上面，同時歌詞、翻譯軌照 `show`；`show.reading`：主軌與同時歌詞軌有讀音時，
/// 它下面多一列讀音（Qt 版 `relayout`）。
#[must_use]
pub fn blocks(
    s: &Session,
    view: &View,
    width: f64,
    duration_ms: Option<i64>,
    show: Lanes,
) -> (Vec<Block>, usize) {
    let ctx = match duration_ms {
        Some(d) => karastella_core::time::TimeContext::with_audio(d),
        None => karastella_core::time::TimeContext::without_audio(s.document()),
    };
    let lanes = s.timeline_lanes(show.simultaneous, show.translation, ctx);
    // 有讀音的軌（整首看一次）
    let with_reading: std::collections::BTreeSet<Id> = if show.reading {
        s.timeline_reading_spans(0, i64::from(i32::MAX), true, ctx)
            .into_iter()
            .map(|r| r.track)
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    let mut first_row = Vec::with_capacity(lanes.len());
    let mut reading_row = std::collections::BTreeMap::new();
    let mut rows = 0;
    for l in &lanes {
        first_row.push(rows);
        rows += l.sub_rows.max(1);
        if with_reading.contains(&l.track) {
            reading_row.insert(l.track, rows);
            rows += 1;
        }
    }
    let t0 = view.start_ms.floor() as i64;
    let t1 = view.end_ms(width).ceil() as i64;
    let sel = s.selection().line.map(|(_, l)| l);
    let station = s.selection().station;
    // 選到的那一行最後一個單位（選到行尾時標在它的右緣）
    let last_unit = s.selection().line.and_then(|(t, l)| {
        let track = s.document().tracks.iter().find(|x| x.id == t)?;
        let line = track.lines.iter().find(|x| x.id == l)?;
        line.words.len().checked_sub(1)
    });
    // 選取範圍（一段或多段）蓋到的單位
    let ranges = range_lines(s);
    let in_range = |line: Id, unit: Option<usize>| ranges.iter().any(|m| covers(m, line, unit));
    let mut out: Vec<Block> = s
        .timeline_spans(t0, t1, show.simultaneous, show.translation, ctx)
        .into_iter()
        .map(|sp| {
            let x = view.x_of(sp.start as f64);
            let w = ((sp.end - sp.start) as f64 / view.mpp).max(2.0);
            Block {
                x,
                w,
                row: first_row.get(sp.lane).copied().unwrap_or(0) + sp.sub,
                text: sp.text,
                own: sp.own_start,
                selected: in_range(sp.line, sp.unit),
                focus: sel == Some(sp.line)
                    && match sp.unit {
                        Some(0) => matches!(station, Station::Unit(0) | Station::Head),
                        Some(u) => station == Station::Unit(u),
                        None => station == Station::Head,
                    },
                tail: sel == Some(sp.line)
                    && station == Station::End
                    && (sp.unit.is_none() || sp.unit == last_unit),
                quiet: lanes
                    .get(sp.lane)
                    .is_some_and(|l| l.role != karastella_core::ir::TrackRole::Main),
                hit: (sp.track, sp.line, sp.unit),
                // 翻譯、羅馬字一行一塊：左緣是行頭、右緣是行尾（studio-ui §1.9）
                drag_left: true,
                drag_right: sp.own_end,
                unit_end: sp.unit_end,
                start_ms: sp.start,
                end_ms: sp.end,
                kana: None,
                reading: false,
            }
        })
        .collect();
    if !reading_row.is_empty() {
        // 打點對象是讀音行、照全假名打點時游標也標在這裡（tap-flow §2.1）；行尾標在最後一段的右緣
        let last_kana = s.selection().line.and_then(|(t, l)| {
            let track = s.document().tracks.iter().find(|x| x.id == t)?;
            let line = track.lines.iter().find(|x| x.id == l)?;
            karastella_core::edit::actions::kana_stops(line)
                .len()
                .checked_sub(1)
        });
        for r in s.timeline_reading_spans(t0, t1, show.simultaneous, ctx) {
            let Some(&row) = reading_row.get(&r.track) else {
                continue;
            };
            out.push(Block {
                x: view.x_of(r.start as f64),
                w: ((r.end - r.start) as f64 / view.mpp).max(2.0),
                row,
                text: r.text,
                own: true,
                selected: false,
                focus: sel == Some(r.line)
                    && r.kana.is_some_and(|k| {
                        station == Station::Kana(k) || station == Station::Reading(k)
                    }),
                tail: sel == Some(r.line)
                    && matches!(station, Station::KanaEnd | Station::ReadingEnd)
                    && r.kana.is_some()
                    && r.kana == last_kana,
                quiet: true,
                hit: (r.track, r.line, r.unit),
                drag_left: r.kana.is_some(),
                drag_right: false,
                unit_end: false,
                start_ms: r.start,
                end_ms: r.end,
                kana: r.kana,
                reading: true,
            });
        }
    }
    (out, rows.max(1))
}

/// 換成畫面的方塊；`fonts`：每條軌的歌詞字型（`studio_table::track_families`）。
#[must_use]
pub fn to_ui(b: Block, fonts: &std::collections::HashMap<Id, &'static str>) -> crate::StudioBlock {
    crate::StudioBlock {
        x: b.x as f32,
        w: b.w as f32,
        row: i32::try_from(b.row).unwrap_or(0),
        text: b.text.into(),
        own: b.own,
        selected: b.selected,
        focus: b.focus,
        tail: b.tail,
        quiet: b.quiet,
        drag_left: b.drag_left,
        drag_right: b.drag_right,
        reading: b.reading,
        font: fonts.get(&b.hit.0).copied().unwrap_or("").into(),
    }
}

/// 一個單位的位置：（軌, 行, 第幾個單位）。
pub type UnitAt = (Id, Id, usize);

/// 多段選取每一段蓋到的行（行 → 第一個與最後一個單位；None＝整行）；不是多段時空的。
#[must_use]
pub fn segment_lines(s: &Session) -> Vec<std::collections::HashMap<Id, Option<(usize, usize)>>> {
    if s.tap().is_some() {
        return Vec::new();
    }
    s.segment_spans()
        .map(|(_, segs)| {
            segs.into_iter()
                .map(|lines| lines.into_iter().collect())
                .collect()
        })
        .unwrap_or_default()
}

/// 選取範圍蓋到的行與單位：多段時每一段、一段時那一個範圍；沒有範圍、打點模式中是空的。
fn range_lines(s: &Session) -> Vec<std::collections::HashMap<Id, Option<(usize, usize)>>> {
    let segs = segment_lines(s);
    if !segs.is_empty() || s.tap().is_some() {
        return segs;
    }
    s.range_lines()
        .map(|(_, lines)| vec![lines.into_iter().collect()])
        .unwrap_or_default()
}

fn covers(
    m: &std::collections::HashMap<Id, Option<(usize, usize)>>,
    line: Id,
    unit: Option<usize>,
) -> bool {
    match (m.get(&line), unit) {
        (None, _) => false,
        (Some(None), _) | (Some(Some(_)), None) => true,
        (Some(Some((lo, hi))), Some(u)) => (*lo..=*hi).contains(&u),
    }
}

/// 多段選取每一段在時間軸上的範圍（x, 寬；畫面上的像素），照這一段蓋到的方塊（看得到的）算；看不到的段不畫。
#[must_use]
pub fn segment_bands(s: &Session, blocks: &[Block]) -> Vec<(f64, f64)> {
    segment_lines(s)
        .iter()
        .filter_map(|m| {
            let mut it = blocks
                .iter()
                .filter(|b| !b.reading && covers(m, b.hit.1, b.hit.2))
                .map(|b| (b.x, b.x + b.w));
            let first = it.next()?;
            let (a, z) = it.fold(first, |(a, z), (x0, x1)| (a.min(x0), z.max(x1)));
            Some((a, z - a))
        })
        .collect()
}

/// 列名欄：每一列的名字，順序同 [`blocks`] 的列——軌的第一條子列寫軌名（`studio_table::track_name`），
/// 其他子列空白，讀音列寫「讀音」（Qt 版 timeline.py 的列名）。
#[must_use]
pub fn lane_names(s: &Session, duration_ms: Option<i64>, show: Lanes) -> Vec<String> {
    let ctx = match duration_ms {
        Some(d) => karastella_core::time::TimeContext::with_audio(d),
        None => karastella_core::time::TimeContext::without_audio(s.document()),
    };
    let with_reading: std::collections::BTreeSet<Id> = if show.reading {
        s.timeline_reading_spans(0, i64::from(i32::MAX), true, ctx)
            .into_iter()
            .map(|r| r.track)
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    let mut out = Vec::new();
    for l in s.timeline_lanes(show.simultaneous, show.translation, ctx) {
        out.push(crate::studio_table::track_name(&s.track_label(l.index)));
        for _ in 1..l.sub_rows.max(1) {
            out.push(String::new());
        }
        if with_reading.contains(&l.track) {
            out.push(crate::tc("Timeline", "", "讀音"));
        }
    }
    out
}

/// 列名欄每一列的（軌角色, 軌）（和 [`lane_names`] 同一個順序；讀音列是 None）——右鍵（S24）照它決定給同時歌詞或翻譯的子選單，
/// 「軌 ▸」照它選到那條軌上的行。
#[must_use]
pub fn lane_roles(
    s: &Session,
    duration_ms: Option<i64>,
    show: Lanes,
) -> Vec<Option<(karastella_core::ir::TrackRole, Id)>> {
    let ctx = match duration_ms {
        Some(d) => karastella_core::time::TimeContext::with_audio(d),
        None => karastella_core::time::TimeContext::without_audio(s.document()),
    };
    let with_reading: std::collections::BTreeSet<Id> = if show.reading {
        s.timeline_reading_spans(0, i64::from(i32::MAX), true, ctx)
            .into_iter()
            .map(|r| r.track)
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    let mut out = Vec::new();
    for l in s.timeline_lanes(show.simultaneous, show.translation, ctx) {
        for _ in 0..l.sub_rows.max(1) {
            out.push(Some((l.role, l.track)));
        }
        if with_reading.contains(&l.track) {
            out.push(None);
        }
    }
    out
}

/// 時間軸列名右鍵的「軌 ▸」（S24）要作用的行：`track` 上行頭在 `t_ms` 以前的最後一行，都在後面（或都沒有行頭）時第一行；
/// 軌是空的時 None（Qt 版 `_select_lane_line`）。
#[must_use]
pub fn line_near(s: &Session, track: Id, t_ms: f64) -> Option<Id> {
    let t = s.document().tracks.iter().find(|t| t.id == track)?;
    let first = t.lines.first()?.id;
    Some(
        t.lines
            .iter()
            .rfind(|l| l.start.is_some_and(|m| f64::from(m.get()) <= t_ms))
            .map_or(first, |l| l.id),
    )
}

/// 縮放列的顯示範圍（Qt 版 `range_text`）：一分鐘內寫秒（10 秒內一位小數），以上寫 m:ss。
#[must_use]
pub fn range_text(view: &View, width: f64) -> String {
    let sec = (view.mpp * width / 1000.0).max(0.0);
    if sec < 59.5 {
        let n = if sec < 9.95 {
            format!("{sec:.1}")
        } else {
            format!("{sec:.0}")
        };
        return crate::tf("Timeline", "{0} 秒", &[&n]);
    }
    let whole = sec.round() as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

/// 縮放列打的顯示範圍 → 秒：`3.2`、`3.2 秒`、`3.2s`、`1:30`（全形的數字也收）；看不懂或不是正的回 None。
#[must_use]
pub fn parse_range(text: &str) -> Option<f64> {
    let half: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + u8::try_from(c as u32 - '０' as u32).unwrap_or(0)),
            '．' | ',' | '，' => '.',
            '：' => ':',
            _ => c,
        })
        .collect();
    let end = half
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ':')))
        .unwrap_or(half.len());
    let (number, unit) = half.split_at(end);
    let unit = unit.trim();
    if unit
        .chars()
        .any(|c| c.is_ascii_digit() || c.is_whitespace())
    {
        return None;
    }
    let (min, sec) = match number.split_once(':') {
        Some((m, s)) => (m.parse::<u32>().ok()?, s),
        None => (0, number),
    };
    let sec = f64::from(min) * 60.0 + sec.parse::<f64>().ok()?;
    (sec.is_finite() && sec > 0.0).then_some(sec)
}

/// 拖曳出的選取範圍（Qt 版 `select_band`；studio-ui §3.2 S10、PV-36）：`row`＝列內空白處按下的那一列（`None`＝時間尺、波形，取主軌），
/// 那條軌在 `t_a`～`t_b` 碰到的單位（開始不晚於結尾、結束不早於開頭），照列序與單位序的第一個與最後一個。
/// 讀音列、沒有碰到單位時是 `None`。列的編號和 [`blocks`] 一樣（`show`＝顯示哪些列）。
#[must_use]
pub fn band_select(
    s: &Session,
    duration_ms: Option<i64>,
    show: Lanes,
    row: Option<usize>,
    t_a: f64,
    t_b: f64,
) -> Option<(UnitAt, UnitAt)> {
    use karastella_core::ir::TrackRole;
    let ctx = match duration_ms {
        Some(d) => karastella_core::time::TimeContext::with_audio(d),
        None => karastella_core::time::TimeContext::without_audio(s.document()),
    };
    let lanes = s.timeline_lanes(show.simultaneous, show.translation, ctx);
    let track = match row {
        None => lanes.iter().find(|l| l.role == TrackRole::Main)?.track,
        Some(want) => {
            let with_reading: std::collections::BTreeSet<Id> = if show.reading {
                s.timeline_reading_spans(0, i64::from(i32::MAX), true, ctx)
                    .into_iter()
                    .map(|r| r.track)
                    .collect()
            } else {
                std::collections::BTreeSet::new()
            };
            let mut at = 0;
            let mut found = None;
            for l in &lanes {
                let n = l.sub_rows.max(1);
                if (at..at + n).contains(&want) {
                    found = Some(l.track);
                    break;
                }
                at += n;
                if with_reading.contains(&l.track) {
                    if want == at {
                        return None; // 讀音列不拉範圍
                    }
                    at += 1;
                }
            }
            found?
        }
    };
    let (a, b) = (t_a.min(t_b), t_a.max(t_b));
    let mut hits: Vec<(usize, usize, Id, Id)> = s
        .timeline_spans(
            a.floor() as i64 - 1,
            b.ceil() as i64 + 1,
            show.simultaneous,
            show.translation,
            ctx,
        )
        .into_iter()
        .filter(|sp| sp.track == track && (sp.start as f64) <= b && (sp.end as f64) >= a)
        .filter_map(|sp| {
            Some((
                s.row_of(sp.track, sp.line).unwrap_or(0),
                sp.unit?,
                sp.track,
                sp.line,
            ))
        })
        .collect();
    hits.sort_unstable_by_key(|h| (h.0, h.1));
    let (f, l) = (hits.first()?, hits.last()?);
    Some(((f.2, f.3, f.1), (l.2, l.3, l.1)))
}

/// 波形畫成遮罩（RGBA：有聲音的地方白色不透明，其他透明；顏色由畫面上色）。`gain`：波形再放大幾倍。
#[must_use]
pub fn wave_mask(peaks: &Peaks, view: &View, width: usize, height: usize, gain: f32) -> Vec<u8> {
    let t1 = view.end_ms(width as f64);
    let argb = peaks.render(
        view.start_ms,
        t1,
        width,
        height,
        (0xFFFF_FFFF, 0x0000_0000),
        gain,
    );
    // ARGB32 的小端位元組是 B、G、R、A → RGBA
    let mut out = Vec::with_capacity(argb.len());
    for c in argb.as_chunks::<4>().0 {
        out.extend_from_slice(&[c[2], c[1], c[0], c[3]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S24 的「軌 ▸」選哪一行（Qt 版 `_select_lane_line`）：行頭在那個時間以前的最後一行，都在後面時第一行
    #[test]
    fn line_near_picks_the_last_line_started() {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::plugins::host::{Host, NoCalls};
        use karastella_core::settings::Settings;
        let text = "[00:01.00]一\n[00:05.00]二\n[00:09.00]三\n";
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
        let s = Session::from_opened(opened, text.as_bytes().to_vec());
        let t = &s.document().tracks[0];
        let ids: Vec<Id> = t.lines.iter().map(|l| l.id).collect();
        let track = t.id;
        assert_eq!(line_near(&s, track, 0.0), Some(ids[0]));
        assert_eq!(line_near(&s, track, 5_000.0), Some(ids[1]));
        assert_eq!(line_near(&s, track, 8_999.0), Some(ids[1]));
        assert_eq!(line_near(&s, track, 60_000.0), Some(ids[2]));
        assert_eq!(line_near(&s, Id::new(999_999).expect("id"), 0.0), None);
    }

    #[test]
    fn wave_height_stays_between_one_and_sixteen() {
        assert!(
            (wave_gain(0.0, 1.0) - 1.25).abs() < 1e-9,
            "一開始（沒有值）當作 1 倍"
        );
        assert!(
            (wave_gain(2.0, 0.5) - 2.0 * 1.25_f64.sqrt()).abs() < 1e-9,
            "觸控板照比例"
        );
        assert_eq!(wave_gain(1.0, -3.0), 1.0);
        assert_eq!(wave_gain(10.0, 40.0), WAVE_GAIN_MAX);
    }

    /// 刻度：1 秒＝168 px 時每秒一個大刻度、中間每 0.2 秒一個小刻度，字只寫到秒；放大到不到一秒一格時寫到毫秒
    #[test]
    fn ruler_has_labelled_seconds_and_small_ticks() {
        let v = View {
            start_ms: 500.0,
            mpp: 1000.0 / 168.0,
        };
        let got = ticks(&v, 168.0 * 3.0);
        let labels: Vec<&str> = got
            .iter()
            .map(|t| t.1.as_str())
            .filter(|t| !t.is_empty())
            .collect();
        assert_eq!(labels, ["00:01", "00:02", "00:03"]);
        // 大刻度排在前面；小刻度 0.6～3.4 秒之間每 0.2 秒一個，整秒的不重複
        assert!(got[..3].iter().all(|t| !t.1.is_empty()));
        assert_eq!(got.len() - 3, 12);
        assert!((got[0].0 - 84.0).abs() < 1e-6);
        assert!((got[3].0 - 16.8).abs() < 1e-6);
        // 放大：半秒一格、寫到毫秒
        let v = View {
            start_ms: 0.0,
            mpp: 5.0,
        };
        assert_eq!(ticks(&v, 210.0)[1].1, "00:00.500");
        // 縮小：五分鐘的歌整首看，一小時以上加小時
        let v = View {
            start_ms: 3_600_000.0,
            mpp: 300.0,
        };
        assert_eq!(ticks(&v, 500.0)[0].1, "1:00:00");
    }

    /// 方塊的標示（同 Qt 版）：選到單位＝只有那一塊加框；選到行頭＝第一塊；選到行尾＝最後一塊的右緣；
    /// 選取範圍＝範圍裡的單位。整行不塗滿
    #[test]
    fn only_the_selected_unit_is_marked() {
        use karastella_core::edit::selection::Selection;
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let mut s = crate::studio_table::open(&p, None, None).expect("開得起來");
        let (track, line, units) = {
            let t = &s.document().tracks[0];
            (t.id, t.lines[0].id, t.lines[0].words.len())
        };
        assert!(units >= 2, "樣本第一行要有兩個以上的單位");
        let view = View::default();
        let marks = |s: &Session| {
            let (b, _) = blocks(s, &view, 100_000.0, None, Lanes::ALL);
            let of = |f: fn(&Block) -> bool| {
                b.iter()
                    .filter(|b| !b.reading && f(b))
                    .map(|b| (b.hit.1 == line, b.hit.2))
                    .collect::<Vec<_>>()
            };
            (of(|b| b.focus), of(|b| b.selected), of(|b| b.tail))
        };
        s.select(Selection::at(track, line, Station::Unit(1)));
        assert_eq!(marks(&s), (vec![(true, Some(1))], vec![], vec![]));
        s.select(Selection::at(track, line, Station::Head));
        assert_eq!(marks(&s), (vec![(true, Some(0))], vec![], vec![]));
        s.select(Selection::at(track, line, Station::End));
        assert_eq!(marks(&s), (vec![], vec![], vec![(true, Some(units - 1))]));
        s.select(Selection::at(track, line, Station::Unit(0)));
        s.select_to(Selection::at(track, line, Station::Unit(1)));
        assert_eq!(marks(&s).1, vec![(true, Some(0)), (true, Some(1))]);
        // 讀音列是淡底、主歌詞不是
        let (b, _) = blocks(&s, &view, 100_000.0, None, Lanes::ALL);
        assert!(b.iter().any(|b| b.reading) && b.iter().all(|b| b.quiet == b.reading));
    }

    #[test]
    fn follow_pages_like_qt() {
        let mut v = View::default();
        // 1,000 像素＝10 秒：8.4 秒不翻、8.6 秒翻到播放頭在 10%
        assert!(!v.follow(8_400.0, 1000.0, Some(60_000.0)));
        assert!(v.follow(8_600.0, 1000.0, Some(60_000.0)));
        assert!((v.start_ms - 7_600.0).abs() < 1e-6);
        // 往回跳到左邊外面也翻
        assert!(v.follow(1_000.0, 1000.0, Some(60_000.0)));
        assert!((v.start_ms - 0.0).abs() < 1e-6);
        // 曲尾附近不超過曲長
        assert!(v.follow(59_500.0, 1000.0, Some(60_000.0)));
        assert!((v.start_ms - 50_000.0).abs() < 1e-6);
    }

    /// 拉範圍（S10）：時間尺上拉 1.5～2.2 秒＝第一行「字」（1.4～1.8）到第二行「明」（2.0～2.4；「漢」到 1.4 為止、「日」從 2.4 開始，都不算）；第二行碰到一半也算；沒有單位的空檔不選；讀音列不拉。
    #[test]
    fn band_selects_units_like_qt() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = crate::studio_table::open(&p, None, None).expect("開得起來");
        let ((t0, l0, u0), (t1, l1, u1)) =
            band_select(&s, None, Lanes::ALL, None, 2_200.0, 1_500.0).expect("有單位");
        assert_eq!(t0, t1, "同一條軌");
        assert_eq!(u0, 1, "第一行的「字」");
        assert_ne!(l0, l1);
        assert_eq!(u1, 0, "第二行的「明」");
        assert!(
            band_select(&s, None, Lanes::ALL, None, 90_000.0, 91_000.0).is_none(),
            "空檔"
        );
        // 列 0＝主軌、列 1＝主軌的讀音列（這份樣本有讀音）
        assert!(band_select(&s, None, Lanes::ALL, Some(0), 1_500.0, 2_200.0).is_some());
        assert!(
            band_select(&s, None, Lanes::ALL, Some(1), 1_500.0, 2_200.0).is_none(),
            "讀音列"
        );
    }

    #[test]
    fn zoom_keeps_point_under_mouse() {
        let mut v = View {
            start_ms: 5_000.0,
            mpp: 10.0,
        };
        let at = v.ms_of(300.0);
        assert_eq!(v.zoom_by(ZOOM_STEP, 300.0, 1000.0, None), None);
        assert!((v.ms_of(300.0) - at).abs() < 1e-6);
        assert!((v.mpp - 10.0 / ZOOM_STEP).abs() < 1e-9);
        for _ in 0..40 {
            v.zoom_by(ZOOM_STEP, 0.0, 1000.0, None);
        }
        // 最細：1 秒佔滿整個寬；再放大就說已經到底
        assert!((v.mpp - 1.0).abs() < 1e-9);
        assert_eq!(v.zoom_by(ZOOM_STEP, 0.0, 1000.0, None), Some(true));
        // 最粗：整首符合視窗
        for _ in 0..40 {
            v.zoom_by(1.0 / ZOOM_STEP, 0.0, 1000.0, Some(200_000.0));
        }
        assert!((v.mpp - 200.0).abs() < 1e-9 && v.start_ms.abs() < 1e-9);
        assert_eq!(
            v.zoom_by(1.0 / ZOOM_STEP, 0.0, 1000.0, Some(200_000.0)),
            Some(false)
        );
    }

    #[test]
    fn slider_covers_the_whole_range_and_the_range_field_reads_what_it_shows() {
        let r = mpp_range(1000.0, Some(200_000.0));
        assert!((r.0 - 1.0).abs() < 1e-9 && (r.1 - 200.0).abs() < 1e-9);
        assert!(slider_of(200.0, r).abs() < 1e-9);
        assert!((slider_of(1.0, r) - 1.0).abs() < 1e-9);
        for at in [0.0, 0.25, 0.5, 0.75, 1.0] {
            assert!((slider_of(mpp_of_slider(at, r), r) - at).abs() < 1e-9);
        }
        // 比一秒還短的檔：最細與最粗一樣，滑桿停在頭
        let short = mpp_range(1000.0, Some(400.0));
        assert!((short.0 - short.1).abs() < 1e-9);
        assert!(slider_of(5.0, short).abs() < 1e-9);
        for (text, want) in [
            ("3.2", Some(3.2)),
            ("3.2 秒", Some(3.2)),
            ("3.2s", Some(3.2)),
            ("1:30", Some(90.0)),
            ("１：３０", Some(90.0)),
            ("2,5", Some(2.5)),
            ("", None),
            ("0", None),
            ("abc", None),
            ("1:", None),
            ("3 4", None),
            ("-3", None),
        ] {
            assert_eq!(parse_range(text), want, "{text:?}");
        }
    }

    /// 雙指縮放（PV-442）：手指中間那一點的時間不動；捏兩倍＝每像素的毫秒減半；壞的倍率不動；到上限為止。
    #[test]
    fn pinch_zoom_keeps_point_between_fingers() {
        let mut v = View {
            start_ms: 5_000.0,
            mpp: 10.0,
        };
        let at = v.ms_of(400.0);
        v.zoom_by(2.0, 400.0, 1000.0, None);
        assert!((v.ms_of(400.0) - at).abs() < 1e-6);
        assert!((v.mpp - 5.0).abs() < 1e-9);
        v.zoom_by(0.5, 400.0, 1000.0, None);
        assert!((v.mpp - 10.0).abs() < 1e-9);
        let before = v;
        v.zoom_by(0.0, 400.0, 1000.0, None);
        v.zoom_by(f64::NAN, 400.0, 1000.0, None);
        assert!((v.mpp - before.mpp).abs() < 1e-12 && (v.start_ms - before.start_ms).abs() < 1e-9);
        v.zoom_by(1e9, 0.0, 1000.0, None);
        assert!((v.mpp - 1.0).abs() < 1e-9);
    }

    /// 有讀音的主軌下面多一列讀音；讀音方塊帶著照全假名打點的站，左緣可以拖；關掉讀音列時沒有。
    #[test]
    fn reading_row_under_main() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
        let s = crate::studio_table::open(&p, None, None).expect("開得起來");
        let v = View::default();
        let (b, rows) = blocks(&s, &v, 1000.0, Some(10_000), Lanes::ALL);
        assert_eq!(rows, 2, "主軌一列＋讀音一列");
        let kanji = b
            .iter()
            .find(|x| x.reading && x.text == "かんじ")
            .expect("「かんじ」的讀音方塊");
        assert_eq!(kanji.row, 1);
        assert_eq!(kanji.kana, Some(0));
        assert!(kanji.drag_left && !kanji.drag_right);
        assert_eq!(kanji.start_ms, 1_000);
        let (b2, rows2) = blocks(
            &s,
            &v,
            1000.0,
            Some(10_000),
            Lanes {
                reading: false,
                ..Lanes::ALL
            },
        );
        assert_eq!(rows2, 1);
        assert!(b2.iter().all(|x| !x.reading));
    }

    #[test]
    fn ticks_at_the_default_zoom() {
        let v = View {
            start_ms: 1_234.0,
            mpp: DEFAULT_MPP,
        };
        let t = ticks(&v, 1000.0);
        // 每像素 10 ms：1 秒一個大刻度（100 像素），中間每 0.2 秒一個小刻度（1.4～11.2 秒，整秒的不重複）
        assert_eq!(t[0].1, "00:02");
        assert!((t[1].0 - t[0].0 - 100.0).abs() < 1e-6);
        assert_eq!(t.iter().filter(|x| !x.1.is_empty()).count(), 10);
        assert_eq!(t.len(), 10 + 40);
    }
}
