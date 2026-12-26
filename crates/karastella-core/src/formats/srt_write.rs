//! SRT 的 writer（`docs/spec/formats/srt.md` §6；README §10.3～§10.7）。
//!
//! 這一步做的：主軌的 cue（時間照 README §10.3 與 S-7）、照原文寫（§6.4，含「修正播放器讀不了的
//! 寫法」只換時間行）、模板（`srt.markup`）、換行的整理、跳脫不了的文字、括號內嵌的讀音、
//! 座標、原樣行、原檔位元組捷徑、會失去的資訊與 WriteError。
//! 翻譯與假名行照排法（同一個 cue／各自一個 cue）、同時歌詞與沒有配對的行各自一個 cue（README §10.3）。
//! 從 WebVTT 來的標記照 S-3 換成 SRT 的寫法；另存的翻譯檔由 `formats::separate` 組好文件後交給這裡寫。

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::formats::FormatId;
use crate::formats::lrc_write::time_only;
use crate::formats::srt_read::{coordinates, is_broken_time_line, parse_time_line, strip_markup};
use crate::formats::sublayout;
use crate::formats::write::{
    Encoder, FileRole, LineEnding, Losses, OutFile, PosKey, PrefixOutput, SimultaneousOutput,
    SubtitleLayout, WriteError, WriteOptions, WriteOutput,
};
use crate::ir::{Document, Line, LineKind, Ms, TagOrigin, TrackRole};
use crate::lines::is_blank;
use crate::time::{CueTimes, TimeContext, TimeIndex, TrackTimes};

/// WebVTT 的 cue 文字（`vtt.markup`）換成 SRT 的寫法（§6.3；README §10.12 S-3）：
/// `<b>`、`<i>`、`<u>` 照寫（小寫、拿掉 class 與註記）；時間戳、`<ruby>`、`<rt>…</rt>` 整段拿掉
/// （讀音與逐字時間由各自的會失去列）；`<c>`、`<v>`、`<lang>` 與略過的標籤拿掉；字元參照解開；
/// 標記配成對（沒開就關的拿掉、交錯的關掉再重開、沒關的在結尾補上）。
/// 回傳（各行、有沒有拿掉或改動標記）。
fn vtt_to_srt(m: &str) -> (Vec<String>, bool) {
    let mut out = String::new();
    let mut changed = false;
    let mut open: Vec<String> = Vec::new();
    let mut rt_depth = 0usize;
    let mut ruby_depth = 0usize;
    let mut i = 0usize;
    while i < m.len() {
        let c = m[i..].chars().next().unwrap_or('\u{FFFD}');
        if c == '<'
            && let Some(close) = m[i + 1..].find('>')
        {
            let inner = &m[i + 1..i + 1 + close];
            i += close + 2;
            if inner.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                continue; // 時間戳
            }
            let (is_end, rest) = match inner.strip_prefix('/') {
                Some(r) => (true, r),
                None => (false, inner),
            };
            let name_end = rest
                .find(|ch: char| ch == '.' || ch.is_whitespace())
                .unwrap_or(rest.len());
            // WebVTT 的標籤名稱分大小寫（webvtt §3.5）：`<B>` 不是標籤，讀檔時略過
            let name = rest[..name_end].to_string();
            if rt_depth > 0 {
                if name == "rt" {
                    if is_end {
                        rt_depth -= 1;
                    } else {
                        rt_depth += 1;
                    }
                }
                continue;
            }
            match name.as_str() {
                // `<rt>` 只有在 `<ruby>` 裡才是讀音（外面的是略過的標籤，內容照樣是文字）
                "rt" if !is_end && ruby_depth > 0 => rt_depth = 1,
                "ruby" if !is_end => ruby_depth += 1,
                "ruby" => ruby_depth = ruby_depth.saturating_sub(1),
                "rt" if ruby_depth > 0 => {}
                "b" | "i" | "u" if is_end => {
                    let Some(k) = open.iter().rposition(|x| *x == name) else {
                        changed = true; // 沒開就關
                        continue;
                    };
                    let reopen: Vec<String> = open.drain(k + 1..).collect();
                    for x in reopen.iter().rev() {
                        out.push_str(&format!("</{x}>"));
                    }
                    open.pop();
                    out.push_str(&format!("</{name}>"));
                    for x in &reopen {
                        out.push_str(&format!("<{x}>"));
                    }
                    if !reopen.is_empty() {
                        changed = true;
                    }
                    open.extend(reopen);
                }
                "b" | "i" | "u" => {
                    if rest.len() != name.len() {
                        changed = true; // class、註記
                    }
                    out.push_str(&format!("<{name}>"));
                    open.push(name);
                }
                _ => changed = true,
            }
            continue;
        }
        if c == '&'
            && let Some((t, used)) = crate::formats::vtt_text::char_ref(&m[i..])
        {
            if rt_depth == 0 {
                out.push_str(&t);
            }
            i += used;
            continue;
        }
        if rt_depth == 0 {
            out.push(c);
        }
        i += c.len_utf8();
    }
    while let Some(x) = open.pop() {
        out.push_str(&format!("</{x}>"));
        changed = true;
    }
    (out.split('\n').map(str::to_string).collect(), changed)
}

/// 只有標點、符號、空白（沒有字母也沒有數字）。
fn chars_neutral(s: &str) -> bool {
    crate::chars::classes(s)
        .iter()
        .all(|c| *c == crate::chars::Class::Neutral)
}

/// `HH:MM:SS,mmm`（§6.2）。
pub fn fmt_time(ms: i64) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

/// 一個要寫的 cue，或第一個 cue 之前的原樣行。
enum Out {
    /// 第一個 cue 之前的原樣行。
    Pre(String),
    /// cue：時間行與文字各行；`start` 是有效開始（照時間插行用）。
    Cue {
        timing: String,
        text: Vec<String>,
        key: PosKey,
        at: Location,
        start: Option<i64>,
        /// 同一個 cue 裡接在 L 後面的行（假名行、羅馬字行、翻譯行）的位置鍵（模擬讀回用）。
        extra: Vec<PosKey>,
    },
}

