//! 演唱者前綴（authoring-conventions §6.3、§6.9；singer-display §3.6；ir-reference §9）：行首的「角色名：」拿掉、
//! 變成這一行的演唱者，原文存 singer_prefix。在自動分軌之後跑，作用在主軌與同時歌詞軌；翻譯、羅馬字行的文字不動。
//!
//! - 「名字：」（名字裡沒有空白）看一行就算；其他寫法——名字中間有空白、「甲、乙：」、`【名字】`、`(名字)`——要看**這首歌自己的
//!   證據**：同一個名字在別的地方單獨當過前綴，或後面接過兩句以上不同的歌詞（[`find`]）。
//! - 中點、`&`、`×` 這類可能是名字的一部分：分開之後有一位在這首歌單獨當過前綴（或這首歌別的前綴證明過同一個符號是
//!   連接用的）、或分成三段以上才分成好幾位，否則整串是一位。
//! - 男女合唱前綴（`M:`／`F:`／`D:`、「男：」「女：」「合：」）與段落標題 `[Verse 1: 甲 & 乙]` 延續到後面沒有前綴的行
//!   （formats/lrc-family §2）；標題那一行標成資訊行，不當歌詞顯示。

use std::collections::{BTreeMap, BTreeSet};

use super::info::{is_credit, title_key};
use super::text::{line_start, line_text};
use super::{Item, Outcome};
use crate::chars::{self, NAMES_MAX, PREFIX_COLONS, PREFIX_MAX, looks_like_name, name_parts};
use crate::display::credits::split_names;
use crate::display::singers::name_key;
use crate::ir::{Base, Document, Id, Line, LineKind, Ms, Singer, SingerKind, TrackRole};
use crate::unicode;

/// 「全員」的別名（`[conventions] all_names` 的預設，settings §8.3；singer-display §3.6）：都歸到同一位種類是全員的演唱者。
pub const ALL_NAMES: &[&str] = &[
    "全員",
    "ぜんいん",
    "全体",
    "全體",
    "みんな",
    "合唱",
    "合",
    "全",
    "All",
    "Everyone",
    "Chorus",
    "Both",
    "모두",
    "다같이",
    "함께",
];

/// 段落的名稱（[`section_key`] 之後的寫法）：不是人名，也用來認段落標題。
const SECTIONS: &[&str] = &[
    "intro",
    "verse",
    "pre-chorus",
    "prechorus",
    "chorus",
    "post-chorus",
    "postchorus",
    "bridge",
    "hook",
    "refrain",
    "interlude",
    "instrumental",
    "break",
    "breakdown",
    "solo",
    "outro",
    "drop",
    "coda",
    "part",
    "aメロ",
    "bメロ",
    "cメロ",
    "dメロ",
    "サビ",
    "落ちサビ",
    "大サビ",
    "ラスサビ",
    "ラストサビ",
    "頭サビ",
    "イントロ",
    "アウトロ",
    "間奏",
    "前奏",
    "後奏",
    "番",
    "主歌",
    "副歌",
    "導歌",
    "导歌",
    "橋段",
    "桥段",
    "尾奏",
    "间奏",
    "後奏",
    "后奏",
    "인트로",
    "벌스",
    "후렴",
    "브릿지",
    "간주",
    "아웃트로",
];

/// 男女合唱前綴（寬度折疊、小寫後）：延續到後面沒有前綴的行。
fn carries(key: &str) -> bool {
    matches!(key, "m" | "f" | "d" | "男" | "女" | "合" | "男女" | "both")
}

/// 段落名稱比較用：NFKC、小寫、拿掉編號與空白。
fn section_key(s: &str) -> String {
    title_key(s)
        .chars()
        .filter(|c| !c.is_numeric() && !unicode::is_white_space(*c))
        .collect()
}

fn is_section(s: &str) -> bool {
    let k = section_key(s);
    SECTIONS.contains(&k.as_str())
}

/// 吉他和弦的寫法（`[Am]`、`[F#7]`）：方括號裡的不當名字。
fn is_chord(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| ('A'..='G').contains(&c))
        && it
            .as_str()
            .trim_start_matches(['#', '♯', 'b', '♭'])
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .to_ascii_lowercase()
            .split('/')
            .next()
            .is_some_and(|q| matches!(q, "" | "m" | "maj" | "min" | "dim" | "aug" | "sus" | "add"))
}

/// 前綴的寫法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// 「名字：」
    Colon,
    /// 「【名字】」「[名字]」
    Square,
    /// 「(名字)」
    Round,
}

fn bracket(c: char) -> Option<(Form, char)> {
    Some(match c {
        '【' => (Form::Square, '】'),
        '［' => (Form::Square, '］'),
        '[' => (Form::Square, ']'),
        '（' => (Form::Round, '）'),
        '(' => (Form::Round, ')'),
        _ => return None,
    })
}

/// 一行開頭看起來像前綴的部分。
#[derive(Clone, Debug)]
struct Shape {
    form: Form,
    /// 幾位的名字：照「、」「，」與前後有空白的「／」分開，附註括號拿掉
    names: Vec<String>,
    /// 前綴到哪裡（位元組；含冒號或右括號，不含後面的空白）
    end: usize,
    /// 不看前後文就算：「名字：」（[`chars::prefix_len`]），或只多了附註括號、冒號前的空白
    certain: bool,
}

/// 名字的部分分成幾位；有一位不像名字就不是前綴。
fn people(text: &str) -> Option<Vec<String>> {
    let names: Vec<String> = split_names(text).into_iter().map(|n| n.name).collect();
    ((1..=NAMES_MAX).contains(&names.len()) && names.iter().all(|n| looks_like_name(n)))
        .then_some(names)
}

