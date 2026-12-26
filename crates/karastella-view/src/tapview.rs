//! 打點頁（快速打點；docs/design/quick-tap.md §1）畫什麼、排在哪裡：游標所在那條軌的每一行、每個字有沒有時間、游標框哪裡，
//! 以及歌詞帶各列的位置與切列。兩個編輯器與手機共用；只算、不畫，字寬用估的（畫的時候照實際的字寬排）。

use karastella_core::edit::actions::{ReadingStop, kana_stops, reading_pieces_of, reading_stops};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{ChangeSet, Session, TapRefusal, TapTarget};
use karastella_core::ir::{Id, Line, ReadingTiming, Track};

/// 讀音的一段（單位上面的小字）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegView {
    pub text: String,
    /// 已有時間（第一段：單位有時間就算）
    pub timed: bool,
    /// 游標在這一段（讀音行、假名打點）
    pub cursor: bool,
}

/// 畫面上的一個單位。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitView {
    pub text: String,
    /// 已有時間（第一個單位：自己或行頭有時間）
    pub timed: bool,
    /// 游標在這個單位（逐字的起點；假名打點時沒有讀音的字）
    pub cursor: bool,
    /// 第一份讀音的各段（還沒分段的整份一段；沒有讀音時空的）
    pub ruby: Vec<SegView>,
    /// 起點的時間（毫秒；第一個單位沒有自己的時用行頭的）
    pub time: Option<i64>,
}

/// 畫面上的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineView {
    /// 第幾行（從 1 起；照軌裡的順序）
    pub no: usize,
    pub units: Vec<UnitView>,
    /// 游標在行頭
    pub head_cursor: bool,
    /// 游標在行尾
    pub end_cursor: bool,
    /// 行尾有時間
    pub end_timed: bool,
    /// 游標所在的行
    pub current: bool,
    /// 行頭的時間（毫秒；沒有行頭時用第一個單位的）
    pub start: Option<i64>,
}

/// 畫面上的一列（長的行照畫面寬度切成好幾列）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    /// 第幾行（[`Tapper::view`] 的索引；點字時交回去）
    pub line: usize,
    /// 這一列的第一個單位是那一行的第幾個
    pub first: usize,
    /// 行號（從 1 起）；只有那一行的第一列畫
    pub no: usize,
    /// 那一行的第一列（畫行號與行頭的站）
    pub first_row: bool,
    /// 那一行的最後一列（畫行尾的站）
    pub last_row: bool,
    pub units: Vec<UnitView>,
    pub head_cursor: bool,
    pub end_cursor: bool,
    pub end_timed: bool,
    /// 游標所在的行（每一列都標底色）
    pub current: bool,
    pub start: Option<i64>,
}

/// 一列的字多大、放得下多寬（邏輯像素；和 ui/tapping.slint 的排法一致）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// 本文
    pub text: f32,
    /// 讀音；0＝不畫
    pub ruby: f32,
    /// 一個單位除了字以外的寬（左右留白加上和下一個的間距）
    pub pad: f32,
    /// 一個單位至少多寬（下面寫得下時間）
    pub least: f32,
    /// 這一列給單位用的寬
    pub room: f32,
}

/// 陽春版的清單：每一行都一樣大。
fn plain_look(room: f32) -> Look {
    Look {
        text: 28.0,
        ruby: 16.0,
        pad: 14.0,
        least: 0.0,
        room: room.max(120.0),
    }
}

/// 字的估計寬度（邏輯像素）：全形（中日韓、假名、全形符號）一個字寬、其他 0.6 個字寬。
fn est_width(text: &str, px: f32) -> f32 {
    text.chars()
        .map(|c| {
            let u = c as u32;
            let wide = (0x1100..=0x115F).contains(&u)
                || (0x2E80..=0xA4CF).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0xF900..=0xFAFF).contains(&u)
                || (0xFE30..=0xFE4F).contains(&u)
                || (0xFF00..=0xFF60).contains(&u)
                || (0xFFE0..=0xFFE6).contains(&u)
                || (0x1F000..=0x1FAFF).contains(&u)
                || (0x20000..=0x3FFFD).contains(&u);
            if wide { px } else { px * 0.6 }
        })
        .sum()
}

/// 一個單位在畫面上大約多寬。
fn unit_width(u: &UnitView, look: Look) -> f32 {
    let text = est_width(&u.text, look.text);
    let ruby: f32 = if look.ruby > 0.0 {
        u.ruby
            .iter()
            .map(|s| est_width(&s.text, look.ruby) + 5.0)
            .sum()
    } else {
        0.0
    };
    (text.max(ruby) + look.pad).max(look.least)
}