/// 假名行：要寫的文字、照 `reading_raw` 寫的整個 cue（時間行, 文字各行）、independent 的結束。
struct KanaRow {
    text: String,
    raw: Option<(String, Vec<String>)>,
    end: Option<i64>,
}

struct Writer<'a> {
    doc: &'a Document,
    /// 逐行推算有效時間用的索引
    times: Rc<TimeIndex<'a>>,
    opts: &'a WriteOptions,
    same_format: bool,
    main_idx: usize,
    losses: Losses,
    /// 這次寫了假名行（或照原文寫進 cue）的主軌行。
    kana_written: std::collections::BTreeSet<usize>,
    /// 照原文、照模板寫出、而有播放器讀不了的寫法的 cue 數（README §10.8）。
    kept_mismatch: usize,
    singer_not_written: usize,
    /// 從 WebVTT 的模板乾淨地換成 SRT 標記的主軌行：`vtt.markup` 不列 loss.format_attrs。
    s3_clean: std::collections::BTreeSet<usize>,
}

/// 寫成 SRT。`original` 是原檔的位元組（原檔位元組捷徑用）。
pub fn write(
    doc: &Document,
    opts: &WriteOptions,
    original: Option<&[u8]>,
) -> Result<WriteOutput, WriteError> {
    let same_format = doc.source.as_ref().is_some_and(|s| s.format == "srt");
    let main_idx = doc
        .tracks
        .iter()
        .position(|t| t.role == TrackRole::Main)
        .unwrap_or(0);
    let mut w = Writer {
        doc,
        times: Rc::new(TimeIndex::new(doc)),
        opts,
        same_format,
        main_idx,
        losses: Losses::default(),
        kana_written: std::collections::BTreeSet::new(),
        kept_mismatch: 0,
        singer_not_written: 0,
        s3_clean: std::collections::BTreeSet::new(),
    };
    // 原檔位元組捷徑（ir-reference §9；README §10.6）
    if let (Some(bytes), Some(src)) = (original, &doc.source)
        && src.unedited
        && same_format
        && doc.tracks.iter().all(|t| t.role == TrackRole::Main)
        && opts.same_as_source(doc)
    {
        return Ok(WriteOutput {
            files: vec![OutFile {
                role: FileRole::Main,
                suffix: None,
                ext: "srt".into(),
                bytes: bytes.to_vec(),
            }],
            losses: Vec::new(),
            notices: Vec::new(),
        });
    }
    let outs = w.cues()?;
    w.other_losses();
    // 組成檔案：每個 cue 後面一個空行
    let nl = opts.newline.as_str();
    let mut enc = Encoder::new(opts.encoding);
    let mut text = String::new();
    let mut n = 0usize;
    let any_cue = outs.iter().any(|o| matches!(o, Out::Cue { .. }));
    let final_nl = doc
        .source
        .as_ref()
        .and_then(|s| s.final_newline)
        .unwrap_or(true);
    let count = outs.len();
    // 每個 cue：時間行的行號與文字各行的位置鍵（模擬讀回用）
    let mut cues: Vec<(u32, Vec<PosKey>)> = Vec::new();
    let mut line_no = 1usize;
    for (k, o) in outs.into_iter().enumerate() {
        match o {
            Out::Pre(s) => {
                line_no += s.matches('\n').count() + 1;
                text.push_str(&s);
                if any_cue || k + 1 < count || final_nl {
                    text.push_str(nl);
                }
            }
            Out::Cue {
                timing,
                text: lines,
                key,
                at,
                extra,
                ..
            } => {
                n += 1;
                cues.push((
                    u32::try_from(line_no + 1).unwrap_or(u32::MAX),
                    crate::formats::readback::cue_rows(lines.len(), key, &extra),
                ));
                line_no += lines.len() + 3;
                text.push_str(&n.to_string());
                text.push_str(nl);
                text.push_str(&timing);
                text.push_str(nl);
                for l in lines {
                    let (s, bad) = enc.sanitize(&l);
                    for _ in 0..bad {
                        w.losses.add("loss.encoding", key, at.clone());
                    }
                    text.push_str(&s);
                    text.push_str(nl);
                }
                text.push_str(nl);
            }
        }
    }
    let bytes = enc.encode(&text, opts.bom);
    let mut notices = Vec::new();
    // 讀回來的辨識（README §8.4）：時間換成這次寫出的座標（加上偏移）
    {
        let offset = i64::from(doc.meta.offset.as_ref().map_or(0, |o| o.ms.get()));
        let conv = |m: Ms| -> u32 {
            u32::try_from((i64::from(m.get()) + offset).max(0)).unwrap_or(u32::MAX)
        };
        crate::formats::readback::Sim {
            doc,
            losses: &mut w.losses,
            notices: &mut notices,
        }
        .readback(
            FormatId::Srt,
            opts.encoding,
            &bytes,
            &crate::formats::readback::Layout::Cues(cues),
            &conv,
        );
    }
    if w.kept_mismatch > 0 {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.player_mismatch_kept",
                "some writings that players cannot read were kept as in the source",
            )
            .arg("count", int(w.kept_mismatch)),
        );
    }
    if w.singer_not_written > 0 {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.singer_not_written",
                "singers of some lines are not written",
            )
            .arg("count", int(w.singer_not_written)),
        );
    }
    if opts.newline == LineEnding::Cr {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.cr_newline",
            "some readers do not accept a lone CR as a line ending",
        ));
    }
    if (opts.encoding == encoding_rs::UTF_16LE || opts.encoding == encoding_rs::UTF_16BE)
        && !opts.bom
    {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.utf16_no_bom",
                "UTF-16 without a BOM is not recognized by many players",
            )
            .arg("file", 0_i64),
        );
    }
    Ok(WriteOutput {
        files: vec![OutFile {
            role: FileRole::Main,
            suffix: None,
            ext: "srt".into(),
            bytes,
        }],
        losses: w.losses.finish(),
        notices,
    })
}

fn int(n: usize) -> ArgValue {
    ArgValue::Int(i64::try_from(n).unwrap_or(i64::MAX))
}

