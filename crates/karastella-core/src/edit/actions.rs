//! 時間的動作：設定時間、清除時間、微調（studio-ui §2.2「時間標籤」；tap-flow §2.3）。蓋章在打點引擎那一步加，
//! 用同一套站的規則。
//!
//! - 畫面上看到、輸入的是有效時間（ir-reference §5.1）；存回標籤時去掉全曲偏移，去掉後是負值就不做
//!   （design/dialogs §8），超出 IR 的上限也不做——都回傳 [`Refusal`]，不默默夾住。
//! - **行頭與第一個單位**（tap-flow §2.3）：兩者同值，或另一個還沒有時間時，視為同一站一起改；另一個已有
//!   不同的時間時只改你動的那一站。清除時間只清你選的那一站。
//! - 改了開始而換組的非主軌行，照組重新排好（studio-ui §1.9），和這次編輯算同一步。
//! - **假名行的站**（讀音行打點，tap-flow §2.1）：只在假名行時間獨立（`reading_timing = independent`）的行。
//!   站照字的順序：每份讀音的每一段（沒有分段的讀音算一段）、沒有讀音蓋到的字（連續的一串算一站；標點與空白不算），
//!   最後是假名行的行尾。沒有讀音的字蓋下去時，在那個單位建一份只涵蓋那幾個字、文字相同的讀音（只存時間的讀音，
//!   ir-reference §4.7）。永遠不改主行。還沒分段的讀音、沒有讀音的一串字照切分規則切成幾站（有漢字的一串整串一站），
//!   蓋到時才真的切。
//! - **照全假名打點**（打點對象 4，tap-flow §2.7）：站和讀音行相同，但假名行時間共用主行的行也有；每一站寫那一組——
//!   讀音那一邊，以及這一站是單位的第一站時那個單位的開始（[`kana_unit_of`]）；行尾連同假名行的行尾。

use unicode_normalization::UnicodeNormalization;

use crate::edit::selection::Station;
use crate::ir::{Base, Line, Ms, Reading, ReadingTiming, Segment};

/// 假名行上的一站（索引都照目前的行算；改了讀音之後重算）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingStop {
    /// 第 w 個單位第 r 份讀音的第 s 段
    Segment { w: usize, r: usize, s: usize },
    /// 還沒分段的讀音：照切分規則切出的第 p 段（蓋到時才真的切，和那一下算同一步；tap-flow §2.1）
    Piece { w: usize, r: usize, p: usize },
    /// 第 w 個單位裡沒有讀音蓋到的一串字（純量值索引，含頭不含尾）照切分規則切出的第 p 段（有漢字的一串整串一段）
    Bare {
        w: usize,
        from: u32,
        to: u32,
        p: usize,
    },
    /// 對不齊的整行假名的第 s 段
    LooseSegment { s: usize },
    /// 對不齊的整行假名，還沒分段：照切分規則切出的第 p 段
    LoosePiece { p: usize },
}

fn neutral(c: char) -> bool {
    matches!(
        crate::chars::class_of(c),
        Some(crate::chars::Class::Neutral)
    )
}

fn han(c: char) -> bool {
    matches!(
        crate::chars::class_of(c),
        Some(crate::chars::Class::Letter(crate::chars::Letter::Han))
    )
}

/// 照切分規則把一段假名切成幾段（tap-flow §2.1：促音、拗音、長音併前，與主行相同；暫定用內建的規則）。
/// 有漢字的整串一段（沒有讀音的漢字當一站，tap-flow §2.7 K-3）。回傳每一段的文字，依序相接等於原文。
#[must_use]
pub fn pieces(text: &str) -> Vec<String> {
    cut_pieces(None, text, &piece_rules())
}

/// `before`：`text` 前面緊接的字（[`crate::segment::segment_after`]）。
fn cut_pieces(before: Option<char>, text: &str, rules: &crate::segment::Rules) -> Vec<String> {
    if text.is_empty() || text.chars().any(han) {
        return vec![text.to_string()];
    }
    let ranges = crate::segment::segment_after(before, text, rules);
    if ranges.is_empty() {
        return vec![text.to_string()];
    }
    ranges.into_iter().map(|r| text[r].to_string()).collect()
}

thread_local! {
    /// 還沒分段的讀音要不要一份一站（選項 `timing.kana_whole_reading`，產品預設開；
    /// 這裡的預設關＝照切分規則切成一拍一拍）。由 Session 照設定設（[`set_whole_readings`]）。
    static WHOLE_READINGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// 讀音切成一拍一拍時用的切分規則（`editor.segment_rules`；Studio 進打點、打樁與切分時交給核心，
    /// 撥音、長母音、雙母音併前也照它，PV-160）。沒交時用核心的預設。
    static PIECE_RULES: std::cell::Cell<crate::segment::Rules> = std::cell::Cell::new(crate::segment::Rules::default());
}

/// 設定讀音分段用的切分規則。
pub fn set_piece_rules(rules: crate::segment::Rules) {
    PIECE_RULES.with(|r| r.set(rules));
}

fn piece_rules() -> crate::segment::Rules {
    PIECE_RULES.with(std::cell::Cell::get)
}

