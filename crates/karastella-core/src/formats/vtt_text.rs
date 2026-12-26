//! WebVTT 的 cue 文字（`docs/spec/formats/webvtt.md` §3.5、§4.1～§4.4）：記號、字元參照、
//! 標籤樹，整理成「`<rt>` 外的文字＋切分點＋時間戳＋讀音組＋演唱者＋語言」。
//!
//! 和規格的差別只有：沒有 `>` 的 `<` 當文字（`vtt.unclosed_tag`）；讀不出的時間戳給 `time.malformed_tag`。

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::formats::srt_read::{TimeForm, read_time};

/// 字元參照解開：回傳（解出的字、用掉的位元組數）；不是參照時 None（`&` 當文字）。
pub fn char_ref(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix('&')?;
    if let Some(num) = rest.strip_prefix('#') {
        let (hex, digits) = match num.strip_prefix(['x', 'X']) {
            Some(h) => (true, h),
            None => (false, num),
        };
        let n = digits
            .bytes()
            .take_while(|b| {
                if hex {
                    b.is_ascii_hexdigit()
                } else {
                    b.is_ascii_digit()
                }
            })
            .count();
        if n == 0 {
            return None;
        }
        let v = u32::from_str_radix(&digits[..n], if hex { 16 } else { 10 }).unwrap_or(u32::MAX);
        let mut used = 1 + 1 + usize::from(hex) + n;
        if s.as_bytes().get(used) == Some(&b';') {
            used += 1;
        }
        return Some((numeric(v).to_string(), used));
    }
    // 具名：最長的相符（含不加分號的舊寫法）。名稱只有英文字母與數字
    let table = named();
    let word = rest
        .bytes()
        .take(40)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let semicolon = usize::from(rest.as_bytes().get(word) == Some(&b';'));
    (2..=1 + word + semicolon)
        .rev()
        .find_map(|k| table.get(&s[..k]).map(|c| (c.to_string(), k)))
}

/// 數字參照的碼位（HTML 的規則：0、代理、超出範圍 → U+FFFD；0x80～0x9F 照 windows-1252）。
fn numeric(v: u32) -> char {
    const C1: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    let v = match v {
        0x80..=0x9F => C1[(v - 0x80) as usize],
        _ => v,
    };
    if v == 0 {
        return '\u{FFFD}';
    }
    char::from_u32(v).unwrap_or('\u{FFFD}')
}

fn named() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| {
        entities::ENTITIES
            .iter()
            .map(|e| (e.entity, e.characters))
            .collect()
    })
}

/// 解開一段文字裡的所有字元參照。
pub fn decode_refs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        if s.as_bytes()[i] == b'&'
            && let Some((c, used)) = char_ref(&s[i..])
        {
            out.push_str(&c);
            i += used;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// 註記照規格正規化：去掉頭尾空白、連續空白當一個（§4.3）。
pub fn normalize_annotation(s: &str) -> String {
    decode_refs(s)
        .split([' ', '\t', '\n', '\u{000C}', '\r'])
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 讀的時候的事情（位置是 cue 文字裡的位元組位置）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextNote {
    Unclosed(usize),
    Malformed(usize),
    Ignored(usize),
}

/// 一個時間戳：值與寫法、在 cue 文字裡的位置（`<` 的位元組位置）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub form: TimeForm,
    pub pos: usize,
    /// `>` 之後的位元組位置。
    pub end: usize,
}

/// 一組讀音（`<ruby>` 裡的一組「親文字＋`<rt>`」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RubyGroup {
    /// 是第幾個 `<ruby>`（照開始的順序）。
    pub ruby: usize,
    /// 親文字在 base 的範圍。
    pub base: (usize, usize),
    pub reading: String,
    /// `<rt>` 裡的時間戳：（讀音裡第幾個字之前、時間戳）。
    pub stamps: Vec<(usize, Stamp)>,
    /// `<ruby>` 的 `<` 的位置。
    pub pos: usize,
    /// `<rt>` 標籤的 `>` 之後的位置。
    pub rt_end: usize,
    /// 讀音每個字在 cue 文字裡的來源（位元組範圍；字元參照解出的字是整個參照）。
    pub reading_pos: Vec<(usize, usize)>,
}

/// 整理好的 cue 文字。
#[derive(Clone, Debug, Default)]
pub struct CueText {
    /// `<rt>` 外的文字（各行用 LF 接）。
    pub base: Vec<char>,
    /// base 每個字在 cue 文字裡的來源（位元組範圍）。
    pub base_pos: Vec<(usize, usize)>,
    /// base 每個字屬於哪一位演唱者（最裡面、名字不是空的 `<v>`）。
    pub voices: Vec<Option<Rc<str>>>,
    /// `<v>` 造成的切分點（base 的位置）。
    pub vbounds: Vec<usize>,
    /// 名字不是空的 `<v>` 元素數。
    pub vcount: usize,
    /// `<rt>` 外的時間戳：（base 的位置、時間戳），照文件順序。
    pub stamps: Vec<(usize, Stamp)>,
    /// 讀音組，照 `<ruby>` 結束的順序（裡面的先）。
    pub groups: Vec<RubyGroup>,
    /// `<rt>` 外的 `<lang>`：（base 範圍、正規化的註記、深度）。
    pub langs: Vec<(usize, usize, String, usize)>,
    pub notes: Vec<TextNote>,
}