/// 時間行有表一（播放器讀不了）的寫法嗎（§3.2）。
fn has_player_mismatch(time_line: &str) -> bool {
    parse_time_line(time_line).is_some_and(|t| {
        [t.start, t.end]
            .iter()
            .any(|x| x.hour_digits.is_none() || !matches!(x.fraction, Some((',', 3))))
    })
}

impl<'a> Writer<'a> {
    fn main(&self) -> Option<&'a crate::ir::Track> {
        self.doc
            .tracks
            .get(self.main_idx)
            .filter(|t| t.role == TrackRole::Main)
    }

    fn at(&self, l: &Line, word: Option<usize>) -> Location {
        Location {
            track: self.main().map(|t| t.id),
            line: Some(l.id),
            word: word.and_then(|i| l.words.get(i).map(|w| w.id)),
            ..Location::default()
        }
    }

    fn key(&self, li: usize, word: Option<usize>) -> PosKey {
        (self.main_idx + 1, li + 1, word.map_or(0, |w| w + 1), 0)
    }

    fn loss(&mut self, code: &'static str, li: usize, l: &Line, word: Option<usize>) {
        let (k, at) = (self.key(li, word), self.at(l, word));
        self.losses.add(code, k, at);
    }

    /// 演唱者前綴（lrc-family §7.6；README §10.12 S-4）。
    fn prefix(&self, l: &Line) -> Option<String> {
        if l.words.iter().all(|w| is_blank(&w.text)) {
            return None;
        }
        match self.opts.prefix {
            PrefixOutput::Keep => l.singer_prefix.clone(),
            PrefixOutput::Rebuild => {
                let names: Vec<&str> = l
                    .singers
                    .iter()
                    .filter_map(|id| self.doc.singers.iter().find(|s| s.id == *id))
                    .map(|s| s.name.as_str())
                    .collect();
                (!names.is_empty()).then(|| format!("{}：", names.join("・")))
            }
            PrefixOutput::None => None,
        }
    }

    /// 這個 cue 要寫的文字（前綴＋各單位相接，括號內嵌的讀音；強調寫成 `<b>` 時另回傳那一版）。
    fn cue_text(&self, l: &Line) -> (String, Option<String>) {
        let mut plain = String::new();
        let mut bold = String::new();
        if let Some(p) = self.prefix(l) {
            plain.push_str(&p);
            bold.push_str(&p);
        }
        // 括號內嵌：每份讀音在範圍最後一個字之後緊接「（讀音）」
        let mut inserts: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
        // ルビ或兩者都寫括號內嵌（srt §6.3：「兩者」是括號內嵌加雙行）
        if self.opts.reading.ruby() {
            for (wi, w) in l.words.iter().enumerate() {
                for r in &w.readings {
                    if time_only(l, wi, r) {
                        continue;
                    }
                    let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                    let last = (wi + span - 1).min(l.words.len() - 1);
                    let last_len = l.words[last].text.chars().count();
                    let end = match r.base {
                        Some(b) => usize::try_from(b.to).unwrap_or(last_len).min(last_len),
                        None => last_len,
                    };
                    inserts
                        .entry((last, end))
                        .or_default()
                        .push(format!("（{}）", r.text));
                }
            }
        }
        let any_bold = self.opts.emphasis_bold && l.words.iter().any(|w| w.emphasis);
        for (wi, w) in l.words.iter().enumerate() {
            let mut t = String::new();
            for (ci, c) in w.text.chars().enumerate() {
                if let Some(v) = inserts.get(&(wi, ci)) {
                    v.iter().for_each(|x| t.push_str(x));
                }
                t.push(c);
            }
            if let Some(v) = inserts.get(&(wi, w.text.chars().count())) {
                v.iter().for_each(|x| t.push_str(x));
            }
            plain.push_str(&t);
            if w.emphasis && self.opts.emphasis_bold {
                bold.push_str(&format!("<b>{t}</b>"));
            } else {
                bold.push_str(&t);
            }
        }
        (plain, any_bold.then_some(bold))
    }

    /// 照原文寫的條件（README §10.6；§6.4）：raw 讀回來的文字與存的開始、結束都相同。
    fn raw_cue(&self, l: &Line, text: &str, has_bold: bool) -> Option<(String, Vec<String>)> {
        let raw = l.raw.as_deref()?;
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        if !self.same_format || offset != 0 || has_bold {
            return None;
        }
        let mut parts = raw.split('\n');
        let timing = parts.next()?.to_string();
        let lines: Vec<String> = parts.map(str::to_string).collect();
        let plain: Vec<String> = lines.iter().map(|x| strip_markup(x).0).collect();
        if plain.join("\n") != text {
            return None;
        }
        let (start, end) = match parse_time_line(&timing) {
            Some(t) => (clamp(t.start.ms), clamp(t.end.ms)),
            None if is_broken_time_line(&timing) => (None, None),
            None => return None,
        };
        (start == l.start && end == l.end).then_some((timing, lines))
    }

    /// 主軌的行 → cue（README §10.3；§6.1、§6.3、§6.4）：翻譯與假名行照排法寫進同一個 cue 或各自一個 cue，
    /// 同時歌詞行與沒有配對的行各自一個 cue，照開始插在組之間。
    #[allow(clippy::too_many_lines)]
    fn cues(&mut self) -> Result<Vec<Out>, WriteError> {
        let Some(main) = self.main() else {
            return Ok(Vec::new());
        };
        let ctx = TimeContext::without_audio(self.doc).with_cap(self.opts.last_word_cap_ms);
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(self.doc, main, ctx).indexed(&index);
        let first_lyric = main
            .lines
            .iter()
            .position(|l| l.kind == LineKind::Lyric)
            .unwrap_or(main.lines.len());
        let (paired, lonely) = sublayout::paired(self.doc, self.opts);
        let same = self.opts.subtitle_layout == SubtitleLayout::Same;
        let mut out = Vec::new();
        let mut negative: Vec<Location> = Vec::new();
        let mut too_big: Vec<Location> = Vec::new();
        // 寫出之後照前綴辨識讀回來的演唱者（看整首歌的證據，所以先一次算好）
        let sung: Vec<usize> = (0..main.lines.len())
            .filter(|&li| main.lines[li].kind != LineKind::Passthrough)
            .collect();
        let rows: Vec<crate::recognize::Written> = sung
            .iter()
            .map(|&li| {
                let l = &main.lines[li];
                crate::recognize::Written {
                    prefix: self.prefix(l),
                    text: l.words.iter().map(|w| w.text.as_str()).collect(),
                    info: l.marks.info,
                    no_singers: l.singers.is_empty(),
                }
            })
            .collect();
        let everyone = crate::recognize::everyone_names(self.doc);
        let read_back: std::collections::BTreeMap<usize, Vec<String>> = sung
            .into_iter()
            .zip(crate::recognize::readback(&rows, &everyone))
            .collect();
        for (li, l) in main.lines.iter().enumerate() {
            let key = self.key(li, None);
            let at = self.at(l, None);
            if l.kind == LineKind::Passthrough {
                let raw = l.raw.clone().unwrap_or_default();
                if self.same_format && is_broken_time_line(&raw) {
                    out.push(Out::Cue {
                        timing: raw,
                        text: Vec::new(),
                        key,
                        at,
                        start: None,
                        extra: Vec::new(),
                    });
                } else if self.same_format && li < first_lyric {
                    out.push(Out::Pre(raw));
                } else if !is_blank(&raw) {
                    self.loss("loss.passthrough", li, l, None);
                }
                continue;
            }
            let (text, bold) = self.cue_text(l);
            // 寫出之後照前綴辨識（含男女合唱前綴的延續）讀回來，演唱者不同的行列入 loss.singer（lrc-family §7.6）
            let prefix = self.prefix(l);
            let got = read_back.get(&li).cloned().unwrap_or_default();
            if !crate::recognize::same_people(self.doc, &l.singers, &got, &everyone) {
                self.loss("loss.singer", li, l, None);
            }
            if !l.singers.is_empty() && prefix.is_none() {
                // 提示「可以改選依目前演唱者重建」：已經選了重建時（沒寫出只因為沒有看得到的字）不提示
                if self.opts.prefix != PrefixOutput::Rebuild {
                    self.singer_not_written += 1;
                }
            }
            // 這一行的假名行與配對的羅馬字、翻譯行（README §10.3）
            let kana = self.kana_row(li, l, &text, same);
            if kana.is_some() {
                self.kana_written.insert(li);
            }
            let extra: Vec<(usize, usize)> = paired.get(&l.id).cloned().unwrap_or_default();
            // L 沒有看得到的字（沒有單位或只有空白）：L 自己不寫，配對的行照排法寫（README §10.3）
            let blank_main = l.words.iter().all(|w| is_blank(&w.text));
            // L 沒有單位、或只有標點、符號、空白：讀回來整組不分或主客對調，配對的行列 loss.track（同 lrc-family §7.5）
            let body: String = l.words.iter().map(|w| w.text.as_str()).collect();
            if l.words.is_empty() || chars_neutral(&body) {
                for &(ti, xi) in &extra {
                    self.track_loss("loss.track", ti, xi, None);
                }
            }
            // 同一個 cue：各行用換行接起來
            let mut joined = if blank_main {
                String::new()
            } else {
                text.clone()
            };
            let mut joined_bold = if blank_main { None } else { bold.clone() };
            let mut extra_keys: Vec<PosKey> = Vec::new();
            if same {
                let mut rows: Vec<String> = Vec::new();
                if let Some(k) = &kana {
                    rows.push(k.text.clone());
                    extra_keys.push((self.main_idx + 1, li + 1, 0, 1));
                }
                for &(ti, xi) in &extra {
                    let x = &self.doc.tracks[ti].lines[xi];
                    rows.push(x.words.iter().map(|w| w.text.as_str()).collect());
                    extra_keys.push((ti + 1, xi + 1, 0, 0));
                    if sublayout::has_own_time(x) {
                        self.track_loss("loss.pair_time", ti, xi, sublayout::inner_time(x));
                    }
                }
                for r in rows {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(&r);
                    if let Some(b) = joined_bold.as_mut() {
                        b.push('\n');
                        b.push_str(&r);
                    }
                }
            }
            let Some(ct) = times.cue_times(li) else {
                // 照原文寫：時間讀不出的 cue（README §10.6）
                if let Some((timing, lines)) = self.raw_cue(l, &joined, bold.is_some()) {
                    self.word_losses(li, l);
                    out.push(Out::Cue {
                        timing,
                        text: lines,
                        key,
                        at,
                        start: None,
                        extra: extra_keys.clone(),
                    });
                } else if l.words.iter().any(|w| !is_blank(&w.text)) {
                    self.loss("loss.untimed", li, l, None);
                }
                continue;
            };
            // 照原文寫
            let raw_cue = self.raw_cue(l, &joined, bold.is_some());
            let kept = raw_cue.is_some();
            if let Some((timing, lines)) = raw_cue {
                let timing = if has_player_mismatch(&timing) {
                    if self.opts.fix_player {
                        fix_timing(&timing)
                    } else {
                        self.kept_mismatch += 1;
                        timing
                    }
                } else {
                    timing
                };
                self.word_losses(li, l);
                out.push(Out::Cue {
                    timing,
                    text: lines,
                    key,
                    at,
                    start: Some(ct.start),
                    extra: extra_keys.clone(),
                });
            } else if !joined.is_empty() && !(blank_main && !same) {
                if ct.start < 0 {
                    negative.push(self.at(l, None));
                    continue;
                }
                if ct.end > i64::from(Ms::MAX) {
                    too_big.push(self.at(l, None));
                    continue;
                }
                if ct.dropped_end {
                    self.loss("loss.line_end", li, l, None);
                }
                if ct.capped {
                    self.loss("loss.duration_cap", li, l, None);
                }
                if let Some(lines) = self.cue_lines(li, l, &joined, joined_bold.as_ref()) {
                    let timing = self.timing_line(li, l, ct.start, ct.end);
                    self.word_losses(li, l);
                    out.push(Out::Cue {
                        timing,
                        text: lines,
                        key,
                        at,
                        start: Some(ct.start),
                        extra: extra_keys.clone(),
                    });
                }
            } else if !(blank_main && !same && (kana.is_some() || !extra.is_empty())) {
                continue; // 清空畫面的空行：不寫，不列入會失去
            }
            // 各自一個 cue 而 L 沒有看得到的字：L 的 cue 不寫，下面照樣寫它的假名行與配對的行
            // 各自一個 cue：假名行、羅馬字行、翻譯行依序
            if !same {
                if let Some(k) = kana {
                    let (timing, lines) = self.kana_cue(li, l, k, &ct, kept);
                    let lines: Vec<String> = lines.into_iter().filter(|x| !is_blank(x)).collect();
                    if !lines.is_empty() {
                        out.push(Out::Cue {
                            timing,
                            text: lines,
                            key: (self.main_idx + 1, li + 1, 0, 1),
                            at: self.at(l, None),
                            start: Some(ct.start),
                            extra: Vec::new(),
                        });
                    }
                }
                for &(ti, xi) in &extra {
                    if let Some(c) = self.own_cue(ti, xi)? {
                        out.push(c);
                    }
                }
            }
        }
        // 沒有配對的翻譯、羅馬字行與同時歌詞行：各自一個 cue，照開始插在組之間
        let mut standalone: Vec<(usize, usize)> = Vec::new();
        if same {
            for &(ti, xi) in &lonely {
                self.track_loss("loss.unpaired_line", ti, xi, None);
            }
        } else {
            standalone.extend(lonely.iter().copied());
        }
        if self.opts.simultaneous == SimultaneousOutput::Insert {
            for (ti, t) in self.doc.tracks.iter().enumerate() {
                if t.role == TrackRole::Simultaneous {
                    for (xi, x) in t.lines.iter().enumerate() {
                        if x.kind == LineKind::Lyric {
                            standalone.push((ti, xi));
                            self.track_loss("loss.track", ti, xi, None);
                        }
                    }
                }
            }
        }
        for (ti, xi) in standalone {
            let Some(c) = self.own_cue(ti, xi)? else {
                continue;
            };
            let Out::Cue { start: Some(s), .. } = &c else {
                out.push(c);
                continue;
            };
            let s = *s;
            // 有同一個開始的組：接在最後一個之後；沒有時放在第一個開始比它晚的 cue 之前
            let same_at = out
                .iter()
                .rposition(|o| matches!(o, Out::Cue { start: Some(x), .. } if *x == s));
            let later = out
                .iter()
                .position(|o| matches!(o, Out::Cue { start: Some(x), .. } if *x > s));
            match (same_at, later) {
                (Some(i), _) => out.insert(i + 1, c),
                (None, Some(i)) => out.insert(i, c),
                (None, None) => out.push(c),
            }
        }
        if !negative.is_empty() {
            return Err(error("write.negative_time", negative, None));
        }
        if !too_big.is_empty() {
            return Err(error(
                "write.out_of_range",
                too_big,
                Some(i64::from(Ms::MAX)),
            ));
        }
        Ok(out)
    }

    /// 時間行（§6.2；座標照原檔）。
    fn timing_line(&mut self, li: usize, l: &Line, start: i64, end: i64) -> String {
        let mut timing = format!("{} --> {}", fmt_time(start), fmt_time(end));
        if let Some(extra) = l.format_attrs.get("srt.timing_extra") {
            match coordinates(&format!(" {extra}")).filter(|_| self.same_format) {
                Some(c) => {
                    timing.push(' ');
                    timing.push_str(&c);
                }
                None => self.loss("loss.format_attrs", li, l, None),
            }
        }
        timing
    }

    /// 重新產生（或照模板）的文字各行（§6.3）；整理後沒有文字時 None。
    fn cue_lines(
        &mut self,
        li: usize,
        l: &Line,
        text: &str,
        bold: Option<&String>,
    ) -> Option<Vec<String>> {
        let markup = l.format_attrs.get("srt.markup");
        let template = markup
            .filter(|_| self.same_format && bold.is_none())
            .and_then(|m| {
                let lines: Vec<String> = m.split('\n').map(str::to_string).collect();
                let plain: Vec<String> = lines.iter().map(|x| strip_markup(x).0).collect();
                let tidy = lines.iter().all(|x| !is_blank(x)) && !lines.is_empty();
                (plain.join("\n") == text && tidy).then_some(lines)
            });
        // 從 WebVTT 來的行內標記（§6.3；README §10.12 S-3）：換成 SRT 的寫法，拿掉標記後要和這個 cue 的文字相同
        let template = template.or_else(|| {
            if self.same_format || markup.is_some() || bold.is_some() {
                return None;
            }
            let m = l.format_attrs.get("vtt.markup")?;
            let (lines, changed) = vtt_to_srt(m);
            let plain: Vec<String> = lines.iter().map(|x| strip_markup(x).0).collect();
            let tidy = lines.iter().all(|x| !is_blank(x)) && !lines.is_empty();
            if plain.join("\n") != text || !tidy {
                return None;
            }
            // 拿掉或改動了標記的，由換格式的 format_attrs 一起列（同一個位置只列一次）
            if !changed {
                self.s3_clean.insert(li);
            }
            Some(lines)
        });
        let from_template = template.is_some();
        if markup.is_some() && !from_template {
            self.loss("loss.format_attrs", li, l, None);
        }
        let raw_lines: Vec<String> = match template {
            // 模板裡沒有時間：時間行重新產生，一律是標準寫法
            Some(t) => t,
            None => bold
                .cloned()
                .unwrap_or_else(|| text.to_string())
                .split('\n')
                .map(str::to_string)
                .collect(),
        };
        // 換行的整理
        let kept: Vec<String> = raw_lines.iter().filter(|x| !is_blank(x)).cloned().collect();
        if kept.is_empty() {
            // 文字只有半形空白與 Tab 的 cue 不寫，不列會失去（沒有看得到的字，§6.3 的正規化表）
            return None;
        }
        if kept.len() != raw_lines.len() {
            self.loss("loss.line_break", li, l, None);
        }
        // 寫出後會被讀成別的東西的文字（§6.3）
        if !from_template {
            let bad = text.split('\n').any(|x| {
                parse_time_line(x).is_some() || is_broken_time_line(x) || strip_markup(x).1
            });
            if bad {
                self.loss("loss.text_as_tag", li, l, None);
            }
        }
        Some(kept)
    }

    /// 非主軌的一行寫成自己的 cue（各自一個 cue 的翻譯、羅馬字行，沒有配對的行，同時歌詞行）。
    fn own_cue(&mut self, ti: usize, xi: usize) -> Result<Option<Out>, WriteError> {
        let doc = self.doc;
        let track = &doc.tracks[ti];
        let x = &track.lines[xi];
        let at = Location {
            track: Some(track.id),
            line: Some(x.id),
            ..Location::default()
        };
        let key = (ti + 1, xi + 1, 0, 0);
        let (text, bold) = self.cue_text(x);
        let ctx = TimeContext::without_audio(doc).with_cap(self.opts.last_word_cap_ms);
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(doc, track, ctx).indexed(&index);
        // 照原文寫：從別的 cue 搬過來、還留著 raw 的行
        if let Some((timing, lines)) = self.raw_cue(x, &text, bold.is_some()) {
            let start = times.cue_times(xi).map(|c| c.start);
            return Ok(Some(Out::Cue {
                timing,
                text: lines,
                key,
                at,
                start,
                extra: Vec::new(),
            }));
        }
        let Some(ct) = times.cue_times(xi) else {
            if x.words.iter().any(|w| !is_blank(&w.text)) {
                self.track_loss("loss.untimed", ti, xi, None);
            }
            return Ok(None);
        };
        if ct.start < 0 {
            return Err(error("write.negative_time", vec![at], None));
        }
        if ct.end > i64::from(Ms::MAX) {
            return Err(error(
                "write.out_of_range",
                vec![at],
                Some(i64::from(Ms::MAX)),
            ));
        }
        let lines: Vec<String> = bold
            .unwrap_or(text)
            .split('\n')
            .filter(|s| !is_blank(s))
            .map(str::to_string)
            .collect();
        if lines.is_empty() {
            return Ok(None);
        }
        self.track_word_losses(ti, xi);
        Ok(Some(Out::Cue {
            timing: format!("{} --> {}", fmt_time(ct.start), fmt_time(ct.end)),
            text: lines,
            key,
            at,
            start: Some(ct.start),
            extra: Vec::new(),
        }))
    }

    /// L 的假名行（README §10.3、§10.4；lrc-family §7.4）：要寫的文字、照 `reading_raw` 寫的整個 cue、結束。
    fn kana_row(&mut self, li: usize, l: &Line, text: &str, same: bool) -> Option<KanaRow> {
        if !self.opts.reading.dual() {
            if l.format_attrs.contains_key("reading_raw") {
                let computed = sublayout::kana_text(l);
                self.reading_form(li, l, &computed);
            }
            return None;
        }
        let raw = l.format_attrs.get("reading_raw");
        let basis_ok = raw.is_some()
            && l.format_attrs
                .get("reading_raw_basis")
                .is_some_and(|b| *b == crate::recognize::basis(l, &self.doc.singers));
        let prefix = self
            .prefix(l)
            .map(|p| sublayout::kana_prefix(self.doc, l, &p));
        let generated = format!(
            "{}{}",
            prefix.clone().unwrap_or_default(),
            sublayout::kana_text(l)
        );
        let own = sublayout::kana_own_times(l);
        // 原文優先：同一個 cue 時是 cue 裡的片段，各自一個 cue 時是整個 cue。只有寫回同一種格式時：別種格式的寫法
        // （時間行、行內的時間標籤）在這裡是錯的
        if basis_ok
            && self.same_format
            && let Some(r) = raw
        {
            let whole = r.split_once('\n').is_some_and(|(t, _)| t.contains("-->"));
            if same && !whole && self.main_unchanged(l) {
                let plain = strip_markup(r).0;
                return Some(KanaRow {
                    text: plain,
                    raw: None,
                    end: None,
                });
            }
            if !same
                && whole
                && let Some((t, rest)) = r.split_once('\n')
            {
                return Some(KanaRow {
                    text: generated,
                    raw: Some((
                        t.to_string(),
                        rest.split('\n').map(str::to_string).collect(),
                    )),
                    end: self.kana_end(l),
                });
            }
        }
        if raw.is_some() {
            self.reading_form(li, l, &generated);
        }
        // 雙行冗餘摺疊：同一個 cue 一律摺；各自一個 cue 照選項（README §10.4）
        let body = text
            .strip_prefix(prefix.as_deref().unwrap_or(""))
            .unwrap_or(text);
        let folded = generated == text || sublayout::kana_text(l) == body;
        // 各自一個 cue／事件時：前綴的讀音（演唱者的讀音）和主行的前綴不同就不算相同，照寫（lrc-family §7.4）
        let prefix_same = prefix == self.prefix(l);
        if folded && (same || (self.opts.dual_fold && !own && prefix_same)) {
            return None;
        }
        // SRT 寫不出假名行的時間：照單位列在 other_losses
        Some(KanaRow {
            text: generated,
            raw: None,
            end: self.kana_end(l),
        })
    }

    /// 時間獨立的假名行的結束。
    fn kana_end(&self, l: &Line) -> Option<i64> {
        let offset = self
            .doc
            .meta
            .offset
            .as_ref()
            .map_or(0, |o| i64::from(o.ms.get()));
        l.reading_end
            .filter(|_| l.reading_timing == crate::ir::ReadingTiming::Independent)
            .map(|e| i64::from(e.get()) + offset)
    }

    /// 這一行的文字從讀入之後沒有改過。
    fn main_unchanged(&self, l: &Line) -> bool {
        let Some((_, body)) = l.raw.as_deref().and_then(|r| r.split_once('\n')) else {
            return false;
        };
        let plain: Vec<String> = body.split('\n').map(|x| strip_markup(x).0).collect();
        sublayout::text_unchanged(l, self.prefix(l).as_deref(), &plain.join("\n"))
    }

    /// 各自一個 cue 的假名行：時間行與文字。`kept`：L 照原文寫出，原本的 cue 也照寫（lrc-family §7.9）；
    /// 否則時間照現在的，文字沒有動到時沿用原本的寫法。
    fn kana_cue(
        &mut self,
        li: usize,
        l: &Line,
        k: KanaRow,
        ct: &CueTimes,
        kept: bool,
    ) -> (String, Vec<String>) {
        let generated: Vec<String> = k.text.split('\n').map(str::to_string).collect();
        let end = k.end.filter(|e| *e > ct.start).unwrap_or(ct.end);
        let mut timing = format!("{} --> {}", fmt_time(ct.start), fmt_time(end));
        let Some((t, lines)) = k.raw else {
            return (timing, generated);
        };
        if kept {
            return (t, lines);
        }
        if let Some(rest) = parse_time_line(&t).map(|x| x.rest).filter(|r| !is_blank(r)) {
            match coordinates(rest) {
                Some(c) => {
                    timing.push(' ');
                    timing.push_str(&c);
                }
                None => self.loss("loss.format_attrs", li, l, None),
            }
        }
        let plain: Vec<String> = lines.iter().map(|x| strip_markup(x).0).collect();
        if self.main_unchanged(l) || plain == generated {
            return (timing, lines);
        }
        self.reading_form(li, l, &k.text);
        if plain != lines {
            self.loss("loss.format_attrs", li, l, None);
        }
        (timing, generated)
    }

    /// `loss.reading_form`（lrc-family §7.4「重寫時列出」；比對時兩邊都拿掉行內標記，srt §6.3）。
    fn reading_form(&mut self, li: usize, l: &Line, computed: &str) {
        let Some(r) = l.format_attrs.get("reading_raw") else {
            return;
        };
        let body = match r.split_once('\n') {
            Some((t, rest)) if t.contains("-->") => rest.to_string(),
            _ => r.clone(),
        };
        let raw_text: Vec<String> = body.split('\n').map(|x| strip_markup(x).0).collect();
        if raw_text.join("\n").trim_end() != computed.trim_end() {
            self.loss("loss.reading_form", li, l, None);
        }
    }

    /// 非主軌的行的會失去。
    fn track_loss(&mut self, code: &'static str, ti: usize, xi: usize, word: Option<usize>) {
        let t = &self.doc.tracks[ti];
        let x = &t.lines[xi];
        self.losses.add(
            code,
            (ti + 1, xi + 1, word.map_or(0, |i| i + 1), 0),
            Location {
                track: Some(t.id),
                line: Some(x.id),
                word: word.and_then(|i| x.words.get(i)).map(|w| w.id),
                ..Location::default()
            },
        );
    }

    /// 非主軌的行寫成自己的 cue 時，單位的時間與邊界寫不出（同 [`Self::word_losses`]）。
    fn track_word_losses(&mut self, ti: usize, xi: usize) {
        let t = &self.doc.tracks[ti];
        let x = &t.lines[xi];
        for (wi, w) in x.words.iter().enumerate() {
            let at = Location {
                track: Some(t.id),
                line: Some(x.id),
                word: Some(w.id),
                ..Location::default()
            };
            let key = (ti + 1, xi + 1, wi + 1, 0);
            if w.start.is_some() && !(wi == 0 && (x.start.is_none() || w.start == x.start)) {
                self.losses.add("loss.word_time", key, at.clone());
            }
            if w.end.is_some() {
                self.losses.add("loss.word_end", key, at.clone());
            }
            if wi > 0 {
                self.losses.add("loss.unit_boundary", key, at);
            }
        }
    }

    /// SRT 沒有逐字時間（§6.3）：和 Simple LRC 同樣計法。
    fn word_losses(&mut self, li: usize, l: &Line) {
        for (wi, w) in l.words.iter().enumerate() {
            if w.start.is_some() && !(wi == 0 && (l.start.is_none() || w.start == l.start)) {
                self.loss("loss.word_time", li, l, Some(wi));
            }
            if w.end.is_some() {
                self.loss("loss.word_end", li, l, Some(wi));
            }
            if wi > 0 {
                self.loss("loss.unit_boundary", li, l, Some(wi));
            }
        }
    }

    /// 檔頭、讀音、聲部、強調、格式屬性、非主軌（README §10.3；§6.5）。
    fn other_losses(&mut self) {
        let doc = self.doc;
        let tags = &doc.meta.tags;
        let readable: Vec<usize> = tags
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.key.eq_ignore_ascii_case("offset")
                    && matches!(t.origin, TagOrigin::Lrc | TagOrigin::Spec)
                    && offset_ok(&t.value)
            })
            .map(|(i, _)| i)
            .collect();
        let adopted = doc.meta.offset.as_ref().and_then(|o| {
            readable.iter().copied().find(|i| {
                Some(&tags[*i].value) == o.raw.as_ref()
                    || o.raw.is_none() && Some(*i) == readable.first().copied()
            })
        });
        for (i, t) in tags.iter().enumerate() {
            let lower = t.key.to_ascii_lowercase();
            let ruby = t.origin == TagOrigin::Spec
                && lower
                    .strip_prefix("ruby")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            if ruby {
                continue;
            }
            let at = Location {
                tag: u32::try_from(i).ok(),
                ..Location::default()
            };
            let key = (0, 0, 0, i + 1);
            if readable.contains(&i) {
                if Some(i) != adopted {
                    self.losses.add("loss.offset_tag", key, at);
                }
            } else if !(t.origin == TagOrigin::Vtt && t.key == "WEBVTT" && t.value.is_empty()) {
                // WebVTT 的簽章標籤值是空的時沒有資訊，不列（README §10.3）
                self.losses.add("loss.meta", key, at);
            }
        }
        let Some(main) = self.main() else {
            return;
        };
        if main.default_part.is_some() {
            self.losses.add(
                "loss.part",
                (self.main_idx + 1, 0, 0, 0),
                Location {
                    track: Some(main.id),
                    ..Location::default()
                },
            );
        }
        let lines = main.lines.clone();
        for (li, l) in lines.iter().enumerate() {
            let s3 = self.s3_clean.contains(&li);
            let cross_attrs = l.format_attrs.keys().any(|k| {
                !k.starts_with("srt.")
                    && k != "reading_raw"
                    && k != "reading_raw_basis"
                    && !(s3 && k == "vtt.markup")
            }) || (!self.same_format
                && l.format_attrs.keys().any(|k| k.starts_with("srt.")));
            if cross_attrs {
                self.loss("loss.format_attrs", li, l, None);
            }
            let kana = self.kana_written.contains(&li);
            if l.reading_unaligned.is_some() && !kana {
                self.loss("loss.reading_unaligned", li, l, None);
            }
            if l.reading_end.is_some() {
                self.loss("loss.reading_time", li, l, None);
            }
            for (wi, w) in l.words.iter().enumerate() {
                if w.part.is_some() {
                    self.loss("loss.part", li, l, Some(wi));
                }
                if w.emphasis && !self.opts.emphasis_bold {
                    self.loss("loss.emphasis", li, l, Some(wi));
                }
                if !w.format_attrs.is_empty() {
                    self.loss("loss.format_attrs", li, l, Some(wi));
                }
                for r in &w.readings {
                    let timed = r.segments.iter().any(|s| s.start.is_some());
                    if !time_only(l, wi, r) && (!kana || self.opts.reading.ruby()) {
                        // 括號內嵌讀回來是文字；不輸出就是沒有（README §10.4）
                        self.loss("loss.reading", li, l, Some(wi));
                    }
                    if timed {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                }
            }
        }
        // 這次沒寫出的非主軌（寫出的已在 cues 裡列）
        let selected = sublayout::selected_tracks(doc, self.opts);
        for (ti, t) in doc.tracks.iter().enumerate() {
            let code = match t.role {
                TrackRole::Main => continue,
                TrackRole::Translation | TrackRole::Romanization if selected.contains(&ti) => {
                    continue;
                }
                TrackRole::Translation | TrackRole::Romanization => "loss.unpaired_line",
                TrackRole::Simultaneous if self.opts.simultaneous == SimultaneousOutput::Insert => {
                    continue;
                }
                TrackRole::Simultaneous => "loss.track",
            };
            for (li, l) in t.lines.iter().enumerate() {
                if l.kind == LineKind::Lyric {
                    self.losses.add(
                        code,
                        (ti + 1, li + 1, 0, 0),
                        Location {
                            track: Some(t.id),
                            line: Some(l.id),
                            ..Location::default()
                        },
                    );
                }
            }
        }
    }
}