/// 設定「還沒分段的讀音一份一站」（打點對象 3、4 的站序與蓋章一起照它）。
pub fn set_whole_readings(on: bool) {
    WHOLE_READINGS.with(|w| w.set(on));
}

/// 目前是不是「還沒分段的讀音一份一站」。
#[must_use]
pub fn whole_readings() -> bool {
    WHOLE_READINGS.with(std::cell::Cell::get)
}

/// 一份還沒分段的讀音切成幾站：一份一站時整份一段，否則照切分規則（同 [`pieces`]，但讀音是一個詞，裡面沒有助詞）。
fn reading_pieces(text: &str) -> Vec<String> {
    if whole_readings() {
        vec![text.to_string()]
    } else {
        let rules = crate::segment::Rules {
            within_word: true,
            ..piece_rules()
        };
        cut_pieces(None, text, &rules)
    }
}

thread_local! {
    /// 讀音的樁（只存在專案檔）：（單位 id, 第幾份讀音）→ 讀音裡的切點（字數）；空的＝整份一站
    /// （「這一行重來」留下的，不存檔）。由 Session 交過來（[`set_reading_stakes`]）。
    static READING_STAKES: std::cell::RefCell<crate::project::ReadingStakes> =
        const { std::cell::RefCell::new(crate::project::ReadingStakes::new()) };
}

/// 交讀音的樁（站序與蓋章照它切還沒分段的讀音）。
pub fn set_reading_stakes(stakes: &crate::project::ReadingStakes) {
    READING_STAKES.with(|s| s.borrow_mut().clone_from(stakes));
}

/// 照樁切讀音：切點都在 1～字數−1 之間才算數（讀音改過、切點不合時當作沒有樁）。
#[must_use]
pub fn split_at_cuts(text: &str, cuts: &[usize]) -> Option<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    if cuts.is_empty() || cuts.iter().any(|&c| c == 0 || c >= chars.len()) {
        return None;
    }
    let mut out = Vec::new();
    let mut a = 0;
    for &c in cuts {
        if c <= a {
            return None;
        }
        out.push(chars[a..c].iter().collect());
        a = c;
    }
    out.push(chars[a..].iter().collect());
    Some(out)
}

/// 單位（id `word`）第 `r` 份還沒分段的讀音切成幾站：有樁照樁（比「一份一站」優先），沒有照 [`reading_pieces`]。
/// 樁是目前那個文件的（[`set_reading_stakes`]；從外面用時先叫 `Session::sync_stakes`）。
pub fn reading_pieces_of(word: crate::ir::Id, r: usize, text: &str) -> Vec<String> {
    READING_STAKES
        .with(|s| {
            s.borrow().get(&(word, r)).and_then(|cuts| {
                if cuts.is_empty() {
                    Some(vec![text.to_string()])
                } else {
                    split_at_cuts(text, cuts)
                }
            })
        })
        .unwrap_or_else(|| reading_pieces(text))
}

impl ReadingStop {
    /// 這一站在第幾個單位（對不齊的整行假名沒有）。
    pub fn word(self) -> Option<usize> {
        match self {
            ReadingStop::Segment { w, .. }
            | ReadingStop::Piece { w, .. }
            | ReadingStop::Bare { w, .. } => Some(w),
            ReadingStop::LooseSegment { .. } | ReadingStop::LoosePiece { .. } => None,
        }
    }
}

/// 假名行的站序（行尾另算）；不是假名行時間獨立的行回空的（讀音行打點）。
pub fn reading_stops(line: &Line) -> Vec<ReadingStop> {
    if line.reading_timing != ReadingTiming::Independent {
        return Vec::new();
    }
    stops_of(line)
}

/// 照全假名打點（打點對象 4，tap-flow §2.7）的站序：和讀音行同一套站，但假名行時間共用主行的行也有（行尾另算）。
pub fn kana_stops(line: &Line) -> Vec<ReadingStop> {
    stops_of(line)
}

/// 第 `w` 個單位第 `r` 份讀音的第 `s` 段（沒給段時那份讀音的第一站）在 `stops`（[`kana_stops`]）裡是第幾站。
/// 已分段的讀音照段對；還沒分段的讀音（照切分規則或一份一站）只能對到第一站（「跳至」與時間軸的讀音列用）。
#[must_use]
pub fn kana_stop_of(stops: &[ReadingStop], w: usize, r: usize, s: Option<usize>) -> Option<usize> {
    stops.iter().position(|st| match *st {
        ReadingStop::Segment {
            w: sw,
            r: sr,
            s: ss,
        } => sw == w && sr == r && s.is_none_or(|s| s == ss),
        ReadingStop::Piece { w: pw, r: pr, p } => pw == w && pr == r && p == 0,
        _ => false,
    })
}