/// 一個比整列還寬的單位（例：逐行同步的歌詞，一行就是一個單位）照估計寬度切成幾段，每段不超過那一列的寬
/// （左右留白照 [`unit_width`]）。只是畫面上的分段，不改資料。拉丁字母等有空白的，盡量在空白後面切；
/// 不在結合符號、ZWJ 之類的前後切。每段至少一個字（一個字就比整列寬時照樣放）。
fn split_wide(text: &str, look: Look) -> Vec<String> {
    let limit = (look.room - look.pad).max(look.text);
    // 照看起來的一個字切：濁點、國旗、合起來的表情、南亞文字的組合都不分開
    let parts: Vec<&str> = karastella_core::chars::graphemes(text).collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < parts.len() {
        let mut w = 0.0;
        let mut end = start;
        // 能放進去的最遠處（至少一個字）
        while end < parts.len() {
            let cw = est_width(parts[end], look.text).min(look.text * 2.0);
            if end > start && w + cw > limit {
                break;
            }
            w += cw;
            end += 1;
        }
        // 有空白的話，在這一段裡最後一個空白後面切（整段只有一個字時不管）
        if end < parts.len()
            && let Some(sp) = (start + 1..end).rev().find(|&i| parts[i - 1] == " ")
        {
            end = sp;
        }
        out.push(parts[start..end].concat());
        start = end;
    }
    out
}

/// 把各行照可用寬度（給單位用的寬，邏輯像素）切成好幾列；回傳各列與游標所在的那一列（整首打完、沒有目前的行時沒有）。
/// 單一個單位比整列還寬時（[`split_wide`]），把它的字切成幾段、每段一列：前面幾段各自一列（那一列的 `first`
/// 就是這個單位，點哪一段都是它），最後一段後面接著排下一個單位（索引照 `first`＋位置剛好對得上）。
/// 讀音放在第一段上面；游標、有沒有時間每一段都照原單位。
pub fn wrap(lines: Vec<LineView>, avail: f32) -> (Vec<RowView>, Option<usize>) {
    wrap_by(lines, |_, _| plain_look(avail))
}

/// 同 [`wrap`]，每一行的字級與寬自己定（第幾行、那一行）。
fn wrap_by(
    lines: Vec<LineView>,
    look_of: impl Fn(usize, &LineView) -> Look,
) -> (Vec<RowView>, Option<usize>) {
    let mut rows = Vec::new();
    let mut cursor_row = None;
    let mut current_row = None;
    for (li, l) in lines.into_iter().enumerate() {
        let look = look_of(li, &l);
        let avail = look.room;
        let mut chunks: Vec<(usize, Vec<UnitView>)> = Vec::new();
        let mut cur: Vec<UnitView> = Vec::new();
        let mut first = 0;
        let mut w = 0.0;
        for (k, u) in l.units.into_iter().enumerate() {
            let uw = unit_width(&u, look);
            if uw > avail && u.text.chars().count() > 1 {
                // 太寬的單位：前面排著的先收成一列，再一段一列
                if !cur.is_empty() {
                    chunks.push((first, std::mem::take(&mut cur)));
                }
                let pieces = split_wide(&u.text, look);
                let n = pieces.len();
                for (pi, text) in pieces.into_iter().enumerate() {
                    let piece = UnitView {
                        text,
                        timed: u.timed,
                        cursor: u.cursor,
                        ruby: if pi == 0 { u.ruby.clone() } else { Vec::new() },
                        time: if pi == 0 { u.time } else { None },
                    };
                    if pi + 1 < n {
                        chunks.push((k, vec![piece]));
                    } else {
                        first = k;
                        w = unit_width(&piece, look);
                        cur.push(piece);
                    }
                }
                continue;
            }
            if !cur.is_empty() && w + uw > avail {
                chunks.push((first, std::mem::take(&mut cur)));
                first = k;
                w = 0.0;
            }
            w += uw;
            cur.push(u);
        }
        if !cur.is_empty() || chunks.is_empty() {
            chunks.push((first, cur));
        }
        let last = chunks.len() - 1;
        for (ci, (first, units)) in chunks.into_iter().enumerate() {
            let has_cursor = units
                .iter()
                .any(|u| u.cursor || u.ruby.iter().any(|s| s.cursor))
                || (ci == 0 && l.head_cursor)
                || (ci == last && l.end_cursor);
            // 一個單位切成好幾段時每一段都有游標：算第一段，捲過去才看得到開頭
            if has_cursor && cursor_row.is_none() {
                cursor_row = Some(rows.len());
            }
            if l.current && current_row.is_none() {
                current_row = Some(rows.len());
            }
            rows.push(RowView {
                line: li,
                first,
                no: l.no,
                first_row: ci == 0,
                last_row: ci == last,
                units,
                head_cursor: ci == 0 && l.head_cursor,
                end_cursor: ci == last && l.end_cursor,
                end_timed: l.end_timed,
                current: l.current,
                start: l.start,
            });
        }
    }
    (rows, cursor_row.or(current_row))
}