fn offset_ok(v: &str) -> bool {
    let d = v.strip_prefix(['+', '-']).unwrap_or(v);
    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
}

fn clamp(ms: i64) -> Option<Ms> {
    Ms::new(u32::try_from(ms.clamp(0, i64::from(Ms::MAX))).unwrap_or(Ms::MAX))
}

/// 「修正播放器讀不了的寫法」：只把時間行裡的兩個時間換成標準寫法（§6.4）。
fn fix_timing(timing: &str) -> String {
    let Some(t) = parse_time_line(timing) else {
        return timing.to_string();
    };
    let lead = &timing[..t.start.pos];
    let b = timing.as_bytes();
    let mut i = t.start.pos;
    let _ = crate::formats::srt_read::read_time(b, &mut i);
    let mid_start = i;
    let mid = &timing[mid_start..t.end.pos];
    format!(
        "{lead}{}{mid}{}{}",
        fmt_time(t.start.ms.max(0)),
        fmt_time(t.end.ms.max(0)),
        t.rest
    )
}

fn error(code: &str, positions: Vec<Location>, max: Option<i64>) -> WriteError {
    let mut args = BTreeMap::from([("count".to_string(), int(positions.len()))]);
    if let Some(m) = max {
        args.insert("max".into(), ArgValue::Int(m));
    }
    WriteError {
        code: code.into(),
        args,
        positions,
        message: if code == "write.negative_time" {
            "some times become negative after applying the offset".into()
        } else {
            "some times exceed what this format can write".into()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S-3：WebVTT 的標記換成 SRT 的寫法（srt §6.3）。
    #[test]
    fn vtt_markup_to_srt() {
        let one = |m: &str| vtt_to_srt(m);
        // <b><i><u> 照寫，時間戳拿掉不算改動
        assert_eq!(
            one("<b>a</b><00:01.000><i>b</i>"),
            (vec!["<b>a</b><i>b</i>".to_string()], false)
        );
        // class 拿掉、<c>、<v> 拿掉、參照解開 → 改動
        assert_eq!(
            one("<i.x>a</i> <c>b</c> <v Ann>c</v> &amp;"),
            (vec!["<i>a</i> b c &".to_string()], true)
        );
        // 大寫不是標籤（略過）、<rt> 在 <ruby> 外面是略過的標籤、在裡面整段拿掉
        assert_eq!(
            one("<B>x</B> <rt>s</rt> <ruby>r<rt>る</rt></ruby>"),
            (vec!["x s r".to_string()], true)
        );
        // 沒開就關的拿掉、交錯的關掉再重開、沒關的補上
        assert_eq!(
            one("</i>a<b><i>b</b>c"),
            (vec!["a<b><i>b</i></b><i>c</i>".to_string()], true)
        );
        // 換行照分行
        assert_eq!(one("a\nb"), (vec!["a".to_string(), "b".to_string()], false));
    }

    #[test]
    fn times() {
        assert_eq!(fmt_time(3_723_004), "01:02:03,004");
        assert_eq!(
            fix_timing("  00:01,5 --> 00:00:02.25  X1:1 X2:2 Y1:3 Y2:4"),
            "  00:00:01,500 --> 00:00:02,250  X1:1 X2:2 Y1:3 Y2:4"
        );
    }
}
