//! WebVTT 的 writer（`docs/spec/formats/webvtt.md` §6；README §10.3～§10.7）。
//!
//! 這一步做的：檔頭、原樣行、cue 的順序（§11 VTT-1）、識別碼與設定、照原文寫（§6.5）、
//! 照模板寫（§6.4：時間戳照角色換值、插入、拿掉，照模板的文件順序套時間順序限制，寫完驗證；
//! 文字的處理在 `vtt_retime`）、重新產生（§6.3：時間戳與時間順序限制、`<ruby>`、`<v>`、
//! `<lang>`、`<b>`、跳脫、換行的整理）、會失去的資訊。
//! 翻譯與假名行的排法和其他字幕格式共用（`formats::sublayout`；假名行 cue 的模板是 §6.4 第 8 點），
//! 從 SRT 來的標記照 S-3 換成 WebVTT 的寫法；另存的翻譯檔由 `formats::separate` 組好文件後交給這裡寫。

use std::collections::BTreeSet;
use std::rc::Rc;

use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::encoding::Method;
use crate::formats::FormatId;
use crate::formats::lrc_write::time_only;
use crate::formats::read::ReadOptions;
use crate::formats::sublayout;
use crate::formats::vtt_read;
use crate::formats::vtt_retime::{Edits, Role};
use crate::formats::vtt_text;
use crate::formats::write::{
    Encoder, FileRole, Losses, OutFile, PosKey, PrefixOutput, SimultaneousOutput, SubtitleLayout,
    WriteError, WriteOptions, WriteOutput,
};
use crate::ir::{Document, Line, LineKind, Ms, Reading, TagOrigin, Track, TrackRole};
use crate::lines::is_blank;
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// `hh:mm:ss.ttt`，或 `omit_hours` 而且不到 1 小時時 `mm:ss.ttt`（§6.2）。
pub fn fmt_time(ms: i64, omit_hours: bool) -> String {
    let ms = ms.max(0);
    let (h, m, s, f) = (
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000,
    );
    if omit_hours && h == 0 {
        format!("{m:02}:{s:02}.{f:03}")
    } else {
        format!("{h:02}:{m:02}:{s:02}.{f:03}")
    }
}

/// 跳脫（§6.3）：`&`、`<`、`>`；U+0000 → U+FFFD；U+000D → 半形空白。回傳（文字、換掉的 NUL 數、CR 數）。
fn escape(s: &str) -> (String, usize, usize) {
    let mut out = String::with_capacity(s.len());
    let (mut nul, mut cr) = (0, 0);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\0' => {
                nul += 1;
                out.push('\u{FFFD}');
            }
            '\r' => {
                cr += 1;
                out.push(' ');
            }
            c => out.push(c),
        }
    }
    (out, nul, cr)
}

/// 一個要寫的區塊。
struct Block {
    lines: Vec<String>,
    /// 排序用的開始（cue 才有）。
    start: Option<i64>,
    is_cue: bool,
    /// 第一個 cue 之前要放的（STYLE、REGION）。
    early: bool,
    /// cue 的位置鍵與同一個 cue 裡接在 L 後面的行（假名行、羅馬字行、翻譯行）的位置鍵（模擬讀回用）。
    key: Option<PosKey>,
    extra: Vec<PosKey>,
}

/// 假名行：要寫的文字、照 `reading_raw` 寫的整個 cue（各自一個 cue 時）。
struct KanaRow {
    text: String,
    raw: Option<Vec<String>>,
}

struct Writer<'a> {
    doc: &'a Document,
    /// 逐行推算有效時間用的索引
    times: Rc<TimeIndex<'a>>,
    opts: &'a WriteOptions,
    same_format: bool,
    omit_hours: bool,
    main_idx: usize,
    /// 目前在寫的軌（會失去的資訊的位置）。
    cur: usize,
    /// 這次寫了假名行的主軌行。
    kana_written: BTreeSet<usize>,
    /// 前綴已經在文字裡（假名行的 cue）。
    no_prefix: bool,
    losses: Losses,
    kept_mismatch: usize,
    /// 從 SRT 的模板乾淨地換成 WebVTT 標記的主軌行：`srt.markup` 不列 loss.format_attrs。
    s3_clean: std::collections::BTreeSet<usize>,
    /// 同一個 cue 裡接在 L 後面的各行（已跳脫、需要時已包自己的 `<lang>`）：[`Self::generate`] 在包
    /// 整個 cue 的 `<lang>` 之前接上（§6.3「有 X 時整個 cue 包」）。
    cue_tail: Vec<String>,
    /// 同一個 cue 的假名行（cue_tail 的第一行）：L 一個時間戳都沒寫時，[`Self::generate`] 用它在掃光點寫時間戳
    /// （§6.3「假名行、羅馬字行、翻譯行」的例外）；（假名行、是不是 independent、有沒有自己的時間）。
    cue_kana: Option<(Line, bool, bool)>,
    /// 正在產生 cue_tail 裡的一行（不包 `<lang>`、不接 cue_tail）。
    in_tail: bool,
    ids: BTreeSet<String>,
}

/// 寫成 WebVTT（一律 UTF-8）。
pub fn write(
    doc: &Document,
    opts: &WriteOptions,
    original: Option<&[u8]>,
) -> Result<WriteOutput, WriteError> {
    let src = doc.source.as_ref();
    let same_format = src.is_some_and(|s| s.format == "vtt");
    let main_idx = doc
        .tracks
        .iter()
        .position(|t| t.role == TrackRole::Main)
        .unwrap_or(0);
    let sig_ok = doc
        .meta
        .tags
        .iter()
        .find(|t| t.origin == TagOrigin::Vtt)
        .and_then(|t| t.raw.as_deref())
        .is_some_and(|r| {
            r.strip_prefix("WEBVTT")
                .is_some_and(|x| x.is_empty() || x.starts_with([' ', '\t']))
        });
    // 原檔位元組捷徑（README §10.6：簽章錯、不是 UTF-8 的不走）
    if let (Some(bytes), Some(s)) = (original, src)
        && s.unedited
        && same_format
        && sig_ok
        && s.encoding.as_deref() == Some("utf-8")
        && doc.tracks.iter().all(|t| t.role == TrackRole::Main)
        && opts.same_as_source(doc)
    {
        return Ok(WriteOutput {
            files: vec![OutFile {
                role: FileRole::Main,
                suffix: None,
                ext: "vtt".into(),
                bytes: bytes.to_vec(),
            }],
            losses: Vec::new(),
            notices: Vec::new(),
        });
    }
    let mut w = Writer {
        doc,
        times: Rc::new(TimeIndex::new(doc)),
        opts,
        same_format,
        omit_hours: src
            .and_then(|s| s.options.get("vtt.hours"))
            .map(String::as_str)
            == Some("omit"),
        main_idx,
        cur: main_idx,
        kana_written: BTreeSet::new(),
        no_prefix: false,
        losses: Losses::default(),
        kept_mismatch: 0,
        s3_clean: std::collections::BTreeSet::new(),
        cue_tail: Vec::new(),
        cue_kana: None,
        in_tail: false,
        ids: BTreeSet::new(),
    };
    let header = w.header();
    let blocks = w.blocks()?;
    w.other_losses();
    // 組成：檔頭、空行、區塊之間一個空行
    let unsorted = src.and_then(|s| s.options.get("vtt.unsorted")).is_some();
    let mut ordered = order(blocks, unsorted);
    let early: Vec<Block> = {
        let (e, rest): (Vec<Block>, Vec<Block>) = ordered.drain(..).partition(|b| b.early);
        ordered = rest;
        e
    };
    let nl = opts.newline.as_str();
    let mut text = header.join(nl);
    // 每個 cue：時間行的行號與文字各行的位置鍵（模擬讀回用）
    let mut cues: Vec<(u32, Vec<PosKey>)> = Vec::new();
    let mut line_no: usize = header.iter().map(|h| h.matches('\n').count() + 1).sum();
    for b in early.iter().chain(ordered.iter()) {
        text.push_str(nl);
        text.push_str(nl);
        text.push_str(&b.lines.join(nl));
        let first = line_no + 2;
        if let (true, Some(key)) = (b.is_cue, b.key)
            && let Some(t) = b.lines.iter().position(|x| x.contains("-->"))
        {
            cues.push((
                u32::try_from(first + t).unwrap_or(u32::MAX),
                crate::formats::readback::cue_rows(b.lines.len() - t - 1, key, &b.extra),
            ));
        }
        line_no = first
            + b.lines
                .iter()
                .map(|x| x.matches('\n').count() + 1)
                .sum::<usize>()
            - 1;
    }
    let final_nl = src.and_then(|s| s.final_newline).unwrap_or(true);
    if final_nl {
        text.push_str(nl);
    }
    let enc = Encoder::new(encoding_rs::UTF_8);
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
            FormatId::Vtt,
            encoding_rs::UTF_8,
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
    if unsorted {
        let starts: Vec<i64> = ordered.iter().filter_map(|b| b.start).collect();
        let n = starts.windows(2).filter(|p| p[1] < p[0]).count();
        if n > 0 {
            notices.push(
                Diagnostic::new(
                    Severity::Info,
                    "export.cue_order_kept",
                    "some cues are not in start-time order; browsers sort them",
                )
                .arg("count", int(n)),
            );
        }
    }
    Ok(WriteOutput {
        files: vec![OutFile {
            role: FileRole::Main,
            suffix: None,
            ext: "vtt".into(),
            bytes,
        }],
        losses: w.losses.finish(),
        notices,
    })
}

