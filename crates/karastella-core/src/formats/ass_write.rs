//! ASS／SSA 的 writer（`docs/spec/formats/ass.md` §7；README §10.3～§10.7）。
//!
//! 這一步做的：讀入來源是 ASS 時照原位置寫回（原樣行、標籤、事件一律寫在事件區段、照生效的
//! `Format:` 寫欄位）、照原文寫（§7.8）、照模板寫（§7.7：音節照角色換 `\k` 的長度與變體、沒有 `\k`
//! 的模板插入 `\k`、寫完驗證）、重新產生（§7.4 的音節表、變體、強調、前綴、跳脫、振假名語法的ルビ）、
//! 新文件與其他來源的檔頭與本工具的樣式組、ASS-6 的整行 `\kf`、會失去的資訊與 WriteError；
//! 雙行的假名行（§7.5：各自一個事件或用 `\N` 接、原文優先）、翻譯與羅馬字事件、同時歌詞與沒有配對的行
//! 插在組之間（§7.6）、聲部的 `\r` 與整行同一個聲部改 Style（§7.3、§7.4）、補上用到的衍生樣式
//! （`-kana`、聲部、`Translation`、`Romaji`，照 PlayResY 換算；原檔沒有樣式區段時新增一個，§7.2）、
//! ルビ（整個、只蓋住一部分、跨單位，§7.5）、假名行事件照 `reading_raw` 的模板換 `\k` 的長度、
//! 新增的 Script Info 鍵（§7.1）、模擬讀回（README §8.4）。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::encoding::Method;
use crate::formats::FormatId;
use crate::formats::ass_read::{self, STD_ASS, STD_SSA, field_name, known_header, style_key};
use crate::formats::ass_text::{self, Parsed};
use crate::formats::lrc_write::time_only;
use crate::formats::read::ReadOptions;
use crate::formats::sublayout::{self, Paired};
use crate::formats::write::{
    AssKaraoke, AssStyles, Encoder, FileRole, LineEnding, Losses, OutFile, PosKey, PrefixOutput,
    SimultaneousOutput, SubtitleLayout, WriteError, WriteOptions, WriteOutput,
};
use crate::ir::{Document, Line, LineKind, Ms, Part, ReadingTiming, TagOrigin, Track, TrackRole};
use crate::lines::is_blank;
use crate::time::{CueTimes, TimeContext, TimeIndex, TrackTimes};

/// 本工具的 `Default` 樣式（§7.2、§12 ASS-6：唱過淺藍、還沒唱白）。
const TOOL_DEFAULT: &str = "Style: Default,Arial,72,&H00FFCC66,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,3,0,2,20,20,20,1";
const STYLE_FORMAT: &str = "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding";
/// SSA 的樣式欄位（§7.2：18 欄）。
const SSA_STYLE_FORMAT: &str = "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, TertiaryColour, BackColour, Bold, Italic, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, AlphaLevel, Encoding";
const EVENT_FORMAT: &str =
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

/// `H:MM:SS.CC`（§7.3：小時不補零）。`cs` 是百分之一秒。
pub fn fmt_time(cs: i64) -> String {
    let cs = cs.max(0);
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        (cs / 6000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

/// 只有標點、符號、空白（沒有字母也沒有數字）。
fn chars_neutral(s: &str) -> bool {
    crate::chars::classes(s)
        .iter()
        .all(|c| *c == crate::chars::Class::Neutral)
}

/// 毫秒 → 百分之一秒（四捨五入，ir-reference §5.5）。
fn cs(ms: i64) -> i64 {
    (ms + 5).div_euclid(10)
}

/// 只有第一個單位存了開始、而且就是事件的開始：改行頭或整段平移時，沒有逐字時間的行也會這樣存。
/// 它不是逐字時間，沿用原樣式的事件不因此加上 `\k`（§7.4、ASS-6）。原本有 `\k`、明寫結束或讀音的不算。
fn head_only(l: &Line, s_cs: i64, offset: i32) -> bool {
    l.words.iter().enumerate().all(|(i, w)| {
        w.end.is_none()
            && w.readings.is_empty()
            && !w.format_attrs.contains_key("ass.k")
            && w.start
                .is_none_or(|v| i == 0 && cs(i64::from(v.get()) + i64::from(offset)) == s_cs)
    })
}

struct Writer<'a> {
    doc: &'a Document,
    /// 逐行推算有效時間用的索引
    times: Rc<TimeIndex<'a>>,
    opts: &'a WriteOptions,
    same_format: bool,
    ssa: bool,
    wrap2: bool,
    main_idx: usize,
    /// 目前在寫的軌（會失去的資訊的位置）。
    cur: usize,
    /// 寫假名行事件時：L 的行號（會失去的資訊的位置寫在 L 的假名行上）。
    kana_key: Option<usize>,
    /// 這次寫了假名行的主軌行。
    kana_written: BTreeSet<usize>,
    /// 要補上的衍生樣式：（名稱, 底樣式, 種類）。
    derived: Vec<(String, String, Derived)>,
    /// 配對到主軌各行的羅馬字、翻譯行。
    paired: Paired,
    /// 自己一個事件、插在組之間的行（有效開始, 軌, 行），照開始排好。
    standalone: Vec<(i64, usize, usize)>,
    standalone_next: usize,
    /// 翻譯、羅馬字軌的樣式名（§7.2）。
    track_styles: BTreeMap<usize, String>,
    /// 事件區段最後一行 `Format:` 的欄位。
    events_format: Option<Vec<String>>,
    /// 這個事件用的樣式（假名行、翻譯、羅馬字事件）。
    force_style: Option<String>,
    /// 不寫 ASS-6 的整行掃光（翻譯）。
    no_sweep: bool,
    /// ASS-6 整行掃光的結束（百分之一秒；假名行事件用 L 的）。
    kf_end: Option<i64>,
    /// 上一次 [`Self::generate`] 寫出的最後一個音節的結束（百分之一秒；沒寫卡拉 OK 時是 None）。
    tail_end: Option<i64>,
    /// 這個事件的樣式（聲部的 `\r<樣式>-<聲部>` 以它為底，§7.4）。
    cur_style: String,
    /// 這個事件整行是同一個非主唱的聲部（事件的 Style 已經是 `<樣式>-<聲部>`，不寫 `\r`；§7.3），
    /// 或聲部寫不出（原檔的 `Format:` 沒有 Style 欄）：不寫 `\r`。
    no_voice_tags: bool,
    /// 底樣式是粗體的樣式（`style_key`；§7.4「強調」）。
    bold_styles: Vec<String>,
    /// 讀音只蓋住單位的一部分、又沒有切分的時間的位置（`export.ass_partial_ruby` 的處數，§7.5；同一個位置可能產生好幾次）。
    partial_ruby: BTreeSet<PosKey>,
    /// 寫了振假名語法嗎（`export.ass_furigana_visible`，§12 ASS-2）。
    furigana: bool,
    /// 讀音以全形「＜」開頭的位置（`export.ass_fullwidth_flag`，§12 ASS-5；同一個位置可能產生好幾次）。
    fullwidth_flag: BTreeSet<PosKey>,
    /// 主軌裡有原檔的事件、這次沒有照原文寫的行（`export.ass_fx_stale`、`export.ass_layers_stale` 從這裡找）。
    redone: BTreeSet<usize>,
    /// 這個事件的開始與結束（假名行事件）。
    ct_override: Option<CueTimes>,
    /// 前綴已經在文字裡（假名行事件）。
    no_prefix: bool,
    /// 上一個 `event_line` 照原文或模板寫出。
    last_kept: bool,
    /// 同一個事件裡接在 L 後面的行的位置鍵（L 的位置鍵 → 假名行、羅馬字行、翻譯行；模擬讀回用）。
    event_extra: HashMap<PosKey, Vec<PosKey>>,
    losses: Losses,
    kept_mismatch: usize,
    long_time: bool,
}

/// 寫成 ASS（讀入來源是 SSA 時照原檔寫回仍是 SSA）。
pub fn write(
    doc: &Document,
    opts: &WriteOptions,
    original: Option<&[u8]>,
) -> Result<WriteOutput, WriteError> {
    let src = doc.source.as_ref();
    let same_format = src.is_some_and(|s| s.format == "ass");
    let main_idx = doc
        .tracks
        .iter()
        .position(|t| t.role == TrackRole::Main)
        .unwrap_or(0);
    let tag = |k: &str| {
        doc.meta
            .tags
            .iter()
            .filter(|t| t.origin == TagOrigin::Ass && t.key.eq_ignore_ascii_case(k))
            .map(|t| t.value.clone())
            .collect::<Vec<_>>()
    };
    let main_lines: &[Line] = doc.tracks.get(main_idx).map_or(&[], |t| t.lines.as_slice());
    let v4_styles = main_lines.iter().any(|l| {
        l.kind == LineKind::Passthrough
            && l.raw.as_deref().and_then(known_header) == Some("[v4 styles]")
    });
    let ssa = same_format
        && match tag("scripttype").first() {
            Some(v) => v.eq_ignore_ascii_case("v4.00"),
            None => v4_styles,
        };
    let ext = if ssa { "ssa" } else { "ass" };
    // 原檔位元組捷徑
    if let (Some(bytes), Some(s)) = (original, src)
        && s.unedited
        && same_format
        && doc.tracks.iter().all(|t| t.role == TrackRole::Main)
        && opts.same_as_source(doc)
    {
        return Ok(WriteOutput {
            files: vec![OutFile {
                role: FileRole::Main,
                suffix: None,
                ext: ext.into(),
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
        ssa,
        wrap2: tag("wrapstyle").last().is_some_and(|v| v.trim() == "2"),
        main_idx,
        cur: main_idx,
        kana_key: None,
        kana_written: BTreeSet::new(),
        derived: Vec::new(),
        paired: Paired::new(),
        standalone: Vec::new(),
        standalone_next: 0,
        track_styles: BTreeMap::new(),
        events_format: None,
        force_style: None,
        no_sweep: false,
        kf_end: None,
        tail_end: None,
        cur_style: String::new(),
        no_voice_tags: false,
        bold_styles: Vec::new(),
        partial_ruby: BTreeSet::new(),
        furigana: false,
        fullwidth_flag: BTreeSet::new(),
        redone: BTreeSet::new(),
        ct_override: None,
        no_prefix: false,
        last_kept: false,
        event_extra: HashMap::new(),
        losses: Losses::default(),
        kept_mismatch: 0,
        long_time: false,
    };
    w.plan_tracks();
    let out_lines = if same_format {
        w.bold_styles = w.find_bold_styles();
        w.same_format_file()?
    } else {
        w.new_file()?
    };
    w.other_losses();
    let nl = opts.newline.as_str();
    let final_nl = src.and_then(|s| s.final_newline).unwrap_or(true);
    let mut enc = Encoder::new(opts.encoding);
    let mut text = String::new();
    let n = out_lines.len();
    // 每一個事件：行號與文字各行（`\N` 分開）的位置鍵（模擬讀回用；原樣行可能是好幾個實體行）
    let mut cues: Vec<(u32, Vec<PosKey>)> = Vec::new();
    let mut line_no = 1usize;
    for (k, (line, key, at)) in out_lines.into_iter().enumerate() {
        let (s, bad) = enc.sanitize(&line);
        for _ in 0..bad {
            w.losses.add("loss.encoding", key, at.clone());
        }
        if is_event_line(&s) {
            let mut rows = s.matches("\\N").count() + 1;
            if w.wrap2 {
                rows += s.matches("\\n").count();
            }
            let extra = w.event_extra.get(&key).map_or(&[][..], Vec::as_slice);
            cues.push((
                u32::try_from(line_no).unwrap_or(u32::MAX),
                crate::formats::readback::cue_rows(rows, key, extra),
            ));
        }
        line_no += s.matches('\n').count() + 1;
        text.push_str(&s.replace('\n', nl));
        if k + 1 < n || final_nl {
            text.push_str(nl);
        }
    }
    let bytes = enc.encode(&text, opts.bom);
    let mut notices = Vec::new();
    // 讀回來的辨識（README §8.4）：時間換成這次寫出的座標（加上偏移、捨入到 10 ms）
    {
        let offset = i64::from(doc.meta.offset.as_ref().map_or(0, |o| o.ms.get()));
        let conv = |m: Ms| -> u32 {
            u32::try_from(cs((i64::from(m.get()) + offset).max(0)) * 10).unwrap_or(u32::MAX)
        };
        crate::formats::readback::Sim {
            doc,
            losses: &mut w.losses,
            notices: &mut notices,
        }
        .readback(
            FormatId::Ass,
            opts.encoding,
            &bytes,
            &crate::formats::readback::Layout::Cues(cues),
            &conv,
        );
    }
    if opts.encoding == encoding_rs::UTF_8 && !opts.bom {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.ass_no_bom",
            "VSFilter-based players do not read UTF-8 ASS without a BOM",
        ));
    }
    if opts.newline == LineEnding::Cr {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.cr_newline",
            "some readers do not accept a lone CR as a line ending",
        ));
    }
    if w.long_time {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.ass_long_time",
            "times of 10 hours or more cannot be read by Aegisub",
        ));
    }
    if !w.partial_ruby.is_empty() {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.ass_partial_ruby",
                "readings cover only part of a unit without a split time: the other characters light up at once",
            )
            .arg(
                "count",
                ArgValue::Int(i64::try_from(w.partial_ruby.len()).unwrap_or(i64::MAX)),
            ),
        );
    }
    if w.furigana {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.ass_furigana_visible",
            "readings are written in the furigana syntax, which players show as plain text",
        ));
    }
    if !w.fullwidth_flag.is_empty() {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.ass_fullwidth_flag",
                "readings that begin with a full-width less-than sign are taken as a layout flag by Aegisub",
            )
            .arg(
                "count",
                ArgValue::Int(i64::try_from(w.fullwidth_flag.len()).unwrap_or(i64::MAX)),
            ),
        );
    }
    let (fx_stale, layers) = w.stale_effects();
    if fx_stale {
        notices.push(Diagnostic::new(
            Severity::Info,
            "export.ass_fx_stale",
            "a karaoke template source line was changed; its generated fx lines were not",
        ));
    }
    if layers > 0 {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.ass_layers_stale",
                "effect layers of changed lines were written as in the source",
            )
            .arg(
                "count",
                ArgValue::Int(i64::try_from(layers).unwrap_or(i64::MAX)),
            ),
        );
    }
    if w.kept_mismatch > 0 {
        notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.player_mismatch_kept",
                "some writings that players cannot read were kept as in the source",
            )
            .arg(
                "count",
                ArgValue::Int(i64::try_from(w.kept_mismatch).unwrap_or(i64::MAX)),
            ),
        );
    }
    Ok(WriteOutput {
        files: vec![OutFile {
            role: FileRole::Main,
            suffix: None,
            ext: ext.into(),
            bytes,
        }],
        losses: w.losses.finish(),
        notices,
    })
}