fn shape(text: &str) -> Option<Shape> {
    let ws = unicode::is_white_space;
    let body = text.trim_start_matches(ws);
    let lead = text.len() - body.len();
    if let Some(end) = chars::prefix_len(text) {
        let name = text[lead..end].trim_end_matches(PREFIX_COLONS);
        return Some(Shape {
            form: Form::Colon,
            names: people(name)?,
            end,
            certain: true,
        });
    }
    let first = body.chars().next()?;
    let (form, name, end) = if let Some((form, close)) = bracket(first) {
        let from = first.len_utf8();
        let (at, _) = body[from..]
            .char_indices()
            .take(PREFIX_MAX + 1)
            .find(|&(_, c)| c == close)?;
        let mut end = from + at + close.len_utf8();
        // 「【名字】：」的冒號一起算
        let rest = body[end..].trim_start_matches(ws);
        if let Some(c) = rest.chars().next().filter(|c| PREFIX_COLONS.contains(c)) {
            end = body.len() - rest.len() + c.len_utf8();
        }
        (form, &body[from..from + at], end)
    } else {
        let (at, c) = body
            .char_indices()
            .take(PREFIX_MAX + 1)
            .find(|(_, c)| PREFIX_COLONS.contains(c))?;
        (Form::Colon, &body[..at], at + c.len_utf8())
    };
    // 網址（`https://…`）不是名字；用「・」「&」接起來的也算進位數
    if form == Form::Colon && body[end..].starts_with("//") {
        return None;
    }
    let names = people(name)?;
    if names.iter().map(|n| name_parts(n).count()).sum::<usize>() > NAMES_MAX {
        return None;
    }
    // 一位、名字裡沒有空白的「名字（附註）：」「名字 ：」和「名字：」一樣明確
    let certain = form == Form::Colon && matches!(names.as_slice(), [n] if !n.contains(ws));
    Some(Shape {
        form,
        names,
        end: lead + end,
        certain,
    })
}

/// 行首像前綴的部分有多長（位元組），不看證據——給已經知道這一行有前綴的地方用。
pub(crate) fn loose_len(text: &str) -> Option<usize> {
    shape(text).map(|s| s.end)
}

/// 段落標題：整行是「[段落名稱]」或「[段落名稱: 甲 & 乙]」。回傳裡面寫的演唱者（沒寫是空的）；
/// 不是段落標題時 None。
#[must_use]
pub fn section_title(text: &str) -> Option<Vec<String>> {
    let t = text.trim_matches(unicode::is_white_space);
    let first = t.chars().next()?;
    let (Form::Square, close) = bracket(first)? else {
        return None;
    };
    let inner = t.strip_prefix(first)?.strip_suffix(close)?;
    let (label, names) = match inner
        .char_indices()
        .find(|(_, c)| PREFIX_COLONS.contains(c))
    {
        Some((i, c)) => (&inner[..i], &inner[i + c.len_utf8()..]),
        None => (inner, ""),
    };
    if !is_section(label) {
        return None;
    }
    // 標題裡的「&」「and」「×」「+」是分開兩位；中點照原樣（可能是外文姓名）
    let mut out = Vec::new();
    for n in split_names(&names.replace(" and ", "、")) {
        for p in n
            .name
            .split(|c| matches!(unicode::width_fold(c), '&' | '×' | '+'))
        {
            let p = p.trim_matches(unicode::is_white_space);
            if looks_like_name(p) && out.len() < NAMES_MAX {
                out.push(p.to_string());
            }
        }
    }
    Some(out)
}

/// 一行認出來的。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// 前綴：到哪裡（位元組，不含後面的空白）、哪幾位、要不要延續到後面沒有前綴的行
    Prefix {
        end: usize,
        names: Vec<String>,
        carry: bool,
    },
    /// 段落標題：後面沒有前綴的行是這幾位（空的＝到這裡為止）
    Title { names: Vec<String> },
}

/// 連接符號比較用：全形半形、各種中點視為同一個。
fn joiner_key(c: char) -> char {
    if chars::is_middle_dot(c) {
        '・'
    } else {
        unicode::width_fold(c)
    }
}