fn int(n: usize) -> ArgValue {
    ArgValue::Int(i64::try_from(n).unwrap_or(i64::MAX))
}

/// VTT-1：原檔沒排好時照歌詞的順序；否則照開始時間排（穩定），夾在中間的區塊跟著後面的 cue。
fn order(blocks: Vec<Block>, unsorted: bool) -> Vec<Block> {
    if unsorted {
        return blocks;
    }
    let mut groups: Vec<(Option<i64>, Vec<Block>)> = Vec::new();
    let mut pending: Vec<Block> = Vec::new();
    for b in blocks {
        if b.is_cue {
            let start = b.start;
            pending.push(b);
            groups.push((start, std::mem::take(&mut pending)));
        } else {
            pending.push(b);
        }
    }
    let mut sorted: Vec<(Option<i64>, Vec<Block>)> = groups;
    sorted.sort_by_key(|g| g.0.unwrap_or(i64::MAX));
    let mut out: Vec<Block> = sorted.into_iter().flat_map(|g| g.1).collect();
    out.extend(pending);
    out
}

impl<'a> Writer<'a> {
    fn main(&self) -> Option<&'a Track> {
        self.doc
            .tracks
            .get(self.main_idx)
            .filter(|t| t.role == TrackRole::Main)
    }

    fn key(&self, li: usize, word: Option<usize>) -> PosKey {
        (self.cur + 1, li + 1, word.map_or(0, |w| w + 1), 0)
    }

    fn loss(&mut self, code: &'static str, li: usize, l: &Line, word: Option<usize>) {
        let at = Location {
            track: self.doc.tracks.get(self.cur).map(|t| t.id),
            line: Some(l.id),
            word: word.and_then(|i| l.words.get(i).map(|w| w.id)),
            ..Location::default()
        };
        let k = self.key(li, word);
        // 讀音的時間已經在整行列過（同一個 cue 的假名行）：單位不再列
        if code == "loss.reading_time"
            && word.is_some()
            && self.losses.has(code, self.key(li, None))
        {
            return;
        }
        self.losses.add(code, k, at);
    }

    /// §6.1 第 1 點。
    fn header(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, t) in self.doc.meta.tags.iter().enumerate() {
            let at = Location {
                tag: u32::try_from(i).ok(),
                ..Location::default()
            };
            let key = (0, 0, 0, i + 1);
            if t.origin != TagOrigin::Vtt {
                let lower = t.key.to_ascii_lowercase();
                let ruby = lower
                    .strip_prefix("ruby")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
                if ruby && t.origin == TagOrigin::Spec {
                    continue;
                }
                let code = if lower == "offset" {
                    "loss.offset_tag"
                } else {
                    "loss.meta"
                };
                // 採用的偏移換算進時間，不算失去
                let adopted = lower == "offset"
                    && self
                        .doc
                        .meta
                        .offset
                        .as_ref()
                        .is_some_and(|o| o.raw.as_deref() == Some(t.value.as_str()));
                if !adopted {
                    self.losses.add(code, key, at);
                }
                continue;
            }
            if out.is_empty() {
                // 簽章：照 raw；簽章錯一律寫標準形
                let raw = t.raw.as_deref().unwrap_or("");
                let ok = t.key == "WEBVTT"
                    && raw
                        .strip_prefix("WEBVTT")
                        .is_some_and(|x| x.is_empty() || x.starts_with([' ', '\t']));
                if ok {
                    out.push(raw.to_string());
                } else if t.key == "WEBVTT" {
                    out.push(if t.value.is_empty() {
                        "WEBVTT".into()
                    } else {
                        format!("WEBVTT {}", t.value)
                    });
                } else {
                    out.push("WEBVTT".into());
                    match &t.raw {
                        Some(r) => out.push(r.clone()),
                        None => self.losses.add("loss.meta", key, at),
                    }
                }
                continue;
            }
            match &t.raw {
                Some(r) => out.push(r.clone()),
                None => self.losses.add("loss.meta", key, at),
            }
        }
        if out.is_empty() {
            out.push("WEBVTT".into());
        }
        out
    }

    /// 這一行有沒有表一（瀏覽器讀不了）的時間寫法、或沒有 `>` 的 `<`。
    fn has_mismatch(text: &str) -> bool {
        let opts = ReadOptions::default();
        let doc = format!("WEBVTT\n\n{text}\n");
        vtt_read::read(doc.as_bytes(), &opts).is_ok_and(|o| {
            o.diagnostics
                .iter()
                .any(|d| d.code == "time.player_mismatch" || d.code == "vtt.unclosed_tag")
        })
    }

    /// 把一個 cue（時間行＋文字）照 reader 讀回來，和 IR 的那一行比（§6.5 的項目）。
    fn reads_back_same(&self, l: &Line, cue: &str, times: bool) -> bool {
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let text = format!("WEBVTT\n\n{cue}\n");
        let Ok(out) = vtt_read::read(text.as_bytes(), &opts) else {
            return false;
        };
        let Some(b) = out.document.tracks[0].lines.first() else {
            return false;
        };
        if out.document.tracks[0].lines.len() != 1 || b.kind != LineKind::Lyric {
            return false;
        }
        let ruby = self.ruby_tags();
        let words = |x: &Line, d: &Document| -> Vec<String> {
            x.words
                .iter()
                .enumerate()
                .map(|(wi, w)| {
                    let rs: Vec<String> = w
                        .readings
                        .iter()
                        .filter(|r| !time_only(x, wi, r))
                        .map(|r| format!("{:?}", (r.text.clone(), r.base, r.span, &r.segments)))
                        .collect();
                    let _ = d;
                    format!(
                        "{:?}",
                        (
                            &w.text,
                            w.start,
                            w.end,
                            w.format_attrs.get("vtt.voice"),
                            if ruby { rs } else { Vec::new() }
                        )
                    )
                })
                .collect()
        };
        // 這次讀音輸出不含ルビ、而原文或模板裡有 `<ruby>`：不同（§6.4 第 1 點、§6.5）
        if !ruby && cue.contains("<ruby") {
            return false;
        }
        let names = |x: &Line, d: &Document| -> Vec<String> {
            x.singers
                .iter()
                .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
                .map(|s| s.name.clone())
                .collect()
        };
        words(l, self.doc) == words(b, &out.document)
            && names(l, self.doc) == names(b, &out.document)
            && l.format_attrs.get("vtt.lang") == b.format_attrs.get("vtt.lang")
            && (!times || (l.start == b.start && l.end == b.end))
    }

    /// 同一個 cue 的排法下照原文寫（README §10.6 第 1～3 步）：raw 讀回來在行的交界切開，
    /// L 那一段照 §6.5 的項目比，其餘各行比文字。
    fn reads_back_split(&self, l: &Line, raw: &str, extras: &[String]) -> bool {
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let text = format!("WEBVTT\n\n{raw}\n");
        let Ok(out) = vtt_read::read(text.as_bytes(), &opts) else {
            return false;
        };
        let Some(b) = out.document.tracks[0].lines.first() else {
            return false;
        };
        if out.document.tracks[0].lines.len() != 1 || b.kind != LineKind::Lyric {
            return false;
        }
        let whole: String = b.words.iter().map(|w| w.text.as_str()).collect();
        let l_text: String = l.words.iter().map(|w| w.text.as_str()).collect();
        let mut want = l_text.clone();
        for e in extras {
            want.push('\n');
            want.push_str(e);
        }
        if whole != want {
            return false;
        }
        // 其餘各行：照 README §10.2 第 4 點切開
        let chars: Vec<char> = whole.chars().collect();
        let mut start = l_text.chars().count() + 1;
        let mut picks = Vec::new();
        for (k, e) in extras.iter().enumerate() {
            let n = e.chars().count();
            picks.push(((start, start + n), u32::try_from(k + 1).unwrap_or(u32::MAX)));
            start += n + 1;
        }
        if start - 1 != chars.len() {
            return false;
        }
        let mut next = 1u32;
        let mut fresh = || {
            next += 1;
            crate::ir::Id::new(next).unwrap_or(l.id)
        };
        let (kept, _) = crate::recognize::split_cue_line(b, &picks, &|_| None, &mut fresh);
        let mut b2 = b.clone();
        b2.words = kept.words;
        let mut doc2 = out.document.clone();
        doc2.tracks[0].lines[0] = b2.clone();
        let s = Self::compare_line(self, l, &b2, &doc2);
        s && l.start == b.start && l.end == b.end
    }

    /// 兩行照 §6.5 的項目比（文字、單位、時間、讀音、演唱者、語言）。
    fn compare_line(&self, l: &Line, b: &Line, bd: &Document) -> bool {
        let ruby = self.ruby_tags();
        let words = |x: &Line| -> Vec<String> {
            x.words
                .iter()
                .enumerate()
                .map(|(wi, w)| {
                    let rs: Vec<String> = w
                        .readings
                        .iter()
                        .filter(|r| !time_only(x, wi, r))
                        .map(|r| format!("{:?}", (r.text.clone(), r.base, r.span, &r.segments)))
                        .collect();
                    format!(
                        "{:?}",
                        (
                            &w.text,
                            w.start,
                            w.end,
                            w.format_attrs.get("vtt.voice"),
                            if ruby { rs } else { Vec::new() }
                        )
                    )
                })
                .collect()
        };
        let names = |x: &Line, d: &Document| -> Vec<String> {
            x.singers
                .iter()
                .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
                .map(|s| s.name.clone())
                .collect()
        };
        words(l) == words(b)
            && names(l, self.doc) == names(b, bd)
            && l.format_attrs.get("vtt.lang") == b.format_attrs.get("vtt.lang")
    }

    /// L 的假名行（README §10.3、§10.4；webvtt §6.3～§6.5）。
    fn kana_row(&mut self, li: usize, l: &Line, same: bool) -> Option<KanaRow> {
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
        // 假名行的前綴：演唱者都有讀音時寫讀音（lrc-family §7.4）
        let prefix = self
            .prefix(l)
            .map(|p| sublayout::kana_prefix(self.doc, l, &p));
        let text_with = |t: &str| format!("{}{t}", prefix.clone().unwrap_or_default());
        let generated = text_with(&sublayout::kana_text(l));
        let own = sublayout::kana_own_times(l);
        // 原文優先：只有寫回同一種格式時（別種格式的寫法在這裡是錯的，例：SRT 的時間行用逗號）
        if basis_ok
            && self.same_format
            && let Some(r) = raw
        {
            let whole = r.lines().any(|x| x.contains("-->"));
            if same && !whole && self.main_unchanged(l) {
                let t: String = vtt_text::parse(r).base.iter().collect();
                return Some(KanaRow { text: t, raw: None });
            }
            if !same && whole {
                return Some(KanaRow {
                    text: generated,
                    raw: Some(r.split('\n').map(str::to_string).collect()),
                });
            }
        }
        if raw.is_some() {
            self.reading_form(li, l, &generated);
        }
        let l_text: String = l.words.iter().map(|w| w.text.as_str()).collect();
        let folded = sublayout::kana_text(l) == l_text;
        // 各自一個 cue／事件時：前綴的讀音（演唱者的讀音）和主行的前綴不同就不算相同，照寫（lrc-family §7.4）
        let prefix_same = prefix == self.prefix(l);
        if folded && (same || (self.opts.dual_fold && !own && prefix_same)) {
            return None;
        }
        // 同一個 cue：假名行的時間寫不寫得出要看 L 有沒有寫時間戳（webvtt §6.3），由 generate 判斷
        if same {
            let prefix = self
                .prefix(l)
                .map(|p| sublayout::kana_prefix(self.doc, l, &p));
            let independent = l.reading_timing == crate::ir::ReadingTiming::Independent;
            self.cue_kana = Some((sublayout::kana_line(l, prefix.as_deref()), independent, own));
        }
        Some(KanaRow {
            text: generated,
            raw: None,
        })
    }

    /// 這一行的文字從讀入之後沒有改過。
    fn main_unchanged(&self, l: &Line) -> bool {
        let Some((_, body)) = l.raw.as_deref().and_then(|r| r.split_once('\n')) else {
            return false;
        };
        let plain: String = vtt_text::parse(body).base.iter().collect();
        sublayout::text_unchanged(l, self.prefix(l).as_deref(), &plain)
    }

    /// `loss.reading_form`（lrc-family §7.4「重寫時列出」；webvtt §4.6 讀出 `<rt>` 外的文字）。
    fn reading_form(&mut self, li: usize, l: &Line, computed: &str) {
        let Some(r) = l.format_attrs.get("reading_raw") else {
            return;
        };
        let body: String = match r.lines().position(|x| x.contains("-->")) {
            Some(i) => r.split('\n').skip(i + 1).collect::<Vec<_>>().join("\n"),
            None => r.clone(),
        };
        let t: String = vtt_text::parse(&body).base.iter().collect();
        if t.trim_end() != computed.trim_end() {
            self.loss("loss.reading_form", li, l, None);
        }
    }

    /// 非主軌的一行寫成自己的 cue（翻譯、羅馬字、同時歌詞行；各自一個 cue 的假名行用 `kana_line`）。
    fn own_block(&mut self, ti: usize, xi: usize, x: &Line) -> Result<Option<Block>, WriteError> {
        let doc = self.doc;
        let track = &doc.tracks[ti];
        let offset = doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        let prev = self.cur;
        self.cur = ti;
        // 照原文寫：從別的 cue 搬過來、還留著 raw 的行
        if self.same_format
            && offset == 0
            && let Some(raw) = &x.raw
            && self.reads_back_same(x, raw, true)
        {
            self.cur = prev;
            return Ok(Some(Block {
                lines: raw.split('\n').map(str::to_string).collect(),
                start: x.start.map(|m| i64::from(m.get())),
                is_cue: true,
                early: false,
                key: Some((ti + 1, xi + 1, 0, 0)),
                extra: Vec::new(),
            }));
        }
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(
            doc,
            track,
            TimeContext::without_audio(doc).with_cap(self.opts.last_word_cap_ms),
        )
        .indexed(&index);
        let Some(ct) = times.cue_times(xi) else {
            if x.words.iter().any(|w| !is_blank(&w.text)) {
                self.loss("loss.untimed", xi, x, None);
            }
            self.cur = prev;
            return Ok(None);
        };
        if ct.start < 0 {
            self.cur = prev;
            return Err(WriteError {
                code: "write.negative_time".into(),
                args: [("count".to_string(), int(1))].into_iter().collect(),
                positions: vec![Location {
                    line: Some(x.id),
                    ..Location::default()
                }],
                message: "some times become negative after applying the offset".into(),
            });
        }
        let lines = self.generate(xi, x, ct.start, ct.end, offset);
        self.cur = prev;
        if lines.is_empty() {
            return Ok(None);
        }
        let mut all = vec![format!(
            "{} --> {}",
            fmt_time(ct.start, self.omit_hours),
            fmt_time(ct.end, self.omit_hours)
        )];
        all.extend(lines);
        Ok(Some(Block {
            lines: all,
            start: Some(ct.start),
            is_cue: true,
            early: false,
            key: Some((ti + 1, xi + 1, 0, 0)),
            extra: Vec::new(),
        }))
    }

    /// 各自一個 cue 的假名行 cue（README §10.3：開始＝L 的有效開始，結束＝L 的有效結束或 reading_end）。
    /// `kept`：L 照原文寫出，原本的假名行 cue 也照寫（lrc-family §7.9）；否則時間照現在的，原本的 cue 當模板（§6.3 第 8 步）。
    #[allow(clippy::too_many_arguments)]
    fn kana_block(
        &mut self,
        li: usize,
        l: &Line,
        k: KanaRow,
        start: i64,
        end: i64,
        kept: bool,
    ) -> Option<Block> {
        let raw = match k.raw {
            Some(lines) if kept => {
                return Some(Block {
                    lines,
                    start: Some(start),
                    is_cue: true,
                    early: false,
                    key: Some((self.main_idx + 1, li + 1, 0, 1)),
                    extra: Vec::new(),
                });
            }
            raw => raw,
        };
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        let prefix = self
            .prefix(l)
            .map(|p| sublayout::kana_prefix(self.doc, l, &p));
        let kl = sublayout::kana_line(l, prefix.as_deref());
        let kend = kl
            .end
            .map(|e| i64::from(e.get()) + i64::from(offset))
            .filter(|e| *e > start)
            .unwrap_or(end);
        let mut timing = format!(
            "{} --> {}",
            fmt_time(start, self.omit_hours),
            fmt_time(kend, self.omit_hours)
        );
        // 原本的 cue：識別碼、位置設定、文字
        let old = raw.as_ref().and_then(|ls| {
            let at = ls.iter().position(|x| x.contains("-->"))?;
            let settings: Vec<&str> = ls[at]
                .split_once("-->")?
                .1
                .split([' ', '\t', '\u{000C}'])
                .filter(|x| !x.is_empty())
                .skip(1)
                .collect();
            Some((
                ls[..at].to_vec(),
                settings.join(" "),
                ls[at + 1..].join("\n"),
            ))
        });
        let mut all: Vec<String> = Vec::new();
        if let Some((id, settings, _)) = &old {
            all.extend(id.iter().cloned());
            if !settings.is_empty() {
                timing.push(' ');
                timing.push_str(settings);
            }
        }
        // `no_prefix` 之前先看：比的時候要連前綴
        let same_text = self.main_unchanged(l);
        self.no_prefix = true;
        let mut lines = old
            .as_ref()
            .and_then(|(_, _, body)| self.retime(li, &kl, &timing, body, start, kend, offset))
            .map(|t| t.split('\n').map(str::to_string).collect::<Vec<_>>())
            .unwrap_or_default();
        if lines.is_empty() {
            lines = self.generate(li, &kl, start, kend, offset);
            if let Some((_, _, body)) = &old {
                // 沒有逐字的時間、原文也沒有改過：文字照原本的寫法
                let stamp = |x: &str| {
                    x.split('<')
                        .skip(1)
                        .any(|y| y.starts_with(|c: char| c.is_ascii_digit()))
                };
                if !stamp(body) && !stamp(&lines.join("\n")) && same_text {
                    lines = body.split('\n').map(str::to_string).collect();
                } else {
                    self.reading_form(li, l, &k.text);
                    if body
                        .split('<')
                        .skip(1)
                        .any(|y| !y.starts_with(|c: char| c.is_ascii_digit()))
                    {
                        self.loss("loss.format_attrs", li, l, None);
                    }
                }
            }
        }
        self.no_prefix = false;
        if lines.is_empty() {
            return None;
        }
        all.push(timing);
        all.extend(lines);
        Some(Block {
            lines: all,
            start: Some(start),
            is_cue: true,
            early: false,
            key: Some((self.main_idx + 1, li + 1, 0, 1)),
            extra: Vec::new(),
        })
    }

    /// 各自一個 cue：L 的 cue 之後依序寫假名行、羅馬字行、翻譯行的 cue。
    #[allow(clippy::too_many_arguments)]
    fn push_separate(
        &mut self,
        out: &mut Vec<Block>,
        li: usize,
        l: &Line,
        kana: Option<KanaRow>,
        extra: &[(usize, usize)],
        start: i64,
        end: i64,
        kept: bool,
    ) -> Result<(), WriteError> {
        if let Some(k) = kana
            && let Some(b) = self.kana_block(li, l, k, start, end, kept)
        {
            out.push(b);
        }
        for &(ti, xi) in extra {
            let x = &self.doc.tracks[ti].lines[xi];
            if let Some(b) = self.own_block(ti, xi, x)? {
                out.push(b);
            }
        }
        Ok(())
    }

    /// 主軌的行 → 區塊。
    fn blocks(&mut self) -> Result<Vec<Block>, WriteError> {
        let Some(main) = self.main() else {
            return Ok(Vec::new());
        };
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(
            self.doc,
            main,
            TimeContext::without_audio(self.doc).with_cap(self.opts.last_word_cap_ms),
        )
        .indexed(&index);
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        let (paired, lonely) = sublayout::paired(self.doc, self.opts);
        let same = self.opts.subtitle_layout == SubtitleLayout::Same;
        let mut out = Vec::new();
        let mut negative: Vec<Location> = Vec::new();
        let mut seen_cue = false;
        for (li, l) in main.lines.iter().enumerate() {
            if l.kind == LineKind::Passthrough {
                let raw = l.raw.clone().unwrap_or_default();
                if !self.same_format {
                    if !is_blank(&raw) {
                        self.loss("loss.passthrough", li, l, None);
                    }
                    continue;
                }
                let first = raw.lines().next().unwrap_or("");
                let style = first.trim_end() == "STYLE" || first.trim_end() == "REGION";
                out.push(Block {
                    lines: raw.split('\n').map(str::to_string).collect(),
                    start: None,
                    is_cue: false,
                    early: style && (!seen_cue || self.opts.fix_player),
                    key: None,
                    extra: Vec::new(),
                });
                continue;
            }
            let id = l.format_attrs.get("vtt.id").cloned();
            let id_line = |w: &mut Writer<'_>| -> Option<String> {
                let id = id.clone()?;
                if w.ids.insert(id.clone()) {
                    Some(id)
                } else {
                    w.loss("loss.format_attrs", li, l, None);
                    None
                }
            };
            // 假名行與配對的羅馬字、翻譯行（README §10.3）；上一行沒用到的 cue_kana 不留到這一行
            self.cue_kana = None;
            let kana = self.kana_row(li, l, same);
            if kana.is_some() {
                self.kana_written.insert(li);
            }
            let extra: Vec<(usize, usize)> = paired.get(&l.id).cloned().unwrap_or_default();
            // L 沒有單位、或只有標點、符號、空白：讀回來整組不分或主客對調，配對的行列 loss.track（同 lrc-family §7.5）
            let body: String = l.words.iter().map(|w| w.text.as_str()).collect();
            if l.words.is_empty() || chars_neutral(&body) {
                for &(ti, xi) in &extra {
                    let prev = self.cur;
                    self.cur = ti;
                    self.loss("loss.track", xi, &self.doc.tracks[ti].lines[xi], None);
                    self.cur = prev;
                }
            }
            let mut extras: Vec<String> = Vec::new();
            // 寫出的樣子：跳脫；其他來源、勾了「寫出語言標記」、那條軌的 lang 和 cue 的語言 X 不同時另外包 <lang>（§6.3）
            let mut extras_out: Vec<String> = Vec::new();
            let cue_lang = self.cue_lang(l);
            let mut extra_keys: Vec<PosKey> = Vec::new();
            if same {
                if let Some(k) = &kana {
                    extras.push(k.text.clone());
                    extras_out.push(esc(&k.text));
                    extra_keys.push((self.main_idx + 1, li + 1, 0, 1));
                }
                for &(ti, xi) in &extra {
                    let x = &self.doc.tracks[ti].lines[xi];
                    let row: String = x.words.iter().map(|w| w.text.as_str()).collect();
                    let own_lang = self.doc.tracks[ti].lang.clone().filter(|tl| {
                        !self.same_format && self.opts.lang_tags && Some(tl) != cue_lang.as_ref()
                    });
                    extras_out.push(match own_lang {
                        Some(tl) => format!("<lang {}>{}</lang>", esc(&tl), esc(&row)),
                        None => esc(&row),
                    });
                    extras.push(row);
                    extra_keys.push((ti + 1, xi + 1, 0, 0));
                    let own = x.start.is_some()
                        || x.end.is_some()
                        || x.words.iter().any(|w| w.start.is_some() || w.end.is_some());
                    if own {
                        let prev = self.cur;
                        self.cur = ti;
                        self.loss("loss.pair_time", xi, x, sublayout::inner_time(x));
                        self.cur = prev;
                    }
                }
            }
            let ct_all = times.cue_times(li);
            // 照原文寫（§6.5）
            let bold_needed = self.opts.emphasis_bold && l.words.iter().any(|w| w.emphasis);
            if self.same_format
                && offset == 0
                && !bold_needed
                && let Some(raw) = &l.raw
                && if extras.is_empty() {
                    self.reads_back_same(l, raw, true)
                } else {
                    self.reads_back_split(l, raw, &extras)
                }
            {
                let mismatch = Self::has_mismatch(raw);
                if !(mismatch && self.opts.fix_player) {
                    if mismatch {
                        self.kept_mismatch += 1;
                    }
                    let mut lines: Vec<String> = id_line(self).into_iter().collect();
                    lines.extend(raw.split('\n').map(str::to_string));
                    seen_cue = true;
                    out.push(Block {
                        lines,
                        start: l.start.map(|m| i64::from(m.get())),
                        is_cue: true,
                        early: false,
                        key: Some(self.key(li, None)),
                        extra: extra_keys.clone(),
                    });
                    if !same && let Some(ct) = ct_all {
                        self.push_separate(&mut out, li, l, kana, &extra, ct.start, ct.end, true)?;
                    }
                    continue;
                }
            }
            // L 沒有看得到的字、而有假名行或配對的行：L 自己不寫，那些行照排法寫（README §10.3）
            if l.words.iter().all(|w| is_blank(&w.text))
                && (kana.is_some() || !extra.is_empty())
                && let Some(ct) = ct_all.filter(|c| c.start >= 0)
            {
                if same {
                    if !extras.is_empty() {
                        let mut lines: Vec<String> = id_line(self).into_iter().collect();
                        lines.push(format!(
                            "{} --> {}",
                            fmt_time(ct.start, self.omit_hours),
                            fmt_time(ct.end, self.omit_hours)
                        ));
                        lines.extend(extras_out.iter().cloned());
                        seen_cue = true;
                        out.push(Block {
                            lines,
                            start: Some(ct.start),
                            is_cue: true,
                            early: false,
                            key: Some(self.key(li, None)),
                            extra: extra_keys.clone(),
                        });
                    }
                } else {
                    self.push_separate(&mut out, li, l, kana, &extra, ct.start, ct.end, false)?;
                }
                continue;
            }
            if l.words.iter().all(|w| w.text.is_empty()) {
                if id.is_some() {
                    self.loss("loss.format_attrs", li, l, None);
                }
                continue;
            }
            let Some(ct) = times.cue_times(li) else {
                if l.words.iter().any(|w| !is_blank(&w.text)) {
                    self.loss("loss.untimed", li, l, None);
                }
                continue;
            };
            if ct.start < 0 {
                negative.push(Location {
                    line: Some(l.id),
                    ..Location::default()
                });
                continue;
            }
            if ct.dropped_end {
                self.loss("loss.line_end", li, l, None);
            }
            if ct.capped {
                self.loss("loss.duration_cap", li, l, None);
            }
            let mut timing = format!(
                "{} --> {}",
                fmt_time(ct.start, self.omit_hours),
                fmt_time(ct.end, self.omit_hours)
            );
            if self.same_format
                && let Some(s) = l.format_attrs.get("vtt.settings")
            {
                let s: Vec<&str> = s
                    .split([' ', '\t', '\u{000C}'])
                    .filter(|x| !x.is_empty())
                    .collect();
                timing.push(' ');
                timing.push_str(&s.join(" "));
            }
            // 模板（§6.4）：時間戳照角色換值、插入、拿掉
            let markup = l
                .format_attrs
                .get("vtt.markup")
                .filter(|_| self.same_format);
            let templ = markup
                .filter(|_| !bold_needed && extras.is_empty())
                .and_then(|m| self.retime(li, l, &timing, m, ct.start, ct.end, offset));
            // 從 SRT 來的行內標記（§6.3；README §10.12 S-3）：換成 WebVTT 的寫法，再照模板插時間戳
            let templ = templ.or_else(|| {
                if self.same_format || markup.is_some() || bold_needed || !extras.is_empty() {
                    return None;
                }
                let (m, changed) = srt_to_vtt(l.format_attrs.get("srt.markup")?);
                let t = self.retime(li, l, &timing, &m, ct.start, ct.end, offset)?;
                // 拿掉或配對時改動了標記的，由換格式的 format_attrs 一起列
                if !changed {
                    self.s3_clean.insert(li);
                }
                Some(t)
            });
            let text_lines: Vec<String> = match templ {
                Some(m) => {
                    if Self::has_mismatch(&format!("{timing}\n{m}")) {
                        self.kept_mismatch += 1;
                    }
                    m.split('\n').map(str::to_string).collect()
                }
                None => {
                    if markup.is_some() {
                        self.loss("loss.format_attrs", li, l, None);
                    }
                    // 同一個 cue：假名行、羅馬字行、翻譯行只寫文字，接在 L 後面、整個 cue 的 <lang> 裡（webvtt §6.3）
                    self.cue_tail = extras_out.clone();
                    let lines = self.generate(li, l, ct.start, ct.end, offset);
                    self.cue_tail.clear();
                    if lines.is_empty() {
                        continue;
                    }
                    lines
                }
            };
            let mut lines: Vec<String> = id_line(self).into_iter().collect();
            lines.push(timing);
            lines.extend(text_lines);
            seen_cue = true;
            out.push(Block {
                lines,
                start: Some(ct.start),
                is_cue: true,
                early: false,
                key: Some(self.key(li, None)),
                extra: extra_keys.clone(),
            });
            if !same {
                self.push_separate(&mut out, li, l, kana, &extra, ct.start, ct.end, false)?;
            }
        }
        // 沒有配對的翻譯、羅馬字行與同時歌詞行：各自一個 cue（排序照 §11 VTT-1）
        let mut standalone: Vec<(usize, usize)> = Vec::new();
        if same {
            for &(ti, xi) in &lonely {
                let x = &self.doc.tracks[ti].lines[xi];
                let prev = self.cur;
                self.cur = ti;
                self.loss("loss.unpaired_line", xi, x, None);
                self.cur = prev;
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
                            let prev = self.cur;
                            self.cur = ti;
                            self.loss("loss.track", xi, x, None);
                            self.cur = prev;
                        }
                    }
                }
            }
        }
        for (ti, xi) in standalone {
            let x = &self.doc.tracks[ti].lines[xi];
            if let Some(b) = self.own_block(ti, xi, x)? {
                out.push(b);
            }
        }
        if !negative.is_empty() {
            return Err(WriteError {
                code: "write.negative_time".into(),
                args: [("count".to_string(), int(negative.len()))]
                    .into_iter()
                    .collect(),
                positions: negative,
                message: "some times become negative after applying the offset".into(),
            });
        }
        Ok(out)
    }

    /// 讀回一個 cue（時間行＋文字），只有一行歌詞時回傳那一行與文件。
    fn read_cue(cue: &str) -> Option<(Line, Document)> {
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let text = format!("WEBVTT\n\n{cue}\n");
        let out = vtt_read::read(text.as_bytes(), &opts).ok()?;
        let lines = &out.document.tracks.first()?.lines;
        if lines.len() != 1 || lines[0].kind != LineKind::Lyric {
            return None;
        }
        let l = lines[0].clone();
        Some((l, out.document))
    }

    /// 讀音寫成 `<ruby>`：讀音輸出含ルビ、沒勾「讀音以括號內嵌」（README §10.4）。
    fn ruby_tags(&self) -> bool {
        self.opts.reading.ruby() && !self.opts.reading_bracket
    }

    /// 這次要寫成 `<ruby>` 的讀音（不列會失去；條件同 [`Self::plan`]）。
    fn ruby_written(&self, l: &Line, wi: usize, r: &Reading) -> bool {
        let n = l.words.len();
        let voice = |i: usize| l.words[i].format_attrs.get("vtt.voice");
        let span = usize::try_from(r.span.max(1)).unwrap_or(1);
        let last = (wi + span - 1).min(n - 1);
        self.ruby_tags() && !time_only(l, wi, r) && (wi..=last).all(|k| voice(k) == voice(wi))
    }

    /// 一行在 cue 文字裡的結構（§6.4 第 1 點，不含時間）：文字、讀音（範圍與文字）、逐字的演唱者、語言。
    fn structure(&self, l: &Line, d: &Document, written: bool, prefix: &str) -> String {
        let mut text = prefix.to_string();
        let mut off = Vec::new();
        let mut acc = prefix.chars().count();
        for w in &l.words {
            off.push(acc);
            acc += w.text.chars().count();
            text.push_str(&w.text);
        }
        let n = l.words.len();
        let mut rubies: Vec<(usize, usize, String)> = Vec::new();
        for (wi, w) in l.words.iter().enumerate() {
            for r in &w.readings {
                let keep = if written {
                    self.ruby_written(l, wi, r)
                } else {
                    !time_only(l, wi, r)
                };
                if !keep {
                    continue;
                }
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                let last = (wi + span - 1).min(n - 1);
                let (a, b) = match r.base {
                    Some(x) => (
                        off[wi] + usize::try_from(x.from).unwrap_or(0),
                        off[last] + usize::try_from(x.to).unwrap_or(0),
                    ),
                    None => (off[wi], off[last] + l.words[last].text.chars().count()),
                };
                rubies.push((a, b, r.text.clone()));
            }
        }
        rubies.sort();
        let names: Vec<String> = l
            .singers
            .iter()
            .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
            .map(|s| normalize(&s.name))
            .collect();
        let per_unit = l
            .words
            .iter()
            .any(|w| w.format_attrs.contains_key("vtt.voice"));
        let whole = (!per_unit && !names.is_empty()).then(|| names.join("・"));
        let mut voices: Vec<Option<String>> = vec![whole.clone(); prefix.chars().count()];
        for w in &l.words {
            let v = if per_unit {
                w.format_attrs.get("vtt.voice").map(|s| normalize(s))
            } else {
                whole.clone()
            };
            voices.extend(w.text.chars().map(|_| v.clone()));
        }
        format!(
            "{:?}",
            (text, rubies, voices, names, l.format_attrs.get("vtt.lang"))
        )
    }

    /// 讀回來的單位與時間（§6.4 第 5 點的比對）。
    fn readback_key(cue: &str) -> Option<String> {
        let (b, d) = Self::read_cue(cue)?;
        let names: Vec<&str> = b
            .singers
            .iter()
            .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
            .map(|s| s.name.as_str())
            .collect();
        let words: Vec<String> = b
            .words
            .iter()
            .map(|w| {
                format!(
                    "{:?}",
                    (
                        &w.text,
                        w.start,
                        w.end,
                        w.format_attrs.get("vtt.voice"),
                        &w.readings
                    )
                )
            })
            .collect();
        Some(format!(
            "{:?}",
            (words, names, b.format_attrs.get("vtt.lang"))
        ))
    }

    /// §6.4：照模板寫；結構不同、或寫完驗證不過時回傳 None（由呼叫端重新產生）。
    #[allow(clippy::too_many_arguments)]
    fn retime(
        &mut self,
        li: usize,
        l: &Line,
        timing: &str,
        m: &str,
        cue_start: i64,
        cue_end: i64,
        offset: i32,
    ) -> Option<String> {
        // 第 1 點：比不含時間的結構
        let prefix = self.prefix(l).unwrap_or_default();
        let (b, bd) = Self::read_cue(&format!("{timing}\n{m}"))?;
        if !self.ruby_tags() && m.contains("<ruby") {
            return None;
        }
        if self.structure(l, self.doc, true, &prefix) != self.structure(&b, &bd, false, "") {
            return None;
        }
        let saved = std::mem::take(&mut self.losses);
        let out = self.retime_inner(li, l, m, &prefix, cue_start, cue_end, offset);
        // 第 5 點：寫完驗證——和重新產生的讀回來比
        let ok = match &out {
            Some(text) => {
                let held = std::mem::take(&mut self.losses);
                let generated = self.generate(li, l, cue_start, cue_end, offset);
                self.losses = held;
                let a = Self::readback_key(&format!("{timing}\n{text}"));
                a.is_some()
                    && a == Self::readback_key(&format!("{timing}\n{}", generated.join("\n")))
            }
            None => false,
        };
        let mine = std::mem::replace(&mut self.losses, saved);
        if ok {
            self.losses.append(mine);
            out
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn retime_inner(
        &mut self,
        li: usize,
        l: &Line,
        m: &str,
        prefix: &str,
        cue_start: i64,
        cue_end: i64,
        offset: i32,
    ) -> Option<String> {
        let plan = self.plan(li, l, cue_start, cue_end, offset);
        let n = l.words.len();
        let mut off = Vec::with_capacity(n + 1);
        let mut acc = prefix.chars().count();
        for w in &l.words {
            off.push(acc);
            acc += w.text.chars().count();
        }
        off.push(acc);
        // 這次要寫的角色
        let mut wants: Vec<(Role, i64)> = Vec::new();
        let mut rubies: Vec<(usize, usize)> = Vec::new();
        let mut ruby_unit: Vec<((usize, usize), usize)> = Vec::new();
        for i in 0..n {
            if let Some(s) = plan.starts[i] {
                wants.push((Role::Start(off[i]), s));
            }
            if let Some(e) = plan.ends[i] {
                wants.push((Role::End(off[i + 1]), e));
            }
        }
        for (first, from, last, to, segs) in &plan.rubies {
            let range = (off[*first] + from, off[*last] + to);
            rubies.push(range);
            ruby_unit.push((range, *first));
            let mut k = 0usize;
            for (text, start) in segs {
                if let Some(v) = start {
                    wants.push((Role::Seg(range.0, range.1, k), *v));
                }
                k += text.chars().count();
            }
        }
        let ct = vtt_text::parse(m);
        let mut ed = Edits::new(
            m,
            &ct,
            &rubies,
            &wants,
            self.omit_hours,
            self.opts.fix_player,
        );
        // 第 4 點：照模板的文件順序套時間順序限制
        let unit_from = |p: usize| off.iter().position(|&x| x == p);
        let mut last = cue_start;
        let mut prev_end: Option<(usize, usize)> = None;
        for idx in 0..ed.items().len() {
            let (role, ms) = (ed.items()[idx].role, ed.items()[idx].ms);
            if ms > last && ms < cue_end {
                last = ms;
                prev_end = match role {
                    Role::End(q) => Some((idx, q)),
                    _ => None,
                };
                continue;
            }
            ed.drop(idx);
            match role {
                Role::Start(p) => {
                    let u = unit_from(p).unwrap_or(0);
                    if let Some((pi, q)) = prev_end
                        && q == p
                    {
                        ed.drop(pi);
                        self.loss("loss.word_end", li, l, Some(u.saturating_sub(1)));
                    }
                    self.loss("loss.word_time", li, l, Some(u));
                }
                Role::End(q) => {
                    let u = unit_from(q).unwrap_or(1);
                    self.loss("loss.word_end", li, l, Some(u.saturating_sub(1)));
                }
                Role::Seg(a, b, _) => {
                    let u = ruby_unit.iter().find(|x| x.0 == (a, b)).map_or(0, |x| x.1);
                    self.loss("loss.reading_time", li, l, Some(u));
                }
            }
            prev_end = None;
        }
        // 第 3 點的 `loss.unit_boundary`：照寫出的時間戳
        let mut s_written = vec![false; n];
        let mut e_written = vec![false; n];
        for (idx, it) in ed.items().iter().enumerate() {
            if ed.is_dropped(idx) {
                continue;
            }
            match it.role {
                Role::Start(p) => {
                    if let Some(u) = unit_from(p) {
                        s_written[u] = true;
                    }
                }
                Role::End(q) => {
                    if let Some(u) = unit_from(q).filter(|&u| u > 0) {
                        e_written[u - 1] = true;
                    }
                }
                Role::Seg(..) => {}
            }
        }
        self.boundary_losses(li, l, &s_written, &e_written);
        Some(ed.render())
    }

    /// 前綴（lrc-family §7.6；README §10.12 S-4）。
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

    /// §6.3 第 1 點與第 4 點的讀音：這次要寫的時間戳（套時間順序限制之前）。
    #[allow(clippy::needless_range_loop)]
    fn plan(&mut self, li: usize, l: &Line, cue_start: i64, cue_end: i64, offset: i32) -> Plan {
        let eff = |m: Option<Ms>| m.map(|v| i64::from(v.get()) + i64::from(offset));
        let n = l.words.len();
        let ruby = self.ruby_tags();
        // 括號內嵌（README §10.4）：（最後一個單位、範圍最後一個字之後的位置、讀音）；讀音都列入 loss.reading
        let bracket = self.opts.reading.ruby() && self.opts.reading_bracket;
        let mut brackets: Vec<(usize, usize, String)> = Vec::new();
        // 寫了假名行的行：讀音在假名行裡（README §10.4）
        let kana = self.cur == self.main_idx && self.kana_written.contains(&li);
        // independent 的行寫成ルビ、讀回來是 shared：等效條件成立時效果相同，不列（§6.3 第 4 點）
        let equiv = ruby
            && !kana
            && l.reading_timing == crate::ir::ReadingTiming::Independent
            && sublayout::independent_equiv(l);
        let unit_start = |wi: usize| l.words[wi].start.or(if wi == 0 { l.start } else { None });
        // 只有第一段有開始、而且和單位的開始同值（讀回來由單位的開始帶出）
        let first_only = |wi: usize, r: &Reading| {
            r.segments.first().and_then(|x| x.start) == unit_start(wi)
                && r.segments.iter().skip(1).all(|x| x.start.is_none())
        };
        // 讀音：（第一個單位、範圍的頭、最後一個單位、範圍的尾、各段（文字、開始））
        let mut rubies: Vec<RubyOut> = Vec::new();
        for (wi, w) in l.words.iter().enumerate() {
            for r in &w.readings {
                let timed = r.segments.iter().any(|s| s.start.is_some());
                if time_only(l, wi, r) {
                    if timed && !(equiv && first_only(wi, r)) {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                    continue;
                }
                if bracket {
                    let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                    let last = (wi + span - 1).min(n - 1);
                    let last_len = l.words[last].text.chars().count();
                    let to = r
                        .base
                        .map_or(last_len, |b| usize::try_from(b.to).unwrap_or(last_len))
                        .min(last_len);
                    brackets.push((last, to, r.text.clone()));
                    self.loss("loss.reading", li, l, Some(wi));
                    if timed && !kana {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                    continue;
                }
                if !ruby {
                    if !kana {
                        self.loss("loss.reading", li, l, Some(wi));
                        if timed {
                            self.loss("loss.reading_time", li, l, Some(wi));
                        }
                    }
                    continue;
                }
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                let last = (wi + span - 1).min(n - 1);
                let (from, to) = match r.base {
                    Some(b) => (
                        usize::try_from(b.from).unwrap_or(0),
                        usize::try_from(b.to).unwrap_or(0),
                    ),
                    None => (0, l.words[last].text.chars().count()),
                };
                let mut segs: Vec<(String, Option<i64>)> = if r.segments.is_empty() {
                    vec![(r.text.clone(), None)]
                } else {
                    r.segments
                        .iter()
                        .map(|s| (s.text.clone(), eff(s.start)))
                        .collect()
                };
                // 從單位第一個字開始的讀音，第一段的開始不寫（只有 independent 的行會有）；
                // 和單位的開始同值、等效條件成立時效果相同
                if from == 0 && segs[0].1.is_some() {
                    let same = equiv && r.segments.first().and_then(|x| x.start) == unit_start(wi);
                    segs[0].1 = None;
                    if !same {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                }
                rubies.push((wi, from, last, to, segs));
            }
        }
        // 每個單位要寫的時間戳（第 1 點）
        let mut starts: Vec<Option<i64>> = l.words.iter().map(|w| eff(w.start)).collect();
        if let Some(s) = starts.first_mut()
            && *s == Some(cue_start)
        {
            *s = None;
        }
        let mut ends: Vec<Option<i64>> = vec![None; n];
        for i in 0..n {
            let Some(e) = eff(l.words[i].end) else {
                continue;
            };
            if i + 1 < n {
                match eff(l.words[i + 1].start) {
                    Some(ns) if e < ns => ends[i] = Some(e),
                    Some(ns) if e == ns => {}
                    _ => self.loss("loss.word_end", li, l, Some(i)),
                }
            } else if e < cue_end {
                ends[i] = Some(e);
            }
        }
        Plan {
            starts,
            ends,
            rubies,
            brackets,
        }
    }

    /// §6.3 第 3 點：單位的邊界沒有時間戳、也不是 `<v>` 的邊界，讀回來會併。
    fn boundary_losses(&mut self, li: usize, l: &Line, starts: &[bool], ends: &[bool]) {
        let voice = |i: usize| l.words[i].format_attrs.get("vtt.voice");
        for i in 1..l.words.len() {
            if !starts[i] && !ends[i - 1] && voice(i) == voice(i - 1) && l.words[i].start.is_none()
            {
                self.loss("loss.unit_boundary", li, l, Some(i));
            }
        }
    }

    /// §6.3：重新產生 cue 的文字（各行）。
    #[allow(clippy::too_many_lines, clippy::needless_range_loop)]
    fn generate(
        &mut self,
        li: usize,
        l: &Line,
        cue_start: i64,
        cue_end: i64,
        offset: i32,
    ) -> Vec<String> {
        let n = l.words.len();
        let Plan {
            mut starts,
            mut ends,
            mut rubies,
            brackets,
        } = self.plan(li, l, cue_start, cue_end, offset);
        // 時間順序限制（第 2 點）：照文件順序——單位 i 的開始、落在單位 i 裡的 `<rt>`、單位 i 的明寫結束
        let mut last = cue_start;
        for i in 0..n {
            if let Some(s) = starts[i] {
                if s > last && s < cue_end {
                    last = s;
                } else {
                    starts[i] = None;
                    if i > 0 && ends[i - 1].is_some() {
                        ends[i - 1] = None;
                        self.loss("loss.word_end", li, l, Some(i - 1));
                    }
                    self.loss("loss.word_time", li, l, Some(i));
                }
            }
            let mut here: Vec<usize> = (0..rubies.len()).filter(|&k| rubies[k].2 == i).collect();
            here.sort_by_key(|&k| rubies[k].3);
            for k in here {
                let first_unit = rubies[k].0;
                for seg in &mut rubies[k].4 {
                    if let Some(s) = seg.1 {
                        if s > last && s < cue_end {
                            last = s;
                        } else {
                            seg.1 = None;
                            self.loss("loss.reading_time", li, l, Some(first_unit));
                        }
                    }
                }
            }
            if let Some(e) = ends[i] {
                if e > last && e < cue_end {
                    last = e;
                } else {
                    ends[i] = None;
                    self.loss("loss.word_end", li, l, Some(i));
                }
            }
        }
        // 單位的邊界沒有時間戳、也不是 `<v>` 的邊界：讀回來會併（第 3 點）
        let s_written: Vec<bool> = starts.iter().map(Option::is_some).collect();
        let e_written: Vec<bool> = ends.iter().map(Option::is_some).collect();
        // 同一個 cue 的假名行（§6.3）：L 一個時間戳都沒寫（含 <rt> 裡的）時在掃光點寫時間戳，否則它的時間寫不出
        if !self.in_tail
            && let Some((kl, independent, own)) = self.cue_kana.take()
        {
            let wrote = s_written.iter().chain(&e_written).any(|x| *x)
                || rubies.iter().any(|r| r.4.iter().any(|seg| seg.1.is_some()));
            let marks = kl.words.iter().any(|w| w.start.is_some());
            if wrote {
                if own || marks {
                    self.loss("loss.reading_time", li, l, None);
                }
            } else if !self.cue_tail.is_empty() {
                let mut timed = kl.clone();
                timed.end = None; // reading_end 寫不出：cue 的結束屬於 L
                self.in_tail = true;
                let saved = (self.no_prefix, std::mem::take(&mut self.cue_tail));
                self.no_prefix = true;
                let rows = self.generate(li, &timed, cue_start, cue_end, offset);
                self.no_prefix = saved.0;
                self.cue_tail = saved.1;
                self.in_tail = false;
                if !rows.is_empty() {
                    self.cue_tail[0] = rows.join("\n");
                }
                if independent
                    && kl
                        .end
                        .is_some_and(|e| i64::from(e.get()) + i64::from(offset) != cue_end)
                {
                    self.loss("loss.reading_time", li, l, None);
                }
            }
        }
        self.boundary_losses(li, l, &s_written, &e_written);
        // 演唱者（第 6 點）
        let names: Vec<String> = l
            .singers
            .iter()
            .filter_map(|id| self.doc.singers.iter().find(|s| s.id == *id))
            .map(|s| normalize(&s.name))
            .collect();
        let unit_voices: BTreeSet<String> = l
            .words
            .iter()
            .filter_map(|w| w.format_attrs.get("vtt.voice"))
            .map(|s| normalize(s))
            .collect();
        let per_unit = !unit_voices.is_empty()
            && unit_voices == names.iter().cloned().collect::<BTreeSet<_>>();
        let whole_voice = (!per_unit && !names.is_empty()).then(|| names.join("・"));
        // 跨 `<v>` 交界的讀音（§6.3 第 4、8 點）：逐單位寫 `<v>` 時才會跨。範圍頭尾要在單位邊界上
        // （`<ruby>` 開始前關掉目前的 `<v>`，親文字裡照單位寫各自的 `<v>`），否則寫不出
        let voice_of = |i: usize| {
            l.words[i]
                .format_attrs
                .get("vtt.voice")
                .map(|s| normalize(s))
        };
        let mut cross_v: Vec<bool> = vec![false; rubies.len()];
        if per_unit {
            let mut keep = Vec::new();
            for (k, (first, from, last_u, to, segs)) in rubies.drain(..).enumerate() {
                let crosses = (first..=last_u).any(|u| voice_of(u) != voice_of(first));
                let whole_units = from == 0 && to >= l.words[last_u].text.chars().count();
                if crosses && !whole_units {
                    self.loss("loss.reading", li, l, Some(first));
                    continue;
                }
                let _ = k;
                keep.push(((first, from, last_u, to, segs), crosses));
            }
            cross_v = keep.iter().map(|x| x.1).collect();
            rubies = keep.into_iter().map(|x| x.0).collect();
        }
        // 單位 i 在哪一個跨 <v> 的讀音裡（第一個、最後一個單位）
        let in_cross = |i: usize| {
            rubies
                .iter()
                .zip(&cross_v)
                .find(|((first, _, last_u, _, _), c)| **c && *first <= i && i <= *last_u)
                .map(|((first, _, last_u, _, _), _)| (*first, *last_u))
        };
        if !per_unit && names.len() > 1 {
            self.loss("loss.singer", li, l, None);
        }
        // 組成 L（第 8 點的巢狀：`<lang>`、`<v>`、時間戳、跨單位的 `<ruby>`、`<b>`、單位內的 `<ruby>`）
        let rt = |segs: &[(String, Option<i64>)], omit: bool| -> String {
            segs.iter()
                .map(|(t, s)| match s {
                    Some(v) => format!("<{}>{}", fmt_time(*v, omit), esc(t)),
                    None => esc(t),
                })
                .collect()
        };
        let mut body = String::new();
        let mut open_voice: Option<String> = None;
        if let Some(v) = &whole_voice {
            body.push_str(&format!("<v {}>", esc(v)));
        }
        if !self.no_prefix
            && let Some(p) = self.prefix(l)
        {
            body.push_str(&esc(&p));
        }
        let (mut nul, mut cr) = (0usize, 0usize);
        for i in 0..n {
            let w = &l.words[i];
            let cross = in_cross(i);
            if let Some((first, _)) = cross {
                // 跨 <v> 的讀音：開始前關掉目前的 <v>，範圍裡每個單位各自包 <v>
                if first == i {
                    if open_voice.take().is_some() {
                        body.push_str("</v>");
                    }
                    body.push_str("<ruby>");
                }
                if let Some(name) = voice_of(i) {
                    body.push_str(&format!("<v {}>", esc(&name)));
                }
            } else if per_unit {
                let v = w.format_attrs.get("vtt.voice").map(|s| normalize(s));
                if v != open_voice {
                    if open_voice.is_some() {
                        body.push_str("</v>");
                    }
                    if let Some(name) = &v {
                        body.push_str(&format!("<v {}>", esc(name)));
                    }
                    open_voice = v;
                }
            }
            if let Some(s) = starts[i] {
                body.push_str(&format!("<{}>", fmt_time(s, self.omit_hours)));
            }
            // 插入點：（字的位置、先後、標籤）
            let chars: Vec<char> = w.text.chars().collect();
            let mut marks: Vec<(usize, u8, String)> = Vec::new();
            for (k, (first, from, last_u, to, segs)) in rubies.iter().enumerate() {
                if cross_v.get(k).copied().unwrap_or(false) {
                    continue; // 跨 <v> 的讀音在外面寫
                }
                let cross = first != last_u;
                if *first == i {
                    marks.push((*from, if cross { 0 } else { 2 }, "<ruby>".into()));
                }
                if *last_u == i {
                    let tag = format!("<rt>{}</rt></ruby>", rt(segs, self.omit_hours));
                    marks.push((*to, if cross { 3 } else { 1 }, tag));
                }
                let _ = k;
            }
            for (u, pos, t) in &brackets {
                if *u == i {
                    marks.push((*pos, 4, format!("（{}）", escape(t).0)));
                }
            }
            marks.sort_by_key(|m| (m.0, m.1));
            let bold = self.opts.emphasis_bold && w.emphasis;
            let mut text = String::new();
            let mut k = 0usize;
            let mut bold_open = false;
            for (pos, order, tag) in marks {
                let pos = pos.min(chars.len());
                let (s, a, b) = escape(&chars[k..pos].iter().collect::<String>());
                nul += a;
                cr += b;
                if bold && !bold_open && !s.is_empty() {
                    text.push_str("<b>");
                    bold_open = true;
                }
                text.push_str(&s);
                k = pos;
                // 括號內嵌的讀音在排版標記的結束標記之後（README §10.4）
                if order == 4 {
                    if bold_open {
                        text.push_str("</b>");
                        bold_open = false;
                    }
                    text.push_str(&tag);
                    continue;
                }
                // 跨單位的 `<ruby>` 在 `<b>` 外：開始與結束（`<rt>` 之前）都先關掉 `<b>`
                if bold && (order == 0 || order == 3) && bold_open {
                    text.push_str("</b>");
                    bold_open = false;
                }
                if bold && order != 0 && order != 3 && !bold_open {
                    text.push_str("<b>");
                    bold_open = true;
                }
                text.push_str(&tag);
                k = pos;
            }
            let (s, a, b) = escape(&chars[k..].iter().collect::<String>());
            nul += a;
            cr += b;
            if bold && !bold_open && !s.is_empty() {
                text.push_str("<b>");
                bold_open = true;
            }
            text.push_str(&s);
            if bold_open {
                text.push_str("</b>");
            }
            body.push_str(&text);
            match cross {
                Some((_, last_u)) => {
                    // 中間的單位：明寫結束寫在 </v> 之前；最後一個單位：寫在 </ruby> 之後
                    if i != last_u
                        && let Some(e) = ends[i]
                    {
                        body.push_str(&format!("<{}>", fmt_time(e, self.omit_hours)));
                    }
                    if voice_of(i).is_some() {
                        body.push_str("</v>");
                    }
                    if i == last_u {
                        let k = rubies
                            .iter()
                            .zip(&cross_v)
                            .position(|((_, _, lu, _, _), c)| *c && *lu == i);
                        if let Some(k) = k {
                            body.push_str(&format!(
                                "<rt>{}</rt></ruby>",
                                rt(&rubies[k].4, self.omit_hours)
                            ));
                        }
                        if let Some(e) = ends[i] {
                            body.push_str(&format!("<{}>", fmt_time(e, self.omit_hours)));
                        }
                    }
                }
                None => {
                    if let Some(e) = ends[i] {
                        body.push_str(&format!("<{}>", fmt_time(e, self.omit_hours)));
                    }
                }
            }
        }
        if open_voice.is_some() {
            body.push_str("</v>");
        }
        if whole_voice.is_some() {
            body.push_str("</v>");
        }
        for _ in 0..nul {
            self.loss("loss.encoding", li, l, None);
        }
        for _ in 0..cr {
            self.loss("loss.line_break", li, l, None);
        }
        // 同一個 cue 裡接在 L 後面的各行（§6.3）
        if !self.in_tail {
            for row in std::mem::take(&mut self.cue_tail) {
                body.push('\n');
                body.push_str(&row);
            }
            // 語言（§6.3、§11 VTT-2）：有 X 時整個 cue 包 <lang X>
            if let Some(x) = self.cue_lang(l) {
                body = format!("<lang {}>{body}</lang>", esc(&x));
            }
        }
        // 換行的整理
        let raw_lines: Vec<&str> = body.split('\n').collect();
        let kept: Vec<String> = raw_lines
            .iter()
            .filter(|x| !x.is_empty())
            .map(|x| x.to_string())
            .collect();
        // 沒有看得到的字的 cue 不寫，不列會失去（先判斷，才不會多列換行的整理）
        let plain: String = l.words.iter().map(|w| w.text.as_str()).collect();
        if plain.trim().is_empty() {
            return Vec::new();
        }
        if kept.len() != raw_lines.len() {
            self.loss("loss.line_break", li, l, None);
        }
        kept
    }

    /// cue 的語言標籤 X（§6.3、§11 VTT-2）：L 的 `vtt.lang`；否則讀入來源不是 WebVTT、勾了「寫出語言標記」、
    /// 主軌有 lang 時用主軌的。
    fn cue_lang(&self, l: &Line) -> Option<String> {
        l.format_attrs.get("vtt.lang").cloned().or_else(|| {
            (!self.same_format && self.opts.lang_tags)
                .then(|| self.main().and_then(|t| t.lang.clone()))
                .flatten()
        })
    }

    fn other_losses(&mut self) {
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
        for (li, l) in main.lines.iter().enumerate() {
            let s3 = self.s3_clean.contains(&li);
            let foreign = l.format_attrs.keys().any(|k| {
                !k.starts_with("vtt.")
                    && k != "reading_raw"
                    && k != "reading_raw_basis"
                    && !(s3 && k == "srt.markup")
            }) || (!self.same_format
                && l.format_attrs.keys().any(|k| k.starts_with("vtt.")));
            if foreign {
                self.loss("loss.format_attrs", li, l, None);
            }
            let kana = self.kana_written.contains(&li);
            if l.reading_unaligned.is_some() && !kana {
                self.loss("loss.reading_unaligned", li, l, None);
            }
            if l.reading_end.is_some() && l.reading_end != l.end && !kana {
                self.loss("loss.reading_time", li, l, None);
            }
            for (wi, w) in l.words.iter().enumerate() {
                if w.part.is_some() {
                    self.loss("loss.part", li, l, Some(wi));
                }
                if w.emphasis && !self.opts.emphasis_bold {
                    self.loss("loss.emphasis", li, l, Some(wi));
                }
                let foreign_word = w.format_attrs.keys().any(|k| k != "vtt.voice")
                    || (!self.same_format && !w.format_attrs.is_empty());
                if foreign_word {
                    self.loss("loss.format_attrs", li, l, Some(wi));
                }
            }
        }
        let selected = sublayout::selected_tracks(self.doc, self.opts);
        for (ti, t) in self.doc.tracks.iter().enumerate() {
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

/// 要寫的讀音：（第一個單位、範圍的頭、最後一個單位、範圍的尾、各段（文字、開始））。
type RubyOut = (usize, usize, usize, usize, Vec<(String, Option<i64>)>);

/// §6.3 第 1 點算出的時間戳（套時間順序限制之前）。
struct Plan {
    starts: Vec<Option<i64>>,
    ends: Vec<Option<i64>>,
    /// （第一個單位、範圍的頭、最後一個單位、範圍的尾、各段（文字、開始））。
    rubies: Vec<RubyOut>,
    /// 括號內嵌的讀音：（最後一個單位、插入的位置、讀音）。
    brackets: Vec<(usize, usize, String)>,
}

/// 名字照規格正規化（去掉頭尾空白、連續空白當一個）。
fn normalize(s: &str) -> String {
    s.split([' ', '\t', '\n', '\u{000C}', '\r'])
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 只有標點、符號、空白（沒有字母也沒有數字）。
fn chars_neutral(s: &str) -> bool {
    crate::chars::classes(s)
        .iter()
        .all(|c| *c == crate::chars::Class::Neutral)
}

/// SRT 的 cue 文字（`srt.markup`）換成 WebVTT 的寫法（§6.3；README §10.12 S-3）：`<b>`、`<i>`、`<u>`
/// 照寫（小寫）；`<br>`、`\N` 換成換行，`\h` 換成 U+00A0；`<s>`、`<font>`、`{\…}` 拿掉；文字照跳脫寫；
/// 標記配成對（沒開就關的拿掉、交錯的照開的順序關掉再重開、沒關的在結尾補上）。
/// 回傳（WebVTT 的 cue 文字、有沒有拿掉或改動標記）。時間戳由模板換時間插（§6.4）。
fn srt_to_vtt(m: &str) -> (String, bool) {
    let mut out = String::new();
    let mut changed = false;
    let mut open: Vec<String> = Vec::new();
    let mut rest = m;
    while let Some(c) = rest.chars().next() {
        let Some(n) = crate::formats::srt_read::markup_len(rest) else {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let tag = &rest[..n];
        rest = &rest[n..];
        let lower = tag.to_ascii_lowercase();
        if lower == "\\n" || lower.starts_with("<br") {
            out.push('\n');
            continue;
        }
        if tag == "\\h" {
            out.push('\u{00A0}');
            continue;
        }
        let name = lower.trim_start_matches('<').trim_end_matches('>');
        match name {
            "b" | "i" | "u" => {
                out.push_str(&format!("<{name}>"));
                open.push(name.to_string());
            }
            "/b" | "/i" | "/u" => {
                let name = &name[1..];
                let Some(k) = open.iter().rposition(|x| x == name) else {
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
            _ => changed = true, // <s>、<font>、{\…}
        }
    }
    while let Some(x) = open.pop() {
        out.push_str(&format!("</{x}>"));
        changed = true;
    }
    (out, changed)
}

fn esc(s: &str) -> String {
    escape(s).0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S-3：SRT 的標記換成 WebVTT 的寫法（webvtt §6.3）。
    #[test]
    fn srt_markup_to_vtt() {
        // <b><i><u> 照寫（小寫）、<br> 與 \N 換行、\h 換 U+00A0、文字跳脫
        assert_eq!(
            srt_to_vtt("<B>a</B><br>b\\Nc\\hd & <x>"),
            ("<b>a</b>\nb\nc\u{00A0}d &amp; &lt;x&gt;".to_string(), false)
        );
        // <s>、<font>、{\…} 拿掉 → 改動
        assert_eq!(
            srt_to_vtt("{\\an8}<font color=red>x</font> <s>y</s>"),
            ("x y".to_string(), true)
        );
        // 沒開就關的拿掉、交錯的關掉再重開、沒關的補上
        assert_eq!(
            srt_to_vtt("</u>a<b><i>b</b>c"),
            ("a<b><i>b</i></b><i>c</i>".to_string(), true)
        );
    }

    #[test]
    fn times() {
        assert_eq!(fmt_time(3_723_004, false), "01:02:03.004");
        assert_eq!(fmt_time(62_500, true), "01:02.500");
        assert_eq!(fmt_time(3_600_000, true), "01:00:00.000");
        assert_eq!(escape("a<b>&\0\r").0, "a&lt;b&gt;&amp;\u{FFFD} ");
    }
}
