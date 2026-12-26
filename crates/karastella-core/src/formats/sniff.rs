//! 格式偵測（`docs/spec/formats/README.md` §7；各分冊的特徵與分數：
//! lrc-family §10、srt §9、webvtt §9、ass §10）。
//!
//! 分數用百分點（0～100）的整數算，避免浮點數的同分誤差。

use crate::diag::{Diagnostic, Severity};
use crate::encoding::{self, Decision, Options};
use crate::formats::FormatId;
use crate::formats::lrc_lex::{Bracket, LrcLine, Shape, Token, classify, line_shape, tokenize};
use crate::formats::subtitle_time::{is_index_line, is_time_line};
use crate::lines::{is_blank, split_lines, trim_ws};

/// 取樣的大小（README §7.1）。
pub const SAMPLE_BYTES: usize = 64 * 1024;

/// 內建格式的總分上限（README §7.2）。
const BUILTIN_CAP: u32 = 90;

/// 偵測結果（README §7.3 第 4 點）。
#[derive(Clone, Debug)]
pub struct Detection {
    /// 認不出時 None。
    pub format: Option<FormatId>,
    /// 0～100。
    pub score: u32,
    /// 前三名與分數。
    pub candidates: Vec<(FormatId, u32)>,
    /// 編碼決定（已套用第 6 步的格式規定）。
    pub encoding: Decision,
    /// 偵測的診斷（`format.unknown`、`format.plugin_required`）；編碼的診斷在 `encoding.diagnostics`。
    pub diagnostics: Vec<Diagnostic>,
}

/// 偵測：決定編碼（整份，一次）→ 取樣解碼 → 各格式打分數 → 決定 → 套用格式規定的編碼。
/// `ext` 是副檔名（不含點；大小寫不拘）。
pub fn detect(bytes: &[u8], ext: &str) -> Detection {
    detect_with(bytes, ext, Options::default())
}

/// 同 [`detect`]，但編碼照讀檔選項（例：你指定的編碼，encoding-detection §3.3 第 1 步）。
pub fn detect_with(bytes: &[u8], ext: &str, opts: Options) -> Detection {
    let ext = ext.to_ascii_lowercase();
    let mut decision = encoding::decide(bytes, opts);
    let end = bytes.len().min(decision.bom_len + SAMPLE_BYTES);
    let sample = encoding::decode(&bytes[..end], &decision, end == bytes.len());
    let content = content_scores(&sample.text, &ext);
    let mut scored: Vec<(FormatId, u32)> = FormatId::ORDER
        .iter()
        .map(|f| {
            let base = content.score(*f);
            (*f, (base + f.ext_bonus(&ext)).min(BUILTIN_CAP))
        })
        .collect();
    // 分數高的在前；同分照 ORDER（sort_by 是穩定排序）
    scored.sort_by_key(|x| std::cmp::Reverse(x.1));
    let (best, best_score) = scored[0];
    let mut diagnostics = Vec::new();
    let format = if best_score >= 50 {
        Some(best)
    } else {
        diagnostics.push(
            Diagnostic::new(
                Severity::Error,
                "format.unknown",
                "could not recognize the lyrics format",
            )
            .arg("best", best.as_str())
            .arg("score", best_score),
        );
        if content.duration_type {
            diagnostics.push(Diagnostic::new(
                Severity::Info,
                "format.plugin_required",
                "this looks like a format that needs an extension plugin",
            ));
        }
        None
    };
    if let Some(f) = format {
        encoding::apply_format_rule(&mut decision, f.requires_utf8());
    }
    Detection {
        format,
        score: best_score,
        candidates: scored.into_iter().take(3).collect(),
        encoding: decision,
        diagnostics,
    }
}

/// 各格式的內容分數（百分點）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentScores {
    pub vtt: u32,
    pub ass: u32,
    pub srt: u32,
    pub a2: u32,
    pub dot: u32,
    pub spec: u32,
    pub simple: u32,
    /// LRC 系列的規則 2（duration 型的分流，README §7.4）成立。
    pub duration_type: bool,
}