/// 照整首歌的證據認前綴。`texts` 照檔案順序，不參加的行是 None；`known` 是已經有的演唱者（名字）；
/// `all` 是「全員」的別名：只拿來認「有寫演唱者的歌」（有一位有自己的證據，或用了兩種以上「男」「女」這類）裡的
/// `【全員】`，本身不算證據——「みんな」「All」「Everyone」也是歌詞常用的字。
pub(crate) fn find(texts: &[Option<&str>], known: &[String], all: &[String]) -> Vec<Option<Found>> {
    let shapes: Vec<Option<Shape>> = texts.iter().map(|t| shape((*t)?)).collect();
    // 名字後面接過哪些不同的歌詞（副歌重複的同一句只算一次）
    let mut sung: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut certain: BTreeSet<String> = BTreeSet::new();
    let mut single: BTreeSet<String> = BTreeSet::new();
    // 寫法像和弦的（照原文的大小寫看；鍵已經轉成小寫）
    let mut chords: BTreeSet<String> = BTreeSet::new();
    for (t, s) in texts.iter().zip(&shapes) {
        let (Some(t), Some(s)) = (t, s) else { continue };
        let body = title_key(&t[s.end..]);
        if body.is_empty() {
            continue;
        }
        // 圓括號裡多半是和聲、補充的歌詞（「(Both) …」「(All) …」）：不能拿它自己證明是人名
        if s.form != Form::Round {
            for n in &s.names {
                sung.entry(name_key(n)).or_default().insert(body.clone());
                if is_chord(n) {
                    chords.insert(name_key(n));
                }
            }
        }
        if let [one] = s.names.as_slice()
            && s.form != Form::Round
            && name_parts(one).count() == 1
        {
            single.insert(name_key(one));
            if s.certain {
                certain.insert(name_key(one));
            }
        }
    }
    // 「[D] …」是和弦、段落記號，不是男女合唱的標籤（「D：…」出現過才是）：也不算證據
    let note = |k: &str| !certain.contains(k) && matches!(k, "m" | "f" | "d");
    sung.retain(|k, _| !note(k) && (certain.contains(k) || !chords.contains(k)));
    let known: BTreeSet<String> = known.iter().map(|n| name_key(n)).collect();
    let all: BTreeSet<String> = all.iter().map(|n| name_key(n)).collect();
    // 一定是人名：已經有的、「名字：」單獨出現過的，或後面接過兩句以上不同的歌詞
    let own = |k: &str| {
        known.contains(k) || certain.contains(k) || sung.get(k).is_some_and(|b| b.len() >= 2)
    };
    // 這首歌有寫演唱者：有一位（不是「全員」「合」這類）自己的證據就夠
    let cast = shapes.iter().flatten().any(|s| {
        s.form != Form::Round
            && s.names.iter().any(|n| {
                let k = name_key(n);
                !all.contains(&k) && !carries(&k) && !is_section(n) && !is_chord(n) && own(&k)
            })
    });
    // 「男」「女」「合」這類：這首歌用了兩種以上，或有寫演唱者，才是標籤；單獨一種可能是歌詞。
    // 種類連圓括號裡的一起數：整首用「（男）…」「（女）…」標的對唱很多，兩種以上就不會是和聲
    let followed: Vec<&Shape> = texts
        .iter()
        .zip(&shapes)
        .filter_map(|(t, s)| Some(((*t)?, s.as_ref()?)))
        .filter(|(t, s)| !title_key(&t[s.end..]).is_empty())
        .map(|(_, s)| s)
        .collect();
    let kinds: BTreeSet<String> = followed
        .iter()
        .flat_map(|s| s.names.iter().map(|n| name_key(n)))
        .filter(|k| carries(k) && !note(k))
        .collect();
    let duet = kinds.len() >= 2;
    // 標籤就是用圓括號寫的歌：圓括號裡的「全員」也是標籤
    let round = followed
        .iter()
        .filter(|s| s.form == Form::Round)
        .flat_map(|s| s.names.iter().map(|n| name_key(n)))
        .filter(|k| kinds.contains(k))
        .collect::<BTreeSet<String>>()
        .len()
        >= 2;
    let evident = |k: &str| own(k) || carries(k) && (duet || cast);
    // 單獨當過前綴（而且一定是人名）
    let alone = |n: &str| {
        let k = name_key(n);
        known.contains(&k) || single.contains(&k) && evident(&k)
    };
    // 這首歌拿來連接好幾位的符號：有一個前綴證明過（分開後有一位單獨當過前綴），整首都照它
    let joiners: BTreeSet<char> = shapes
        .iter()
        .flatten()
        .flat_map(|s| &s.names)
        .filter(|n| !alone(n) && name_parts(n).count() > 1 && name_parts(n).any(alone))
        .flat_map(|n| {
            n.chars()
                .filter(|c| chars::may_join_names(*c))
                .map(joiner_key)
        })
        .collect();
    let split = |n: &str| {
        let parts = name_parts(n).count();
        parts > 1
            && !alone(n)
            && (parts > 2
                || name_parts(n).any(alone)
                || n.chars()
                    .filter(|c| chars::may_join_names(*c))
                    .all(|c| joiners.contains(&joiner_key(c))))
    };
    let accept = |s: &Shape| match s.form {
        Form::Colon => s.certain || s.names.iter().any(|n| evident(&name_key(n))),
        Form::Square => {
            !s.names.iter().any(|n| {
                let k = name_key(n);
                is_section(n)
                    || (is_chord(n) || matches!(k.as_str(), "m" | "f" | "d"))
                        && !certain.contains(&k)
            }) && s.names.iter().any(|n| {
                let k = name_key(n);
                evident(&k) || (cast || duet) && all.contains(&k)
            })
        }
        // 圓括號多半是和聲、補充的歌詞：每一位都要單獨當過前綴，或是「男」「合」這類
        Form::Round => s.names.iter().all(|n| {
            let k = name_key(n);
            alone(n)
                || carries(&k) && !matches!(k.as_str(), "m" | "f" | "d") && evident(&k)
                || round && all.contains(&k)
        }),
    };
    texts
        .iter()
        .zip(&shapes)
        .map(|(t, s)| {
            if let Some(names) = section_title((*t)?) {
                return Some(Found::Title { names });
            }
            let s = s.as_ref().filter(|s| accept(s))?;
            // 拿掉後沒有字的不拿
            if (*t)?[s.end..]
                .trim_matches(unicode::is_white_space)
                .is_empty()
            {
                return None;
            }
            let mut names = Vec::new();
            for n in &s.names {
                if name_key(n) == "d" {
                    names.extend(["M".to_string(), "F".to_string()]);
                } else if split(n) {
                    names.extend(name_parts(n).map(str::to_string));
                } else {
                    names.push(n.clone());
                }
            }
            // 「D」是兩位：展開之後超過上限的不是前綴（前綴最多幾位都照同一個上限）
            if names.len() > NAMES_MAX {
                return None;
            }
            let carry = matches!(s.names.as_slice(), [n] if carries(&name_key(n)));
            Some(Found::Prefix {
                end: s.end,
                names,
                carry,
            })
        })
        .collect()
}

/// 寫出的一行（[`readback`] 用）。
pub(crate) struct Written {
    /// 寫在最前面的前綴
    pub prefix: Option<String>,
    /// 其餘的文字
    pub text: String,
    /// 資訊行
    pub info: bool,
    /// 這一行在文件裡沒有演唱者
    pub no_singers: bool,
}

/// 寫出的每一行讀回來、照前綴辨識會得到的演唱者（formats/lrc-family §7.6「會失去的」）：和 [`recognize`] 同樣的規則。
/// 寫出端沒有加前綴、文件裡也沒有演唱者的行：像前綴的是你的文字（例：前綴辨識關著），寫出的和讀入的一樣，不算。
/// `everyone` 是「全員」的別名（[`everyone_names`]：連同設定裡自己加的）。
pub(crate) fn readback(rows: &[Written], everyone: &BTreeSet<String>) -> Vec<Vec<String>> {
    let full: Vec<String> = rows
        .iter()
        .map(|r| format!("{}{}", r.prefix.as_deref().unwrap_or_default(), r.text))
        .collect();
    let texts: Vec<Option<&str>> = rows
        .iter()
        .zip(&full)
        .map(|(r, t)| {
            let blank = t.trim_matches(unicode::is_white_space).is_empty();
            // 段落標題標成資訊行之後，讀回來一樣是標題
            let skip = blank || r.info && section_title(t).is_none() || is_credit(t);
            (!skip).then_some(t.as_str())
        })
        .collect();
    let all: Vec<String> = everyone.iter().cloned().collect();
    let mut cont: Vec<String> = Vec::new();
    let mut titled = false;
    find(&texts, &[], &all)
        .into_iter()
        .zip(rows)
        .zip(&texts)
        .map(|((found, r), t)| match found {
            Some(Found::Title { names }) => {
                if !names.is_empty() || titled {
                    titled = !names.is_empty();
                    cont = names;
                }
                Vec::new()
            }
            Some(Found::Prefix { names, carry, .. }) => {
                if r.prefix.is_none() && r.no_singers {
                    return Vec::new();
                }
                cont = if carry { names.clone() } else { Vec::new() };
                titled = false;
                names
            }
            None if t.is_some() && shape_only(t.unwrap_or_default()) => Vec::new(),
            None if t.is_some() => cont.clone(),
            None => Vec::new(),
        })
        .collect()
}

/// 只有「名字：」、後面沒有字的行（不拿，也不套用延續）。
fn shape_only(text: &str) -> bool {
    shape(text).is_some_and(|s| {
        s.form == Form::Colon
            && text[s.end..]
                .trim_matches(unicode::is_white_space)
                .is_empty()
    })
}