/// 快速打點的歌詞帶（quick-tap §1）裡，一列是哪一種。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 目前這一行：大字、讀音、時間，外面有框
    Current,
    /// 下一行：中字
    Next,
    /// 前面的行：小字、淡
    Before,
    /// 再下面的行：小字
    After,
}

/// 歌詞帶的一列：內容、哪一種、位置與高。
#[derive(Clone, Debug, PartialEq)]
pub struct BandRow {
    pub row: RowView,
    pub kind: Kind,
    pub y: f32,
    pub h: f32,
}

/// 歌詞帶：各列與目前這一行的框（邏輯像素，從第一列的上面算起）。
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub rows: Vec<BandRow>,
    /// 目前這一行的框：位置、高（沒有目前的行時高是 0、位置在最後幾行）
    pub frame: (f32, f32),
    /// 游標所在的那一列：位置、高
    pub cursor: (f32, f32),
    /// 游標在第幾列（整首打完時沒有）
    pub cursor_row: Option<usize>,
    pub height: f32,
}

/// 歌詞帶停在哪裡（[`Band::follow`]）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// 各列在畫面上的位置＝`y − offset`
    pub offset: f32,
    /// 可以捲開多遠：（往下看，負的；往上看，正的）
    pub scroll: (f32, f32),
}

impl Band {
    /// 畫面高 `height`、字級倍率 `s` 時停在哪裡：目前這一行的框固定在上面三分之一的同一個位置（眼睛不必跟著找），
    /// 上面至少露出前一行；這一行切成很多列、游標那一列在畫面外時再往下捲到看得到。和 ui/tapping.slint 的 `TapBand` 同一個算法。
    #[must_use]
    pub fn follow(&self, height: f32, s: f32) -> Spot {
        let small = band_small(s);
        let top = ((height / 3.0 - 75.0 * s) / small).floor().max(1.0) * small + 8.0;
        let more = (top + self.cursor.0 + self.cursor.1 + 8.0 - self.frame.0 - height).max(0.0);
        let content = top + self.height + (height - self.frame.1).max(0.0);
        let most = (content - height).max(0.0);
        let down = (self.frame.0 + more).min(most);
        Spot {
            offset: down - top,
            scroll: (down - most, down),
        }
    }
}

/// 歌詞帶的字級倍率：平板與一般螢幕照短邊放大縮小，手機不小於 0.75 倍。
#[must_use]
pub fn band_scale(w: f32, h: f32) -> f32 {
    (w.min(h) / 800.0).clamp(0.75, 1.75)
}

/// 歌詞帶左右的留白（窄的畫面少留；ui/tapping.slint 用同一個值）。
#[must_use]
pub fn band_margin(w: f32) -> f32 {
    if w < 600.0 {
        8.0
    } else if w < 1000.0 {
        24.0
    } else {
        48.0
    }
}

/// 小字那幾列的高（手指點得到）。
#[must_use]
pub fn band_small(s: f32) -> f32 {
    (40.0 * s).max(40.0)
}