struct Elem {
    name: String,
    /// 在 `<rt>` 裡開始的（不讀成讀音、演唱者、語言）。
    inert: bool,
    voice: Option<Rc<str>>,
    start: usize,
    ann: String,
    /// `<ruby>`：序號、目前這一組的開始、已完成的組、位置。
    ruby: Option<(usize, usize, Vec<RubyGroup>, usize)>,
}

/// 開著的元素。每個字都要問「在不在 `<rt>` 裡」「目前的演唱者」「最裡面的 `<ruby>`」，另外記著，
/// 標籤一層包一層時才不必每次從頭找。
#[derive(Default)]
struct Stack {
    open: Vec<Elem>,
    /// 開著的 `<rt>` 有幾個。
    rt: usize,
    /// 開著、名字不是空的 `<v>`（最裡面的在最後）。
    voices: Vec<Rc<str>>,
    /// 開著的 `<ruby>` 在 `open` 的位置。
    rubies: Vec<usize>,
}

impl Stack {
    fn push(&mut self, e: Elem) {
        self.rt += usize::from(e.name == "rt");
        self.voices.extend(e.voice.clone());
        if e.ruby.is_some() {
            self.rubies.push(self.open.len());
        }
        self.open.push(e);
    }

    fn pop(&mut self) -> Option<Elem> {
        let e = self.open.pop()?;
        self.rt -= usize::from(e.name == "rt");
        if e.voice.is_some() {
            self.voices.pop();
        }
        if e.ruby.is_some() {
            self.rubies.pop();
        }
        Some(e)
    }

    fn in_rt(&self) -> bool {
        self.rt > 0
    }

    /// 目前這一組讀音：最裡面的 `<ruby>` 的最後一組。
    fn group(&mut self) -> Option<&mut RubyGroup> {
        let k = *self.rubies.last()?;
        self.open.get_mut(k)?.ruby.as_mut()?.2.last_mut()
    }
}

const KNOWN: [&str; 8] = ["c", "i", "b", "u", "ruby", "rt", "v", "lang"];

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{000C}' | '\r')
}

/// 讀 cue 文字。
pub fn parse(text: &str) -> CueText {
    let mut out = CueText::default();
    let mut stack = Stack::default();
    let mut rubies = 0usize;
    // 後面已經沒有 `>` 了：之後的 `<` 都是文字，不必再找到結尾
    let mut no_close = false;
    let mut i = 0usize;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap_or('\u{FFFD}');
        if c == '<' {
            let close = if no_close {
                None
            } else {
                text[i + 1..].find('>')
            };
            let Some(close) = close else {
                no_close = true;
                out.notes.push(TextNote::Unclosed(i));
                push_text(&mut out, &mut stack, "<", (i, i + 1));
                i += 1;
                continue;
            };
            let inner = &text[i + 1..i + 1 + close];
            let pos = i;
            i += close + 2;
            if let Some(name) = inner.strip_prefix('/') {
                end_tag(&mut out, &mut stack, name, pos);
                continue;
            }
            if inner.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                let ib = inner.as_bytes();
                let mut j = 0usize;
                match read_time(ib, &mut j).filter(|_| j == ib.len()) {
                    Some(form) => {
                        let st = Stamp { form, pos, end: i };
                        if stack.in_rt() {
                            if let Some(g) = stack.group() {
                                g.stamps.push((g.reading_pos.len(), st));
                            }
                        } else {
                            out.stamps.push((out.base.len(), st));
                        }
                    }
                    None => out.notes.push(TextNote::Malformed(pos)),
                }
                continue;
            }
            // 開始標籤：名稱、class、註記
            let name_end = inner
                .find(|c: char| c == '.' || is_ws(c))
                .unwrap_or(inner.len());
            let name = &inner[..name_end];
            let ann = inner[name_end..]
                .find(is_ws)
                .map(|k| &inner[name_end + k..])
                .unwrap_or("");
            let top_is_ruby = stack.open.last().is_some_and(|e| e.name == "ruby");
            if !KNOWN.contains(&name) || (name == "rt" && !top_is_ruby) {
                out.notes.push(TextNote::Ignored(pos));
                continue;
            }
            let inert = stack.in_rt();
            let mut e = Elem {
                name: name.to_string(),
                inert,
                voice: None,
                start: out.base.len(),
                ann: normalize_annotation(ann),
                ruby: None,
            };
            match name {
                "v" if !inert && !e.ann.is_empty() => {
                    out.vbounds.push(out.base.len());
                    out.vcount += 1;
                    e.voice = Some(Rc::from(e.ann.as_str()));
                }
                "ruby" => {
                    e.ruby = Some((rubies, out.base.len(), Vec::new(), pos));
                    rubies += 1;
                }
                "rt" => {
                    // 這一組的親文字＝這一組開始到這裡
                    if let Some(r) = stack.open.last_mut().and_then(|e| e.ruby.as_mut()) {
                        let (id, gs, _, rpos) = (r.0, r.1, (), r.3);
                        r.2.push(RubyGroup {
                            ruby: id,
                            base: (gs, out.base.len()),
                            reading: String::new(),
                            stamps: Vec::new(),
                            pos: rpos,
                            rt_end: i,
                            reading_pos: Vec::new(),
                        });
                    }
                }
                _ => {}
            }
            stack.push(e);
            continue;
        }
        if c == '&'
            && let Some((s, used)) = char_ref(&text[i..])
        {
            push_text(&mut out, &mut stack, &s, (i, i + used));
            i += used;
            continue;
        }
        let mut buf = [0u8; 4];
        push_text(
            &mut out,
            &mut stack,
            c.encode_utf8(&mut buf),
            (i, i + c.len_utf8()),
        );
        i += c.len_utf8();
    }
    while !stack.open.is_empty() {
        pop(&mut out, &mut stack);
    }
    out
}