fn stops_of(line: &Line) -> Vec<ReadingStop> {
    if line.kind != crate::ir::LineKind::Lyric {
        return Vec::new();
    }
    if let Some(lr) = &line.reading_unaligned {
        return if lr.segments.is_empty() {
            (0..pieces(&lr.text).len())
                .map(|p| ReadingStop::LoosePiece { p })
                .collect()
        } else {
            (0..lr.segments.len())
                .map(|s| ReadingStop::LooseSegment { s })
                .collect()
        };
    }
    let lens: Vec<u32> = line
        .words
        .iter()
        .map(|w| u32::try_from(w.text.chars().count()).unwrap_or(u32::MAX))
        .collect();
    let mut covered: Vec<Vec<bool>> = lens.iter().map(|n| vec![false; *n as usize]).collect();
    // （單位, 開始的字, 同一位置的先後, 站）
    let mut keyed: Vec<(usize, u32, usize, ReadingStop)> = Vec::new();
    for (wi, w) in line.words.iter().enumerate() {
        for (ri, r) in w.readings.iter().enumerate() {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            let last = (wi + span - 1).min(line.words.len() - 1);
            let from = r.base.map_or(0, |b| b.from);
            let to_last = if span == 1 {
                r.base.map_or(lens[wi], |b| b.to)
            } else {
                r.base.map_or(lens[last], |b| b.to)
            };
            for (k, cov) in covered.iter_mut().enumerate().take(last + 1).skip(wi) {
                let a = if k == wi { from } else { 0 };
                let b = if k == last { to_last } else { lens[k] };
                for c in cov.iter_mut().take(b as usize).skip(a as usize) {
                    *c = true;
                }
            }
            if r.segments.is_empty() {
                keyed.extend(
                    (0..reading_pieces_of(w.id, ri, &r.text).len())
                        .map(|p| (wi, from, p, ReadingStop::Piece { w: wi, r: ri, p })),
                );
            } else {
                keyed.extend(
                    (0..r.segments.len())
                        .map(|s| (wi, from, s, ReadingStop::Segment { w: wi, r: ri, s })),
                );
            }
        }
    }
    for (wi, w) in line.words.iter().enumerate() {
        let chars: Vec<char> = w.text.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if covered[wi][i] || neutral(chars[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len() && !covered[wi][i] && !neutral(chars[i]) {
                i += 1;
            }
            let (from, to) = (
                u32::try_from(start).unwrap_or(u32::MAX),
                u32::try_from(i).unwrap_or(u32::MAX),
            );
            keyed.extend(
                (0..run_pieces(line, wi, from, to).len())
                    .map(|p| (wi, from, p, ReadingStop::Bare { w: wi, from, to, p })),
            );
        }
    }
    keyed.sort_by_key(|(w, from, s, _)| (*w, *from, *s));
    keyed.into_iter().map(|(_, _, _, stop)| stop).collect()
}

/// 一串沒有讀音蓋到的字（單位 w 的 [from, to)）。
fn run_text(line: &Line, w: usize, from: u32, to: u32) -> String {
    line.words[w]
        .text
        .chars()
        .skip(from as usize)
        .take((to - from) as usize)
        .collect()
}

/// 一串沒有讀音蓋到的字切成幾站（單位 w 的 [from, to)）：和重切一樣看得到前面緊接的字——讀音蓋到的那個漢字，
/// 或前一個單位的最後一個字。整個單位（附在上面的標點、空白不算）本來就是一段的——切好的、使用者合併的——不看前文，
/// 不再拆開。
fn run_pieces(line: &Line, w: usize, from: u32, to: u32) -> Vec<String> {
    let (text, rules) = (run_text(line, w, from, to), piece_rules());
    let unit = line.words[w].text.chars().enumerate();
    if unit
        .filter(|(i, _)| !(from as usize..to as usize).contains(i))
        .all(|(_, c)| neutral(c))
    {
        let alone = cut_pieces(None, &text, &rules);
        if alone.len() == 1 {
            return alone;
        }
    }
    let before = match from {
        0 => w
            .checked_sub(1)
            .and_then(|p| line.words[p].text.chars().next_back()),
        n => line.words[w].text.chars().nth(n as usize - 1),
    };
    cut_pieces(before, &text, &rules)
}

/// 一站的文字（狀態列與歌詞表的標示用）。
pub fn reading_stop_text(line: &Line, stop: ReadingStop) -> String {
    let nth = |ps: Vec<String>, p: usize| ps.into_iter().nth(p).unwrap_or_default();
    match stop {
        ReadingStop::Segment { w, r, s } => line.words[w].readings[r].segments[s].text.clone(),
        ReadingStop::Piece { w, r, p } => {
            reading_pieces_of(line.words[w].id, r, &line.words[w].readings[r].text)
                .get(p)
                .cloned()
                .unwrap_or_default()
        }
        ReadingStop::Bare { w, from, to, p } => nth(run_pieces(line, w, from, to), p),
        ReadingStop::LooseSegment { s } => line
            .reading_unaligned
            .as_ref()
            .map(|lr| lr.segments[s].text.clone())
            .unwrap_or_default(),
        ReadingStop::LoosePiece { p } => line
            .reading_unaligned
            .as_ref()
            .map(|lr| nth(pieces(&lr.text), p))
            .unwrap_or_default(),
    }
}

/// 這一站從單位裡的哪個字開始、到哪個字（只有讀音的第一段與沒有讀音蓋到的字有；判斷「單位的第一站」用）。
fn stop_range(line: &Line, stop: ReadingStop) -> Option<(usize, u32, u32)> {
    let len = |w: usize| u32::try_from(line.words[w].text.chars().count()).unwrap_or(u32::MAX);
    match stop {
        ReadingStop::Segment { w, r, s: 0 } | ReadingStop::Piece { w, r, p: 0 } => {
            let rd = &line.words[w].readings[r];
            let from = rd.base.map_or(0, |b| b.from);
            let to = if rd.span <= 1 {
                rd.base.map_or(len(w), |b| b.to)
            } else {
                len(w)
            };
            Some((w, from, to))
        }
        ReadingStop::Bare { w, from, to, p } => {
            let ps = run_pieces(line, w, from, to);
            let before: usize = ps.iter().take(p).map(|x| x.chars().count()).sum();
            let n = ps.get(p).map_or(0, |x| x.chars().count());
            let a = from + u32::try_from(before).unwrap_or(0);
            Some((w, a, a + u32::try_from(n).unwrap_or(0)))
        }
        _ => None,
    }
}

/// 單位 w 的起點字（略過開頭的標點與空白；ir-reference §12 IR-13）。整個是標點時 None。
fn first_letter(line: &Line, w: usize) -> Option<u32> {
    line.words[w]
        .text
        .chars()
        .position(|c| !neutral(c))
        .and_then(|i| u32::try_from(i).ok())
}

/// 照全假名打點：第 k 站是不是某個單位的第一站（蓋到那個單位的起點字），是就回那個單位（tap-flow §2.7）。
#[must_use]
pub fn kana_unit_of(line: &Line, k: usize) -> Option<usize> {
    let stop = *kana_stops(line).get(k)?;
    let (w, a, b) = stop_range(line, stop)?;
    let first = first_letter(line, w)?;
    (a <= first && first < b).then_some(w)
}

/// 這一站的讀音那一邊要不要寫：共用主行的行、這一站是單位的第一站而且從單位的第 0 個字開始時不存
/// （第一段的時間就是單位的開始，ir-reference §6.1）。
fn kana_writes_reading(line: &Line, k: usize, unit: Option<usize>) -> bool {
    if line.reading_timing == ReadingTiming::Independent || unit.is_none() {
        return true;
    }
    let Some(stop) = kana_stops(line).get(k).copied() else {
        return false;
    };
    !matches!(stop_range(line, stop), Some((_, 0, _)))
}

fn stop_get(line: &Line, stop: ReadingStop) -> Option<Ms> {
    match stop {
        ReadingStop::Segment { w, r, s } => line.words[w].readings[r].segments[s].start,
        ReadingStop::LooseSegment { s } => line.reading_unaligned.as_ref()?.segments[s].start,
        ReadingStop::Piece { .. } | ReadingStop::Bare { .. } | ReadingStop::LoosePiece { .. } => {
            None
        }
    }
}

fn reading_get(line: &Line, k: usize) -> Option<Option<Ms>> {
    Some(stop_get(line, *reading_stops(line).get(k)?))
}

/// 沒有時間的段都拿掉（「完全沒有時間時省略 segments」）。
/// 一個單位所有讀音的逐字時間拿掉（讀音的文字留著）；只存時間的讀音（文字就是它蓋的字、只蓋這一個單位）整份拿掉。
/// 回傳拿掉了幾個時間。「清除時間」作用在單位時與「清除讀音的時間」共用。
pub(crate) fn clear_word_reading_times(word: &mut crate::ir::Word) -> usize {
    let chars: Vec<char> = word.text.chars().collect();
    let len = chars.len();
    let mut lost = 0;
    word.readings.retain_mut(|r| {
        let n = r.segments.iter().filter(|x| x.start.is_some()).count();
        if n == 0 {
            return true;
        }
        lost += n;
        r.segments.clear();
        let (a, b) = r
            .base
            .map_or((0, len), |b| (b.from as usize, b.to as usize));
        let base: String = chars[a.min(len)..b.min(len).max(a.min(len))]
            .iter()
            .collect();
        !(r.span <= 1 && r.text == base)
    });
    lost
}

fn tidy(segments: &mut Vec<Segment>) {
    if segments.iter().all(|s| s.start.is_none()) {
        segments.clear();
    }
}

fn reading_set(line: &mut Line, k: usize, v: Option<Ms>) {
    if let Some(stop) = reading_stops(line).get(k).copied() {
        stop_set(line, stop, v);
    }
}

/// 切好的幾段還沒有時間的樣子。
fn untimed(pieces: Vec<String>) -> Vec<Segment> {
    pieces
        .into_iter()
        .map(|t| Segment {
            text: t,
            start: None,
        })
        .collect()
}

fn stop_set(line: &mut Line, stop: ReadingStop, v: Option<Ms>) {
    match stop {
        ReadingStop::Segment { w, r, s } => {
            let word = &mut line.words[w];
            let base_text = reading_base_text(&word.text, word.readings[r].base);
            let rd = &mut word.readings[r];
            rd.segments[s].start = v;
            tidy(&mut rd.segments);
            // 清掉時間的「只存時間的讀音」整份拿掉（回到沒有讀音的字）
            if rd.segments.is_empty() && rd.span == 1 && rd.text.nfc().eq(base_text.nfc()) {
                word.readings.remove(r);
            }
        }
        ReadingStop::Piece { w, r, p } => {
            if v.is_some() {
                let word = line.words[w].id;
                let rd = &mut line.words[w].readings[r];
                // 蓋到時才照切分規則切段（和這一下算同一步）；一份一站時整份一段；有樁照樁
                rd.segments = reading_pieces_of(word, r, &rd.text)
                    .into_iter()
                    .map(|t| Segment {
                        text: t,
                        start: None,
                    })
                    .collect();
                if let Some(seg) = rd.segments.get_mut(p) {
                    seg.start = v;
                }
            }
        }
        ReadingStop::Bare { w, from, to, p } => {
            if v.is_some() {
                let text = run_text(line, w, from, to);
                let mut segments = untimed(run_pieces(line, w, from, to));
                let word = &mut line.words[w];
                let len = u32::try_from(word.text.chars().count()).unwrap_or(u32::MAX);
                let base = (from != 0 || to != len).then_some(Base { from, to });
                let at = word
                    .readings
                    .iter()
                    .position(|r| r.base.map_or(0, |b| b.from) > from)
                    .unwrap_or(word.readings.len());
                if let Some(seg) = segments.get_mut(p) {
                    seg.start = v;
                }
                word.readings.insert(
                    at,
                    Reading {
                        text,
                        base,
                        span: 1,
                        segments,
                    },
                );
            }
        }
        ReadingStop::LooseSegment { s } => {
            if let Some(lr) = line.reading_unaligned.as_mut() {
                lr.segments[s].start = v;
                tidy(&mut lr.segments);
            }
        }
        ReadingStop::LoosePiece { p } => {
            if let Some(lr) = line.reading_unaligned.as_mut()
                && v.is_some()
            {
                lr.segments = untimed(pieces(&lr.text));
                if let Some(seg) = lr.segments.get_mut(p) {
                    seg.start = v;
                }
            }
        }
    }
}

/// 照全假名打點的一站（第 k 站，或 `None`＝行尾）上的時間動作：同一站寫的那一組一起改（tap-flow §2.7）——
/// 讀音那一邊（共用主行的行、單位第一站從第 0 個字開始時不存）與這一站是單位的第一站時那個單位的開始；
/// 蓋章時這一行的第一站連同行頭（PV-9）。行尾：行的結束，獨立的行連同假名行的行尾。
fn kana_apply(
    line: &Line,
    k: Option<usize>,
    action: TimeAction,
    offset: i64,
) -> Result<Line, Refusal> {
    let mut out = line.clone();
    let independent = line.reading_timing == ReadingTiming::Independent;
    let Some(k) = k else {
        // 行尾
        let sides: Vec<Station> = if independent {
            vec![Station::End, Station::ReadingEnd]
        } else {
            vec![Station::End]
        };
        let any_time = sides.iter().any(|s| get(line, *s).flatten().is_some());
        match action {
            TimeAction::Set { eff, .. } | TimeAction::Stamp { eff, .. } => {
                let v = to_tag(eff, offset)?;
                for s in &sides {
                    set(&mut out, *s, Some(v));
                }
            }
            TimeAction::Clear { .. } => {
                for s in &sides {
                    set(&mut out, *s, None);
                }
            }
            TimeAction::Nudge { delta, .. } => {
                if !any_time {
                    return Err(Refusal::NoTime);
                }
                for s in &sides {
                    if let Some(old) = get(line, *s).flatten() {
                        let v = to_tag(i64::from(old.get()) + offset + delta, offset)?;
                        set(&mut out, *s, Some(v));
                    }
                }
            }
        }
        return if out == *line {
            Err(Refusal::Unchanged)
        } else {
            Ok(out)
        };
    };
    let stop = *kana_stops(line).get(k).ok_or(Refusal::NoStation)?;
    let unit = kana_unit_of(line, k);
    let reading = kana_writes_reading(line, k, unit);
    match action {
        TimeAction::Set { eff, .. } | TimeAction::Stamp { eff, .. } => {
            let v = to_tag(eff, offset)?;
            if let Some(w) = unit {
                if matches!(action, TimeAction::Stamp { .. }) && k == 0 {
                    // 這一行的第一站：行頭一律跟著改（PV-9，擴大到打點對象 4）
                    out.words[w].start = Some(v);
                    out.start = Some(v);
                } else {
                    out = apply(&out, unit_action(action, w), offset).or_else(|e| {
                        if e == Refusal::Unchanged {
                            Ok(out.clone())
                        } else {
                            Err(e)
                        }
                    })?;
                }
            }
            if reading {
                stop_set(&mut out, stop, Some(v));
            }
        }
        TimeAction::Clear { .. } => {
            if let Some(w) = unit {
                out.words[w].start = None;
            }
            if reading {
                stop_set(&mut out, stop, None);
            }
        }
        TimeAction::Nudge { delta, .. } => {
            let unit_old = unit.and_then(|w| line.words[w].start);
            let reading_old = if reading { stop_get(line, stop) } else { None };
            if unit_old.is_none() && reading_old.is_none() {
                return Err(Refusal::NoTime);
            }
            if let (Some(w), Some(_)) = (unit, unit_old) {
                out = apply(&out, unit_action(action, w), offset)?;
            }
            if let Some(old) = reading_old {
                let v = to_tag(i64::from(old.get()) + offset + delta, offset)?;
                stop_set(&mut out, stop, Some(v));
            }
        }
    }
    if out == *line {
        Err(Refusal::Unchanged)
    } else {
        Ok(out)
    }
}

fn unit_action(action: TimeAction, w: usize) -> TimeAction {
    let station = Station::Unit(w);
    match action {
        TimeAction::Set { eff, .. } => TimeAction::Set { station, eff },
        TimeAction::Stamp { eff, .. } => TimeAction::Stamp { station, eff },
        TimeAction::Clear { .. } => TimeAction::Clear { station },
        TimeAction::Nudge { delta, .. } => TimeAction::Nudge { station, delta },
    }
}

/// 照全假名打點第 k 站（`None`＝行尾）存的時間：單位的第一站是單位的開始，其他站是那一段讀音的開始；
/// 行尾是行的結束（獨立的行沒有時用假名行的行尾）。
#[must_use]
pub fn kana_get(line: &Line, k: Option<usize>) -> Option<Option<Ms>> {
    let Some(k) = k else {
        let rend = (line.reading_timing == ReadingTiming::Independent)
            .then_some(line.reading_end)
            .flatten();
        return Some(line.end.or(rend));
    };
    let stop = *kana_stops(line).get(k)?;
    Some(match kana_unit_of(line, k) {
        Some(w) => line.words[w].start,
        None => stop_get(line, stop),
    })
}

/// 讀音蓋住的那幾個字（span 是 1 時；只存時間的讀音的比對用）。
fn reading_base_text(text: &str, base: Option<Base>) -> String {
    match base {
        None => text.to_string(),
        Some(b) => text
            .chars()
            .skip(b.from as usize)
            .take(b.to.saturating_sub(b.from) as usize)
            .collect(),
    }
}

/// 一個時間動作。`eff` 與 `delta` 是有效時間的毫秒。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeAction {
    Set {
        station: Station,
        eff: i64,
    },
    /// 蓋章：同 `Set`，但蓋第一個單位時行頭一律跟著改，即使原本是不同的時間
    /// （暫定，PV-9；逐字打點的那一下比之前的行頭準。行頭那一站照 `Set` 的連動規則）。
    Stamp {
        station: Station,
        eff: i64,
    },
    Clear {
        station: Station,
    },
    Nudge {
        station: Station,
        delta: i64,
    },
}