type Out = (String, PosKey, Location);

impl<'a> Writer<'a> {
    fn main(&self) -> Option<&'a Track> {
        self.doc
            .tracks
            .get(self.main_idx)
            .filter(|t| t.role == TrackRole::Main)
    }

    fn key(&self, li: usize, word: Option<usize>) -> PosKey {
        match self.kana_key {
            Some(k) => (self.cur + 1, k + 1, word.map_or(0, |w| w + 1), 1),
            None => (self.cur + 1, li + 1, word.map_or(0, |w| w + 1), 0),
        }
    }

    /// 翻譯、羅馬字的配對、各軌的樣式名、插在組之間的行（README §10.3；§7.2、§7.6）。
    fn plan_tracks(&mut self) {
        let doc = self.doc;
        let (paired, lonely) = sublayout::paired(doc, self.opts);
        self.paired = paired;
        let (mut nt, mut nr) = (0usize, 0usize);
        for ti in sublayout::selected_tracks(doc, self.opts) {
            let (base, n) = match doc.tracks[ti].role {
                TrackRole::Translation => ("Translation", &mut nt),
                _ => ("Romaji", &mut nr),
            };
            *n += 1;
            let name = if *n == 1 {
                base.to_string()
            } else {
                format!("{base}{n}")
            };
            self.track_styles.insert(ti, name);
        }
        let mut items: Vec<(usize, usize)> = Vec::new();
        if self.opts.subtitle_layout == SubtitleLayout::Same {
            for (ti, xi) in lonely {
                let t = &doc.tracks[ti];
                self.losses.add(
                    "loss.unpaired_line",
                    (ti + 1, xi + 1, 0, 0),
                    Location {
                        track: Some(t.id),
                        line: Some(t.lines[xi].id),
                        ..Location::default()
                    },
                );
            }
        } else {
            items.extend(lonely);
        }
        if self.opts.simultaneous == SimultaneousOutput::Insert {
            for (ti, t) in doc.tracks.iter().enumerate() {
                if t.role != TrackRole::Simultaneous {
                    continue;
                }
                for (xi, x) in t.lines.iter().enumerate() {
                    if x.kind == LineKind::Lyric {
                        items.push((ti, xi));
                        // 讀回來是主軌的行
                        self.losses.add(
                            "loss.track",
                            (ti + 1, xi + 1, 0, 0),
                            Location {
                                track: Some(t.id),
                                line: Some(x.id),
                                ..Location::default()
                            },
                        );
                    }
                }
            }
        }
        let ctx = TimeContext::without_audio(doc).with_cap(self.opts.last_word_cap_ms);
        let index = Rc::clone(&self.times);
        self.standalone = items
            .into_iter()
            .map(|(ti, xi)| {
                let s = TrackTimes::new(doc, &doc.tracks[ti], ctx)
                    .indexed(&index)
                    .line_start(xi)
                    .unwrap_or(i64::MAX);
                (s, ti, xi)
            })
            .collect();
        self.standalone.sort_unstable();
    }

    fn at(&self, l: &Line, word: Option<usize>) -> Location {
        Location {
            track: self.doc.tracks.get(self.cur).map(|t| t.id),
            line: Some(l.id),
            word: word.and_then(|i| l.words.get(i).map(|w| w.id)),
            ..Location::default()
        }
    }

    fn loss(&mut self, code: &'static str, li: usize, l: &Line, word: Option<usize>) {
        let (k, at) = (self.key(li, word), self.at(l, word));
        self.losses.add(code, k, at);
    }

    fn tool_styles(&self) -> bool {
        self.opts.ass_styles == AssStyles::Tool
    }

    /// 讀入來源是 ASS：照原位置寫回（§7.1）。
    fn same_format_file(&mut self) -> Result<Vec<Out>, WriteError> {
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
        // 錨在行上的檔頭標籤
        let mut after: HashMap<u32, Vec<Out>> = HashMap::new();
        let mut head: Vec<Out> = Vec::new();
        // 新增的 Script Info 鍵（§7.1：沒有 raw、沒有錨點；例：在曲目資訊加了標題）
        let mut new_keys: Vec<Out> = Vec::new();
        for (i, t) in self.doc.meta.tags.iter().enumerate() {
            let key = (0, 0, 0, i + 1);
            let at = Location {
                tag: u32::try_from(i).ok(),
                ..Location::default()
            };
            if t.origin != TagOrigin::Ass {
                self.losses.add("loss.meta", key, at);
                continue;
            }
            let mut text = match &t.raw {
                Some(r) => r.clone(),
                None => format!("{}: {}", t.key, t.value),
            };
            // S-6（§11；diagnostics §6.3）：libass 分大小寫的鍵寫成標準的大小寫
            if self.opts.fix_player
                && let Some(p) = text.find(':')
                && let Some(std) = ass_read::LIBASS_KEYS
                    .iter()
                    .find(|k| k.eq_ignore_ascii_case(text[..p].trim()))
                && text[..p].trim() != *std
            {
                text = format!("{std}{}", &text[p..]);
            }
            match t.after_line {
                Some(a) => after.entry(a.get()).or_default().push((text, key, at)),
                None if t.raw.is_none() => new_keys.push((text, key, at)),
                None => head.push((text, key, at)),
            }
        }
        let mut out: Vec<Out> = head;
        let mut section = "";
        let mut format: Option<Vec<String>> = None;
        let mut pending: Vec<(usize, &Line)> = Vec::new();
        let mut late: Vec<(usize, &Line)> = Vec::new();
        let mut events_end: Option<usize> = None;
        let mut wrote_tool_default = false;
        let mut last_style_idx: Option<usize> = None;
        let mut events_format: Option<Vec<String>> = None;
        for (li, l) in main.lines.iter().enumerate() {
            let key = self.key(li, None);
            let at = self.at(l, None);
            if l.kind == LineKind::Passthrough {
                let raw = l.raw.clone().unwrap_or_default();
                let first = raw.split('\n').next().unwrap_or("");
                if let Some(h) = known_header(first) {
                    if section == "[events]" {
                        events_end = Some(out.len());
                    }
                    section = h;
                }
                let mut text = raw.clone();
                if section.ends_with("styles]") && first.starts_with("Style:") {
                    last_style_idx = Some(out.len());
                    if self.tool_styles() {
                        let name = first[6..].split(',').next().unwrap_or("");
                        if style_key(name) == "default" {
                            if wrote_tool_default {
                                continue;
                            }
                            text = self.tool_default_line(&out);
                            wrote_tool_default = true;
                        }
                    }
                }
                let is_format = section == "[events]" && first.starts_with("Format:");
                if is_format {
                    let names: Vec<String> = first[7..].split(',').map(field_name).collect();
                    events_format = Some(names.clone());
                    self.events_format = Some(names.clone());
                    format = Some(names);
                }
                out.push((text, key, at));
                if is_format {
                    // 事件區段的 `Format:` 之前的事件寫在它之後
                    for (pli, pl) in std::mem::take(&mut pending) {
                        let evs = self.line_events(pli, pl, &times, format.as_deref())?;
                        out.extend(evs);
                    }
                }
                if section == "[events]" {
                    events_end = Some(out.len());
                }
                if let Some(v) = after.remove(&l.id.get()) {
                    out.extend(v);
                }
                continue;
            }
            if section != "[events]" || format.is_none() {
                if events_format.is_some() {
                    late.push((li, l));
                } else {
                    pending.push((li, l));
                }
                if let Some(v) = after.remove(&l.id.get()) {
                    out.extend(v);
                }
                continue;
            }
            let evs = self.line_events(li, l, &times, format.as_deref())?;
            if !evs.is_empty() {
                out.extend(evs);
                events_end = Some(out.len());
            }
            if let Some(v) = after.remove(&l.id.get()) {
                out.extend(v);
            }
        }
        // 沒有配對的行與同時歌詞行：寫在事件區段最後一個事件之後
        let std_names = events_format.clone();
        let standalone = self.flush_standalone(None, std_names.as_deref())?;
        if !standalone.is_empty() {
            let at = events_end.unwrap_or(out.len());
            let n = standalone.len();
            out.splice(at..at, standalone);
            events_end = Some(at + n);
        }
        // 衍生樣式（§7.2）：補在最後一個 `Style:` 之後
        if let Some(i) = last_style_idx {
            let lines = self.derived_styles(&out);
            let n = lines.len();
            out.splice(i + 1..i + 1, lines);
            if let Some(e) = events_end.as_mut()
                && *e > i
            {
                *e += n;
            }
        }
        // 原檔沒有樣式區段（§7.1）：要補的樣式放進新的樣式區段，寫在事件區段之前
        if last_style_idx.is_none() {
            let mut styles: Vec<Out> = Vec::new();
            if self.tool_styles() && !wrote_tool_default {
                styles.push((
                    self.tool_default_line(&out),
                    (0, 0, 0, 0),
                    Location::default(),
                ));
                wrote_tool_default = true;
            }
            let mut probe = out.clone();
            probe.extend(styles.iter().cloned());
            styles.extend(self.derived_styles(&probe));
            if !styles.is_empty() {
                let z = |s: &str| (s.to_string(), (0, 0, 0, 0), Location::default());
                let mut block = vec![
                    z(if self.ssa {
                        "[V4 Styles]"
                    } else {
                        "[V4+ Styles]"
                    }),
                    z(if self.ssa {
                        SSA_STYLE_FORMAT
                    } else {
                        STYLE_FORMAT
                    }),
                ];
                block.extend(styles);
                block.push(z(""));
                let at = out
                    .iter()
                    .position(|o| o.0.trim().eq_ignore_ascii_case("[events]"))
                    .unwrap_or(out.len());
                let n = block.len();
                out.splice(at..at, block);
                if let Some(e) = events_end.as_mut()
                    && *e >= at
                {
                    *e += n;
                }
            }
        }
        // 本工具的樣式組：原檔沒有 `Default` 時補在最後一個 `Style:` 之後
        if self.tool_styles() && !wrote_tool_default {
            let at = last_style_idx.map_or(0, |i| i + 1);
            let line = self.tool_default_line(&out);
            out.insert(at, (line, (0, 0, 0, 0), Location::default()));
            if let Some(e) = events_end.as_mut()
                && *e >= at
            {
                *e += 1;
            }
        }
        // 落在事件區段之後的事件：寫在事件區段最後一個事件之後
        if !late.is_empty() {
            let mut lines = Vec::new();
            for (li, l) in late {
                let evs = self.line_events(li, l, &times, events_format.as_deref())?;
                lines.extend(evs);
            }
            let at = events_end.unwrap_or(out.len());
            out.splice(at..at, lines);
        }
        // 原檔沒有事件區段：在檔尾加
        if !pending.is_empty() {
            out.push(("[Events]".into(), (0, 0, 0, 0), Location::default()));
            out.push((
                if self.ssa {
                    EVENT_FORMAT.replace("Layer", "Marked")
                } else {
                    EVENT_FORMAT.to_string()
                },
                (0, 0, 0, 0),
                Location::default(),
            ));
            for (li, l) in std::mem::take(&mut pending) {
                let evs = self.line_events(li, l, &times, None)?;
                out.extend(evs);
            }
        }
        for v in after.into_values() {
            out.extend(v);
        }
        // 新增的 Script Info 鍵錨在 `[Script Info]` 最後一個鍵之後（沒有鍵時在區段標頭之後）；
        // 原檔完全沒有 `[Script Info]` 時，在檔首加一個（§7.1）
        if !new_keys.is_empty() {
            let mut section = "";
            let mut at: Option<usize> = None;
            for (i, o) in out.iter().enumerate() {
                let first = o.0.split('\n').next().unwrap_or("");
                if let Some(h) = known_header(first) {
                    section = h;
                    if h == "[script info]" {
                        at = Some(i + 1);
                    }
                    continue;
                }
                if section == "[script info]"
                    && !first.trim_start().starts_with(';')
                    && first.contains(':')
                {
                    at = Some(i + 1);
                }
            }
            match at {
                Some(a) => {
                    out.splice(a..a, new_keys);
                }
                None => {
                    let z = |t: &str| (t.to_string(), (0, 0, 0, 0), Location::default());
                    let mut block = vec![z("[Script Info]")];
                    block.extend(new_keys);
                    block.push(z(""));
                    out.splice(0..0, block);
                }
            }
        }
        Ok(out)
    }

    /// 其他來源、新文件（§7.1）。
    fn new_file(&mut self) -> Result<Vec<Out>, WriteError> {
        let z = || ((0usize, 0usize, 0usize, 0usize), Location::default());
        let mut out: Vec<Out> = Vec::new();
        let mut push = |s: &str| {
            let (k, a) = z();
            out.push((s.to_string(), k, a));
        };
        push("[Script Info]");
        if let Some(t) = &self.doc.meta.title {
            push(&format!("Title: {t}"));
        }
        for l in [
            "ScriptType: v4.00+",
            "WrapStyle: 0",
            "ScaledBorderAndShadow: yes",
            "YCbCr Matrix: None",
            "PlayResX: 1920",
            "PlayResY: 1080",
            "",
            "[V4+ Styles]",
            STYLE_FORMAT,
            TOOL_DEFAULT,
            "",
            "[Events]",
            EVENT_FORMAT,
        ] {
            push(l);
        }
        // 別的格式的檔頭標籤：Title 以外列入會失去
        for (i, t) in self.doc.meta.tags.iter().enumerate() {
            let lower = t.key.to_ascii_lowercase();
            let title = matches!(
                (t.origin, lower.as_str()),
                (TagOrigin::Lrc, "ti") | (TagOrigin::Spec, "title") | (TagOrigin::Ass, "title")
            );
            let ruby = t.origin == TagOrigin::Spec
                && lower
                    .strip_prefix("ruby")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            let empty_sig = t.origin == TagOrigin::Vtt && t.key == "WEBVTT" && t.value.is_empty();
            if title || ruby || empty_sig {
                continue;
            }
            let adopted = lower == "offset"
                && self
                    .doc
                    .meta
                    .offset
                    .as_ref()
                    .is_some_and(|o| o.raw.as_deref() == Some(t.value.as_str()));
            if adopted {
                continue;
            }
            let code = if lower == "offset" {
                "loss.offset_tag"
            } else {
                "loss.meta"
            };
            self.losses.add(
                code,
                (0, 0, 0, i + 1),
                Location {
                    tag: u32::try_from(i).ok(),
                    ..Location::default()
                },
            );
        }
        let Some(main) = self.main() else {
            return Ok(out);
        };
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(
            self.doc,
            main,
            TimeContext::without_audio(self.doc).with_cap(self.opts.last_word_cap_ms),
        )
        .indexed(&index);
        let std: Vec<String> = STD_ASS.iter().map(|s| s.to_string()).collect();
        self.events_format = Some(std.clone());
        for (li, l) in main.lines.iter().enumerate() {
            if l.kind == LineKind::Passthrough {
                if !l.raw.as_deref().is_none_or(is_blank) {
                    self.loss("loss.passthrough", li, l, None);
                }
                continue;
            }
            let evs = self.line_events(li, l, &times, Some(&std))?;
            out.extend(evs);
        }
        out.extend(self.flush_standalone(None, Some(&std))?);
        // 衍生樣式（§7.2）：補在 `Default` 之後
        if let Some(i) = out.iter().position(|o| o.0 == TOOL_DEFAULT) {
            let lines = self.derived_styles(&out);
            out.splice(i + 1..i + 1, lines);
        }
        Ok(out)
    }

    /// 把一個事件讀回來，和 IR 的那一行比（§7.8 的項目）。
    /// 讀回一個事件行（第一行歌詞與文件）。
    fn read_event(&self, event: &str, names: &[String]) -> Option<(Line, Document)> {
        let fmt = names
            .iter()
            .map(|n| match n.as_str() {
                "marginl" => "MarginL".to_string(),
                "marginr" => "MarginR".to_string(),
                "marginv" => "MarginV".to_string(),
                other => {
                    let mut c = other.chars();
                    c.next()
                        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                        .unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let wrap = if self.wrap2 { "WrapStyle: 2\n" } else { "" };
        let mini = format!(
            "[Script Info]\nScriptType: {}\n{wrap}\n[Events]\nFormat: {fmt}\n{event}\n",
            if self.ssa { "v4.00" } else { "v4.00+" }
        );
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let out = ass_read::read(mini.as_bytes(), &opts).ok()?;
        let b = out
            .document
            .tracks
            .first()?
            .lines
            .iter()
            .find(|x| x.kind == LineKind::Lyric)?
            .clone();
        Some((b, out.document))
    }

    /// 讀回來的單位、時間、讀音與演唱者（§7.7 第 7 點的比對）。
    fn readback_key(&self, event: &str, names: &[String]) -> Option<String> {
        let (b, d) = self.read_event(event, names)?;
        let singers: Vec<&str> = b
            .singers
            .iter()
            .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
            .map(|s| s.name.as_str())
            .collect();
        let words: Vec<String> = b
            .words
            .iter()
            .map(|w| {
                // 變體兩邊照同一個選項寫；第 0 個音節的 `\k0` 只多出 `ass.k`（§7.10），不比
                format!("{:?}", (&w.text, w.start, w.end, &w.readings))
            })
            .collect();
        Some(format!("{:?}", (b.start, b.end, words, singers)))
    }

    /// 改過的歌詞行：卡拉 OK 樣板產生的 fx 行、效果疊層的其他層是原樣行，照原樣寫出、沒有跟著改（§12 ASS-1、ASS-4）。
    /// 回傳：（改過的行裡有沒有樣板的來源行、而且檔裡有 fx 行；沒跟著改的疊層有幾個事件）。
    fn stale_effects(&self) -> (bool, usize) {
        let Some(main) = self.main().filter(|_| !self.redone.is_empty()) else {
            return (false, 0);
        };
        let names = self.events_names();
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        // 事件的（開始, 結束, 名字）與是不是 fx
        let fields = |raw: &str| -> Option<([String; 3], bool)> {
            let (kind, content) = raw.split_once(':')?;
            if !["dialogue", "comment"].contains(&kind.trim().to_ascii_lowercase().as_str()) {
                return None;
            }
            let (f, _) = ass_read::split_event(content.trim_start(), &names)?;
            let get = |k: &str| {
                f.iter()
                    .find(|x| x.0 == k)
                    .map_or_else(String::new, |x| x.1.clone())
            };
            Some((
                [get("start"), get("end"), get("name")],
                get("effect").eq_ignore_ascii_case("fx"),
            ))
        };
        let mut has_fx = false;
        let mut others: BTreeMap<[String; 3], Vec<&str>> = BTreeMap::new();
        for raw in main
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Passthrough)
            .filter_map(|l| l.raw.as_deref())
        {
            // 連續的 fx 行合成一個原樣行（§3.1）：看第一行就夠
            let first = raw.split('\n').next().unwrap_or(raw);
            match fields(first) {
                Some((_, true)) => has_fx = true,
                Some((key, false)) => others.entry(key).or_default().push(first),
                None => {}
            }
        }
        if !has_fx && others.is_empty() {
            return (false, 0);
        }
        let text = |l: &Line| l.words.iter().map(|w| w.text.as_str()).collect::<String>();
        let (mut source, mut layers) = (false, 0);
        for &li in &self.redone {
            let l = &main.lines[li];
            let Some((raw, (old, _))) = l
                .raw
                .as_deref()
                .and_then(|r| Some((r, self.read_event(r, &names)?)))
            else {
                continue;
            };
            let starts = |x: &Line| x.words.iter().map(|w| w.start).collect::<Vec<_>>();
            let same = offset == 0
                && text(l) == text(&old)
                && (l.start, l.end) == (old.start, old.end)
                && starts(l) == starts(&old);
            if same {
                continue;
            }
            if l.format_attrs.get("ass.event").map(String::as_str) == Some("Comment") {
                source = true;
            }
            let copies = fields(raw).and_then(|(key, _)| others.get(&key));
            layers += copies.map_or(0, |v| {
                v.iter()
                    .filter(|r| {
                        self.read_event(r, &names)
                            .is_some_and(|(x, _)| text(&x) == text(&old))
                    })
                    .count()
            });
        }
        (source && has_fx, layers)
    }

    fn reads_back_same(&self, l: &Line, event: &str, names: &[String]) -> bool {
        let Some((b, doc)) = self.read_event(event, names) else {
            return false;
        };
        self.compare_line(l, &b, &doc)
    }

    /// 同一個事件的排法下照原文寫（§7.8；README §10.6 第 1～3 步）：讀回來在行的交界切開，
    /// L 那一段照 §7.8 的項目比，其餘各行比文字。
    fn reads_back_split(&self, l: &Line, event: &str, names: &[String], extras: &[String]) -> bool {
        let Some((b, doc)) = self.read_event(event, names) else {
            return false;
        };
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
        let mut start = l_text.chars().count() + 1;
        let mut picks = Vec::new();
        for (k, e) in extras.iter().enumerate() {
            let n = e.chars().count();
            picks.push(((start, start + n), u32::try_from(k + 1).unwrap_or(u32::MAX)));
            start += n + 1;
        }
        let mut next = 1u32;
        let mut fresh = || {
            next += 1;
            crate::ir::Id::new(next).unwrap_or(l.id)
        };
        let (kept, _) = crate::recognize::split_cue_line(&b, &picks, &|_| None, &mut fresh);
        let mut b2 = b.clone();
        b2.words = kept.words;
        self.compare_line(l, &b2, &doc)
    }

    /// 兩行照 §7.8 的項目比。
    fn compare_line(&self, l: &Line, b: &Line, doc: &Document) -> bool {
        let ruby = self.opts.reading.ruby() && !self.opts.reading_bracket;
        if !ruby && b.words.iter().any(|w| !w.readings.is_empty()) {
            return false;
        }
        let words = |x: &Line| -> Vec<String> {
            x.words
                .iter()
                .enumerate()
                .map(|(wi, w)| {
                    let rs: Vec<String> = w
                        .readings
                        .iter()
                        .filter(|r| ruby && !time_only(x, wi, r))
                        .map(|r| format!("{:?}", (&r.text, r.base, r.span, &r.segments)))
                        .collect();
                    format!("{:?}", (&w.text, w.start, w.end, &w.format_attrs, rs))
                })
                .collect()
        };
        let names_of = |x: &Line, d: &Document| -> Vec<String> {
            x.singers
                .iter()
                .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
                .map(|s| s.name.clone())
                .collect()
        };
        let attrs = |x: &Line| -> BTreeMap<String, String> {
            x.format_attrs
                .iter()
                .filter(|(k, _)| *k != "reading_raw" && *k != "reading_raw_basis")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        l.start == b.start
            && l.end == b.end
            && words(l) == words(b)
            && names_of(l, self.doc) == names_of(b, doc)
            && attrs(l) == attrs(b)
    }

    /// 一行 → 事件行（`None`＝不寫）。`names` 是生效的 `Format:`（沒有時用標準的）。
    #[allow(clippy::too_many_lines)]
    fn event_line(
        &mut self,
        li: usize,
        l: &Line,
        times: &TrackTimes<'_>,
        names: Option<&[String]>,
        extras: &[String],
    ) -> Result<Option<Out>, WriteError> {
        let std_names: Vec<String> = (if self.ssa { STD_SSA } else { STD_ASS })
            .iter()
            .map(|s| s.to_string())
            .collect();
        let names: Vec<String> = names.map_or(std_names, <[String]>::to_vec);
        let key = self.key(li, None);
        let at = self.at(l, None);
        let keep =
            self.opts.ass_styles == AssStyles::Keep && self.opts.ass_karaoke == AssKaraoke::Keep;
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        // 照原文寫（§7.8）
        if self.same_format
            && keep
            && offset == 0
            && !(self.opts.emphasis_bold && l.words.iter().any(|w| w.emphasis))
            && l.words.iter().all(|w| self.voice(w).is_none())
            && let Some(raw) = &l.raw
            && if extras.is_empty() {
                self.reads_back_same(l, raw, &names)
            } else {
                self.reads_back_split(l, raw, &names, extras)
            }
        {
            let mismatch = raw_has_mismatch(raw, &names);
            if !(mismatch && self.opts.fix_player) {
                if mismatch {
                    self.kept_mismatch += 1;
                }
                self.last_kept = true;
                return Ok(Some((raw.clone(), key, at)));
            }
        }
        if self.same_format
            && self.cur == self.main_idx
            && self.kana_key.is_none()
            && l.raw.is_some()
        {
            self.redone.insert(li);
        }
        // 清空畫面的空行；有要接在同一個事件的行（L 沒有單位而有配對的行，README §10.3）時照寫那些行
        let main_blank = l.words.iter().all(|w| w.text.is_empty());
        if main_blank && extras.is_empty() {
            return Ok(None);
        }
        let Some(ct) = self.ct_override.or_else(|| times.cue_times(li)) else {
            if l.words.iter().any(|w| !is_blank(&w.text)) {
                self.loss("loss.untimed", li, l, None);
            }
            return Ok(None);
        };
        if ct.start < 0 {
            return Err(WriteError {
                code: "write.negative_time".into(),
                args: [("count".to_string(), ArgValue::Int(1))]
                    .into_iter()
                    .collect(),
                positions: vec![at],
                message: "some times become negative after applying the offset".into(),
            });
        }
        if ct.dropped_end {
            self.loss("loss.line_end", li, l, None);
        }
        if ct.capped {
            self.loss("loss.duration_cap", li, l, None);
        }
        let (s_cs, e_cs) = (cs(ct.start), cs(ct.end));
        if s_cs * 10 != ct.start || e_cs * 10 != ct.end {
            self.loss("loss.rounding", li, l, None);
        }
        if e_cs >= 360_000 {
            self.long_time = true;
        }
        // 欄位
        let attr = |k: &str| l.format_attrs.get(k).cloned();
        let style = if let Some(f) = self.force_style.clone() {
            if self.tool_styles()
                && attr("ass.style").is_some_and(|s| style_key(&s) != style_key(&f))
            {
                self.loss("loss.format_attrs", li, l, None);
            }
            let kind = if let Some(base) = f.strip_suffix("-kana") {
                Some((base.to_string(), Derived::Kana))
            } else if f.starts_with("Translation") {
                Some(("Default".to_string(), Derived::Translation))
            } else if f.starts_with("Romaji") {
                Some(("Default".to_string(), Derived::Romaji))
            } else {
                None
            };
            if let Some((base, kind)) = kind
                && !self.derived.iter().any(|d| d.0 == f)
            {
                self.derived.push((f.clone(), base, kind));
            }
            f
        } else if self.tool_styles() {
            if attr("ass.style").is_some_and(|s| style_key(&s) != "default") {
                self.loss("loss.format_attrs", li, l, None);
            }
            "Default".to_string()
        } else {
            attr("ass.style").unwrap_or_else(|| "Default".into())
        };
        // 聲部（§7.3）：原檔的 `Format:` 沒有 Style 欄時寫不出；整行同一個非主唱的聲部時改事件的 Style
        let voices: Vec<Option<Part>> = l.words.iter().map(|w| self.voice(w)).collect();
        let uniform = voices
            .first()
            .copied()
            .flatten()
            .filter(|p| voices.iter().all(|v| *v == Some(*p)));
        self.cur_style = style.clone();
        self.no_voice_tags = false;
        let style = if !names.iter().any(|n| n == "style") {
            for (wi, v) in voices.iter().enumerate() {
                if v.is_some() {
                    self.loss("loss.part", li, l, Some(wi));
                }
            }
            self.no_voice_tags = true;
            style
        } else if let Some(p) = uniform {
            let name = format!("{style}-{}", part_name(p));
            self.add_derived(&name, &style, Derived::Part(p));
            self.no_voice_tags = true;
            name
        } else {
            style
        };
        let singer_names: Vec<String> = l
            .singers
            .iter()
            .filter_map(|id| self.doc.singers.iter().find(|s| s.id == *id))
            .map(|s| s.name.clone())
            .collect();
        let mut name = singer_names.join("・");
        if singer_names.len() > 1 || name.contains([',', '\n']) {
            self.loss("loss.singer", li, l, None);
            name = name.replace(',', ";").replace('\n', " ");
        }
        if !names.iter().any(|n| n == "name") && !name.is_empty() {
            self.loss("loss.singer", li, l, None);
        }
        // Text：模板（§7.7：照角色換 `\k` 的長度）或重新產生
        let src_markup = attr("ass.markup").filter(|_| self.same_format);
        let markup = src_markup.clone().filter(|_| {
            self.opts.ass_styles == AssStyles::Keep
                && extras.is_empty()
                && voices.iter().all(Option::is_none)
        });
        let fields_for = |text: &str| -> String {
            let vals: Vec<String> = names
                .iter()
                .take_while(|n| *n != "text")
                .map(|n| match n.as_str() {
                    "layer" => attr("ass.layer").unwrap_or_else(|| "0".into()),
                    "marked" => attr("ass.marked").unwrap_or_else(|| "Marked=0".into()),
                    "start" => fmt_time(s_cs),
                    "end" => fmt_time(e_cs),
                    "style" => style.clone(),
                    "name" => name.clone(),
                    "marginl" => attr("ass.margin_l").unwrap_or_else(|| "0".into()),
                    "marginr" => attr("ass.margin_r").unwrap_or_else(|| "0".into()),
                    "marginv" => attr("ass.margin_v").unwrap_or_else(|| "0".into()),
                    "effect" => attr("ass.effect").unwrap_or_default(),
                    other => attr(&format!("ass.field.{other}")).unwrap_or_default(),
                })
                .collect();
            let kind = if attr("ass.event").as_deref() == Some("Comment") {
                "Comment"
            } else {
                "Dialogue"
            };
            format!("{kind}: {},{text}", vals.join(","))
        };
        if let Some(m) = &markup {
            let t = self.retime(li, l, m, (s_cs, e_cs), offset, times, &fields_for, &names);
            if let Some(t) = t {
                let candidate = fields_for(&t);
                if raw_has_mismatch(&candidate, &names) {
                    self.kept_mismatch += 1;
                }
                self.last_kept = true;
                return Ok(Some((candidate, key, at)));
            }
        }
        // §7.7 第 8 點、§7.10：重新產生時，模板裡 `\k` 系列以外的覆寫與振假名語法的旗標寫不出
        // （只有 `\N` 的模板不算；不照模板的「樣式組」「同一個事件」也一樣）
        if let Some(m) = &src_markup
            && has_non_k_override(m)
        {
            self.loss("loss.format_attrs", li, l, None);
        }
        let mut text = if main_blank {
            String::new()
        } else {
            self.generate(li, l, (s_cs, e_cs), offset, times, false)
        };
        // 同一個事件：L 寫出的最後一個音節比事件早結束時，`\N` 前面先寫一個到事件結束的 `\k` 區塊
        // （§7.4「同一個事件的排法」），後面的行在那個時間一次變色
        if !main_blank
            && !extras.is_empty()
            && let Some(t) = self.tail_end
            && t < e_cs
        {
            text.push_str(&format!("{{\\k{}}}", e_cs - t));
        }
        // 同一個事件：假名行、羅馬字行、翻譯行用 `\N` 接在後面，不寫 `\k`（ass §7.5、§7.6）；
        // L 沒有單位時事件只寫那些行
        for (i, e) in extras.iter().enumerate() {
            let mut as_tag = false;
            if !(main_blank && i == 0) {
                text.push_str("\\N");
            }
            let t = self.escape(li, l, e, &mut as_tag);
            text.push_str(&t);
        }
        Ok(Some((fields_for(&text), key, at)))
    }

    /// §7.7：照模板寫——只換 `\k` 系列的參數（第 2～5 點），或在沒有 `\k` 的模板插入（第 6 點）；
    /// 形狀不同、或寫完驗證不過（第 7 點）時回傳 None（由呼叫端重新產生）。
    #[allow(clippy::too_many_arguments)]
    fn retime(
        &mut self,
        li: usize,
        l: &Line,
        m: &str,
        (s_cs, e_cs): (i64, i64),
        offset: i32,
        times: &TrackTimes<'_>,
        fields_for: &dyn Fn(&str) -> String,
        names: &[String],
    ) -> Option<String> {
        if self.opts.emphasis_bold && l.words.iter().any(|w| w.emphasis) {
            return None;
        }
        let tp = ass_text::parse(m, self.wrap2);
        if tp.has_kt || tp.drawing_only {
            return None;
        }
        // 第 3 點：這次要寫的音節表（照 §7.4 重新產生，會失去的照它列）
        let saved = std::mem::take(&mut self.losses);
        // 模板有 `\k` 時一律算音節表（沒有單位存開始的行，第一個單位從事件的開始算）
        let generated = self.generate(li, l, (s_cs, e_cs), offset, times, tp.karaoke);
        let mine = std::mem::replace(&mut self.losses, saved);
        let gp = ass_text::parse(&generated, self.wrap2);
        let out = match (tp.karaoke, gp.karaoke) {
            (true, true) => self.replace_k(m, &tp, &gp)?,
            (false, true) => insert_k(m, &tp, &generated, &gp)?,
            (false, false) => m.to_string(),
            (true, false) => return None,
        };
        // 第 7 點：讀回來和重新產生的相同
        let a = self.readback_key(&fields_for(&out), names);
        if a.is_none() || a != self.readback_key(&fields_for(&generated), names) {
            return None;
        }
        // 模板的文字照原檔，重新產生時才有的 `loss.text_as_tag` 不算
        self.losses.append(mine.without("loss.text_as_tag"));
        Some(out)
    }

    /// 第 4、5 點：比形狀，相同時換 `\k` 系列的參數。
    fn replace_k(&self, m: &str, tp: &Parsed, gp: &Parsed) -> Option<String> {
        let tr = syl_roles(tp);
        let gr = syl_roles(gp);
        let counted = |r: &SylRole| !matches!(r, SylRole::Trail | SylRole::Cont);
        let mut gi: Vec<usize> = (1..gp.syls.len()).filter(|&j| counted(&gr[j])).collect();
        let ti: Vec<usize> = (1..tp.syls.len()).filter(|&j| counted(&tr[j])).collect();
        // 第 0 個音節：照模板保留；這次的第一個單位沒有開始（長度 0）時對到它
        let (t0, g0) = (&tp.syls[0].text, &gp.syls[0].text);
        if t0 != g0 {
            let first = gi.first().copied()?;
            if !g0.is_empty() || gr[first] != SylRole::Unit(t0.clone()) || gp.syls[first].dur != 0 {
                return None;
            }
            gi.remove(0);
        }
        if ti.len() != gi.len() || ti.iter().zip(&gi).any(|(&a, &b)| tr[a] != gr[b]) {
            return None;
        }
        let mut dur: Vec<Option<i64>> = vec![None; tp.syls.len()];
        for (&a, &b) in ti.iter().zip(&gi) {
            dur[a] = Some(gp.syls[b].dur);
        }
        // 不帶讀音的接續音節照原本的長度，差額由前面的音節吸收
        for (j, role) in tr.iter().enumerate().skip(1) {
            if *role == SylRole::Cont {
                let k = (1..j).rev().find(|&k| dur[k].is_some())?;
                dur[k] = dur[k].map(|d| d - tp.syls[j].dur);
            }
        }
        if dur.iter().flatten().any(|&d| d < 0) {
            return None;
        }
        let variant = match self.opts.ass_karaoke {
            AssKaraoke::Keep => None,
            AssKaraoke::Kf => Some("kf"),
            AssKaraoke::K => Some("k"),
            AssKaraoke::Ko => Some("ko"),
        };
        let mut out = String::with_capacity(m.len() + 16);
        let mut i = 0usize;
        for (j, syl) in tp.syls.iter().enumerate() {
            let Some((bs, ps, pe)) = syl.tag else {
                continue;
            };
            let param = &m[ps..pe];
            let name = variant.unwrap_or(&m[bs + 1..ps]);
            let keep_param = !param.trim().is_empty()
                && !(self.opts.fix_player && param.contains('.'))
                && dur[j].is_none_or(|d| d == syl.dur);
            out.push_str(&m[i..=bs]);
            out.push_str(name);
            if keep_param {
                out.push_str(param);
            } else {
                out.push_str(&cs(dur[j].unwrap_or(syl.dur)).to_string());
            }
            i = pe;
        }
        out.push_str(&m[i..]);
        Some(out)
    }

    /// §7.4：重新產生 Text。`force_k`：沒有單位存開始也寫音節表（§7.7 第 3 點）。
    #[allow(clippy::too_many_lines)]
    fn generate(
        &mut self,
        li: usize,
        l: &Line,
        (s_cs, e_cs): (i64, i64),
        offset: i32,
        times: &TrackTimes<'_>,
        force_k: bool,
    ) -> String {
        let eff = |m: Option<Ms>| m.map(|v| cs(i64::from(v.get()) + i64::from(offset)));
        let n = l.words.len();
        let karaoke = force_k
            || (l.words.iter().any(|w| w.start.is_some())
                && (self.tool_styles() || !head_only(l, s_cs, offset)));
        let variant = |i: usize| -> String {
            match self.opts.ass_karaoke {
                AssKaraoke::Keep => l.words[i]
                    .format_attrs
                    .get("ass.k")
                    .cloned()
                    .unwrap_or_else(|| "kf".into()),
                AssKaraoke::Kf => "kf".into(),
                AssKaraoke::K => "k".into(),
                AssKaraoke::Ko => "ko".into(),
            }
        };
        // ルビ寫成振假名語法；勾了「讀音以括號內嵌」時改寫成括號內嵌（README §10.4）
        let ruby = self.opts.reading.ruby() && !self.opts.reading_bracket;
        let bracket = self.opts.reading.ruby() && self.opts.reading_bracket;
        let mut text = String::new();
        let mut as_tag = false;
        self.tail_end = None;
        // 括號內嵌：每份讀音在範圍最後一個字之後緊接「（讀音）」，都列入 loss.reading（讀音的時間另列）
        let mut brk: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
        if bracket {
            let kana_here = self.cur == self.main_idx
                && self.kana_key.is_none()
                && self.kana_written.contains(&li);
            for (wi, w) in l.words.iter().enumerate() {
                for r in &w.readings {
                    if time_only(l, wi, r) {
                        // 只存時間的讀音不寫，時間也寫不出
                        if !kana_here && r.segments.iter().any(|x| x.start.is_some()) {
                            self.loss("loss.reading_time", li, l, Some(wi));
                        }
                        continue;
                    }
                    let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                    let last = (wi + span - 1).min(n - 1);
                    let last_len = l.words[last].text.chars().count();
                    let to = r
                        .base
                        .map_or(last_len, |b| usize::try_from(b.to).unwrap_or(last_len))
                        .min(last_len);
                    brk.entry((last, to))
                        .or_default()
                        .push(format!("（{}）", r.text));
                    self.loss("loss.reading", li, l, Some(wi));
                    if !kana_here && r.segments.iter().any(|x| x.start.is_some()) {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                }
            }
        }
        let with_brackets = |wi: usize, t: &str| -> String {
            if brk.is_empty() {
                return t.to_string();
            }
            let mut out = String::new();
            let len = t.chars().count();
            for (ci, c) in t.chars().enumerate() {
                if let Some(v) = brk.get(&(wi, ci)) {
                    v.iter().for_each(|x| out.push_str(x));
                }
                out.push(c);
            }
            if let Some(v) = brk.get(&(wi, len)) {
                v.iter().for_each(|x| out.push_str(x));
            }
            out
        };
        if !self.no_prefix
            && let Some(p) = self.prefix(l)
        {
            text.push_str(&self.escape(li, l, &p, &mut as_tag));
        }
        if !karaoke {
            // ASS-6：本工具樣式組的事件寫整行一個 `\kf`
            let mut kf = String::new();
            let mut sweep_end = None;
            if self.tool_styles() && !self.no_sweep {
                let last = n.saturating_sub(1);
                let end = match self.kf_end {
                    Some(e) => e.min(e_cs),
                    None => times.word_end(li, last).map_or(e_cs, |x| cs(x).min(e_cs)),
                };
                let v = match l.words.first().and_then(|w| w.format_attrs.get("ass.k")) {
                    Some(k) if self.opts.ass_karaoke == AssKaraoke::Keep => k.clone(),
                    _ => "kf".to_string(),
                };
                kf = format!("{{\\{v}{}}}", (end - s_cs).max(0));
                self.tail_end = Some(end.max(s_cs));
                sweep_end = Some(end);
            }
            // 沒有單位存了開始的行不寫音節表：明寫結束寫不出（§7.4）
            for (wi, w) in l.words.iter().enumerate() {
                // ASS-6 的整行音節剛好寫到最後一個單位的明寫結束時，讀回來還在
                if w.end.is_some()
                    && !(wi + 1 == n && sweep_end.is_some() && eff(w.end) == sweep_end)
                {
                    self.loss("loss.word_end", li, l, Some(wi));
                }
                // 單位的邊界寫不出：讀回來是一個單位
                if wi > 0 {
                    self.loss("loss.unit_boundary", li, l, Some(wi));
                }
            }
            if n == 0 {
                text.push_str(&kf);
            }
            let mut bold = false;
            let mut voice: Option<Part> = None;
            for (wi, w) in l.words.iter().enumerate() {
                if !w.readings.is_empty() {
                    self.reading_loss(li, l, wi);
                }
                // 聲部、強調：第一個單位的寫進整行音節的區塊（§7.4「區塊的寫法」）
                let tags = self.voice_tags(li, l, wi, &mut voice, &mut bold);
                if wi == 0 && !kf.is_empty() {
                    text.push_str(&format!("{{{tags}{}", &kf[1..]));
                } else if !tags.is_empty() {
                    text.push_str(&format!("{{{tags}}}"));
                }
                let t = with_brackets(wi, &w.text);
                text.push_str(&self.escape(li, l, &t, &mut as_tag));
            }
            if as_tag {
                self.loss("loss.text_as_tag", li, l, None);
            }
            return text;
        }
        // 音節表（第 1～5 點）
        // 單位的時間捨入成百分之一秒（ir-reference §5.5）：和 LRC 系列一樣逐單位列 loss.rounding
        for (i, w) in l.words.iter().enumerate() {
            let off = |m: Ms| (i64::from(m.get()) + i64::from(offset)).rem_euclid(10) != 0;
            if w.start.is_some_and(off) || w.end.is_some_and(off) {
                self.loss("loss.rounding", li, l, Some(i));
            }
        }
        let starts: Vec<Option<i64>> = l.words.iter().map(|w| eff(w.start)).collect();
        let ends: Vec<Option<i64>> = l.words.iter().map(|w| eff(w.end)).collect();
        // 每個單位實際用的開始（None＝併進前一個音節）
        let mut used: Vec<Option<i64>> = vec![None; n];
        let mut cursor = s_cs;
        for i in 0..n {
            let st = match (i, starts[i]) {
                (0, None) => Some(s_cs),
                (0, Some(x)) if x < s_cs => {
                    self.loss("loss.word_time", li, l, Some(0));
                    Some(s_cs)
                }
                (_, Some(x)) if x < cursor => {
                    self.loss("loss.word_time", li, l, Some(i));
                    self.loss("loss.unit_boundary", li, l, Some(i));
                    None
                }
                (_, None) => {
                    self.loss("loss.unit_boundary", li, l, Some(i));
                    if i > 0 && ends[i - 1].is_some() {
                        self.loss("loss.word_end", li, l, Some(i - 1));
                    }
                    None
                }
                (_, x) => x,
            };
            if let Some(x) = st {
                cursor = x;
            }
            used[i] = st;
        }
        // independent 的行寫成ルビ、讀回來是 shared（§7.5）：等效條件成立時效果相同，否則讀音時間列入
        // loss.reading_time；只存時間的讀音不寫，有時間的列入（第一段和單位開始同值、等效時除外）
        let kana_here =
            self.cur == self.main_idx && self.kana_key.is_none() && self.kana_written.contains(&li);
        let independent = l.reading_timing == ReadingTiming::Independent;
        let equiv = ruby && !kana_here && independent && sublayout::independent_equiv(l);
        let unit_start = |wi: usize| l.words[wi].start.or(if wi == 0 { l.start } else { None });
        if ruby && !kana_here {
            let has_reading = l.words.iter().any(|w| !w.readings.is_empty());
            if independent && has_reading && !equiv {
                self.loss("loss.reading_time", li, l, None);
            }
            for (wi, w) in l.words.iter().enumerate() {
                for r in &w.readings {
                    let first_only = r.segments.first().and_then(|x| x.start) == unit_start(wi)
                        && r.segments.iter().skip(1).all(|x| x.start.is_none());
                    if time_only(l, wi, r)
                        && r.segments.iter().any(|x| x.start.is_some())
                        && !(equiv && first_only)
                    {
                        self.loss("loss.reading_time", li, l, Some(wi));
                    }
                }
            }
        }
        // 跨單位的讀音（§7.5）：ルビ時那幾個單位併成一個音節（併掉的單位的開始列入 loss.word_time、
        // 邊界列入 loss.unit_boundary）；group_end[i]＝從 i 開始的音節的最後一個單位
        let mut group_end: Vec<usize> = (0..n).collect();
        let mut consumed: Vec<bool> = vec![false; n];
        if ruby {
            let mut i = 0;
            while i < n {
                let span = l.words[i]
                    .readings
                    .iter()
                    .find(|r| !time_only(l, i, r))
                    .map_or(1, |r| usize::try_from(r.span.max(1)).unwrap_or(1));
                if span > 1 && used[i].is_some() {
                    let last = (i + span - 1).min(n - 1);
                    for k in i + 1..=last {
                        if used[k].is_some() {
                            if starts[k].is_some() {
                                self.loss("loss.word_time", li, l, Some(k));
                            }
                            self.loss("loss.unit_boundary", li, l, Some(k));
                            used[k] = None;
                        }
                        consumed[k] = true;
                    }
                    group_end[i] = last;
                    i = last + 1;
                } else {
                    i += 1;
                }
            }
        }
        let mut bold = false;
        let mut voice: Option<Part> = None;
        // 前一個單位之後的空檔：寫進下一個單位的區塊（§7.4「區塊的寫法」）
        let mut pending_gap = 0i64;
        // 剛寫完的音節以「親文字|讀音」結尾時，它的 `\k` 寫法：後面直接接字會變成讀音的一部分
        let mut open_ruby: Option<String> = None;
        for i in 0..n {
            let w = &l.words[i];
            if consumed[i] {
                // 併進跨單位讀音的音節：中間的明寫結束寫不出（和下一個開始相同時除外）
                if let Some(e) = ends[i]
                    && i < n - 1
                    && starts[i + 1] != Some(e)
                    && !self.losses.has("loss.word_end", self.key(li, Some(i)))
                {
                    self.loss("loss.word_end", li, l, Some(i));
                }
                continue;
            }
            let Some(st) = used[i] else {
                // 併進前一個音節：自己的明寫結束寫不出（和讀回來推算的結束相同時除外）
                if let Some(e) = ends[i] {
                    let implied = (i + 1..n).find_map(|k| used[k]).unwrap_or(e_cs);
                    if e != implied && !self.losses.has("loss.word_end", self.key(li, Some(i))) {
                        self.loss("loss.word_end", li, l, Some(i));
                    }
                }
                let tags = self.voice_tags(li, l, i, &mut voice, &mut bold);
                if !tags.is_empty() {
                    text.push_str(&format!("{{{tags}}}"));
                }
                let t = with_brackets(i, &w.text);
                if !t.is_empty()
                    && let Some(v) = open_ruby.take()
                {
                    text.push_str(&format!("{{\\{v}0}}"));
                }
                text.push_str(&self.escape(li, l, &t, &mut as_tag));
                if !w.readings.is_empty() {
                    self.reading_loss(li, l, i);
                }
                continue;
            };
            open_ruby = None;
            // 這個音節到哪裡：下一個實際用的開始、明寫結束、事件的結束
            let tail = group_end[i];
            if tail > i
                && let Some(e) = ends[i]
                && starts[i + 1] != Some(e)
            {
                self.loss("loss.word_end", li, l, Some(i));
            }
            let next = (tail + 1..n).find_map(|k| used[k]);
            let mut end = next.unwrap_or(e_cs);
            let mut gap_after = 0i64;
            if let Some(e) = ends[tail]
                && used.get(tail + 1).is_none_or(Option::is_some)
            {
                match next {
                    Some(nx) if e < nx && e >= st => {
                        gap_after = nx - e;
                        end = e;
                    }
                    Some(nx) if e > nx => self.loss("loss.word_end", li, l, Some(i)),
                    // 晚於事件的結束的照寫（§3.7：總和和事件長度不同不修正）
                    None if e >= st => end = e,
                    // 早於開始：寫不出
                    None => self.loss("loss.word_end", li, l, Some(i)),
                    _ => {}
                }
            }
            let gap_before = if i == 0 { st - s_cs } else { pending_gap };
            let v = variant(i);
            // 依序：聲部的 `\r`、強調的 `\b`、前面的空檔、自己的 `\k`
            let mut block = self.voice_tags(li, l, i, &mut voice, &mut bold);
            if gap_before > 0 {
                block.push_str(&format!("\\{v}{gap_before}"));
            }
            let len = (end - st).max(0);
            // ルビ（§7.5）：音節的文字（跨單位時是那幾個單位接起來）照讀音的範圍分成前段、讀音段、後段；
            // 讀音段寫 `親文字|讀音`，讀音段有開始的段切成接續音節 `#|段`；前段、後段是自己的音節
            let stext: String = l.words[i..=tail].iter().map(|x| x.text.as_str()).collect();
            let r = w.readings.iter().find(|r| !time_only(l, i, r)).cloned();
            let chars: Vec<char> = stext.chars().collect();
            let lead = chars.iter().take_while(|c| matches!(c, ' ' | '\t')).count();
            let body = stext.trim_matches([' ', '\t']).chars().count();
            let range = r.as_ref().map(|r| {
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                match r.base {
                    None => (0, chars.len()),
                    Some(b) => {
                        let from = usize::try_from(b.from).unwrap_or(0).min(chars.len());
                        let to_rel = usize::try_from(b.to).unwrap_or(0);
                        let to = if span == 1 {
                            to_rel
                        } else {
                            chars.len() - l.words[tail].text.chars().count() + to_rel
                        };
                        (from, to.clamp(from, chars.len()))
                    }
                }
            });
            // 蓋住整個音節（頭尾的半形空白與 Tab 除外，振假名語法讀回來就是這個範圍，§4.4）
            let whole = range.is_some_and(|(from, to)| {
                (from == 0 && to == chars.len()) || (from == lead && to == lead + body)
            });
            let writable = ruby
                && range.is_some_and(|(from, to)| from < to)
                && (whole || chars.iter().any(|c| !matches!(c, ' ' | '\t')));
            if writable && let (Some(r), Some((from, to))) = (&r, range) {
                let (pre, mid, post): (String, String, String) = if whole {
                    (String::new(), stext.clone(), String::new())
                } else {
                    (
                        chars[..from].iter().collect(),
                        chars[from..to].iter().collect(),
                        chars[to..].iter().collect(),
                    )
                };
                let mut segs: Vec<(String, Option<i64>)> = if r.segments.is_empty() {
                    vec![(r.text.clone(), None)]
                } else {
                    r.segments
                        .iter()
                        .map(|s| (s.text.clone(), eff(s.start)))
                        .collect()
                };
                // 讀音段從哪裡開始：前段之後是第一段的開始（切分的時間）；沒有時讀音段拿整個長度，
                // 前段、後段寫 \k0（前面的字瞬間亮起、後面的字在單位結束時亮起）
                let mut mid_start = st;
                let partial = !pre.is_empty() || !post.is_empty();
                {
                    match segs[0].1 {
                        Some(t) if !pre.is_empty() && t > st && t < st + len => mid_start = t,
                        Some(_) if !pre.is_empty() => {
                            self.loss("loss.reading_time", li, l, Some(i));
                        }
                        // 從單位第一個字開始：第一段的開始不寫（只有 independent 的行會有），
                        // 和單位的開始同值、等效條件成立時效果相同
                        Some(_) => {
                            let same =
                                equiv && r.segments.first().and_then(|x| x.start) == unit_start(i);
                            if !same && !kana_here {
                                self.loss("loss.reading_time", li, l, Some(i));
                            }
                        }
                        None if !partial => {}
                        None => {
                            let k = self.key(li, Some(i));
                            self.partial_ruby.insert(k);
                        }
                    }
                }
                segs[0].1 = None;
                // 段的開始落在讀音段的範圍外時不切
                let mut prev = mid_start;
                for s in segs.iter_mut().skip(1) {
                    if let Some(t) = s.1
                        && (t <= prev || t >= st + len)
                    {
                        s.1 = None;
                        self.loss("loss.reading_time", li, l, Some(i));
                    }
                    if let Some(t) = s.1 {
                        prev = t;
                    }
                }
                // 沒有開始的段併進前一段
                let mut merged: Vec<(String, Option<i64>)> = Vec::new();
                for (k, s) in segs.into_iter().enumerate() {
                    match (k, s.1, merged.last_mut()) {
                        (k, None, Some(m)) if k > 0 => m.0.push_str(&s.0),
                        _ => merged.push(s),
                    }
                }
                let cut: Vec<i64> = merged.iter().skip(1).filter_map(|s| s.1).collect();
                text.push('{');
                text.push_str(&block);
                if !pre.is_empty() {
                    text.push_str(&format!("\\{v}{}}}", mid_start - st));
                    text.push_str(&self.escape(li, l, &pre, &mut as_tag));
                    text.push('{');
                }
                let first_len = cut.first().map_or(st + len, |c| *c) - mid_start;
                text.push_str(&format!("\\{v}{first_len}}}"));
                text.push_str(&self.escape(li, l, &mid, &mut as_tag));
                text.push('|');
                self.furigana = true;
                if merged[0].0.starts_with('＜') {
                    let k = self.key(li, Some(i));
                    self.fullwidth_flag.insert(k);
                }
                text.push_str(&self.escape(li, l, &merged[0].0, &mut as_tag));
                for (k, s) in merged.iter().enumerate().skip(1) {
                    let t = s.1.unwrap_or(mid_start);
                    let seg_end = merged.get(k + 1).and_then(|x| x.1).unwrap_or(st + len);
                    text.push_str(&format!("{{\\{v}{}}}#|", (seg_end - t).max(0)));
                    text.push_str(&self.escape(li, l, &s.0, &mut as_tag));
                }
                open_ruby = Some(v.to_string());
                // 同一個單位後面的其他讀音：各寫成一個 `\k0` 的音節；寫不出的列入會失去
                let mut at = if whole { chars.len() } else { to };
                for x in w.readings.iter().filter(|x| !time_only(l, i, x)).skip(1) {
                    let place = x.base.filter(|_| x.span <= 1 && tail == i).and_then(|b| {
                        let from = usize::try_from(b.from).ok()?;
                        let to = usize::try_from(b.to).ok()?;
                        (at <= from && from < to && to <= chars.len()).then_some((from, to))
                    });
                    let Some((from, to)) = place else {
                        self.reading_loss(li, l, i);
                        continue;
                    };
                    if x.segments.iter().any(|g| g.start.is_some()) {
                        self.loss("loss.reading_time", li, l, Some(i));
                    }
                    if at < from {
                        let plain: String = chars[at..from].iter().collect();
                        text.push_str(&format!("{{\\{v}0}}"));
                        text.push_str(&self.escape(li, l, &plain, &mut as_tag));
                    }
                    let base: String = chars[from..to].iter().collect();
                    text.push_str(&format!("{{\\{v}0}}"));
                    text.push_str(&self.escape(li, l, &base, &mut as_tag));
                    text.push('|');
                    text.push_str(&self.escape(li, l, &x.text, &mut as_tag));
                    if x.text.starts_with('＜') {
                        let k = self.key(li, Some(i));
                        self.fullwidth_flag.insert(k);
                    }
                    if x.text.starts_with(['!', '<', '！']) {
                        as_tag = true;
                    }
                    at = to;
                }
                if at < chars.len() {
                    let post: String = chars[at..].iter().collect();
                    text.push_str(&format!("{{\\{v}0}}"));
                    text.push_str(&self.escape(li, l, &post, &mut as_tag));
                    open_ruby = None;
                }
                if merged[0].0.starts_with(['!', '<', '！']) {
                    as_tag = true;
                }
            } else {
                if r.is_some() {
                    self.reading_loss(li, l, i);
                }
                block.push_str(&format!("\\{v}{len}"));
                text.push('{');
                text.push_str(&block);
                text.push('}');
                let t = self.escape(li, l, &with_brackets(i, &stext), &mut as_tag);
                if t.contains(['|', '｜']) || matches!(t.trim(), "#" | "＃") {
                    as_tag = true;
                }
                text.push_str(&t);
            }
            pending_gap = gap_after;
            self.tail_end = Some(st + len);
        }
        if as_tag {
            self.loss("loss.text_as_tag", li, l, None);
        }
        text
    }

    /// 單位開始時要寫的聲部與強調（§7.4「區塊的寫法」的前兩項，不含大括號）：聲部換了寫 `\r<樣式>-<聲部>`
    /// （回到主唱寫 `\r`；`\r` 會把粗體重設成樣式的值）；強調照「強調輸出成粗體」寫 `\b1`、`\b0`，
    /// 底樣式本身是粗體時看不出來，不寫，列入 `loss.emphasis`。
    fn voice_tags(
        &mut self,
        li: usize,
        l: &Line,
        wi: usize,
        voice: &mut Option<Part>,
        bold: &mut bool,
    ) -> String {
        let w = &l.words[wi];
        let mut t = String::new();
        if !self.no_voice_tags {
            let v = self.voice(w);
            if v != *voice {
                match v {
                    Some(p) => {
                        let name = format!("{}-{}", self.cur_style, part_name(p));
                        let base = self.cur_style.clone();
                        self.add_derived(&name, &base, Derived::Part(p));
                        t.push_str(&format!("\\r{name}"));
                    }
                    None => t.push_str("\\r"),
                }
                *voice = v;
                *bold = false;
            }
        }
        if self.opts.emphasis_bold {
            if self.bold_styles.contains(&style_key(&self.cur_style)) {
                if w.emphasis {
                    self.loss("loss.emphasis", li, l, Some(wi));
                }
            } else if w.emphasis != *bold {
                t.push_str(if w.emphasis { "\\b1" } else { "\\b0" });
                *bold = w.emphasis;
            }
        }
        t
    }

    /// 單位的聲部（沒標時用軌的預設聲部）；主唱與沒有都是 None（ir-reference 附錄 A）。
    fn voice(&self, w: &crate::ir::Word) -> Option<Part> {
        let p = w
            .part
            .or_else(|| self.doc.tracks.get(self.cur).and_then(|t| t.default_part));
        p.filter(|p| *p != Part::Lead)
    }

    fn add_derived(&mut self, name: &str, base: &str, kind: Derived) {
        if !self.derived.iter().any(|d| d.0 == name) {
            self.derived
                .push((name.to_string(), base.to_string(), kind));
        }
    }

    /// 原檔裡底樣式是粗體的樣式（Bold 不是 0；本工具的樣式組換掉的 `Default` 不算）。
    fn find_bold_styles(&self) -> Vec<String> {
        let Some(main) = self.main() else {
            return Vec::new();
        };
        let outs: Vec<Out> = main
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Passthrough)
            .filter_map(|l| l.raw.clone())
            .map(|r| (r, (0, 0, 0, 0), Location::default()))
            .collect();
        let (fmt, _) = self.style_format_of(&outs);
        let mut v = Vec::new();
        for o in &outs {
            for t in o.0.split('\n') {
                let Some(rest) = t.strip_prefix("Style:") else {
                    continue;
                };
                let m: BTreeMap<&str, &str> = fmt
                    .iter()
                    .map(String::as_str)
                    .zip(rest.splitn(fmt.len(), ',').map(str::trim))
                    .collect();
                let (Some(name), Some(b)) = (m.get("name"), m.get("bold")) else {
                    continue;
                };
                let key = style_key(name);
                if b.parse::<i64>().is_ok_and(|x| x != 0)
                    && !(self.tool_styles() && key == "default")
                {
                    v.push(key);
                }
            }
        }
        v
    }

    fn reading_loss(&mut self, li: usize, l: &Line, wi: usize) {
        // 寫了假名行的行：讀音在假名行裡（同一個事件時寫不出的時間由 `kana_row` 列）
        if self.cur == self.main_idx && self.kana_key.is_none() && self.kana_written.contains(&li) {
            return;
        }
        for r in &l.words[wi].readings {
            let timed = r.segments.iter().any(|s| s.start.is_some());
            if !time_only(l, wi, r) {
                self.loss("loss.reading", li, l, Some(wi));
            }
            if timed {
                self.loss("loss.reading_time", li, l, Some(wi));
            }
        }
    }

    /// 文字的寫法（§7.4）：換行 → `\N`、U+00A0 → `\h`、U+000D → 空白；會被讀成標籤的記下來。
    fn escape(&mut self, li: usize, l: &Line, s: &str, as_tag: &mut bool) -> String {
        if s.contains('{') || s.contains("\\N") || s.contains("\\n") || s.contains("\\h") {
            *as_tag = true;
        }
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '\n' => out.push_str("\\N"),
                '\u{00A0}' => out.push_str("\\h"),
                '\r' => {
                    self.loss("loss.line_break", li, l, None);
                    out.push(' ');
                }
                c => out.push(c),
            }
        }
        out
    }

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

    /// 主軌的一行 → 它的事件（README §10.3 的順序：L、假名行、羅馬字行、翻譯行）。
    /// 開始比 L 早的沒有配對的行與同時歌詞行先寫（插在組之間）。
    fn line_events(
        &mut self,
        li: usize,
        l: &Line,
        times: &TrackTimes<'_>,
        names: Option<&[String]>,
    ) -> Result<Vec<Out>, WriteError> {
        let mut out = Vec::new();
        if l.kind == LineKind::Lyric
            && let Some(s) = times.line_start(li)
        {
            out.extend(self.flush_standalone(Some(s), names)?);
        }
        self.cur = self.main_idx;
        let same = self.opts.subtitle_layout == SubtitleLayout::Same;
        let kana = if l.kind == LineKind::Lyric {
            self.kana_row(li, l, same)
        } else {
            None
        };
        if kana.is_some() {
            self.kana_written.insert(li);
        }
        let extra: Vec<(usize, usize)> = self.paired.get(&l.id).cloned().unwrap_or_default();
        // L 沒有單位、或只有標點、符號、空白：讀回來整組不分或主客對調，配對的行列 loss.track（同 lrc-family §7.5）
        let body: String = l.words.iter().map(|w| w.text.as_str()).collect();
        if l.kind == LineKind::Lyric && (l.words.is_empty() || chars_neutral(&body)) {
            for &(ti, xi) in &extra {
                self.cur = ti;
                self.loss("loss.track", xi, &self.doc.tracks[ti].lines[xi], None);
                self.cur = self.main_idx;
            }
        }
        let mut extras: Vec<String> = Vec::new();
        let mut extra_keys: Vec<PosKey> = Vec::new();
        if same {
            if let Some(k) = &kana {
                extras.push(k.text.clone());
                extra_keys.push((self.main_idx + 1, li + 1, 0, 1));
            }
            for &(ti, xi) in &extra {
                let x = &self.doc.tracks[ti].lines[xi];
                extras.push(x.words.iter().map(|w| w.text.as_str()).collect());
                extra_keys.push((ti + 1, xi + 1, 0, 0));
                if sublayout::has_own_time(x) {
                    self.cur = ti;
                    self.loss("loss.pair_time", xi, x, sublayout::inner_time(x));
                    self.cur = self.main_idx;
                }
            }
        }
        if !extra_keys.is_empty() {
            self.event_extra.insert(self.key(li, None), extra_keys);
        }
        self.last_kept = false;
        let main_ev = self.event_line(li, l, times, names, &extras)?;
        // 假名行事件的原文優先要 L 的 raw 還在（§7.5）：只改了時間、改照模板寫的 L 不算
        let kept = self.last_kept && l.raw.is_some();
        let main_blank = l.kind == LineKind::Lyric && l.words.iter().all(|w| w.text.is_empty());
        match main_ev {
            Some(ev) => out.push(ev),
            // L 沒有單位：各自一個事件時 L 不寫，它的假名行與配對的行照樣寫（README §10.3）
            None if main_blank && !same => {}
            None => return Ok(out),
        }
        if same {
            return Ok(out);
        }
        if let Some(k) = kana
            && let Some(e) = self.kana_event(li, l, k, times, names, kept)?
        {
            out.push(e);
        }
        for (ti, xi) in extra {
            if let Some(e) = self.own_event(ti, xi, names)? {
                out.push(e);
            }
        }
        Ok(out)
    }

    /// 非主軌的一行寫成自己的事件（羅馬字、翻譯、沒有配對的行、同時歌詞行；§7.6）。
    fn own_event(
        &mut self,
        ti: usize,
        xi: usize,
        names: Option<&[String]>,
    ) -> Result<Option<Out>, WriteError> {
        let doc = self.doc;
        let track = &doc.tracks[ti];
        let x = &track.lines[xi];
        let index = Rc::clone(&self.times);
        let times = TrackTimes::new(
            doc,
            track,
            TimeContext::without_audio(doc).with_cap(self.opts.last_word_cap_ms),
        )
        .indexed(&index);
        self.cur = ti;
        // 樣式：自己的 `ass.style`（沿用原樣式時）＞ 這條軌的樣式（§7.2）
        let own_style = x.format_attrs.contains_key("ass.style") && !self.tool_styles();
        self.force_style = match self.track_styles.get(&ti) {
            Some(s) if !own_style => Some(s.clone()),
            _ => None,
        };
        // 翻譯沒有卡拉 OK（ASS-6）
        self.no_sweep = track.role == TrackRole::Translation;
        let r = self.event_line(xi, x, &times, names, &[]);
        self.force_style = None;
        self.no_sweep = false;
        self.cur = self.main_idx;
        r
    }

    /// 開始早於 `before` 的沒有配對的行與同時歌詞行（`before` 是 None 時寫剩下的全部）。
    fn flush_standalone(
        &mut self,
        before: Option<i64>,
        names: Option<&[String]>,
    ) -> Result<Vec<Out>, WriteError> {
        let mut out = Vec::new();
        while let Some(&(s, ti, xi)) = self.standalone.get(self.standalone_next) {
            if before.is_some_and(|b| s >= b) {
                break;
            }
            self.standalone_next += 1;
            if let Some(e) = self.own_event(ti, xi, names)? {
                out.push(e);
            }
        }
        Ok(out)
    }

    /// 這一行的文字從讀入之後沒有改過。
    fn main_unchanged(&self, l: &Line) -> bool {
        let names = self.events_names();
        l.raw
            .as_deref()
            .and_then(|r| self.read_event(r, &names))
            .is_some_and(|(b, _)| {
                let plain: String = b.words.iter().map(|w| w.text.as_str()).collect();
                sublayout::text_unchanged(l, self.prefix(l).as_deref(), &plain)
            })
    }

    /// L 的假名行（§7.5；README §10.3、§10.4）。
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
        let prefix = self
            .prefix(l)
            .map(|p| sublayout::kana_prefix(self.doc, l, &p));
        let generated = format!(
            "{}{}",
            prefix.clone().unwrap_or_default(),
            sublayout::kana_text(l)
        );
        let own = sublayout::kana_own_times(l);
        let whole = raw.is_some_and(|r| is_event_line(r));
        // 原文優先：只有寫回同一種格式時（別種格式的寫法在這裡是錯的）
        if basis_ok
            && self.same_format
            && let Some(r) = raw
        {
            if same && !whole && self.main_unchanged(l) {
                // 片段：照原文的文字（§4.6）
                return Some(KanaRow {
                    text: self.fragment_text(r).unwrap_or(generated),
                    raw: None,
                    verbatim: false,
                    prefix,
                });
            }
            if !same && whole {
                return Some(KanaRow {
                    text: generated,
                    raw: Some(r.clone()),
                    verbatim: true,
                    prefix,
                });
            }
        }
        if raw.is_some() {
            self.reading_form(li, l, &generated);
        }
        // 同一個事件的排法：另一個事件形狀的 `reading_raw` 用不上，原本假名行事件的欄位與覆寫寫不出
        if same && whole {
            self.loss("loss.format_attrs", li, l, None);
        }
        let l_text: String = l.words.iter().map(|w| w.text.as_str()).collect();
        let folded = sublayout::kana_text(l) == l_text;
        // 各自一個 cue／事件時：前綴的讀音（演唱者的讀音）和主行的前綴不同就不算相同，照寫（lrc-family §7.4）
        let prefix_same = prefix == self.prefix(l);
        if folded && (same || (self.opts.dual_fold && !own && prefix_same)) {
            return None;
        }
        let seg_timed = l
            .words
            .iter()
            .flat_map(|w| w.readings.iter())
            .any(|r| r.segments.iter().any(|s| s.start.is_some()));
        if same && !(self.opts.reading.ruby() && !self.opts.reading_bracket) && (own || seg_timed) {
            // 同一個事件：假名行不寫 `\k`，讀音的時間寫不出（§7.5）
            self.loss("loss.reading_time", li, l, None);
        }
        Some(KanaRow {
            text: generated,
            raw: whole.then(|| raw.cloned()).flatten(),
            verbatim: false,
            prefix,
        })
    }

    /// 片段形狀的 `reading_raw`（§4.6）讀出的文字。
    fn fragment_text(&self, frag: &str) -> Option<String> {
        let std: Vec<String> = STD_ASS.iter().map(|s| s.to_string()).collect();
        let ev = format!("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{frag}");
        let (b, _) = self.read_event(&ev, &std)?;
        Some(b.words.iter().map(|w| w.text.as_str()).collect())
    }

    /// `loss.reading_form`（§7.5「重寫」：`reading_raw` 照 §3、§4 讀出的文字和這次的假名行不同）。
    fn reading_form(&mut self, li: usize, l: &Line, computed: &str) {
        let Some(r) = l.format_attrs.get("reading_raw") else {
            return;
        };
        let text = if is_event_line(r) {
            let names = self.events_names();
            self.read_event(r, &names)
                .map(|(b, _)| b.words.iter().map(|w| w.text.clone()).collect::<String>())
        } else {
            self.fragment_text(r)
        };
        if text.is_none_or(|t| t.trim_end() != computed.trim_end()) {
            self.loss("loss.reading_form", li, l, None);
        }
    }

    /// 新事件用的欄位（事件區段最後一行 `Format:`；沒有時用標準的）。
    fn events_names(&self) -> Vec<String> {
        self.events_format.clone().unwrap_or_else(|| {
            (if self.ssa { STD_SSA } else { STD_ASS })
                .iter()
                .map(|s| s.to_string())
                .collect()
        })
    }

    /// 各自一個事件的假名行事件（§7.5）。`kept`：L 照 raw 或模板寫出。
    fn kana_event(
        &mut self,
        li: usize,
        l: &Line,
        k: KanaRow,
        times: &TrackTimes<'_>,
        names: Option<&[String]>,
        kept: bool,
    ) -> Result<Option<Out>, WriteError> {
        let offset = self.doc.meta.offset.as_ref().map_or(0, |o| o.ms.get());
        let keep =
            self.opts.ass_styles == AssStyles::Keep && self.opts.ass_karaoke == AssKaraoke::Keep;
        let ev_names: Vec<String> = names.map_or_else(|| self.events_names(), <[String]>::to_vec);
        // 原文優先：L 照 raw 或模板寫出、偏移 0、沿用樣式與效果、沒有要修的寫法
        if let Some(r) = &k.raw
            && k.verbatim
            && self.same_format
            && keep
            && kept
            && offset == 0
            && !(self.opts.fix_player && raw_has_mismatch(r, &ev_names))
        {
            self.kana_key = Some(li);
            let out = (r.clone(), self.key(li, None), self.at(l, None));
            self.kana_key = None;
            return Ok(Some(out));
        }
        let Some(ct) = times.cue_times(li) else {
            return Ok(None);
        };
        let mut kl = sublayout::kana_line(l, k.prefix.as_deref());
        kl.singers = l.singers.clone();
        let variants: BTreeSet<&String> = l
            .words
            .iter()
            .filter_map(|w| w.format_attrs.get("ass.k"))
            .collect();
        if variants.len() == 1
            && let Some(v) = variants.into_iter().next()
        {
            for w in &mut kl.words {
                w.format_attrs.insert("ass.k".into(), v.clone());
            }
        }
        // 欄位：`reading_raw`（另一個事件）的 Style、Layer、邊距、Effect；沒有時 `<L 的樣式>-kana`
        let l_style = if self.tool_styles() {
            "Default".to_string()
        } else {
            l.format_attrs
                .get("ass.style")
                .cloned()
                .unwrap_or_else(|| "Default".into())
        };
        let from_raw = k
            .raw
            .as_deref()
            .and_then(|r| self.read_event(r, &ev_names))
            .map(|(b, _)| b.format_attrs);
        self.kana_key = Some(li);
        if let Some(attrs) = &from_raw {
            for key in [
                "ass.layer",
                "ass.marked",
                "ass.margin_l",
                "ass.margin_r",
                "ass.margin_v",
                "ass.effect",
                "ass.style",
            ] {
                if let Some(v) = attrs.get(key) {
                    kl.format_attrs.insert(key.into(), v.clone());
                }
            }
            // §7.5「重寫」：原本的假名行事件的 Text 當模板，照 §7.7 換 `\k` 的長度（角色是掃光點之間的段，
            // 就是假名行的單位）；對不上時重新產生、模板的覆寫列入 loss.format_attrs（都在 event_line 裡）
            if let Some(m) = attrs.get("ass.markup") {
                kl.format_attrs.insert("ass.markup".into(), m.clone());
            }
        }
        if from_raw.is_none() || self.tool_styles() {
            if self.tool_styles()
                && from_raw
                    .as_ref()
                    .is_some_and(|a| a.contains_key("ass.style"))
            {
                self.loss("loss.format_attrs", li, l, None);
            }
            kl.format_attrs.remove("ass.style");
            self.force_style = Some(format!("{l_style}-kana"));
        }
        // 時間：開始和 L 相同；結束和 L 相同，independent 的行寫 reading_end（README §10.3）
        let eff = |m: Ms| i64::from(m.get()) + i64::from(offset);
        let independent =
            l.reading_timing == ReadingTiming::Independent || l.reading_unaligned.is_some();
        let end = if independent {
            l.reading_end
                .map(eff)
                .filter(|e| *e > ct.start)
                .unwrap_or(ct.end)
        } else {
            ct.end
        };
        // 事件的開始以外沒有掃光點：照 ASS-6，範圍與長度同 L
        if kl.words.iter().skip(1).all(|w| w.start.is_none()) {
            if let Some(w) = kl.words.first_mut() {
                w.start = None;
            }
            let last = l.words.len().saturating_sub(1);
            self.kf_end = times.word_end(li, last).map(cs);
        }
        kl.start = u32::try_from(ct.start - i64::from(offset))
            .ok()
            .and_then(Ms::new);
        self.ct_override = Some(CueTimes {
            start: ct.start,
            end,
            capped: false,
            dropped_end: false,
        });
        self.no_prefix = true;
        let track = Track {
            id: self.main().map_or(l.id, |t| t.id),
            role: TrackRole::Main,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            lines: vec![kl],
        };
        let kt = TrackTimes {
            track: &track,
            ..*times
        };
        let kl = &track.lines[0];
        let r = self.event_line(0, kl, &kt, names, &[]);
        self.no_prefix = false;
        self.ct_override = None;
        self.kf_end = None;
        self.force_style = None;
        self.kana_key = None;
        r
    }

    /// 這次用到而檔案裡沒有的衍生樣式（§7.2）：照底樣式改，底樣式找不到時以 `Default` 的數值為底。
    fn derived_styles(&self, out: &[Out]) -> Vec<Out> {
        let mut lines = Vec::new();
        let (fmt, ssa) = self.style_format_of(out);
        let style_lines: Vec<&str> = out
            .iter()
            .map(|o| o.0.as_str())
            .filter(|t| t.starts_with("Style:"))
            .collect();
        let find = |name: &str| -> Option<BTreeMap<String, String>> {
            style_lines.iter().find_map(|t| {
                let vals: Vec<&str> = t[6..].splitn(fmt.len(), ',').collect();
                let m: BTreeMap<String, String> = fmt
                    .iter()
                    .cloned()
                    .zip(vals.iter().map(|v| v.trim().to_string()))
                    .collect();
                (m.get("name").map(|n| style_key(n)) == Some(style_key(name))).then_some(m)
            })
        };
        let mut written: Vec<String> = Vec::new();
        for (name, base, kind) in &self.derived {
            if find(name).is_some() || written.contains(name) {
                continue;
            }
            written.push(name.clone());
            let mut m = find(base).unwrap_or_else(|| self.default_values(ssa));
            let scale = |m: &mut BTreeMap<String, String>, key: &str, f: f64| {
                if let Some(v) = m.get_mut(key)
                    && let Ok(x) = v.trim().parse::<f64>()
                {
                    *v = fmt_num(x * f);
                }
            };
            match kind {
                Derived::Kana => {
                    scale(&mut m, "fontsize", 0.5);
                    scale(&mut m, "outline", 0.5);
                }
                Derived::Translation => {
                    scale(&mut m, "fontsize", 0.75);
                    m.insert("alignment".into(), if ssa { "6" } else { "8" }.into());
                    let white = if ssa { "&HFFFFFF" } else { "&H00FFFFFF" };
                    m.insert("primarycolour".into(), white.into());
                    m.insert("secondarycolour".into(), white.into());
                }
                Derived::Romaji => scale(&mut m, "fontsize", 0.6),
                // 聲部（§7.2）：伴唱、即興大小×0.8，即興另外斜體；合唱相同
                Derived::Part(p) => {
                    if matches!(p, Part::Backing | Part::Adlib) {
                        scale(&mut m, "fontsize", 0.8);
                    }
                    if *p == Part::Adlib {
                        m.insert("italic".into(), "-1".into());
                    }
                }
            }
            m.insert("name".into(), name.replace(',', ";"));
            let vals: Vec<String> = fmt
                .iter()
                .map(|f| m.get(f).cloned().unwrap_or_else(|| "0".into()))
                .collect();
            lines.push((
                format!("Style: {}", vals.join(",")),
                (0, 0, 0, 0),
                Location::default(),
            ));
        }
        lines
    }

    /// 樣式區段的欄位（`Format:` 行；沒有時照這個檔的種類的標準順序）與是不是 SSA 的樣式。
    fn style_format_of(&self, out: &[Out]) -> (Vec<String>, bool) {
        let mut section = "";
        let mut fmt: Option<Vec<String>> = None;
        let mut ssa_section = false;
        for o in out {
            let first = o.0.split('\n').next().unwrap_or("");
            if let Some(h) = known_header(first) {
                section = h;
                if h == "[v4 styles]" {
                    ssa_section = true;
                }
            }
            if section.ends_with("styles]") && first.starts_with("Format:") {
                fmt = Some(first[7..].split(',').map(field_name).collect());
            }
        }
        let ssa = ssa_section || self.ssa;
        let fmt = fmt.unwrap_or_else(|| {
            let std = if ssa { SSA_STYLE_FORMAT } else { STYLE_FORMAT };
            std[7..].split(',').map(field_name).collect()
        });
        (fmt, ssa)
    }

    /// 本工具的 `Default` 樣式行：讀入來源是 ASS 時照樣式區段的欄位與 PlayResY 換算（§7.2）。
    fn tool_default_line(&self, out: &[Out]) -> String {
        if !self.same_format {
            return TOOL_DEFAULT.to_string();
        }
        let (fmt, ssa) = self.style_format_of(out);
        let m = self.default_values(ssa);
        let vals: Vec<String> = fmt
            .iter()
            .map(|f| m.get(f).cloned().unwrap_or_else(|| "0".into()))
            .collect();
        format!("Style: {}", vals.join(","))
    }

    /// 本工具 `Default` 的數值（§7.2）；讀入來源是 ASS 時大小與邊距照原檔的 PlayResY 換算。
    fn default_values(&self, ssa: bool) -> BTreeMap<String, String> {
        let names: Vec<String> = STYLE_FORMAT[7..].split(',').map(field_name).collect();
        let mut m: BTreeMap<String, String> = names
            .into_iter()
            .zip(TOOL_DEFAULT[6..].split(',').map(|v| v.trim().to_string()))
            .collect();
        if self.same_format {
            let f = f64::from(self.play_res_y()) / 1080.0;
            let mut keys = vec!["fontsize", "marginl", "marginr", "marginv"];
            if self.scaled_border() {
                keys.extend(["outline", "shadow"]);
            }
            for k in keys {
                if let Some(v) = m.get_mut(k)
                    && let Ok(x) = v.parse::<f64>()
                {
                    // 邊距是整數
                    *v = if k.starts_with("margin") {
                        fmt_num((x * f).round())
                    } else {
                        fmt_num(x * f)
                    };
                }
            }
        }
        if ssa {
            // SSA：顏色沒有透明度、AlphaLevel 0、對齊用舊編號（下方置中 2）
            for k in [
                "primarycolour",
                "secondarycolour",
                "outlinecolour",
                "backcolour",
            ] {
                if let Some(v) = m.get_mut(k)
                    && v.len() == 10
                {
                    *v = format!("&H{}", &v[4..]);
                }
            }
            if let Some(v) = m.remove("outlinecolour") {
                m.insert("tertiarycolour".into(), v);
            }
            m.insert("alphalevel".into(), "0".into());
        }
        m
    }

    fn script_tag(&self, key: &str) -> Option<String> {
        self.doc
            .meta
            .tags
            .iter()
            .rev()
            .find(|t| t.origin == TagOrigin::Ass && t.key.eq_ignore_ascii_case(key))
            .map(|t| t.value.trim().to_string())
    }

    /// PlayResY（§7.2：沒寫時照 libass）。
    fn play_res_y(&self) -> u32 {
        let num = |k: &str| self.script_tag(k).and_then(|v| v.parse::<u32>().ok());
        match (num("playresx"), num("playresy")) {
            (_, Some(y)) if y > 0 => y,
            (Some(1280), _) => 1024,
            (Some(x), _) if x > 0 => x * 3 / 4,
            _ => 288,
        }
    }

    fn scaled_border(&self) -> bool {
        self.script_tag("scaledborderandshadow")
            .is_some_and(|v| v.eq_ignore_ascii_case("yes"))
    }

    fn other_losses(&mut self) {
        let Some(main) = self.main() else {
            return;
        };
        self.cur = self.main_idx;
        for (li, l) in main.lines.iter().enumerate() {
            let foreign =
                l.format_attrs.keys().any(|k| {
                    !k.starts_with("ass.") && k != "reading_raw" && k != "reading_raw_basis"
                }) || (!self.same_format && l.format_attrs.keys().any(|k| k.starts_with("ass.")));
            if foreign {
                self.loss("loss.format_attrs", li, l, None);
            }
            if l.reading_unaligned.is_some() && !self.kana_written.contains(&li) {
                self.loss("loss.reading_unaligned", li, l, None);
            }
            for (wi, w) in l.words.iter().enumerate() {
                if w.emphasis && !self.opts.emphasis_bold {
                    self.loss("loss.emphasis", li, l, Some(wi));
                }
                let foreign_word = w.format_attrs.keys().any(|k| k != "ass.k")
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

/// 模板裡有沒有重新產生就寫不出的東西（§7.7 第 8 點、§7.10）：`\k` 系列以外的覆寫、註解、
/// 卡拉 OK 行裡振假名語法的旗標（`!`、`<`、`！`；全形 `＜` 是歌詞，§12 ASS-5）。
fn has_non_k_override(m: &str) -> bool {
    // 旗標只在卡拉 OK 行是語法（沒有 `\k` 的行裡 `|` 是文字，§3.8）
    if m.contains("\\k")
        && ["|!", "|<", "|！", "｜!", "｜<", "｜！"]
            .iter()
            .any(|f| m.contains(f))
    {
        return true;
    }
    let mut rest = m;
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        let Some(j) = after.find('}') else {
            return true;
        };
        let block = &after[..j];
        for tag in block.split('\\').skip(1) {
            let name: String = tag.chars().take_while(char::is_ascii_alphabetic).collect();
            if !matches!(name.as_str(), "k" | "K" | "kf" | "ko" | "kt") {
                return true;
            }
        }
        if !block.starts_with('\\') && !block.trim().is_empty() {
            // 註解：照原樣留在模板裡，重新產生就沒有了
            return true;
        }
        rest = &after[j + 1..];
    }
    false
}

/// 假名行：要寫的文字、整個事件的 `reading_raw`（另一個事件的形狀）、前綴。
struct KanaRow {
    text: String,
    raw: Option<String>,
    /// 讀音沒有改過，`raw` 可以原樣寫；改過時 `raw` 只當樣式與欄位的來源。
    verbatim: bool,
    prefix: Option<String>,
}

/// 衍生樣式的種類（§7.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Derived {
    Kana,
    Translation,
    Romaji,
    Part(Part),
}

/// 聲部在樣式名裡的寫法（`<樣式>-<聲部>`，§7.2）。
fn part_name(p: Part) -> &'static str {
    match p {
        Part::Lead => "lead",
        Part::Backing => "backing",
        Part::Adlib => "adlib",
        Part::Chorus => "chorus",
    }
}