/// 排歌詞帶：`w`＝畫面的寬、`s`＝字級倍率（[`band_scale`]）。數字和 ui/tapping.slint 的 `TapBand` 一致：
/// 行號 32、行頭的站 8、行尾的站 22、間距 6、框裡左右 20（都乘倍率）。
#[must_use]
pub fn band(lines: Vec<LineView>, w: f32, s: f32) -> Band {
    let room = w - 2.0 * band_margin(w);
    let big = Look {
        text: 44.0 * s,
        ruby: 20.0 * s,
        pad: 26.0 * s,
        least: 70.0 * s,
        room: (room - (20.0 + 32.0 + 6.0 + 8.0 + 6.0 + 22.0 + 20.0) * s).max(120.0),
    };
    // 其他行只寫字（後面可能接時間）
    let line = |text: f32| Look {
        text: text * s,
        ruby: 0.0,
        pad: 0.0,
        least: 0.0,
        room: (room - (20.0 + 32.0 + 6.0 + 100.0) * s).max(120.0),
    };
    let current = lines.iter().position(|l| l.current);
    let kind = |i: usize| match current {
        Some(c) if i == c => Kind::Current,
        Some(c) if i == c + 1 => Kind::Next,
        Some(c) if i > c => Kind::After,
        _ => Kind::Before,
    };
    let (rows, cursor_row) = wrap_by(lines, |i, _| match kind(i) {
        Kind::Current => big,
        Kind::Next => line(30.0),
        Kind::Before | Kind::After => line(22.0),
    });
    let mut out = Vec::with_capacity(rows.len());
    let mut frame = None;
    let mut y = 0.0;
    for row in rows {
        let kind = kind(row.line);
        if kind == Kind::Current && frame.is_none() {
            y += 10.0 * s;
            frame = Some((y, 0.0));
            y += 16.0 * s;
        }
        let h = match kind {
            Kind::Current => 118.0 * s,
            Kind::Next => (52.0 * s).max(40.0),
            Kind::Before | Kind::After => band_small(s),
        };
        let last = kind == Kind::Current && row.last_row;
        out.push(BandRow { row, kind, y, h });
        y += h;
        if last && let Some(f) = frame.as_mut() {
            y += 16.0 * s;
            f.1 = y - f.0;
            y += 10.0 * s;
        }
    }
    let end = (y - 2.0 * band_small(s)).max(0.0);
    let cursor = cursor_row
        .and_then(|i| out.get(i))
        .map_or((end, 0.0), |r| (r.y, r.h));
    Band {
        rows: out,
        frame: frame.unwrap_or((end, 0.0)),
        cursor,
        cursor_row,
        height: y,
    }
}

/// 毫秒寫成 `m:ss.cc`（打點頁每個字下面；進位同 [`time_text`]）。
pub fn unit_time(ms: i64) -> String {
    let ms = (ms.max(0) + 5) / 10 * 10;
    format!(
        "{}:{:02}.{:02}",
        ms / 60_000,
        ms / 1000 % 60,
        ms % 1000 / 10
    )
}

/// 頂列的時間：現在到十分之一秒、全長到秒（`0:42.3 / 4:00`）。
pub fn clock_text(now: i64, all: i64) -> String {
    let (now, all) = (now.max(0), (all.max(0) + 500) / 1000);
    format!(
        "{}:{:02}.{} / {}:{:02}",
        now / 60_000,
        now / 1000 % 60,
        now % 1000 / 100,
        all / 60,
        all % 60
    )
}

/// 第 k 個單位上面畫哪幾份讀音（第幾份, 讀音）：各蓋不同的字時（還沒切開的單位）照字的順序全部畫；蓋到同樣的字時只畫一份——
/// 游標在第 r 份就畫那一份（第二份以後也看得到游標在哪一段），其他時候畫第一份。
fn readings_shown(
    w: &karastella_core::ir::Word,
    k: usize,
    cursor: Option<(usize, usize, Option<usize>)>,
) -> Vec<(usize, &karastella_core::ir::Reading)> {
    let mut all: Vec<_> = w.readings.iter().enumerate().collect();
    all.sort_by_key(|(_, r)| r.base.map_or(0, |b| b.from));
    let apart = all
        .windows(2)
        .all(|p| matches!((p[0].1.base, p[1].1.base), (Some(a), Some(b)) if a.to <= b.from));
    if apart {
        return all;
    }
    let at = cursor
        .filter(|(cw, r, _)| *cw == k && *r < w.readings.len())
        .map_or(0, |(_, r, _)| r);
    all.into_iter().filter(|(i, _)| *i == at).collect()
}

/// 游標在哪裡：（單位, （單位, 第幾份讀音, 第幾段〔None＝整份〕））。
type CursorAt = (Option<usize>, Option<(usize, usize, Option<usize>)>);

fn cursor_of(line: &Line, st: Station) -> CursorAt {
    let of_stop = |s: &ReadingStop| -> CursorAt {
        match *s {
            // 第 r 份讀音的某一段：畫面在那個字上面畫第 r 份、框那一段（第二份以後也是）
            ReadingStop::Segment { w, r, s } => (None, Some((w, r, Some(s)))),
            // 還沒分段的讀音：框會停的那一站（有樁照樁、一份一站時就是整份）
            ReadingStop::Piece { w, r, p } => (None, Some((w, r, Some(p)))),
            // 沒有讀音蓋到的字：框那個單位
            ReadingStop::Bare { w, .. } => (Some(w), None),
            ReadingStop::LooseSegment { .. } | ReadingStop::LoosePiece { .. } => (None, None),
        }
    };
    match st {
        Station::Unit(k) => (Some(k), None),
        Station::Reading(k) => reading_stops(line).get(k).map_or((None, None), of_stop),
        Station::Kana(k) => kana_stops(line).get(k).map_or((None, None), of_stop),
        _ => (None, None),
    }
}