/// 不做的原因（畫面在狀態列說明）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 沒有選取
    NoSelection,
    /// 選的站不存在（例：單位索引超出、原樣行）
    NoStation,
    /// 微調的那一站還沒有時間
    NoTime,
    /// 去掉全曲偏移後是負值（design/dialogs §8）
    NegativeAfterOffset,
    /// 超出 IR 的上限（359,999,999 ms）
    OutOfRange,
    /// 只能檢視的文件
    ReadOnly,
    /// 已經是這個值，沒有要改的
    Unchanged,
}

pub(crate) fn get(line: &Line, station: Station) -> Option<Option<Ms>> {
    match station {
        Station::Head => Some(line.start),
        Station::End => Some(line.end),
        Station::Unit(i) => line.words.get(i).map(|w| w.start),
        Station::Reading(k) => reading_get(line, k),
        Station::ReadingEnd => {
            (line.reading_timing == ReadingTiming::Independent).then_some(line.reading_end)
        }
        Station::Kana(k) => kana_get(line, Some(k)),
        Station::KanaEnd => kana_get(line, None),
    }
}

fn set(line: &mut Line, station: Station, v: Option<Ms>) {
    match station {
        Station::Head => line.start = v,
        Station::End => line.end = v,
        Station::Unit(i) => {
            if let Some(w) = line.words.get_mut(i) {
                w.start = v;
            }
        }
        Station::Reading(k) => reading_set(line, k, v),
        Station::ReadingEnd => line.reading_end = v,
        // 照全假名打點的站一次改一組，在 [`apply`] 裡處理
        Station::Kana(_) | Station::KanaEnd => {}
    }
}