fn push_text(out: &mut CueText, stack: &mut Stack, s: &str, src: (usize, usize)) {
    if stack.in_rt() {
        if let Some(g) = stack.group() {
            g.reading.push_str(s);
            g.reading_pos.extend(s.chars().map(|_| src));
        }
        return;
    }
    let voice = stack.voices.last();
    for ch in s.chars() {
        out.base.push(ch);
        out.base_pos.push(src);
        out.voices.push(voice.cloned());
    }
}

/// 結束標籤（規格：和目前的節點同名就關；`</ruby>` 而目前是 `<rt>` 時關兩層；其他略過）。
fn end_tag(out: &mut CueText, stack: &mut Stack, name: &str, pos: usize) {
    let top = stack.open.last().map(|e| e.name.as_str());
    if top == Some(name) {
        pop(out, stack);
    } else if name == "ruby" && top == Some("rt") {
        pop(out, stack);
        pop(out, stack);
    } else {
        out.notes.push(TextNote::Ignored(pos));
    }
}

fn pop(out: &mut CueText, stack: &mut Stack) {
    let Some(e) = stack.pop() else {
        return;
    };
    let depth = stack.open.len();
    match e.name.as_str() {
        "rt" => {
            if let Some(r) = stack.open.last_mut().and_then(|x| x.ruby.as_mut()) {
                r.1 = out.base.len();
            }
        }
        "ruby" => {
            if let Some((_, _, groups, _)) = e.ruby {
                out.groups.extend(groups);
            }
        }
        "v" if e.voice.is_some() => out.vbounds.push(out.base.len()),
        "lang" if !e.inert => out.langs.push((e.start, out.base.len(), e.ann, depth)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        assert_eq!(
            decode_refs("a&amp;b&lt&#x3042;&#12354;&nosuch;&#0;&#x80;"),
            "a&b<ああ&nosuch;\u{FFFD}€"
        );
        assert_eq!(normalize_annotation("  A&amp;B   C "), "A&B C");
    }

    #[test]
    fn tree() {
        let t =
            parse("<v Ann>x<00:01.000>y</v> <ruby>漢<rt>か<00:02.000>ん</rt>字<rt>じ</rt></ruby>");
        let base: String = t.base.iter().collect();
        assert_eq!(base, "xy 漢字");
        assert_eq!(t.stamps.len(), 1);
        assert_eq!(t.stamps[0].0, 1);
        assert_eq!(t.vbounds, vec![0, 2]);
        assert_eq!(t.groups.len(), 2);
        assert_eq!(t.groups[0].base, (3, 4));
        assert_eq!(t.groups[0].reading, "かん");
        assert_eq!(t.groups[0].stamps[0].0, 1);
        assert_eq!(t.groups[1].base, (4, 5));
        // 後面有 `>` 的 `<` 照規格是標籤（略過）；到結尾都沒有 `>` 才是文字
        let t = parse("x<B>c</B> <00:0x> a < b");
        let base: String = t.base.iter().collect();
        assert_eq!(base, "xc  a < b");
        assert!(t.notes.contains(&TextNote::Unclosed(20)));
        assert!(t.notes.iter().any(|n| matches!(n, TextNote::Malformed(_))));
        assert_eq!(
            t.notes
                .iter()
                .filter(|n| matches!(n, TextNote::Ignored(_)))
                .count(),
            2
        );
    }
}