/// 打點頁顯示的軌：游標所在的那一條；沒有游標時是主軌。
fn tap_track(session: &Session) -> Option<&Track> {
    let doc = session.document();
    let id = session
        .selection()
        .line
        .map(|(t, _)| t)
        .or_else(|| doc.main_track().map(|t| t.id))?;
    doc.tracks.iter().find(|t| t.id == id)
}

/// 畫面資料：游標所在那條軌的每一行（有單位的行），與游標所在行的索引。
#[must_use]
pub fn lines(session: &Session) -> (Vec<LineView>, usize) {
    let sel = session.selection();
    let at_end = session.tap().is_some_and(|t| t.at_end);
    let Some(track) = tap_track(session) else {
        return (Vec::new(), 0);
    };
    session.sync_stakes();
    // 畫面上的時間一律是套用全曲偏移後的（聽到的時間；和狀態列一致）
    let off = karastella_core::time::offset_of(session.document());
    let mut out = Vec::new();
    let mut current = 0;
    for (i, l) in track.lines.iter().enumerate() {
        if l.words.is_empty() {
            continue;
        }
        let here = !at_end && sel.line.is_some_and(|(_, id)| id == l.id);
        let (cursor_unit, cursor_ruby) = if here {
            cursor_of(l, sel.station)
        } else {
            (None, None)
        };
        // 打點對象是讀音、假名時，還沒分段的讀音照站分開畫；其他對象一份畫成一整段
        let by_stop = match session.tap().map(|t| t.target) {
            Some(TapTarget::Kana) => true,
            Some(TapTarget::Reading) => l.reading_timing == ReadingTiming::Independent,
            _ => here && matches!(sel.station, Station::Reading(_) | Station::Kana(_)),
        };
        let units = l
            .words
            .iter()
            .enumerate()
            .map(|(k, w)| {
                let timed = w.start.is_some() || (k == 0 && l.start.is_some());
                let mut ruby = Vec::new();
                for (r, rd) in readings_shown(w, k, cursor_ruby) {
                    let on = |s: usize| {
                        cursor_ruby.is_some_and(|(cw, cr, cs)| {
                            cw == k && cr == r && cs.is_none_or(|cs| cs == s)
                        })
                    };
                    // 從單位的第一個字開始的讀音，第一段的時間就是單位的
                    let first = timed && rd.base.is_none_or(|b| b.from == 0);
                    if rd.segments.is_empty() && by_stop {
                        // 照會停的站畫：游標框的就是下一下會蓋的那一段；第一段跟著單位，後面的還沒打
                        let parts = reading_pieces_of(w.id, r, &rd.text);
                        ruby.extend(parts.into_iter().enumerate().map(|(i, text)| SegView {
                            text,
                            timed: i == 0 && first,
                            cursor: on(i),
                        }));
                    } else if rd.segments.is_empty() {
                        ruby.push(SegView {
                            text: rd.text.clone(),
                            timed: first,
                            cursor: on(0),
                        });
                    }
                    ruby.extend(rd.segments.iter().enumerate().map(|(i, s)| SegView {
                        text: s.text.clone(),
                        timed: s.start.is_some() || (i == 0 && first),
                        cursor: on(i),
                    }));
                }
                UnitView {
                    text: w.text.clone(),
                    timed,
                    cursor: cursor_unit == Some(k),
                    ruby,
                    time: w
                        .start
                        .or(if k == 0 { l.start } else { None })
                        .map(|t| i64::from(t.get()) + off),
                }
            })
            .collect();
        if here {
            current = out.len();
        }
        out.push(LineView {
            no: i + 1,
            units,
            head_cursor: here && sel.station == Station::Head,
            end_cursor: here
                && matches!(
                    sel.station,
                    Station::End | Station::ReadingEnd | Station::KanaEnd
                ),
            end_timed: l.end.is_some(),
            current: here,
            start: l
                .start
                .or_else(|| l.words.first().and_then(|w| w.start))
                .map(|t| i64::from(t.get()) + off),
        });
    }
    (out, current)
}

/// 畫面上第 `index` 行（[`lines`] 的索引）是哪一條軌的哪一行。
#[must_use]
pub fn line_at(session: &Session, index: usize) -> Option<(Id, Id)> {
    let track = tap_track(session)?;
    let line = track
        .lines
        .iter()
        .filter(|l| !l.words.is_empty())
        .nth(index)?;
    Some((track.id, line.id))
}