/// 行頭與第一個單位要不要一起改（改之前的值判斷；tap-flow §2.3）。
fn coupled(line: &Line, station: Station) -> bool {
    let first = line.words.first().map(|w| w.start);
    match (station, first) {
        (Station::Head, Some(first)) => first == line.start || first.is_none(),
        (Station::Unit(0), Some(first)) => line.start == first || line.start.is_none(),
        _ => false,
    }
}

/// 標籤值 ← 有效時間（去掉全曲偏移）。
pub fn to_tag(eff: i64, offset: i64) -> Result<Ms, Refusal> {
    let tag = eff - offset;
    if tag < 0 {
        return Err(Refusal::NegativeAfterOffset);
    }
    u32::try_from(tag)
        .ok()
        .and_then(Ms::new)
        .ok_or(Refusal::OutOfRange)
}

/// 改單位自己的結束時間（行中的停頓；時間軸上拖它的右緣），回傳新的行。沒有自己的結束時不做。
/// 最後一個單位的結束和行尾是同一刻時，兩個一起改。
pub fn set_unit_end(line: &Line, unit: usize, eff: i64, offset: i64) -> Result<Line, Refusal> {
    let old = line
        .words
        .get(unit)
        .filter(|_| line.kind == crate::ir::LineKind::Lyric)
        .and_then(|w| w.end)
        .ok_or(Refusal::NoStation)?;
    let new = to_tag(eff, offset)?;
    if new == old {
        return Err(Refusal::Unchanged);
    }
    let mut out = line.clone();
    out.words[unit].end = Some(new);
    if unit + 1 == line.words.len() && line.end == Some(old) {
        out.end = Some(new);
    }
    Ok(out)
}