/// `reading_raw` 是整個事件（§4.6）。
fn is_event_line(r: &str) -> bool {
    let t = r.trim_start().to_ascii_lowercase();
    t.starts_with("dialogue:") || t.starts_with("comment:")
}

/// 樣式的數值：整數照整數寫，其他寫到小數兩位（去掉尾端的 0）。
fn fmt_num(x: f64) -> String {
    let r = (x * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.2}").trim_end_matches('0').to_string()
    }
}

/// 事件行裡有沒有 libass 讀不出或讀法不同的時間寫法、`\k` 的小數參數（README §10.8）。
/// 模板音節的角色（§7.7 第 2 點；第 0 個音節不算，索引照 `syls`）。
#[derive(Clone, Debug, PartialEq, Eq)]
enum SylRole {
    /// 第 0 個音節。
    Zero,
    /// 單位的音節（原文，含振假名語法）。
    Unit(String),
    /// 開頭或單位之間的空檔。
    Gap,
    /// 帶讀音段的接續音節。
    Seg(String),
    /// 不帶讀音的接續音節。
    Cont,
    /// 尾端空檔。
    Trail,
}

fn syl_roles(p: &Parsed) -> Vec<SylRole> {
    let last_text = p.syls.iter().rposition(|s| !s.text.is_empty()).unwrap_or(0);
    p.syls
        .iter()
        .enumerate()
        .map(|(j, s)| {
            if j == 0 {
                return SylRole::Zero;
            }
            let (base, reading) = match s.text.find(['|', '｜']) {
                Some(k) => {
                    let len = s.text[k..].chars().next().map_or(1, char::len_utf8);
                    (&s.text[..k], &s.text[k + len..])
                }
                None => (s.text.as_str(), ""),
            };
            match base.trim_matches([' ', '\t']) {
                "#" | "＃" if reading.is_empty() => SylRole::Cont,
                "#" | "＃" => SylRole::Seg(reading.to_string()),
                _ if s.text.is_empty() && j > last_text => SylRole::Trail,
                _ if s.text.is_empty() => SylRole::Gap,
                _ => SylRole::Unit(s.text.clone()),
            }
        })
        .collect()
}