/// 這份文件裡「全員」的別名（[`name_key`] 之後的寫法）：內建的，加上讀進來時寫在全員那幾行前面的名字
/// （設定裡自己加的別名，寫出端看不到設定，但原文記在 `singer_prefix`）。
pub(crate) fn everyone_names(doc: &Document) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = ALL_NAMES.iter().map(|n| name_key(n)).collect();
    let all: Vec<Id> = doc
        .singers
        .iter()
        .filter(|s| s.kind == SingerKind::All)
        .map(|s| s.id)
        .collect();
    for l in doc.tracks.iter().flat_map(|t| &t.lines) {
        if let [id] = l.singers.as_slice()
            && all.contains(id)
            && let Some(s) = l.singer_prefix.as_deref().and_then(shape)
            && let [n] = s.names.as_slice()
        {
            out.insert(name_key(n));
        }
    }
    out
}

/// 讀回來的名字（`got`）是不是這一行的演唱者（`ids`）。照 [`name_key`] 比，全形半形的寫法不同不算不同的人；
/// 「全員」的別名（[`everyone_names`]）都是同一位。
pub(crate) fn same_people(
    doc: &Document,
    ids: &[Id],
    got: &[String],
    everyone: &BTreeSet<String>,
) -> bool {
    let mut read: Vec<Option<Id>> = Vec::new();
    for n in got {
        let k = name_key(n);
        let id = doc
            .singers
            .iter()
            .find(|s| name_key(&s.name) == k)
            .or_else(|| {
                doc.singers
                    .iter()
                    .find(|s| s.kind == SingerKind::All && everyone.contains(&k))
            })
            .map(|s| s.id);
        if !read.contains(&id) {
            read.push(id);
        }
    }
    let mut want: Vec<Option<Id>> = Vec::new();
    for id in ids {
        if doc.singers.iter().any(|s| s.id == *id) && !want.contains(&Some(*id)) {
            want.push(Some(*id));
        }
    }
    read == want
}

/// 照名字找演唱者，沒有就新增；「全員」的別名都是同一位。
fn singer_id(doc: &mut Document, name: &str, all: &[String], out: &mut Outcome) -> Option<Id> {
    let key = name_key(name);
    let everyone = all.iter().any(|a| name_key(a) == key);
    if let Some(s) = doc
        .singers
        .iter()
        .find(|s| name_key(&s.name) == key || everyone && s.kind == SingerKind::All)
    {
        return Some(s.id);
    }
    let id = doc.next_id;
    doc.next_id = Id::new(id.get().checked_add(1)?)?;
    doc.singers.push(Singer {
        id,
        name: name.to_string(),
        reading: None,
        color: None,
        kind: if everyone {
            SingerKind::All
        } else {
            SingerKind::Person
        },
    });
    out.items.push(Item::SingerAdded { singer: id });
    Some(id)
}

/// 前綴的讀法照同樣的寫法分成幾位（份數不同時 None）。
fn split_reading(kana: &str, n: usize) -> Option<Vec<String>> {
    let names = match shape(kana) {
        Some(s) => s.names,
        None => people(kana.trim_end_matches(PREFIX_COLONS))?,
    };
    if names.len() == n {
        return Some(names);
    }
    let parts: Vec<String> = names
        .iter()
        .flat_map(|x| name_parts(x).map(str::to_string).collect::<Vec<_>>())
        .collect();
    (parts.len() == n).then_some(parts)
}

/// 拿掉行首 `cut` 個字（§6.9）：前綴上的讀音一起拿掉，其他讀音的範圍照位移調整；整個拿掉的單位的時間照
/// P-1 處理。回傳（前綴整段的讀法：有讀音蓋到的字換成讀音、其餘的字照原樣——例「星川ミオ：」上只有「星川」標了
/// 「ほしかわ」時是「ほしかわミオ：」；前綴上一份讀音都沒有時 None。丟了幾個時間）。
/// （原本只收讀音本身，演唱者讀音變成「ほしかわ」，寫出的假名行前綴少了「ミオ」，
/// 讀回時假名行對不上原文、被當成同時歌詞。）
fn strip(l: &mut Line, cut: usize) -> (Option<String>, usize) {
    let head = l.start;
    let mut consumed = 0usize;
    let mut kept = Vec::new();
    let mut kana = String::new();
    let mut any_reading = false;
    let mut lost = 0usize;
    // 整個拿掉的單位另外存的開始（和行頭不同的）
    let mut moved: Vec<Ms> = Vec::new();
    for mut w in std::mem::take(&mut l.words) {
        let n = w.text.chars().count();
        if consumed >= cut {
            kept.push(w);
            continue;
        }
        let take = (cut - consumed).min(n);
        consumed += take;
        // 前綴這一段的讀法：完全在前綴裡、只蓋這個單位的讀音換上去，其餘照原字
        {
            let chars: Vec<char> = w.text.chars().collect();
            let mut covers: Vec<(usize, usize, &str)> = w
                .readings
                .iter()
                .filter(|r| r.span.max(1) == 1)
                .filter_map(|r| {
                    let (from, to) = r.base.map_or((0, n), |b| {
                        (
                            usize::try_from(b.from).unwrap_or(0),
                            usize::try_from(b.to).unwrap_or(n),
                        )
                    });
                    (from < to && to <= take).then_some((from, to, r.text.as_str()))
                })
                .collect();
            covers.sort_by_key(|c| c.0);
            let mut i = 0;
            for (from, to, text) in covers {
                if from < i {
                    continue;
                }
                kana.extend(&chars[i..from]);
                kana.push_str(text);
                any_reading = true;
                i = to;
            }
            kana.extend(&chars[i.min(take)..take]);
        }
        let mut rs = Vec::new();
        for mut r in std::mem::take(&mut w.readings) {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            let (from, to) = r.base.map_or((0, n), |b| {
                (
                    usize::try_from(b.from).unwrap_or(0),
                    usize::try_from(b.to).unwrap_or(n),
                )
            });
            let timed = r.segments.iter().any(|s| s.start.is_some());
            if from < take {
                // 蓋到前綴的讀音一起拿掉（讀法已經收在上面）
                let _ = (to, span);
                if timed {
                    lost += 1;
                }
                continue;
            }
            if take > 0 {
                let to = if span == 1 { to - take } else { to };
                r.base = Some(Base {
                    from: u32::try_from(from - take).unwrap_or(0),
                    to: u32::try_from(to).unwrap_or(0),
                });
            }
            rs.push(r);
        }
        w.readings = rs;
        if take == n {
            // 整個拿掉的單位：行頭不動；另外存的開始給下一個沒有開始的單位，給不了才丟
            if let Some(s) = w.start {
                if l.start.is_none() && kept.is_empty() && moved.is_empty() {
                    l.start = Some(s);
                } else if Some(s) != head {
                    moved.push(s);
                }
            }
            if w.end.is_some() {
                lost += 1;
            }
            continue;
        }
        w.text = w.text.chars().skip(take).collect();
        kept.push(w);
    }
    if let Some(t) = moved.pop() {
        match kept.first_mut() {
            Some(f) if f.start.is_none() => f.start = Some(t),
            _ => lost += 1,
        }
    }
    lost += moved.len();
    l.words = kept;
    (any_reading.then_some(kana), lost)
}