impl ContentScores {
    fn score(&self, f: FormatId) -> u32 {
        match f {
            FormatId::Vtt => self.vtt,
            FormatId::Ass => self.ass,
            FormatId::Srt => self.srt,
            FormatId::A2 => self.a2,
            FormatId::Dot => self.dot,
            FormatId::Spec => self.spec,
            FormatId::Simple => self.simple,
        }
    }
}

/// 對取樣的文字算各格式的內容分數。`ext` 已轉小寫（LRC 系列的規則 7 要看它）。
pub fn content_scores(text: &str, ext: &str) -> ContentScores {
    let lines: Vec<&str> = split_lines(text).lines.iter().map(|l| l.text).collect();
    let first_non_blank = lines.iter().copied().find(|l| !is_blank(l));
    let w = first_non_blank.is_some_and(starts_with_webvtt_ci);
    let s = lines.iter().any(|l| is_ass_marker(l));
    let mut out = ContentScores {
        vtt: vtt_score(&lines, first_non_blank),
        ass: ass_score(&lines, first_non_blank),
        srt: srt_score(&lines, first_non_blank, w, s),
        ..ContentScores::default()
    };
    lrc_scores(&lines, w, s, ext, &mut out);
    out
}

fn starts_with_webvtt_ci(line: &str) -> bool {
    line.get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("WEBVTT"))
}

/// `[Script Info]`、`[V4+ Styles]`、`[V4 Styles]` 的行，或 `ScriptType:` 是 v4.00、v4.00+、v4.00++（ass §10 規則 2）。
fn is_ass_marker(line: &str) -> bool {
    let t = trim_ws(line);
    if ["[Script Info]", "[V4+ Styles]", "[V4 Styles]"]
        .iter()
        .any(|h| t.eq_ignore_ascii_case(h))
    {
        return true;
    }
    t.get(..11)
        .is_some_and(|k| k.eq_ignore_ascii_case("ScriptType:"))
        && ["v4.00", "v4.00+", "v4.00++"]
            .iter()
            .any(|v| trim_ws(&t[11..]).eq_ignore_ascii_case(v))
}

/// webvtt §9。
fn vtt_score(lines: &[&str], first_non_blank: Option<&str>) -> u32 {
    if let Some(first) = lines.first()
        && let Some(rest) = first.strip_prefix("WEBVTT")
        && (rest.is_empty() || rest.starts_with([' ', '\t']))
    {
        return 90;
    }
    if first_non_blank.is_some_and(starts_with_webvtt_ci) {
        return 70;
    }
    0
}

/// ass §10。
fn ass_score(lines: &[&str], first_non_blank: Option<&str>) -> u32 {
    if first_non_blank.is_some_and(|l| trim_ws(l).eq_ignore_ascii_case("[Script Info]")) {
        return 90;
    }
    if lines.iter().any(|l| is_ass_marker(l)) {
        return 85;
    }
    let dialogues = lines
        .iter()
        .filter(|l| {
            l.strip_prefix("Dialogue:")
                .is_some_and(|r| r.matches(',').count() >= 9)
        })
        .count();
    if dialogues >= 2 { 60 } else { 0 }
}

/// srt §9。
fn srt_score(lines: &[&str], first_non_blank: Option<&str>, w: bool, s: bool) -> u32 {
    if w || s {
        return 0;
    }
    let first_idx = lines.iter().position(|l| !is_blank(l));
    let f = first_non_blank.is_some_and(is_index_line)
        && first_idx
            .and_then(|i| lines.get(i + 1))
            .is_some_and(|n| is_time_line(n));
    if f {
        return 90;
    }
    let mut t = 0usize;
    let mut idx = 0usize;
    for (k, l) in lines.iter().enumerate() {
        if is_time_line(l) {
            t += 1;
            if k > 0 && is_index_line(lines[k - 1]) {
                idx += 1;
            }
        }
    }
    match t {
        n if n >= 2 && idx * 2 >= n => 85,
        n if n >= 2 => 80,
        1 => 60,
        _ => 0,
    }
}