/// 在一行上做時間動作，回傳新的行（不改原本的）。`offset` 是全曲偏移（有效時間＝標籤＋偏移）。
pub fn apply(line: &Line, action: TimeAction, offset: i64) -> Result<Line, Refusal> {
    if line.kind != crate::ir::LineKind::Lyric {
        return Err(Refusal::NoStation);
    }
    let station = match action {
        TimeAction::Set { station, .. }
        | TimeAction::Stamp { station, .. }
        | TimeAction::Clear { station }
        | TimeAction::Nudge { station, .. } => station,
    };
    match station {
        Station::Kana(k) => return kana_apply(line, Some(k), action, offset),
        Station::KanaEnd => return kana_apply(line, None, action, offset),
        _ => {}
    }
    let current = get(line, station).ok_or(Refusal::NoStation)?;
    let mut out = line.clone();
    match action {
        TimeAction::Clear { .. } => {
            // 清除時間只清你選的那一站；那一站是單位時，連同這個單位讀音的逐字時間（讀音的字留著）
            set(&mut out, station, None);
            if let Station::Unit(w) = station {
                clear_word_reading_times(&mut out.words[w]);
            }
            if out == *line {
                return Err(Refusal::Unchanged);
            }
        }
        TimeAction::Set { eff, .. } | TimeAction::Stamp { eff, .. } => {
            let v = to_tag(eff, offset)?;
            // 蓋章時行頭一律跟著改的（PV-9）：第一個單位；以及前面的單位都沒有自己的時間（例：沒有辨識成前綴的
            // 「名字：」單位，從後面那個字開始打）而且行頭比這一下還晚的（時間順序已經錯了；暫定 PV-144，
            // 前綴的行頭停在草稿的假時間）。行頭比這一下早的不動（可能是刻意的，既有時間不自動更改）
            let leading_untimed = matches!(station, Station::Unit(i) if i > 0
                && line.words.get(..i).is_some_and(|ws| ws.iter().all(|w| w.start.is_none()))
                && line.start.is_some_and(|h| h > v));
            let force = matches!(action, TimeAction::Stamp { .. })
                && (station == Station::Unit(0) || leading_untimed);
            // 蓋章時行頭不同也算要改：只有兩站都已經是這個值才算沒改
            if current == Some(v) && (!force || line.start == Some(v)) {
                return Err(Refusal::Unchanged);
            }
            let both = coupled(line, station) || force;
            set(&mut out, station, Some(v));
            if both {
                let other = if station == Station::Head {
                    Station::Unit(0)
                } else {
                    Station::Head
                };
                set(&mut out, other, Some(v));
            }
        }
        TimeAction::Nudge { delta, .. } => {
            let old = current.ok_or(Refusal::NoTime)?;
            let v = to_tag(i64::from(old.get()) + offset + delta, offset)?;
            if v == old {
                return Err(Refusal::Unchanged);
            }
            let both = coupled(line, station);
            set(&mut out, station, Some(v));
            if both {
                let other = if station == Station::Head {
                    Station::Unit(0)
                } else {
                    Station::Head
                };
                set(&mut out, other, Some(v));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ir::{Id, Word};

    fn ms(n: u32) -> Option<Ms> {
        Ms::new(n)
    }

    fn line(head: Option<u32>, first: Option<u32>, second: Option<u32>) -> Line {
        let mut l = Line::new(Id::new(1).unwrap());
        l.start = head.and_then(Ms::new);
        let mut a = Word::new(Id::new(2).unwrap(), "a");
        a.start = first.and_then(Ms::new);
        let mut b = Word::new(Id::new(3).unwrap(), "b");
        b.start = second.and_then(Ms::new);
        l.words = vec![a, b];
        l
    }

    #[test]
    fn head_and_first_unit_move_together_when_equal_or_one_is_empty() {
        // 同值：改行頭，第一個單位跟著
        let l = apply(
            &line(Some(1000), Some(1000), None),
            TimeAction::Set {
                station: Station::Head,
                eff: 1200,
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(1200), ms(1200)));
        // 第一個單位沒時間：蓋行頭一起設
        let l = apply(
            &line(Some(1000), None, None),
            TimeAction::Set {
                station: Station::Head,
                eff: 900,
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(900), ms(900)));
        // 行頭沒時間：改第一個單位一起設行頭
        let l = apply(
            &line(None, Some(500), None),
            TimeAction::Nudge {
                station: Station::Unit(0),
                delta: 10,
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(510), ms(510)));
    }

    #[test]
    fn a_units_own_end_moves_alone_and_with_the_line_end_when_equal() {
        let mut l = line(Some(1000), Some(1000), Some(2000));
        l.end = ms(3000);
        l.words[0].end = ms(1500);
        let out = set_unit_end(&l, 0, 1600, 0).unwrap();
        assert_eq!((out.words[0].end, out.end), (ms(1600), ms(3000)));
        assert_eq!(out.words[1], l.words[1]);
        // 沒有自己的結束、沒有這個單位：不做
        assert_eq!(set_unit_end(&l, 1, 2500, 0), Err(Refusal::NoStation));
        assert_eq!(set_unit_end(&l, 9, 2500, 0), Err(Refusal::NoStation));
        // 最後一個單位的結束和行尾是同一刻：一起改；不同時各是各的
        l.words[1].end = ms(3000);
        let out = set_unit_end(&l, 1, 2900, 0).unwrap();
        assert_eq!((out.words[1].end, out.end), (ms(2900), ms(2900)));
        l.end = ms(3500);
        let out = set_unit_end(&l, 1, 2900, 0).unwrap();
        assert_eq!((out.words[1].end, out.end), (ms(2900), ms(3500)));
        // 全曲偏移：存的是標籤值；拖到偏移之前的不做
        assert_eq!(
            set_unit_end(&l, 0, 1700, 100).unwrap().words[0].end,
            ms(1600)
        );
        assert_eq!(
            set_unit_end(&l, 0, 100, 200),
            Err(Refusal::NegativeAfterOffset)
        );
    }

    #[test]
    fn different_existing_times_are_left_alone() {
        // 行頭 1000、第一個單位 1100：只改你動的那一站
        let l = apply(
            &line(Some(1000), Some(1100), None),
            TimeAction::Nudge {
                station: Station::Unit(0),
                delta: -10,
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(1000), ms(1090)));
        // 你蓋的這一站還沒時間、另一個已有時間：只動這一站
        let l = apply(
            &line(Some(1000), None, None),
            TimeAction::Set {
                station: Station::Unit(0),
                eff: 1300,
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(1000), ms(1300)));
        // 其他單位不受影響
        let l = apply(
            &line(Some(1000), Some(1000), Some(1500)),
            TimeAction::Set {
                station: Station::Unit(1),
                eff: 1600,
            },
            0,
        )
        .unwrap();
        assert_eq!(
            (l.start, l.words[0].start, l.words[1].start),
            (ms(1000), ms(1000), ms(1600))
        );
    }

    #[test]
    fn clear_only_clears_the_selected_station() {
        let l = apply(
            &line(Some(1000), Some(1000), None),
            TimeAction::Clear {
                station: Station::Unit(0),
            },
            0,
        )
        .unwrap();
        assert_eq!((l.start, l.words[0].start), (ms(1000), None));
        assert_eq!(
            apply(
                &line(Some(1000), None, None),
                TimeAction::Clear {
                    station: Station::Unit(0)
                },
                0
            ),
            Err(Refusal::Unchanged)
        );
    }

    #[test]
    fn offset_and_limits() {
        // 偏移 +500（有效＝標籤＋500）：輸入 1500 → 標籤 1000
        let l = apply(
            &line(None, None, None),
            TimeAction::Set {
                station: Station::End,
                eff: 1500,
            },
            500,
        )
        .unwrap();
        assert_eq!(l.end, ms(1000));
        // 去掉偏移後是負值：不做
        assert_eq!(
            apply(
                &line(None, None, None),
                TimeAction::Set {
                    station: Station::Head,
                    eff: 100
                },
                500
            ),
            Err(Refusal::NegativeAfterOffset)
        );
        assert_eq!(
            apply(
                &line(Some(5), Some(5), None),
                TimeAction::Nudge {
                    station: Station::Head,
                    delta: -10
                },
                0
            ),
            Err(Refusal::NegativeAfterOffset)
        );
        assert_eq!(
            apply(
                &line(None, None, None),
                TimeAction::Set {
                    station: Station::Head,
                    eff: 400_000_000
                },
                0
            ),
            Err(Refusal::OutOfRange)
        );
        assert_eq!(
            apply(
                &line(None, None, None),
                TimeAction::Nudge {
                    station: Station::Head,
                    delta: 10
                },
                0
            ),
            Err(Refusal::NoTime)
        );
        assert_eq!(
            apply(
                &line(None, None, None),
                TimeAction::Set {
                    station: Station::Unit(9),
                    eff: 10
                },
                0
            ),
            Err(Refusal::NoStation)
        );
    }
}