/// 演唱者前綴的辨識（§6.9）。`all` 是「全員」的別名（沒有時用 [`ALL_NAMES`]）。
pub(crate) fn recognize(doc: &mut Document, out: &mut Outcome, all: Option<&[String]>) {
    let all: Vec<String> = match all {
        Some(v) => v.to_vec(),
        None => ALL_NAMES.iter().map(|s| (*s).to_string()).collect(),
    };
    // 證據看整首（主軌與同時歌詞軌一起）
    let mut at: Vec<(usize, usize)> = Vec::new();
    let mut texts: Vec<Option<String>> = Vec::new();
    for (ti, t) in doc.tracks.iter().enumerate() {
        if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
            continue;
        }
        for (li, l) in t.lines.iter().enumerate() {
            if l.kind != LineKind::Lyric || l.words.is_empty() || line_start(l).is_none() {
                continue;
            }
            let text = line_text(l);
            let skip = l.singer_prefix.is_some()
                || is_credit(&text)
                || l.marks.info && section_title(&text).is_none();
            at.push((ti, li));
            texts.push((!skip).then_some(text));
        }
    }
    let known: Vec<String> = doc.singers.iter().map(|s| s.name.clone()).collect();
    let rows: Vec<Option<&str>> = texts.iter().map(Option::as_deref).collect();
    let found = find(&rows, &known, &all);
    let mut changed = false;
    // 延續的演唱者（男女合唱前綴、段落標題；直到出現新的），每條軌各自算
    let mut cont: Option<Vec<Id>> = None;
    // 延續的是段落標題寫的
    let mut titled = false;
    let mut track = usize::MAX;
    for ((&(ti, li), text), hit) in at.iter().zip(&texts).zip(found) {
        if ti != track {
            track = ti;
            cont = None;
            titled = false;
        }
        let Some(text) = text else { continue };
        let (end, names, carry) = match hit {
            Some(Found::Title { names }) => {
                let ids: Vec<Id> = names
                    .iter()
                    .filter_map(|n| singer_id(doc, n, &all, out))
                    .collect();
                // 寫了演唱者的標題不當歌詞顯示；沒寫的照原樣，標題帶來的延續到這裡為止
                let l = &mut doc.tracks[ti].lines[li];
                if !ids.is_empty() && !l.marks.info {
                    l.marks.info = true;
                    out.items.push(Item::InfoLine { line: l.id });
                    changed = true;
                }
                if !ids.is_empty() || titled {
                    titled = !ids.is_empty();
                    cont = titled.then_some(ids);
                }
                continue;
            }
            Some(Found::Prefix { end, names, carry }) => (end, names, carry),
            None => {
                // 沒有前綴：延續
                if let Some(ids) = &cont
                    && !shape_only(text)
                    && !text.trim_matches(unicode::is_white_space).is_empty()
                {
                    let l = &mut doc.tracks[ti].lines[li];
                    if l.singers != *ids {
                        l.singers.clone_from(ids);
                        out.items.push(Item::Continued {
                            line: l.id,
                            singers: ids.clone(),
                        });
                        changed = true;
                    }
                }
                continue;
            }
        };
        // 前綴連同後面的空白一起拿掉
        let rest = &text[end..];
        let end = end + (rest.len() - rest.trim_start_matches(unicode::is_white_space).len());
        let prefix = text[..end].to_string();
        let mut ids: Vec<Id> = Vec::new();
        for n in &names {
            if let Some(id) = singer_id(doc, n, &all, out)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        cont = carry.then(|| ids.clone());
        titled = false;
        let cut = prefix.chars().count();
        let l = &mut doc.tracks[ti].lines[li];
        let (kana, lost) = strip(l, cut);
        l.singers.clone_from(&ids);
        l.singer_prefix = Some(prefix.clone());
        let line = l.id;
        out.items.push(Item::Prefix {
            line,
            prefix,
            singers: ids.clone(),
        });
        if lost > 0 {
            out.items.push(Item::LostTimes { line, count: lost });
        }
        changed = true;
        // 前綴的讀法當演唱者的讀音（只填還沒有的；好幾位時照同樣的寫法分開，份數不同就不填）
        let Some(parts) = kana.and_then(|k| split_reading(&k, ids.len())) else {
            continue;
        };
        for (id, r) in ids.iter().zip(parts) {
            if let Some(s) = doc.singers.iter_mut().find(|s| s.id == *id)
                && s.reading.is_none()
                && !r.is_empty()
            {
                s.reading = Some(r);
                out.items.push(Item::SingerReading { singer: *id });
            }
        }
    }
    if changed && let Some(s) = doc.source.as_mut() {
        s.unedited = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::FormatId;
    use crate::formats::lrc_read::read;
    use crate::formats::read::ReadOptions;

    fn run(src: &str) -> (Document, Outcome) {
        let mut r = read(src.as_bytes(), FormatId::A2, &ReadOptions::default()).expect("讀得出");
        let mut out = Outcome::default();
        recognize(&mut r.document, &mut out, None);
        (r.document, out)
    }

    #[test]
    fn prefix_and_times() {
        // 行頭照留；前綴單位的時間就是行頭，不丟
        let (d, out) = run("[00:12.00]A：<00:12.40>歌<00:13.00>\n");
        let l = &d.tracks[0].lines[0];
        assert_eq!(l.start, Ms::new(12_000));
        assert_eq!(l.words.len(), 1);
        assert_eq!(l.words[0].text, "歌");
        assert_eq!(l.singer_prefix.as_deref(), Some("A："));
        assert_eq!(d.singers[0].name, "A");
        assert!(
            !out.items
                .iter()
                .any(|i| matches!(i, Item::LostTimes { .. }))
        );
    }

    #[test]
    fn prefix_inside_unit_keeps_its_time() {
        // 前綴和歌詞在同一個單位：單位的開始照留
        let (d, _) = run("[00:12.00]<00:12.20>B：歌\n");
        let l = &d.tracks[0].lines[0];
        assert_eq!(l.words[0].text, "歌");
        assert_eq!(l.words[0].start, Ms::new(12_200));
        assert_eq!(names(&d, 0), ["B"]);
    }

    /// 第 `i` 行的演唱者名字。
    fn names(d: &Document, i: usize) -> Vec<String> {
        d.tracks[0].lines[i]
            .singers
            .iter()
            .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
            .map(|s| s.name.clone())
            .collect()
    }

    /// 每一行一秒，前面加上時間。
    fn song(lines: &[&str]) -> String {
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| format!("[00:{i:02}.00]{l}\n"))
            .collect()
    }

    fn plain(d: &Document, i: usize) -> String {
        line_text(&d.tracks[0].lines[i])
    }

    /// 中點與「&」「×」：這首歌裡有一位單獨當過前綴才分成好幾位，否則整串是一位（可能是外文姓名、團體名）。
    #[test]
    fn dots_and_ampersands_split_only_with_evidence() {
        let (d, _) = run(&song(&["春風・星川：一", "春風・星川：二"]));
        assert_eq!(names(&d, 0), ["春風・星川"]);
        for joiner in ["・", "·", "&", "＆", "×", "+", "/"] {
            let (d, _) = run(&song(&["春風：一", &format!("春風{joiner}星川：二")]));
            assert_eq!(names(&d, 1), ["春風", "星川"], "{joiner}");
            assert_eq!(d.singers.len(), 2, "同一位只有一筆");
        }
        // 同一首歌證明過「・」是連接用的，其他的也照它；三段以上一定是好幾位
        let (d, _) = run(&song(&["春風：一", "春風・星川：二", "水面・夕凪：三"]));
        assert_eq!(names(&d, 2), ["水面", "夕凪"]);
        let (d, _) = run(&song(&["水面・夕凪・朝霧：一"]));
        assert_eq!(names(&d, 0), ["水面", "夕凪", "朝霧"]);
    }

    /// 「、」「，」連接的：名字要在別的地方單獨當過前綴，或後面接過兩句以上不同的歌詞。
    #[test]
    fn listed_names_need_evidence() {
        let (d, _) = run(&song(&["あの日、君は言った：さよなら", "次の行"]));
        assert_eq!(
            plain(&d, 0),
            "あの日、君は言った：さよなら",
            "只出現一次的是歌詞"
        );
        assert!(d.singers.is_empty());
        let (d, _) = run(&song(&["春風：一", "春風、星川：二"]));
        assert_eq!(names(&d, 1), ["春風", "星川"]);
        assert_eq!(plain(&d, 1), "二");
        let (d, _) = run(&song(&["春風、星川：一", "春風，星川 ： 二"]));
        assert_eq!((names(&d, 0).len(), names(&d, 1).len()), (2, 2));
        // 同一句重複兩次不算兩次證據
        let (d, _) = run(&song(&["春風、星川：一", "春風、星川：一"]));
        assert!(d.singers.is_empty());
    }

    /// 名字裡的符號、空白與附註括號。
    #[test]
    fn names_with_marks_spaces_and_notes() {
        let (d, _) = run(&song(&["DJ-NOVA：一", "Kumo-RI’：二", "KUMO-RI'：三"]));
        assert_eq!(
            (names(&d, 0), names(&d, 1)),
            (vec!["DJ-NOVA".into()], vec!["Kumo-RI’".into()])
        );
        assert_eq!(names(&d, 2), ["Kumo-RI’"], "大小寫、撇號的寫法不同是同一位");
        let (d, _) = run(&song(&["Ms. Lark：one", "Ms. Lark：two"]));
        assert_eq!(
            (names(&d, 0), plain(&d, 0)),
            (vec!["Ms. Lark".into()], "one".into())
        );
        let (d, _) = run(&song(&["春風(RAP)：一", "春風：二"]));
        assert_eq!(
            (names(&d, 0), plain(&d, 0)),
            (vec!["春風".into()], "一".into())
        );
        assert_eq!(
            d.tracks[0].lines[0].singer_prefix.as_deref(),
            Some("春風(RAP)：")
        );
        // 英文句子不是名字
        let (d, _) = run(&song(&[
            "and she said: one",
            "and she said: two",
            "she said: three",
            "she said: four",
        ]));
        assert!(d.singers.is_empty());
    }

    /// 括號寫法：方括號照證據；圓括號多半是和聲，只認單獨當過前綴的與「男」「合」這類。
    #[test]
    fn bracketed_names() {
        let (d, _) = run(&song(&[
            "【春風】一",
            "【春風】二",
            "【星川】：三",
            "[星川]四",
        ]));
        assert_eq!(
            (names(&d, 0), names(&d, 2), names(&d, 3)),
            (
                vec!["春風".into()],
                vec!["星川".into()],
                vec!["星川".into()]
            )
        );
        assert_eq!(
            d.tracks[0].lines[2].singer_prefix.as_deref(),
            Some("【星川】：")
        );
        let (d, _) = run(&song(&[
            "(oh) 一",
            "(oh) 二",
            "(春風)三",
            "春風：四",
            "（合）五",
        ]));
        assert!(names(&d, 0).is_empty() && names(&d, 1).is_empty());
        assert_eq!(
            (names(&d, 2), names(&d, 4)),
            (vec!["春風".into()], vec!["合".into()])
        );
        // 段落名稱、吉他和弦不是人名
        let (d, _) = run(&song(&[
            "【サビ】一",
            "【サビ】二",
            "[Am]三",
            "[Am]四",
            "[F]五",
            "[F]六",
        ]));
        assert!(d.singers.is_empty());
    }

    /// 「全員」的別名都是同一位；「男」「女」「合」延續到後面沒有前綴的行。
    #[test]
    fn everyone_and_duet_labels() {
        let (d, _) = run(&song(&[
            "全員：一",
            "ALL：二",
            "みんな：三",
            "春風：四",
            "五",
        ]));
        assert_eq!(
            (names(&d, 1), names(&d, 2)),
            (vec!["全員".to_string()], vec!["全員".to_string()])
        );
        assert_eq!(d.singers[0].kind, SingerKind::All);
        assert!(names(&d, 4).is_empty(), "一般的名字不延續");
        let (d, _) = run(&song(&["男：一", "二", "女：三", "合：四", "五"]));
        let got: Vec<_> = (0..5).map(|i| names(&d, i).join("")).collect();
        assert_eq!(got, ["男", "男", "女", "合", "合"]);
        assert_eq!(
            d.singers
                .iter()
                .filter(|s| s.kind == SingerKind::All)
                .count(),
            1
        );
    }

    /// 「全員」的別名、「合」也是歌詞常用的字：沒有別的證據時照原樣是歌詞；有寫演唱者的歌裡 `【全員】` 一次就認。
    #[test]
    fn common_words_are_lyrics_without_other_evidence() {
        for l in [
            "(All) hold on tight",
            "（みんな）で歩こう",
            "(Everyone) is here",
            "【合】の字を書く",
            "All, together: we go",
            "(Both) hands up",
            "https://example.com",
            "甲・乙・丙・丁・戊・己・庚・辛・壬：歌う",
        ] {
            let (d, _) = run(&song(&["一", l, "二"]));
            assert!(d.singers.is_empty() && plain(&d, 1) == l, "{l}");
        }
        let (d, _) = run(&song(&[
            "【春風】一",
            "【春風】二",
            "【全員】三",
            "（合）四",
        ]));
        assert_eq!(
            (names(&d, 2), names(&d, 3)),
            (vec!["全員".to_string()], vec!["全員".to_string()])
        );
        // 有寫演唱者的歌裡，圓括號的「みんな」照樣是歌詞
        let (d, _) = run(&song(&["春風：一", "春風：二", "（みんな）で歩こう"]));
        assert_eq!(plain(&d, 2), "（みんな）で歩こう");
        // 「男」「女」各出現一次：是合唱的標籤
        let (d, _) = run(&song(&["【男】一", "【女】二", "（合）三"]));
        assert_eq!(
            (names(&d, 0), names(&d, 1), names(&d, 2)),
            (vec!["男".into()], vec!["女".into()], vec!["合".into()])
        );
    }

    /// 段落標題：寫了演唱者的套到後面的行、自己標成資訊行；沒寫的只結束延續。
    #[test]
    fn section_titles_name_the_singers_below() {
        assert_eq!(
            section_title("[Verse 1: Lark & Dove]"),
            Some(vec!["Lark".into(), "Dove".into()])
        );
        assert_eq!(section_title("【サビ2】"), Some(vec![]));
        for s in ["[Am]", "[Verse 1", "Verse 1: Lark", "[Lark: Verse]", "[]"] {
            assert_eq!(section_title(s), None, "{s}");
        }
        let (d, out) = run(&song(&[
            "[Verse 1: Lark & Dove]",
            "one",
            "two",
            "[Chorus]",
            "three",
        ]));
        assert!(d.tracks[0].lines[0].marks.info && !d.tracks[0].lines[3].marks.info);
        assert_eq!(
            (names(&d, 1).len(), names(&d, 2).len(), names(&d, 4).len()),
            (2, 2, 0)
        );
        assert_eq!(
            out.items
                .iter()
                .filter(|i| matches!(i, Item::Continued { .. }))
                .count(),
            2
        );
    }

    /// 寫出的行讀回來得到同樣的演唱者（[`readback`] 和辨識是同一套規則）。
    #[test]
    fn what_is_written_reads_back_the_same() {
        let src = song(&[
            "春風：一",
            "春風、星川：二",
            "【星川】三",
            "M:四",
            "五",
            "[Verse 2: 春風]",
            "六",
            "（合）七",
            "she said: 八",
        ]);
        let (d, _) = run(&src);
        let rows: Vec<Written> = d.tracks[0]
            .lines
            .iter()
            .map(|l| Written {
                prefix: l.singer_prefix.clone(),
                text: line_text(l),
                info: l.marks.info,
                no_singers: l.singers.is_empty(),
            })
            .collect();
        let every = everyone_names(&d);
        for (i, got) in readback(&rows, &every).iter().enumerate() {
            let ids = &d.tracks[0].lines[i].singers;
            assert!(same_people(&d, ids, got, &every), "第 {i} 行 {got:?}");
        }
    }

    /// 設定裡自己加的「全員」別名：只出現一次，寫出後照樣讀得回來。
    #[test]
    fn your_own_word_for_everyone_reads_back() {
        let src = song(&["M：一", "F：二", "【オール】三"]);
        let mut d = read(src.as_bytes(), FormatId::A2, &ReadOptions::default())
            .expect("讀得出")
            .document;
        recognize(&mut d, &mut Outcome::default(), Some(&["オール".into()]));
        assert_eq!(names(&d, 2), ["オール"]);
        let rows: Vec<Written> = d.tracks[0]
            .lines
            .iter()
            .map(|l| Written {
                prefix: l.singer_prefix.clone(),
                text: line_text(l),
                info: l.marks.info,
                no_singers: l.singers.is_empty(),
            })
            .collect();
        let every = everyone_names(&d);
        let got = readback(&rows, &every);
        assert!(
            same_people(&d, &d.tracks[0].lines[2].singers, &got[2], &every),
            "{got:?}"
        );
    }

    /// 用了兩種「男」「女」這類標籤的歌：【全員】只出現一次也是標籤，那一行不算前一位唱的。
    #[test]
    fn everyone_once_in_a_duet_song() {
        for src in [
            ["【男】一", "【女】二", "【全員】三"],
            ["M：一", "F：二", "【All】三"],
        ] {
            let (d, _) = run(&song(&src));
            let l = &d.tracks[0].lines[2];
            assert_eq!(line_text(l), "三", "{src:?}");
            let who: Vec<SingerKind> = l
                .singers
                .iter()
                .filter_map(|id| d.singers.iter().find(|s| s.id == *id))
                .map(|s| s.kind)
                .collect();
            assert_eq!(who, [SingerKind::All], "{src:?}");
        }
    }

    /// 整首用圓括號標的對唱：兩種以上的標籤就認。
    #[test]
    fn a_whole_song_in_round_brackets() {
        // 只出現一次的（全員）也是標籤，不算前一位唱的
        let (d, _) = run(&song(&["（男）一", "（女）二", "（全員）六"]));
        assert_eq!(line_text(&d.tracks[0].lines[2]), "六");
        assert_eq!(names(&d, 2), ["全員"]);
        let (d, _) = run(&song(&[
            "（男）一",
            "（女）二",
            "（合）三",
            "（男）四",
            "（女）五",
        ]));
        let got: Vec<(String, Vec<String>)> = d.tracks[0]
            .lines
            .iter()
            .enumerate()
            .map(|(i, l)| (line_text(l), names(&d, i)))
            .collect();
        let want = [
            ("一", "男"),
            ("二", "女"),
            ("三", "合"),
            ("四", "男"),
            ("五", "女"),
        ];
        for (g, (text, who)) in got.iter().zip(want) {
            assert_eq!(
                (g.0.as_str(), g.1.as_slice()),
                (text, &[who.to_string()][..])
            );
        }
    }

    /// 圓括號裡的「Both」「合」「All」唱幾句都還是歌詞；和弦也不能替它作證。
    #[test]
    fn round_brackets_and_chords_are_not_evidence() {
        for src in [
            vec!["(Both) one", "(Both) two", "three"],
            vec!["（合）一", "（合）二", "三"],
            vec!["[D] one", "(Both) two", "three"],
            vec!["(All) one", "(All) two", "All, together: we go"],
            vec!["[Am] one", "[Am] two", "(Am) three"],
        ] {
            let (d, _) = run(&song(&src));
            for (l, want) in d.tracks[0].lines.iter().zip(&src) {
                assert_eq!(line_text(l), *want, "{src:?}");
                assert!(l.singers.is_empty(), "{src:?}");
            }
        }
        // 「D：」加上七位以上：展開後超過上限，不是前綴
        let long = "D、甲乙、丙丁、戊己、庚辛、壬癸、子丑、寅卯：一";
        let (d, _) = run(&song(&[long, "二"]));
        assert_eq!(line_text(&d.tracks[0].lines[0]), long);
    }

    /// 演唱者是全員、字裡寫著「誰か：」的行：讀回來會變成另一個人，不能當成全員而不提醒；
    /// 自己加的別名（原文記在前綴）照樣是全員。
    #[test]
    fn a_stranger_is_not_everyone() {
        let mut r = read(
            song(&["【全員】一", "オール：二", "春風：三"]).as_bytes(),
            FormatId::Simple,
            &ReadOptions::default(),
        )
        .expect("讀得出");
        let names: Vec<String> = ["全員", "オール"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        recognize(&mut r.document, &mut Outcome::default(), Some(&names));
        let d = r.document;
        let all = d
            .singers
            .iter()
            .find(|s| s.kind == SingerKind::All)
            .map(|s| s.id)
            .expect("有全員");
        let every = everyone_names(&d);
        let same = |n: &str| same_people(&d, &[all], &[n.to_string()], &every);
        assert!(same("全員") && same("オール") && same("みんな"));
        assert!(!same("誰か") && !same("春風"));
    }

    #[test]
    fn prefix_unit_time_moves_or_is_lost() {
        // 整個拿掉的前綴單位另外存了開始：下一個單位沒有開始就給它，有的話丟掉
        let mut r = read(
            "[00:12.00]<00:12.20>A：<00:12.40>歌\n".as_bytes(),
            FormatId::A2,
            &ReadOptions::default(),
        )
        .expect("讀得出");
        r.document.tracks[0].lines[0].words[1].start = None;
        let mut out = Outcome::default();
        recognize(&mut r.document, &mut out, None);
        let l = &r.document.tracks[0].lines[0];
        assert_eq!(l.words.len(), 1);
        assert_eq!(l.words[0].start, Ms::new(12_200), "給下一個沒有開始的單位");
        let (d, out) = run("[00:12.00]<00:12.20>A：<00:12.40>歌\n");
        assert_eq!(d.tracks[0].lines[0].words[0].start, Ms::new(12_400));
        assert!(out.items.contains(&Item::LostTimes {
            line: d.tracks[0].lines[0].id,
            count: 1
        }));
    }

    #[test]
    fn gender_prefix_continues() {
        let (d, _) = run("[00:01.00]M:a\n[00:02.00]b\n[00:03.00]D:c\n[00:04.00]x\n[00:05.00]F:d\n");
        let ls = &d.tracks[0].lines;
        assert_eq!(names(&d, 1), ["M"]);
        assert_eq!(names(&d, 2), ["M", "F"]);
        assert_eq!(names(&d, 3), ["M", "F"]);
        assert_eq!(names(&d, 4), ["F"]);
        assert_eq!(ls[1].singer_prefix, None);
    }

    #[test]
    fn singer_reading_keeps_the_kana_of_the_name() {
        // 讀音只標在漢字上（「星川」→「ほしかわ」）：演唱者的讀音是整個名字的讀法「ほしかわミオ」，不能少了「ミオ」
        // （寫出的假名行前綴變成「ほしかわ：」，讀回時被當成同時歌詞）
        let (d, _) = run("@Ruby1=星川,ほしかわ\n[00:07.00]星川ミオ：歌<00:09.00>\n");
        assert_eq!(d.singers[0].name, "星川ミオ");
        assert_eq!(d.singers[0].reading.as_deref(), Some("ほしかわミオ"));
        // 兩位：照「・」分開
        let (d, _) = run(
            "@Ruby1=春風,はるかぜ\n@Ruby2=星川,ほしかわ\n[00:07.00]春風リコ・星川ミオ：歌<00:09.00>\n[00:10.00]星川ミオ：声<00:12.00>\n",
        );
        let rs: Vec<_> = d.singers.iter().map(|s| s.reading.as_deref()).collect();
        assert_eq!(rs, vec![Some("はるかぜリコ"), Some("ほしかわミオ")]);
    }

    #[test]
    fn prefix_reading_becomes_singer_reading() {
        // 前綴上的讀音（@Ruby）當演唱者的讀音；「全員」是種類「全員」
        let (d, out) = run("@Ruby1=全員,ぜんいん\n[00:07.00]全員：秋<00:09.00>\n");
        assert_eq!(d.singers.len(), 1);
        assert_eq!(d.singers[0].kind, SingerKind::All);
        assert_eq!(d.singers[0].reading.as_deref(), Some("ぜんいん"));
        assert!(
            d.tracks[0].lines[0]
                .words
                .iter()
                .all(|w| w.readings.is_empty())
        );
        assert!(
            out.items
                .iter()
                .any(|i| matches!(i, Item::SingerReading { .. }))
        );
    }

    #[test]
    fn empty_after_prefix_is_left() {
        let (d, out) = run("[00:01.00]A：\n");
        assert!(out.items.is_empty());
        assert_eq!(d.tracks[0].lines[0].singer_prefix, None);
    }
}