/// lrc-family §10。
fn lrc_scores(lines: &[&str], w: bool, s: bool, ext: &str, out: &mut ContentScores) {
    let has_sub_time = lines.iter().any(|l| is_time_line(l));
    // 規則 1
    if has_sub_time || w || s {
        return;
    }
    let (mut t, mut a, mut sd, mut sc, mut hd, mut hc, mut hs, mut p, mut at, mut r) = (
        0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize,
    );
    let mut text_or_header = false;
    for line in lines {
        match classify(line) {
            LrcLine::Blank | LrcLine::Comment => continue,
            LrcLine::AtTag { .. } => {
                at += 1;
                text_or_header = true;
                continue;
            }
            LrcLine::IdTag { .. } => {
                text_or_header = true;
                continue;
            }
            LrcLine::MultipleIdTags | LrcLine::Lyric => {}
        }
        text_or_header = true;
        let (tokens, digit_fragments) = tokenize(line);
        if digit_fragments > 0 {
            p += 1;
        }
        let readable = |tag: &crate::formats::lrc_lex::Tag<'_>| tag.value.is_some();
        let tags = tokens.iter().filter_map(|x| {
            if let Token::Tag(tg) = x {
                Some(*tg)
            } else {
                None
            }
        });
        if tags.clone().any(|tg| readable(&tg)) {
            t += 1;
        }
        if tags
            .clone()
            .any(|tg| tg.bracket == Bracket::Angle && readable(&tg))
        {
            a += 1;
        }
        let shape = line_shape(&tokens);
        let body = shape.mid.iter().chain(shape.end.iter());
        let square_shape = |want: Shape| {
            body.clone().any(|tg| {
                tg.bracket == Bracket::Square && tg.value.is_some_and(|(_, sh)| sh == want)
            })
        };
        if square_shape(Shape::Point) {
            sd += 1;
        }
        if square_shape(Shape::Colon) {
            sc += 1;
        }
        let mut readable_heads = 0usize;
        for tg in &shape.head_square {
            if let Some((_, sh)) = tg.value {
                readable_heads += 1;
                match sh {
                    Shape::Point => hd += 1,
                    Shape::Colon => hc += 1,
                    Shape::SecondsOnly => hs += 1,
                }
            }
        }
        if readable_heads >= 2 && shape.mid.is_empty() && shape.end.is_empty() {
            r += 1;
        }
    }
    // 規則 2：duration 型的分流
    if p >= 2 && p * 5 >= t && a == 0 {
        out.duration_type = true;
        return;
    }
    let set_others = |out: &mut ContentScores, winner: FormatId| {
        if t >= 1 {
            for f in [
                FormatId::A2,
                FormatId::Dot,
                FormatId::Spec,
                FormatId::Simple,
            ] {
                if f != winner {
                    set(out, f, 30);
                }
            }
        }
    };
    // 規則 3～6
    let winner = if a >= 1 && a >= sd && a >= sc {
        Some((FormatId::A2, 90))
    } else if sd >= 1 && sd > a && sd >= sc && sd > r && (a == 0 || sd * 5 >= t) {
        Some((FormatId::Dot, 85))
    } else if sc >= 1 && sc * 5 >= t && sc > a && sc > sd {
        Some((FormatId::Spec, if at >= 1 { 90 } else { 85 }))
    } else if t >= 1 {
        if hc > hd + hs || (hs >= 1 && hd == 0 && hc == 0 && at >= 1) {
            Some((FormatId::Spec, if at >= 1 { 85 } else { 80 }))
        } else {
            Some((FormatId::Simple, 80))
        }
    } else {
        None
    };
    if let Some((f, score)) = winner {
        set_others(out, f);
        set(out, f, score);
        return;
    }
    // 規則 7：沒有時間、但有文字行或檔頭標籤，副檔名是 lrc 或 txt → 當成還沒打時間的歌詞
    if text_or_header && (ext == "lrc" || ext == "txt") {
        out.simple = 50;
    }
}

fn set(out: &mut ContentScores, f: FormatId, v: u32) {
    match f {
        FormatId::A2 => out.a2 = v,
        FormatId::Dot => out.dot = v,
        FormatId::Spec => out.spec = v,
        FormatId::Simple => out.simple = v,
        FormatId::Vtt => out.vtt = v,
        FormatId::Ass => out.ass = v,
        FormatId::Srt => out.srt = v,
    }
}