/// 「這一行重來」（quick-tap §1）：清掉這一行要重打的時間（照打點對象：主行、讀音或兩邊；一步復原），打點游標回到那一行的
/// 第一站。使用者明確按下才做（既有時間標籤是刻意編的，不會自動清）。回變更集與有沒有清掉東西。
pub fn restart_line(
    session: &mut Session,
    track: Id,
    line: Id,
) -> Result<(ChangeSet, bool), TapRefusal> {
    let cleared = session.tap_restart_line(track, line)?;
    let mut cs = session.tap_click(Selection::at(track, line, Station::Unit(0)))?;
    let any = cleared.is_some();
    if let Some(c) = cleared {
        cs.lines = c.lines;
        cs.reordered |= c.reordered;
    }
    Ok((cs, any))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn unit(text: &str, cursor: bool) -> UnitView {
        UnitView {
            text: text.into(),
            timed: false,
            cursor,
            ruby: Vec::new(),
            time: None,
        }
    }

    fn line_of(units: Vec<UnitView>) -> LineView {
        LineView {
            no: 1,
            units,
            head_cursor: false,
            end_cursor: false,
            end_timed: false,
            current: true,
            start: None,
        }
    }

    /// 「這一行重來」之後，讀音照原本切的幾段畫、只框下一下會蓋的那一段；復原之後游標回到按之前的地方。
    #[test]
    fn a_restarted_reading_keeps_its_pieces() {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::edit::session::TapTarget;
        use karastella_core::plugins::host::{Host, NoCalls};
        let lrc = "[00:01:00]漢字[00:02:00]の[00:03:00]\n@Ruby1=漢字,か[00:00:30]ん[00:00:60]じ\n";
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let req = OpenRequest {
            bytes: lrc.as_bytes().to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        };
        let opened =
            open_lyrics(&host, &karastella_core::settings::Settings::default(), &req).unwrap();
        let mut s = Session::from_opened(opened, lrc.as_bytes().to_vec());
        s.tap_set_whole_readings(true);
        s.tap_enter(TapTarget::Kana, true).unwrap();
        let ruby = |s: &Session| -> Vec<(String, bool, bool)> {
            let (l, _) = lines(s);
            let r = &l[0].units[0].ruby;
            r.iter()
                .map(|x| (x.text.clone(), x.timed, x.cursor))
                .collect()
        };
        let texts = |s: &Session| -> Vec<String> { ruby(s).into_iter().map(|x| x.0).collect() };
        assert_eq!(texts(&s), ["か", "ん", "じ"]);
        let (t, l) = line_at(&s, 0).unwrap();
        let cursor = s.selection();
        restart_line(&mut s, t, l).unwrap();
        let want = |k: usize| -> Vec<(String, bool, bool)> {
            let parts = ["か", "ん", "じ"].into_iter().enumerate();
            parts.map(|(i, x)| (x.to_string(), i < k, i == k)).collect()
        };
        assert_eq!(ruby(&s), want(0), "只框下一下會蓋的那一段");
        for (k, ms) in [(1, 1_000), (2, 1_300)] {
            s.tap_stamp(ms, true).unwrap();
            assert_eq!(ruby(&s), want(k));
        }
        for _ in 0..3 {
            s.undo().unwrap();
        }
        assert_eq!(s.selection(), cursor, "復原之後游標回到按之前的地方");
        assert!(ruby(&s).iter().all(|x| x.1), "時間都回來了");
    }

    /// 歌詞帶：每一列都放得進畫面（估的字級和畫的不一樣大時，長的行右邊幾個字會在畫面外）；
    /// 各列一列接一列不重疊；框剛好圍住目前這一行的每一列；游標那一列在框裡。
    #[test]
    fn band_rows_fit_and_the_frame_covers_the_current_line() {
        for (w, h) in [
            (360.0, 780.0),
            (412.0, 915.0),
            (800.0, 1280.0),
            (1280.0, 800.0),
            (1920.0, 1080.0),
        ] {
            let s = band_scale(w, h);
            let mut lines = Vec::new();
            for i in 0..5 {
                let mut units: Vec<UnitView> =
                    "あいうえおかきくけこさしすせそたちつてと\u{3099}なにぬねの"
                        .chars()
                        .map(|c| unit(&c.to_string(), false))
                        .collect();
                units.push(unit("extraordinary ", false));
                units.push(unit(&"長".repeat(60), i == 2));
                units.push(unit("い", false));
                let mut l = line_of(units);
                l.no = i + 1;
                l.current = i == 2;
                lines.push(l);
            }
            let b = band(lines, w, s);
            let mut y = 0.0_f32;
            for r in &b.rows {
                assert!(r.y >= y - 0.01, "{w}×{h} 疊到上一列");
                y = r.y + r.h;
                let inner = w - 2.0 * band_margin(w);
                let used: f32 = if r.kind == Kind::Current {
                    let each: f32 = r
                        .row
                        .units
                        .iter()
                        .map(|u| (est_width(&u.text, 44.0 * s) + 26.0 * s).max(70.0 * s))
                        .sum();
                    each + (20.0 + 32.0 + 6.0 + 8.0 + 6.0 + 22.0) * s
                } else {
                    let text = if r.kind == Kind::Next { 30.0 } else { 22.0 };
                    let each: f32 = r
                        .row
                        .units
                        .iter()
                        .map(|u| est_width(&u.text, text * s))
                        .sum();
                    each + (20.0 + 32.0 + 6.0) * s
                };
                assert!(
                    used <= inner + 0.5,
                    "{w}×{h} {:?} 寬 {used}＞{inner}",
                    r.kind
                );
            }
            let cur: Vec<&BandRow> = b.rows.iter().filter(|r| r.kind == Kind::Current).collect();
            assert!(cur.len() > 1, "長的行切成好幾列");
            let (fy, fh) = b.frame;
            assert!(cur[0].y > fy && cur[cur.len() - 1].y + cur[0].h < fy + fh);
            assert!(b.cursor.0 >= fy && b.cursor.0 + b.cursor.1 <= fy + fh);
            assert!(b.height >= y);
            assert_eq!(
                b.rows
                    .iter()
                    .filter(|r| r.kind == Kind::Next)
                    .map(|r| r.row.line)
                    .max(),
                Some(3)
            );
        }
    }

    /// 目前這一行停在固定的位置：第幾行都一樣；切成很多列、游標在畫面外時再往下捲；捲開的範圍不超出頭尾。
    #[test]
    fn the_current_line_stays_at_the_same_height() {
        let make = |cur: usize, long: bool| {
            let lines: Vec<LineView> = (0..30)
                .map(|i| {
                    let n = if long && i == cur { 200 } else { 6 };
                    let mut l =
                        line_of((0..n).map(|k| unit("あ", i == cur && k == n - 1)).collect());
                    l.no = i + 1;
                    l.current = i == cur;
                    l
                })
                .collect();
            band(lines, 1280.0, 1.0)
        };
        let h = 500.0;
        for cur in [0, 1, 7, 29] {
            let b = make(cur, false);
            let s = b.follow(h, 1.0);
            let y = b.frame.0 - s.offset;
            let want = make(7, false);
            let same = want.frame.0 - want.follow(h, 1.0).offset;
            // 第一行上面只有一點留白，其他行一律停在同一個高度
            assert!((y - same).abs() < 0.01, "第 {cur} 行停在 {y}，不是 {same}");
            assert!(y > band_small(1.0), "上面看得到前一行");
            assert!(s.scroll.0 <= 0.0 && s.scroll.1 >= 0.0);
        }
        let b = make(7, true);
        let s = b.follow(h, 1.0);
        assert!(b.frame.1 > h, "這一行比畫面高");
        let bottom = b.cursor.0 + b.cursor.1 - s.offset;
        assert!(bottom <= h, "游標那一列看得到：{bottom}");
    }

    /// 打到底（沒有目前的行）：沒有框，位置停在最後幾行。
    #[test]
    fn band_without_a_current_line_stays_at_the_end() {
        let lines: Vec<LineView> = (0..10)
            .map(|_| {
                let mut l = line_of(vec![unit("あ", false)]);
                l.current = false;
                l
            })
            .collect();
        let b = band(lines, 1280.0, 1.0);
        assert!(b.frame.1.abs() < f32::EPSILON);
        assert_eq!(
            b.cursor_row, None,
            "沒有目前的行：這一行重來、下一行都沒有對象"
        );
        assert!(b.rows.iter().all(|r| r.kind == Kind::Before));
        assert!((b.frame.0 - (b.height - 80.0)).abs() < 0.01);
    }

    #[test]
    fn band_scale_follows_the_short_side() {
        assert!((band_scale(1280.0, 800.0) - 1.0).abs() < 1e-6);
        assert!((band_scale(800.0, 1280.0) - 1.0).abs() < 1e-6);
        assert!((band_scale(412.0, 915.0) - 0.75).abs() < 1e-6);
        assert!((band_scale(1920.0, 1080.0) - 1.35).abs() < 1e-6);
    }

    #[test]
    fn unit_time_has_no_leading_zero_minute() {
        assert_eq!(unit_time(41_200), "0:41.20");
        assert_eq!(unit_time(754_998), "12:35.00");
        assert_eq!(clock_text(42_390, 239_700), "0:42.3 / 4:00");
    }

    #[test]
    fn wide_unit_splits_into_rows_and_clicks_map_back() {
        // 逐行同步：一行就是一個 40 個全形字的單位，可用寬度只放得下約 10 個字（28 px × 10 ＋ 留白）
        let long: String = "あ".repeat(40);
        let lines = vec![line_of(vec![
            unit("前", false),
            unit(&long, true),
            unit("後", false),
        ])];
        let (rows, cur) = wrap(lines, 300.0);
        // 「前」一列；長的那一個切成 4 段以上；最後一段和「後」同一列
        assert_eq!(rows[0].units.len(), 1);
        assert_eq!(rows[0].first, 0);
        let pieces: Vec<&RowView> = rows
            .iter()
            .filter(|r| r.units.iter().any(|u| u.text.starts_with('あ')))
            .collect();
        assert!(pieces.len() >= 4, "{}", pieces.len());
        for r in &pieces {
            assert_eq!(r.first, 1, "點哪一段都是第 2 個單位");
            assert!(r.units[0].cursor, "游標每一段都框");
            assert!(unit_width(&r.units[0], plain_look(300.0)) <= 300.0 + 0.1);
        }
        let joined: String = pieces.iter().map(|r| r.units[0].text.as_str()).collect();
        assert_eq!(joined, long, "切開的段接起來就是原字");
        let last = rows.last().unwrap();
        assert_eq!(last.units.last().unwrap().text, "後");
        assert_eq!(
            last.first + last.units.len() - 1,
            2,
            "「後」照 first＋位置算回第 3 個單位"
        );
        assert!(last.last_row && rows[0].first_row);
        // 游標所在的列是長單位的第一段
        assert_eq!(rows[cur.unwrap()].first, 1);
        assert!(rows.iter().filter(|r| r.first_row).count() == 1);
    }

    #[test]
    fn split_wide_keeps_marks_and_prefers_spaces() {
        // 濁點的結合符號不和前一個字分開
        let t = "か\u{3099}".repeat(30);
        for p in split_wide(&t, plain_look(200.0)) {
            assert!(!p.starts_with('\u{3099}'), "{p:?}");
        }
        // 國旗是兩個字合成的、家庭表情是好幾個接起來的：不切開
        let flags = "\u{1F1EF}\u{1F1F5}\u{1F1F0}\u{1F1F7}".repeat(20);
        for p in split_wide(&flags, plain_look(200.0)) {
            assert_eq!(p.chars().count() % 2, 0, "{p:?}");
        }
        // 拉丁字母在空白後面切（每段結尾是空白或整句結尾）
        let latin = "the quick brown fox jumps over the lazy dog again and again";
        let parts = split_wide(latin, plain_look(200.0));
        assert!(parts.len() > 1);
        assert_eq!(parts.concat(), latin);
        for p in &parts[..parts.len() - 1] {
            assert!(p.ends_with(' '), "{p:?}");
        }
        // 一個字就比整列寬：照樣一段一字
        let narrow = Look {
            room: 10.0,
            ..plain_look(0.0)
        };
        assert_eq!(split_wide("漢字", narrow), vec!["漢", "字"]);
    }

    #[test]
    fn the_reading_under_the_cursor_is_the_one_drawn() {
        // 一個字兩份讀音：平常畫第一份；游標在第二份時畫第二份
        let w: karastella_core::ir::Word = serde_json::from_str(
            r#"{"id":1,"text":"春","readings":[{"text":"はる"},{"text":"しゅん","segments":[{"text":"しゅ"},{"text":"ん"}]}]}"#,
        )
        .unwrap();
        let shown = |w: &karastella_core::ir::Word, k, cursor| {
            readings_shown(w, k, cursor)
                .iter()
                .map(|r| r.1.text.as_str())
                .collect::<Vec<_>>()
                .join("・")
        };
        assert_eq!(shown(&w, 0, None), "はる");
        assert_eq!(shown(&w, 0, Some((0, 1, Some(1)))), "しゅん");
        assert_eq!(shown(&w, 0, Some((3, 1, Some(0)))), "はる", "游標在別的字");
        assert_eq!(
            shown(&w, 0, Some((0, 7, None))),
            "はる",
            "沒有那一份就畫第一份"
        );
        // 還沒切開的單位，讀音各蓋不同的字：照字的順序全部畫
        let w: karastella_core::ir::Word = serde_json::from_str(
            r#"{"id":1,"text":"雨の街","readings":[{"text":"まち","base":{"from":2,"to":3}},{"text":"あめ","base":{"from":0,"to":1}}]}"#,
        )
        .unwrap();
        assert_eq!(shown(&w, 0, None), "あめ・まち");
        assert_eq!(shown(&w, 0, Some((0, 0, None))), "あめ・まち");
    }
}