/// §7.7 第 6 點：沒有 `\k` 的模板，在每個單位第一個字的位置插入重新產生的 `\k` 區塊——
/// 前面緊接著覆寫區塊時加在那個區塊的最後，否則插一個新的區塊。文字不同時 None。
fn insert_k(m: &str, tp: &Parsed, generated: &str, gp: &Parsed) -> Option<String> {
    let ttext: String = tp.units.iter().map(|u| u.text.as_str()).collect();
    let gtext: String = gp.syls.iter().map(|s| s.text.as_str()).collect();
    if ttext != gtext || tp.chars.len() != ttext.chars().count() {
        return None;
    }
    // （字的位置、要插的標籤）：同一個位置的音節（空檔＋單位）放同一個區塊
    let mut blocks: Vec<(usize, String)> = Vec::new();
    let mut c = 0usize;
    for s in &gp.syls {
        if let Some((bs, _, pe)) = s.tag {
            match blocks.last_mut() {
                Some(b) if b.0 == c => b.1.push_str(&generated[bs..pe]),
                _ => blocks.push((c, generated[bs..pe].to_string())),
            }
        }
        c += s.text.chars().count();
    }
    let mut out = String::with_capacity(m.len() + 16 * blocks.len());
    let mut i = 0usize;
    for (c, tags) in blocks {
        let pos = tp.chars.get(c).copied().unwrap_or(m.len());
        let before = &m[i..pos];
        let in_block = m[..pos].ends_with('}')
            && m[..pos - 1]
                .rfind(['{', '}'])
                .is_some_and(|k| m.as_bytes()[k] == b'{');
        if in_block && pos > i {
            out.push_str(&before[..before.len() - 1]);
            out.push_str(&tags);
            out.push('}');
        } else {
            out.push_str(before);
            out.push('{');
            out.push_str(&tags);
            out.push('}');
        }
        i = pos;
    }
    out.push_str(&m[i..]);
    Some(out)
}

fn raw_has_mismatch(event: &str, names: &[String]) -> bool {
    let fmt = names.join(",");
    let mini = format!("[Script Info]\nScriptType: v4.00+\n[Events]\nFormat: {fmt}\n{event}\n");
    ass_read::read(mini.as_bytes(), &ReadOptions::default()).is_ok_and(|o| {
        o.diagnostics
            .iter()
            .any(|d| d.code == "time.player_mismatch")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(fmt_time(372_300), "1:02:03.00");
        assert_eq!(fmt_time(5), "0:00:00.05");
        assert_eq!(cs(1_004), 100);
        assert_eq!(cs(1_005), 101);
    }
}
