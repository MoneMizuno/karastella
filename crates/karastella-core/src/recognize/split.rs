//! 自動分軌：算出去處（authoring-conventions §6.2～§6.8）。這裡僅讀取 IR，改 IR 在 `apply`。

use std::collections::{BTreeMap, BTreeSet};

use crate::chars::{self, TextClass};
use crate::formats::read::LineOrigins;
use crate::ir::{Document, Id, Line, LineKind, Ms, TrackRole};
use crate::unicode::HanForm;

use super::align::{self, Aligned, Cand, Target};
use super::ass::{self, AssPlan};

/// 樣式欄的序號從這裡開始（和（文字類別、序號）的欄分開，formats/ass §6 第 4 點）。
const STYLE_BASE: usize = 1000;
use super::info::{END_WORDS, end_key, is_credit};
use super::syllable::{self, Table};
use super::text::{
    line_start, line_text, prefix_chars, prefix_name, same_form, same_line, same_text,
};
use super::{Basis, Doubt, Meter, SkipWhy};

/// 計算量用完了（§6.1：第一輪沒做完就整首不分）。
pub(crate) struct Exhausted;

/// 一條主軌行的資料。
#[derive(Clone, Debug)]
pub(crate) struct Info {
    /// 在主軌的位置。
    pub idx: usize,
    pub id: Id,
    pub start: Ms,
    /// §6.1 的順序：（原檔行號，同一行裡的順序，主軌的位置）。
    pub key: (u32, u32, usize),
    pub text: String,
    pub class: TextClass,
    /// 只有數字（與標點、符號、空白）。
    pub digits: bool,
}

/// 對齊時略過的前綴字數（§6.3：只有一邊有前綴就略過那一邊的）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Skip {
    pub t: usize,
    pub c: usize,
}

/// 假名行掛在哪一行上。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    /// 這一組的主行。
    Main,
    /// 這一組前面的候選行（§6.6 第 16 步）。
    Cand(usize),
    /// 別的行（§6.7 第 9 點）。
    Line(Id),
}

/// 假名行怎麼併。
#[derive(Clone, Debug)]
pub(crate) enum KanaHow {
    /// 照對齊結果（§6.5）。
    Aligned(Aligned, Skip),
    /// 和主行文字相同的行：時間照字的位置對應（§6.7 第 4、9 點）；`timed`＝時間和主行不同。
    Same { timed: bool },
    /// 整行放進 reading_unaligned（§6.6 第 5 步）。
    Unaligned,
}

/// 候選行的去處。
#[derive(Clone, Debug)]
pub(crate) enum Dest {
    Open,
    Kana(Host, KanaHow, Basis),
    /// 進了某一欄（columns 的索引）。
    Column(usize),
    /// 跟著同一組同一個樣式的第一行進那一欄，沒有配對（formats/ass §6 第 4 點）。
    Follow(usize),
    Suggest(&'static str),
    Unclassified(&'static str),
}

impl Dest {
    fn open(&self) -> bool {
        matches!(self, Dest::Open)
    }

    /// 還沒有去處（認不出或只有建議）。
    fn undecided(&self) -> bool {
        matches!(self, Dest::Open | Dest::Suggest(_) | Dest::Unclassified(_))
    }
}

/// 第一輪記下的線索（§6.4）。
#[derive(Clone, Debug)]
pub(crate) struct Clue {
    pub info: usize,
    pub same: bool,
    pub duet: bool,
    /// 時間和主行不同（相同的行才看）。
    pub timed: bool,
    /// 有逐字時間。
    pub word_times: bool,
    /// 分句同步、而且有中間的時間（§6.4 第 3 點的「不算逐字」那一種；§6.7 第 2 點的補缺用）。
    pub synced: bool,
    /// 文字類別（互補合併後可能改成日）。
    pub class: TextClass,
    /// 對主行的對齊。
    pub to_main: Option<(Aligned, Skip)>,
    /// 主行的字面段假名依序出現在 C 裡的個數。
    pub lcs_main: usize,
    /// 對前面候選行的對齊（候選行在組裡的位置）。
    pub to_prev: Vec<(usize, Aligned, Skip)>,
    /// 自己有可讀段（可以當別人的對象 S）。
    pub readable: bool,
    pub dest: Dest,
    /// 第 14 步退出翻譯欄。
    pub exited: bool,
}

/// 同時間行組。
#[derive(Clone, Debug)]
pub(crate) struct Group {
    /// Info 的索引，照 §6.1 的順序；第一個是主行（有主行時）。
    pub lines: Vec<usize>,
    pub skip: Option<SkipWhy>,
    /// 候選行（lines[1..] 的線索）。
    pub cands: Vec<Clue>,
}

impl Group {
    fn counting(&self) -> bool {
        self.skip.is_none()
    }
}

/// 欄的角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Translation,
    Romanization,
}

/// 欄（§6.6 第 7 步）。
#[derive(Clone, Debug)]
pub(crate) struct Column {
    pub class: TextClass,
    pub k: usize,
    pub established: bool,
    pub role: Role,
    pub lang: Option<String>,
    pub maybe_reading: bool,
    /// 第一次出現（§6.1 的順序）。
    pub first: (u32, u32, usize),
}

/// 不參加的行與緊接在它後面、開始相同的行（§6.4 第 7 點）。
#[derive(Clone, Debug)]
pub(crate) struct Follow {
    /// 不參加的行（主軌的位置）。
    pub host: usize,
    /// 後面那一行（Info 的索引）。
    pub next: usize,
    pub aligned: Option<(Aligned, Skip)>,
}

/// 分析的結果。
#[derive(Clone, Debug, Default)]
pub(crate) struct Plan {
    pub infos: Vec<Info>,
    pub groups: Vec<Group>,
    pub columns: Vec<Column>,
    pub follows: Vec<Follow>,
    /// 可能分錯的提示與它的欄（整首沒有欄時 None）。
    pub doubts: Vec<(Doubt, Option<usize>)>,
    /// 主軌歌詞行照 §6.1 的順序：（原檔行號，同一行裡的順序，主軌的位置）。
    pub order: Vec<(u32, u32, usize)>,
    /// 雙行檔。
    pub dual: bool,
    /// 主軌在 tracks 的位置。
    pub main: usize,
    /// 被不參加的行吸收的主行（§6.7 第 9 點 (b)）。
    pub absorbed_mains: Vec<AbsorbedMain>,
    /// ASS：以樣式為單位（formats/ass §6）。
    pub ass: Option<AssPlan>,
    /// ASS：沒有組的樣式行要搬去的欄（Info 的索引, 欄）。
    pub orphan_cols: Vec<(usize, usize)>,
    /// 照位置補判、不在任何一組裡的行（§6.20）：（行, 欄, 配對到的行）。
    pub paired_fills: Vec<(Id, usize, Id)>,
}

impl Plan {
    /// 有真正去處（併進讀音、進欄）的行。
    pub(crate) fn real_destinations(&self) -> BTreeSet<Id> {
        self.groups
            .iter()
            .flat_map(|g| g.cands.iter())
            .filter(|c| matches!(c.dest, Dest::Kana(..) | Dest::Column(_)))
            .map(|c| self.infos[c.info].id)
            .collect()
    }
}

// ── 建對齊的輸入

/// 照行建 T：略過前 `skip` 個字；回傳每個字對應的（單位，單位裡的位置）。
pub(crate) fn build_target(l: &Line, skip: usize) -> (Target, Vec<(usize, usize)>) {
    let mut units: Vec<String> = Vec::new();
    let mut values: Vec<Option<Ms>> = Vec::new();
    let mut map = Vec::new();
    let mut pos = 0usize;
    for (wi, w) in l.words.iter().enumerate() {
        let mut s = String::new();
        for (k, ch) in w.text.chars().enumerate() {
            if pos >= skip {
                s.push(ch);
                map.push((wi, k));
            }
            pos += 1;
        }
        if !s.is_empty() {
            units.push(s);
            values.push(if wi == 0 {
                w.start.or(l.start)
            } else {
                w.start
            });
        }
    }
    let refs: Vec<&str> = units.iter().map(String::as_str).collect();
    (align::target(&refs, &values), map)
}

/// C 的開始標籤：單位的開始（純量值位置，略過前 `skip` 個字；前綴裡的不算）。
pub(crate) fn cand_tags(l: &Line, skip: usize) -> Vec<(usize, Ms)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    for w in &l.words {
        if let Some(s) = w.start
            && pos >= skip
        {
            out.push((pos - skip, s));
        }
        pos += w.text.chars().count();
    }
    out
}

/// 照行建 C。
pub(crate) fn build_cand(l: &Line, skip: usize) -> Cand {
    let text: String = line_text(l).chars().skip(skip).collect();
    align::cand(&text, &cand_tags(l, skip))
}

pub(crate) fn skips(t: &str, c: &str) -> Skip {
    let (tp, cp) = (prefix_chars(t), prefix_chars(c));
    if tp > 0 && cp > 0 {
        Skip::default()
    } else {
        Skip { t: tp, c: cp }
    }
}

/// 對齊一對行；計算量一對超過上限當作對不上，總量用完回 Exhausted。
fn align_pair(t: &Line, c: &Line, meter: &mut Meter) -> Result<Option<(Aligned, Skip)>, Exhausted> {
    let sk = skips(&line_text(t), &line_text(c));
    let (tt, _) = build_target(t, sk.t);
    let cc = build_cand(c, sk.c);
    if !meter.charge(tt.len(), cc.len()) {
        return if meter.exhausted() {
            Err(Exhausted)
        } else {
            Ok(None)
        };
    }
    Ok(align::align(&tt, &cc, meter.work_cap()).map(|a| (a, sk)))
}

/// 部分對齊一對行（[`align::align_partial`]）；計算量照 [`align_pair`]。
fn align_pair_partial(
    t: &Line,
    c: &Line,
    meter: &mut Meter,
) -> Result<Option<(Aligned, Skip)>, Exhausted> {
    let sk = skips(&line_text(t), &line_text(c));
    let (tt, _) = build_target(t, sk.t);
    let cc = build_cand(c, sk.c);
    if !meter.charge(tt.len(), cc.len()) {
        return if meter.exhausted() {
            Err(Exhausted)
        } else {
            Ok(None)
        };
    }
    Ok(align::align_partial(&tt, &cc, meter.work_cap()).map(|a| (a, sk)))
}

/// 有中間的時間（§6.4 第 3 點的前半；後半見 [`phrase_synced`]）。
fn word_times(l: &Line) -> bool {
    l.words.iter().any(|w| w.end.is_some())
        || l.words
            .iter()
            .enumerate()
            .any(|(k, w)| w.start.is_some() && !(k == 0 && w.start == l.start))
}

/// 分句同步（§6.4 第 3 點）：C 的單位開始與明寫結束
/// （第一個單位的開始和行頭同值的不看）都和 M 的某個時間同值——行頭、單位的開始或結束、行尾。
fn phrase_synced(m: &Line, c: &Line) -> bool {
    let mut set: BTreeSet<Ms> = BTreeSet::new();
    set.extend(m.start);
    set.extend(m.end);
    for w in &m.words {
        set.extend(w.start);
        set.extend(w.end);
    }
    c.words.iter().enumerate().all(|(k, w)| {
        w.end.is_none_or(|e| set.contains(&e))
            && w.start
                .is_none_or(|s| (k == 0 && Some(s) == c.start) || set.contains(&s))
    })
}

/// 時間和主行不同（§6.4 第 2 點；兩行文字相同，位置照字一一對應）。
pub(crate) fn timed_diff(m: &Line, c: &Line) -> bool {
    let (mt, ct) = (line_text(m), line_text(c));
    let (mp, cp) = (prefix_chars(&mt), prefix_chars(&ct));
    let mf = same_form(&mt.chars().skip(mp).collect::<String>());
    let cf = same_form(&ct.chars().skip(cp).collect::<String>());
    // 原文位置 → 寫法的位置（被合併掉的空白算到下一個字）
    let to_norm = |form: &[(char, usize)], skip: usize, p: usize| -> usize {
        let q = p.saturating_sub(skip);
        form.iter().position(|x| x.1 >= q).unwrap_or(form.len())
    };
    // M 的錨點與明寫的結束
    let mut anchors: BTreeMap<usize, Vec<Ms>> = BTreeMap::new();
    let mut ends: BTreeSet<(usize, Ms)> = BTreeSet::new();
    if let Some(s) = m.start {
        anchors.entry(0).or_default().push(s);
    }
    let mut pos = 0usize;
    for w in &m.words {
        let n = w.text.chars().count();
        if let Some(s) = w.start
            && pos >= mp
        {
            anchors.entry(to_norm(&mf, mp, pos)).or_default().push(s);
        }
        if let Some(e) = w.end
            && pos + n >= mp
        {
            ends.insert((to_norm(&mf, mp, pos + n), e));
        }
        pos += n;
    }
    if let Some(e) = m.end {
        anchors.entry(mf.len()).or_default().push(e);
    }
    let differs = |np: usize, v: Ms| {
        !(anchors.get(&np).is_some_and(|a| a.contains(&v)) || ends.contains(&(np, v)))
    };
    let mut pos = 0usize;
    for w in &c.words {
        let n = w.text.chars().count();
        if let Some(s) = w.start
            && pos >= cp
            && differs(to_norm(&cf, cp, pos), s)
        {
            return true;
        }
        if let Some(e) = w.end
            && pos + n >= cp
            && differs(to_norm(&cf, cp, pos + n), e)
        {
            return true;
        }
        pos += n;
    }
    c.end.is_some_and(|e| differs(cf.len(), e))
}

/// 一行有沒有諺文、有沒有假名。
fn has_hangul_kana(text: &str) -> (bool, bool) {
    let ks = chars::classes(text);
    (
        ks.contains(&chars::Class::Letter(chars::Letter::Hangul)),
        ks.contains(&chars::Class::Letter(chars::Letter::Kana)),
    )
}

/// §6.5 的表：這次對齊認不認得成假名行，回傳強弱。
pub(crate) fn meets(t: &Target, a: &Aligned, jp: bool, dual: bool) -> Option<Basis> {
    let c = a.c && jp;
    let strength = |a: bool, b: bool, c: bool| {
        if a && b {
            Basis::AAndB
        } else if a || b {
            Basis::AOrB
        } else if c {
            Basis::C
        } else {
            Basis::DualOnly
        }
    };
    if t.has_literal_kana() {
        if a.a || a.b || c || dual {
            return Some(strength(a.a, a.b, c));
        }
        None
    } else if t.has_han() && jp {
        if c && (a.b || dual) {
            return Some(if a.b {
                strength(false, true, true)
            } else {
                Basis::DualOnly
            });
        }
        None
    } else {
        a.b.then(|| strength(a.a, true, c))
    }
}

/// 語言（§6.8）：漢 → 繁簡證據（和桌面歌詞的中日判定共用，`fontrun::han_majority`）。
fn han_lang(texts: &[&str]) -> &'static str {
    match crate::fontrun::han_majority(texts.iter().copied()) {
        Some(HanForm::Traditional) => "zh-Hant",
        Some(HanForm::Simplified) => "zh-Hans",
        None => "zh",
    }
}

/// 一條軌（或欄）的語言（§6.8）。`texts` 已去掉和原文行相同的行。
pub(crate) fn lang_of(class: TextClass, texts: &[&str]) -> Option<String> {
    match class {
        TextClass::Ja => Some("ja".into()),
        TextClass::Ko => Some("ko".into()),
        TextClass::Zh => Some(han_lang(texts).into()),
        TextClass::Latin => {
            let words: Vec<String> = texts.iter().flat_map(|t| syllable::words(t)).collect();
            let common = words.iter().filter(|w| syllable::common_english(w)).count();
            (!words.is_empty() && common * 10 >= words.len() * 3).then(|| "en".into())
        }
        _ => None,
    }
}

fn table_for(class: TextClass) -> Option<Table> {
    match class {
        TextClass::Ja => Some(Table::Ja),
        TextClass::Zh => Some(Table::Zh),
        TextClass::Ko => Some(Table::Ko),
        _ => None,
    }
}

fn fold_words(text: &str) -> BTreeSet<String> {
    syllable::words(text)
        .iter()
        .map(|w| syllable::fold(w))
        .collect()
}

/// 至少 3 組、而且佔計數的組的三成以上。
fn enough(n: usize, counting: usize) -> bool {
    n >= 3 && n * 10 >= counting * 3
}

/// 分析整首。
#[allow(clippy::too_many_lines)]
pub(crate) fn analyze(
    doc: &Document,
    origins: &LineOrigins,
    pre: &BTreeSet<(TextClass, usize)>,
    meter: &mut Meter,
) -> Result<Option<Plan>, Exhausted> {
    let Some(main) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) else {
        return Ok(None);
    };
    let lines = &doc.tracks[main].lines;
    let key_of = |idx: usize, id: Id| {
        let (a, b) = origins.order.get(&id).copied().unwrap_or((u32::MAX, 0));
        (a, b, idx)
    };
    // §6.2 參加的行
    let mut infos: Vec<Info> = Vec::new();
    let mut nonpart: Vec<usize> = Vec::new();
    for (idx, l) in lines.iter().enumerate() {
        if l.kind != LineKind::Lyric || l.words.is_empty() {
            continue;
        }
        let Some(start) = line_start(l) else { continue };
        let text = line_text(l);
        // 資訊行裡沒有標籤的（曲名、演唱者、作品的整句）照樣參加：它們的翻譯行、假名行才配得到
        if is_credit(&text) {
            nonpart.push(idx);
            continue;
        }
        let body: String = text.chars().skip(prefix_chars(&text)).collect();
        let (class, digits) = chars::text_class(&body);
        infos.push(Info {
            idx,
            id: l.id,
            start,
            key: key_of(idx, l.id),
            text,
            class,
            digits,
        });
    }
    // 開始相同的成一組，組裡照 §6.1 的順序；ASS 以樣式為單位（formats/ass §6）
    let ass_mode = doc.source.as_ref().is_some_and(|s| s.format == "ass");
    let mut ass_plan: Option<AssPlan> = None;
    let mut groups: Vec<Group> = if ass_mode {
        let (gs, ap) = ass::main_groups(&infos, lines, &word_times);
        ass_plan = Some(ap);
        gs.into_iter()
            .map(|v| Group {
                lines: v,
                skip: None,
                cands: Vec::new(),
            })
            .collect()
    } else {
        let mut by_start: BTreeMap<Ms, Vec<usize>> = BTreeMap::new();
        for (k, i) in infos.iter().enumerate() {
            by_start.entry(i.start).or_default().push(k);
        }
        let mut gs: Vec<Group> = by_start
            .into_values()
            .map(|mut v| {
                v.sort_by_key(|&k| infos[k].key);
                Group {
                    lines: v,
                    skip: None,
                    cands: Vec::new(),
                }
            })
            .collect();
        gs.sort_by_key(|g| infos[g.lines[0]].key);
        gs
    };
    // 太大的組、第一行是中性（ASS：在其他樣式的行加入之前判斷）
    let participating: usize = groups.iter().map(|g| g.lines.len()).sum();
    let mut sizes: Vec<usize> = groups.iter().map(|g| g.lines.len()).collect();
    sizes.sort_unstable();
    let median2 = if sizes.is_empty() {
        0
    } else if sizes.len() % 2 == 1 {
        sizes[sizes.len() / 2] * 2
    } else {
        sizes[sizes.len() / 2 - 1] + sizes[sizes.len() / 2]
    };
    for g in &mut groups {
        let n = g.lines.len();
        if n > 16 || (n > 4 && n * 2 > participating) || (n > median2 && n > 8) {
            g.skip = Some(SkipWhy::TooBig);
            continue;
        }
        let first = &infos[g.lines[0]];
        if first.class == TextClass::Neutral && !first.digits {
            g.skip = Some(
                if n == 1
                    || g.lines
                        .iter()
                        .all(|&k| infos[k].class == TextClass::Neutral && !infos[k].digits)
                {
                    SkipWhy::AllNeutral
                } else {
                    SkipWhy::NeutralFirst
                },
            );
        }
    }
    // ASS：其他樣式的行照重疊配到主行
    if let Some(ap) = &mut ass_plan {
        let gl: Vec<Vec<usize>> = groups.iter().map(|g| g.lines.clone()).collect();
        let excl: Vec<bool> = groups.iter().map(|g| g.skip.is_some()).collect();
        let extra = ass::attach(ap, &infos, lines, &gl, &excl);
        for (g, e) in groups.iter_mut().zip(extra) {
            g.lines.extend(e);
        }
    }
    // ── 第一輪（§6.4）
    for g in &mut groups {
        if g.skip.is_some() {
            continue;
        }
        let m = &lines[infos[g.lines[0]].idx];
        let m_text = &infos[g.lines[0]].text;
        let mut cands: Vec<Clue> = Vec::new();
        for &k in &g.lines[1..] {
            let ci = &infos[k];
            let c = &lines[ci.idx];
            let (mp, cp) = (prefix_chars(m_text), prefix_chars(&ci.text));
            let m_body: String = m_text.chars().skip(mp).collect();
            let c_body: String = ci.text.chars().skip(cp).collect();
            let (mut same, mut duet) = (false, false);
            if same_text(&m_body, &c_body) {
                let m_pre: String = m_text.chars().take(mp).collect();
                let c_pre: String = ci.text.chars().take(cp).collect();
                let (mn, cn) = (prefix_name(&m_pre), prefix_name(&c_pre));
                if mp > 0 && cp > 0 && !same_text(mn, cn) {
                    // C 的前綴全是假名、當 M 前綴的讀音對得上而且 (c) 成立 → 一般候選行
                    let all_kana = chars::classes(cn)
                        .iter()
                        .all(|x| *x == chars::Class::Letter(chars::Letter::Kana));
                    let reading = all_kana && {
                        let t = align::target(&[mn], &[None]);
                        let cc = align::cand(cn, &[]);
                        meter.charge(t.len(), cc.len())
                            && align::align(&t, &cc, meter.work_cap()).is_some_and(|a| a.c)
                    };
                    if meter.exhausted() {
                        return Err(Exhausted);
                    }
                    duet = !reading;
                } else {
                    same = true;
                }
            }
            // ASS：文字相同而 Name 不同，算對唱（formats/ass §6 第 5 點）
            if ass_mode && same && c.singers != m.singers {
                same = false;
                duet = true;
            }
            let timed = same && timed_diff(m, c);
            let (hangul, kana) = has_hangul_kana(&ci.text);
            let mut clue = Clue {
                info: k,
                same,
                duet,
                timed,
                word_times: word_times(c) && !phrase_synced(m, c),
                synced: word_times(c) && phrase_synced(m, c),
                class: ci.class,
                to_main: None,
                lcs_main: 0,
                to_prev: Vec::new(),
                readable: false,
                dest: Dest::Open,
                exited: false,
            };
            let sk = skips(m_text, &ci.text);
            let (cand_t, _) = build_target(c, 0);
            clue.readable = cand_t.has_readable();
            if kana && !hangul && !same && !duet {
                clue.to_main = align_pair(m, c, meter)?;
                let (mt, _) = build_target(m, sk.t);
                let cc = build_cand(c, sk.c);
                if meter.charge(mt.literal_kana().len(), cc.kana().len()) {
                    clue.lcs_main = align::lcs(&mt.literal_kana(), &cc.kana());
                } else if meter.exhausted() {
                    return Err(Exhausted);
                }
                for (pi, prev) in cands.iter().enumerate() {
                    if prev.readable && !prev.same && !prev.duet {
                        let s = &lines[infos[prev.info].idx];
                        if let Some(r) = align_pair(s, c, meter)? {
                            clue.to_prev.push((pi, r.0, r.1));
                        }
                    }
                }
            }
            cands.push(clue);
        }
        g.cands = cands;
    }
    // 不參加的行後面的行（§6.4 第 7 點）
    let mut order: Vec<(u32, u32, usize)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == LineKind::Lyric)
        .map(|(i, l)| key_of(i, l.id))
        .collect();
    order.sort_unstable();
    let mut follows = Vec::new();
    let pos_of: BTreeMap<(u32, u32, usize), usize> =
        order.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    let idx_info: BTreeMap<usize, usize> =
        infos.iter().enumerate().map(|(k, i)| (i.idx, k)).collect();
    for &p in &nonpart {
        let pk = key_of(p, lines[p].id);
        let Some(&pos) = pos_of.get(&pk) else {
            continue;
        };
        let Some(next) = order.get(pos + 1).map(|x| x.2) else {
            continue;
        };
        let Some(&ni) = idx_info.get(&next) else {
            continue;
        };
        if line_start(&lines[p]) != Some(infos[ni].start) {
            continue;
        }
        let aligned = align_pair(&lines[p], &lines[next], meter)?;
        follows.push(Follow {
            host: p,
            next: ni,
            aligned,
        });
    }
    let mut plan = Plan {
        infos,
        groups,
        columns: Vec::new(),
        follows,
        doubts: Vec::new(),
        dual: false,
        main,
        absorbed_mains: Vec::new(),
        order,
        ass: ass_plan,
        orphan_cols: Vec::new(),
        paired_fills: Vec::new(),
    };
    second_round(&mut plan, lines, pre, meter)?;
    Ok(Some(plan))
}

/// 第二輪（§6.6）與去處（§6.7）。
#[allow(clippy::too_many_lines, clippy::needless_range_loop)]
fn second_round(
    p: &mut Plan,
    lines: &[Line],
    pre: &BTreeSet<(TextClass, usize)>,
    meter: &mut Meter,
) -> Result<(), Exhausted> {
    let counting = p.groups.iter().filter(|g| g.counting()).count();
    // 1. 日文為主
    let jp_main = p
        .groups
        .iter()
        .filter(|g| g.counting() && p.infos[g.lines[0]].class == TextClass::Ja)
        .count();
    let jp = jp_main * 2 > counting;
    let infos = p.infos.clone();
    let target_of = |k: usize, skip: usize| build_target(&lines[infos[k].idx], skip).0;
    // 2. 主行的假名行（雙行檔的條件先不算）
    let pick_main = |g: &mut Group, dual: bool| {
        let mt_line = g.lines[0];
        let mut best: Option<(usize, Basis)> = None;
        for (ci, c) in g.cands.iter().enumerate() {
            if !c.dest.open() {
                continue;
            }
            if let Some((a, sk)) = &c.to_main
                && let Some(b) = meets(&target_of(mt_line, sk.t), a, jp, dual)
                && best.is_none_or(|x| b > x.1)
            {
                best = Some((ci, b));
            }
        }
        if let Some((ci, b)) = best {
            let (a, sk) = g.cands[ci]
                .to_main
                .clone()
                .unwrap_or_else(|| unreachable!());
            g.cands[ci].dest = Dest::Kana(Host::Main, KanaHow::Aligned(a, sk), b);
        }
    };
    let has_main_kana = |g: &Group| {
        g.cands
            .iter()
            .any(|c| matches!(c.dest, Dest::Kana(Host::Main, ..)))
    };
    for g in p.groups.iter_mut().filter(|g| g.counting()) {
        pick_main(g, false);
    }
    // 3. 雙行檔
    let kept = p
        .groups
        .iter()
        .filter(|g| g.counting() && has_main_kana(g))
        .count();
    let dual = enough(kept, counting);
    p.dual = dual;
    if dual {
        // 4. 補認
        for g in p.groups.iter_mut().filter(|g| g.counting()) {
            if !has_main_kana(g) {
                pick_main(g, true);
            }
        }
        // 5. 對不齊的整行假名
        for g in p.groups.iter_mut().filter(|g| g.counting()) {
            if has_main_kana(g) {
                continue;
            }
            let m_text = &infos[g.lines[0]].text;
            let pick = g.cands.iter().position(|c| {
                // 分母（M 的字面段假名數）和第一輪記下的個數用同一種前綴略過
                let sk = skips(m_text, &infos[c.info].text);
                let mt = target_of(g.lines[0], sk.t);
                let lit = mt.literal_kana().len();
                c.dest.open()
                    && !c.same
                    && !c.duet
                    && mt.has_readable()
                    && lit >= 2
                    && !build_target(&lines[infos[c.info].idx], 0).0.has_han()
                    && c.lcs_main * 2 >= lit
            });
            if let Some(ci) = pick {
                // 先試部分對齊（對得上的照常標、只有對不上的那一段不標）；不成立才整行放進
                // reading_unaligned
                let how = match align_pair_partial(
                    &lines[infos[g.lines[0]].idx],
                    &lines[infos[g.cands[ci].info].idx],
                    meter,
                )? {
                    Some((al, sk)) => KanaHow::Aligned(al, sk),
                    None => KanaHow::Unaligned,
                };
                g.cands[ci].dest = Dest::Kana(Host::Main, how, Basis::DualOnly);
            }
        }
    }
    // 6.～7. 明確的候選行歸欄
    let mut cols: BTreeMap<(TextClass, usize), Vec<(usize, usize)>> = BTreeMap::new();
    let mut first_seen: BTreeMap<(TextClass, usize), (u32, u32, usize)> = BTreeMap::new();
    let mut ordinal: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let style_line = |info: usize, p: &Plan| {
        p.ass
            .as_ref()
            .is_some_and(|a| a.style_lines.contains(&info))
    };
    for (gi, g) in p.groups.iter().enumerate().filter(|(_, g)| g.counting()) {
        let mclass = infos[g.lines[0]].class;
        let mut seen: BTreeMap<TextClass, usize> = BTreeMap::new();
        for (ci, c) in g.cands.iter().enumerate() {
            if c.dest.open()
                && !c.same
                && !c.duet
                && c.class != mclass
                && c.class != TextClass::Neutral
                && !style_line(c.info, p)
            {
                let k = seen.entry(c.class).or_insert(0);
                *k += 1;
                cols.entry((c.class, *k)).or_default().push((gi, ci));
                ordinal.insert((gi, ci), *k);
                let key = infos[c.info].key;
                first_seen
                    .entry((c.class, *k))
                    .and_modify(|x| *x = (*x).min(key))
                    .or_insert(key);
            }
        }
    }
    // ASS：主樣式群以外的樣式一個樣式一欄；同類樣式的行建議改成同時歌詞軌；互補的樣式合併
    let mut style_key: BTreeMap<String, usize> = BTreeMap::new();
    let mut followers: Vec<((usize, usize), (usize, usize))> = Vec::new();
    if let Some(ap) = p.ass.clone() {
        let p_class = ap.p_class.unwrap_or(TextClass::Neutral);
        // 每個樣式：每一組的第一行（帶頭）與其餘
        let mut lead: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
        let mut first: BTreeMap<String, (u32, u32, usize)> = BTreeMap::new();
        for gi in 0..p.groups.len() {
            if !p.groups[gi].counting() {
                continue;
            }
            let mut seen_style: BTreeMap<String, (usize, usize)> = BTreeMap::new();
            for ci in 0..p.groups[gi].cands.len() {
                let c = &p.groups[gi].cands[ci];
                if !ap.style_lines.contains(&c.info) || !c.dest.open() || c.same || c.duet {
                    continue;
                }
                let st = ap.style_of[c.info].clone();
                if ap.style_class.get(&st).copied() == Some(p_class) {
                    p.groups[gi].cands[ci].dest = Dest::Suggest("same_class");
                    continue;
                }
                match seen_style.get(&st) {
                    Some(&leader) => followers.push(((gi, ci), leader)),
                    None => {
                        seen_style.insert(st.clone(), (gi, ci));
                        lead.entry(st.clone()).or_default().push((gi, ci));
                        let key = infos[c.info].key;
                        first
                            .entry(st)
                            .and_modify(|x| *x = (*x).min(key))
                            .or_insert(key);
                    }
                }
            }
        }
        // 互補的樣式合併：文字類別相同、從來不在同一組出現
        let mut merged: Vec<(TextClass, Vec<String>, BTreeSet<usize>)> = Vec::new();
        let mut styles: Vec<String> = lead.keys().cloned().collect();
        styles.sort_by_key(|s| first[s]);
        for st in styles {
            let class = ap.style_class[&st];
            let gs: BTreeSet<usize> = lead[&st].iter().map(|x| x.0).collect();
            match merged
                .iter_mut()
                .find(|m| m.0 == class && m.2.is_disjoint(&gs))
            {
                Some(m) => {
                    m.1.push(st);
                    m.2.extend(gs);
                }
                None => merged.push((class, vec![st], gs)),
            }
        }
        for (i, (class, sts, _)) in merged.into_iter().enumerate() {
            let k = STYLE_BASE + i;
            for st in sts {
                style_key.insert(st.clone(), k);
                cols.entry((class, k))
                    .or_default()
                    .extend(lead[&st].iter().copied());
                let f = first[&st];
                first_seen
                    .entry((class, k))
                    .and_modify(|x| *x = (*x).min(f))
                    .or_insert(f);
            }
        }
        for v in cols.values_mut() {
            v.sort_unstable();
        }
    }
    // 8. 欄成立
    let groups_in = |v: &[(usize, usize)]| v.iter().map(|x| x.0).collect::<BTreeSet<_>>().len();
    // 已有的翻譯、羅馬字軌（依慣例辨識）：那幾欄當作成立，主軌上有它的候選行就分過去
    let mut est: BTreeSet<(TextClass, usize)> = cols
        .iter()
        .filter(|(k, v)| enough(groups_in(v), counting) || pre.contains(k))
        .map(|(k, _)| *k)
        .collect();
    // 9. 互補的欄合併：（漢, k）併進（日, k）
    let zh_keys: Vec<usize> = cols
        .keys()
        .filter(|k| k.0 == TextClass::Zh && k.1 < STYLE_BASE)
        .map(|k| k.1)
        .collect();
    for k in zh_keys {
        if est.contains(&(TextClass::Zh, k)) {
            continue;
        }
        let zh = cols.get(&(TextClass::Zh, k)).cloned().unwrap_or_default();
        let ja = cols.get(&(TextClass::Ja, k)).cloned().unwrap_or_default();
        let zg: BTreeSet<usize> = zh.iter().map(|x| x.0).collect();
        let jg: BTreeSet<usize> = ja.iter().map(|x| x.0).collect();
        if zg.is_disjoint(&jg) && enough(zg.len() + jg.len(), counting) {
            for &(gi, ci) in &zh {
                p.groups[gi].cands[ci].class = TextClass::Ja;
            }
            let fz = first_seen.remove(&(TextClass::Zh, k));
            if let Some(fz) = fz {
                first_seen
                    .entry((TextClass::Ja, k))
                    .and_modify(|x| *x = (*x).min(fz))
                    .or_insert(fz);
            }
            cols.remove(&(TextClass::Zh, k));
            cols.entry((TextClass::Ja, k)).or_default().extend(zh);
            est.insert((TextClass::Ja, k));
        }
    }
    // 欄的資料
    let mut columns: Vec<Column> = est
        .iter()
        .map(|&(class, k)| Column {
            class,
            k,
            established: true,
            role: Role::Translation,
            lang: None,
            maybe_reading: false,
            first: first_seen
                .get(&(class, k))
                .copied()
                .unwrap_or((u32::MAX, 0, 0)),
        })
        .collect();
    let col_of = |class: TextClass, k: usize, columns: &[Column]| {
        columns.iter().position(|c| c.class == class && c.k == k)
    };
    // 10. 完整的組：這一類的明確候選行數＝這一類成立的欄數
    let est_of = |class: TextClass, columns: &[Column]| -> Vec<usize> {
        let mut v: Vec<usize> = columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.class == class && c.established && c.k < STYLE_BASE)
            .map(|(i, _)| i)
            .collect();
        v.sort_by_key(|&i| columns[i].k);
        v
    };
    let explicit = |g: &Group, ci: usize, ordinal: &BTreeMap<(usize, usize), usize>, gi: usize| {
        ordinal.contains_key(&(gi, ci)) && g.cands[ci].dest.open()
    };
    let mut complete: BTreeSet<(usize, TextClass)> = BTreeSet::new();
    let mut assign: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (gi, g) in p.groups.iter().enumerate().filter(|(_, g)| g.counting()) {
        let classes: BTreeSet<TextClass> = (0..g.cands.len())
            .filter(|&ci| explicit(g, ci, &ordinal, gi))
            .map(|ci| g.cands[ci].class)
            .collect();
        for class in classes {
            let mine: Vec<usize> = (0..g.cands.len())
                .filter(|&ci| explicit(g, ci, &ordinal, gi) && g.cands[ci].class == class)
                .collect();
            let cs = est_of(class, &columns);
            if mine.len() == cs.len() {
                complete.insert((gi, class));
                for (ci, col) in mine.into_iter().zip(cs) {
                    assign.insert((gi, ci), col);
                }
            }
        }
    }
    // ASS：樣式欄的行直接進欄（一個樣式一欄，不用第 10、13 步）
    for (col, c) in columns.iter().enumerate() {
        if c.k >= STYLE_BASE {
            for &(gi, ci) in cols.get(&(c.class, c.k)).map_or(&[][..], Vec::as_slice) {
                if p.groups[gi].cands[ci].dest.open() {
                    assign.insert((gi, ci), col);
                }
            }
        }
    }
    // 11. 拉丁欄的角色
    for col in 0..columns.len() {
        if columns[col].class != TextClass::Latin {
            continue;
        }
        let mut words = Vec::new();
        let mut mclasses: BTreeMap<TextClass, usize> = BTreeMap::new();
        for (&(gi, ci), &c) in &assign {
            if c != col {
                continue;
            }
            let g = &p.groups[gi];
            let mw = fold_words(&infos[g.lines[0]].text);
            *mclasses.entry(infos[g.lines[0]].class).or_insert(0) += 1;
            words.extend(
                syllable::words(&infos[g.cands[ci].info].text)
                    .into_iter()
                    .filter(|w| !mw.contains(&syllable::fold(w))),
            );
        }
        let pick = [TextClass::Ja, TextClass::Zh, TextClass::Ko]
            .into_iter()
            .max_by_key(|c| (mclasses.get(c).copied().unwrap_or(0), std::cmp::Reverse(*c)))
            .filter(|c| {
                let n = mclasses.get(c).copied().unwrap_or(0);
                n > 0 && mclasses.values().all(|&x| x <= n)
            });
        if let Some(table) = pick.and_then(table_for) {
            let fit = words.iter().filter(|w| syllable::fits(w, table)).count();
            if words.len() >= 10 && fit * 10 >= words.len() * 8 {
                columns[col].role = Role::Romanization;
            }
        }
    }
    // 12. 欄的語言（只用完整的組）
    for col in 0..columns.len() {
        if columns[col].role == Role::Romanization {
            continue;
        }
        let texts: Vec<&str> = assign
            .iter()
            .filter(|(_, c)| **c == col)
            .map(|(&(gi, ci), _)| infos[p.groups[gi].cands[ci].info].text.as_str())
            .collect();
        columns[col].lang = lang_of(columns[col].class, &texts);
    }
    // 13. 不完整的組：逐行的線索
    let clue_cols = |gi: usize, ci: usize, p: &Plan, columns: &[Column]| -> Vec<usize> {
        let g = &p.groups[gi];
        let c = &g.cands[ci];
        let text = &infos[c.info].text;
        let cs = est_of(c.class, columns);
        match c.class {
            TextClass::Latin => {
                let mw = fold_words(&infos[g.lines[0]].text);
                let rest: Vec<String> = syllable::words(text)
                    .into_iter()
                    .filter(|w| !mw.contains(&syllable::fold(w)))
                    .collect();
                let Some(table) = table_for(infos[g.lines[0]].class) else {
                    return Vec::new();
                };
                if rest.is_empty() {
                    return Vec::new();
                }
                let fit = rest.iter().filter(|w| syllable::fits(w, table)).count();
                let role = if fit * 10 >= rest.len() * 8 {
                    Role::Romanization
                } else {
                    Role::Translation
                };
                cs.into_iter()
                    .filter(|&x| columns[x].role == role)
                    .collect()
            }
            TextClass::Zh => {
                let lang = han_lang(&[text.as_str()]);
                cs.into_iter()
                    .filter(|&x| columns[x].lang.as_deref() == Some(lang))
                    .collect()
            }
            _ => Vec::new(),
        }
    };
    for gi in 0..p.groups.len() {
        if !p.groups[gi].counting() {
            continue;
        }
        let classes: BTreeSet<TextClass> = (0..p.groups[gi].cands.len())
            .filter(|&ci| explicit(&p.groups[gi], ci, &ordinal, gi))
            .map(|ci| p.groups[gi].cands[ci].class)
            .collect();
        for class in classes {
            if complete.contains(&(gi, class)) {
                continue;
            }
            let mine: Vec<usize> = (0..p.groups[gi].cands.len())
                .filter(|&ci| {
                    explicit(&p.groups[gi], ci, &ordinal, gi)
                        && p.groups[gi].cands[ci].class == class
                })
                .collect();
            let picks: Vec<(usize, Vec<usize>)> = mine
                .iter()
                .map(|&ci| (ci, clue_cols(gi, ci, p, &columns)))
                .collect();
            for (ci, cs) in &picks {
                if let [col] = cs.as_slice() {
                    let others = picks
                        .iter()
                        .filter(|(o, ocs)| o != ci && ocs.contains(col))
                        .count();
                    if others == 0 {
                        assign.insert((gi, *ci), *col);
                    }
                }
            }
        }
    }
    // 14. 有逐字時間的行退出翻譯欄
    for (&(gi, ci), &col) in &assign {
        if columns[col].role == Role::Translation && p.groups[gi].cands[ci].word_times {
            p.groups[gi].cands[ci].exited = true;
        }
    }
    let exited_cols: BTreeSet<usize> = assign
        .iter()
        .filter(|(k, _)| p.groups[k.0].cands[k.1].exited)
        .map(|(_, c)| *c)
        .collect();
    assign.retain(|&(gi, ci), _| !p.groups[gi].cands[ci].exited);
    for col in exited_cols {
        let key = (columns[col].class, columns[col].k);
        let n = cols.get(&key).map_or(0, |v| {
            v.iter()
                .filter(|x| !p.groups[x.0].cands[x.1].exited)
                .map(|x| x.0)
                .collect::<BTreeSet<_>>()
                .len()
        });
        if !enough(n, counting) {
            columns[col].established = false;
        }
    }
    assign.retain(|_, col| columns[*col].established);
    for (&(gi, ci), &col) in &assign {
        p.groups[gi].cands[ci].dest = Dest::Column(col);
    }
    // 欄的順序：行數多的在前，平手照第一次出現的先後
    let count_of = |col: usize, p: &Plan| {
        p.groups
            .iter()
            .flat_map(|g| g.cands.iter())
            .filter(|c| matches!(c.dest, Dest::Column(x) if x == col))
            .count()
    };
    // 15. 連相同的假名行也寫
    let mut same_fold = false;
    if dual {
        let tr: Vec<usize> = (0..columns.len())
            .filter(|&c| columns[c].established && columns[c].role == Role::Translation)
            .collect();
        let mut n = 0usize;
        let mut with = 0usize;
        for g in p.groups.iter().filter(|g| g.counting()) {
            if target_of(g.lines[0], 0).has_readable() {
                continue;
            }
            if !tr.iter().all(|&col| {
                g.cands
                    .iter()
                    .any(|c| matches!(c.dest, Dest::Column(x) if x == col))
            }) {
                continue;
            }
            n += 1;
            if g.cands.iter().any(|c| c.same && !c.timed) {
                with += 1;
            }
        }
        same_fold = n >= 3 && with * 2 > n;
    }
    // 16. 同時唱的行的假名行
    for g in p.groups.iter_mut().filter(|g| g.counting()) {
        let mut chose: Vec<(usize, usize, Basis)> = Vec::new();
        for ci in 0..g.cands.len() {
            let c = &g.cands[ci];
            if !c.dest.open() || c.same || c.duet {
                continue;
            }
            let mut best: Option<(usize, Basis)> = None;
            for (si, a, sk) in &c.to_prev {
                let s = &g.cands[*si];
                if !s.dest.open() {
                    continue;
                }
                let t = target_of(s.info, sk.t);
                if let Some(b) = meets(&t, a, jp, dual)
                    && best.is_none_or(|x| b >= x.1)
                {
                    best = Some((*si, b));
                }
            }
            if let Some((si, b)) = best {
                chose.push((ci, si, b));
            }
        }
        // 每個 S 留下最強的一行（同級取前面的）
        let mut keep: BTreeMap<usize, (usize, Basis)> = BTreeMap::new();
        for &(ci, si, b) in &chose {
            keep.entry(si)
                .and_modify(|x| {
                    if b > x.1 {
                        *x = (ci, b);
                    }
                })
                .or_insert((ci, b));
        }
        // 被留下的行也被別的行選作 S 時，那些選擇作廢
        let kept_lines: BTreeSet<usize> = keep.values().map(|x| x.0).collect();
        keep.retain(|si, _| !kept_lines.contains(si));
        for (si, (ci, b)) in keep {
            let (a, sk) = g.cands[ci]
                .to_prev
                .iter()
                .find(|x| x.0 == si)
                .map(|x| (x.1.clone(), x.2))
                .unwrap_or_else(|| unreachable!());
            g.cands[ci].dest = Dest::Kana(Host::Cand(si), KanaHow::Aligned(a, sk), b);
        }
    }
    // ── 去處（§6.7）
    let order: Vec<usize> = {
        let mut v: Vec<usize> = (0..columns.len())
            .filter(|&c| columns[c].established)
            .collect();
        v.sort_by_key(|&c| (std::cmp::Reverse(count_of(c, p)), columns[c].first));
        v
    };
    let tr_order: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&c| columns[c].role == Role::Translation)
        .collect();
    for gi in 0..p.groups.len() {
        if !p.groups[gi].counting() {
            continue;
        }
        let mclass = infos[p.groups[gi].lines[0]].class;
        let missing = |g: &Group| -> Vec<usize> {
            tr_order
                .iter()
                .copied()
                .filter(|&col| {
                    !g.cands
                        .iter()
                        .any(|c| matches!(c.dest, Dest::Column(x) if x == col))
                })
                .collect()
        };
        let has_roman = |g: &Group| {
            order.iter().any(|&col| {
                columns[col].role == Role::Romanization
                    && g.cands
                        .iter()
                        .any(|c| matches!(c.dest, Dest::Column(x) if x == col))
            })
        };
        let roman_col = order
            .iter()
            .copied()
            .find(|&c| columns[c].role == Role::Romanization && columns[c].class == mclass);
        // 2. 明確的候選行：沒進欄的
        for ci in 0..p.groups[gi].cands.len() {
            let c = &p.groups[gi].cands[ci];
            if c.exited {
                p.groups[gi].cands[ci].dest = Dest::Suggest("word_times");
                continue;
            }
            if ordinal.contains_key(&(gi, ci)) && c.dest.open() {
                let k = ordinal[&(gi, ci)];
                let col_ok = col_of(c.class, k, &columns).is_some_and(|x| columns[x].established);
                // 欄不成立、但和主行不同類、分句同步（中間的時間都對著主行的時間），這一組又缺翻譯：補進缺的翻譯欄
                // （每句都有中文翻譯的歌，其中兩句的翻譯是英文，被當成同時歌詞；
                // authoring-conventions §6.19）
                let fill = (!col_ok
                    && c.synced
                    && !c.same
                    && !c.duet
                    && c.class != mclass
                    && c.class != TextClass::Neutral)
                    .then(|| missing(&p.groups[gi]).first().copied())
                    .flatten()
                    .filter(|&col| {
                        fill_ok(p, &style_key, &columns, p.groups[gi].cands[ci].info, col)
                    });
                p.groups[gi].cands[ci].dest = match fill {
                    Some(col) => Dest::Column(col),
                    None => Dest::Unclassified(if col_ok { "ambiguous" } else { "no_column" }),
                };
            } else if c.dest.open()
                && !c.same
                && !c.duet
                && p.ass
                    .as_ref()
                    .is_some_and(|a| style_key.contains_key(&a.style_of[c.info]))
                && !followers.iter().any(|f| f.0 == (gi, ci))
            {
                p.groups[gi].cands[ci].dest = Dest::Unclassified("no_column");
            }
        }
        // 3. 和 M 同類的候選行（「這一組沒有別的同類候選行」照處理前的狀態算）
        let same_class: Vec<usize> = (0..p.groups[gi].cands.len())
            .filter(|&ci| {
                let c = &p.groups[gi].cands[ci];
                c.dest.open()
                    && !c.same
                    && !c.duet
                    && c.class == mclass
                    && mclass != TextClass::Neutral
            })
            .collect();
        for &ci in &same_class {
            let c = p.groups[gi].cands[ci].clone();
            let g = &p.groups[gi];
            let others = same_class.len() > 1;
            let host_of_kana = g
                .cands
                .iter()
                .any(|o| matches!(o.dest, Dest::Kana(Host::Cand(s), ..) if s == ci));
            let fits: Vec<usize> = order
                .iter()
                .copied()
                .filter(|&col| {
                    let cc = columns[col].class;
                    (cc == mclass || (mclass == TextClass::Zh && cc == TextClass::Ja))
                        && !(columns[col].role == Role::Translation && c.word_times)
                        && !g
                            .cands
                            .iter()
                            .any(|o| matches!(o.dest, Dest::Column(x) if x == col))
                })
                .collect();
            let dest = if !others && !host_of_kana && !fits.is_empty() {
                let chosen = if fits.len() == 1 {
                    Some(fits[0])
                } else {
                    let cs = clue_cols(gi, ci, p, &columns);
                    let hit: Vec<usize> = fits.iter().copied().filter(|f| cs.contains(f)).collect();
                    (hit.len() == 1).then(|| hit[0])
                };
                match chosen {
                    Some(col) => Dest::Column(col),
                    None => Dest::Unclassified("ambiguous"),
                }
            } else if !missing(g).is_empty() {
                Dest::Unclassified("maybe_translation")
            } else {
                Dest::Suggest("same_class")
            };
            p.groups[gi].cands[ci].dest = dest;
        }
        // 4. 相同的行
        let mut same_left: Vec<usize> = Vec::new();
        for ci in 0..p.groups[gi].cands.len() {
            let c = &p.groups[gi].cands[ci];
            if !c.same || !c.dest.open() {
                continue;
            }
            let g = &p.groups[gi];
            let main_has = has_main_kana(g);
            if c.timed {
                let dest = if main_has {
                    Dest::Suggest("same_text")
                } else {
                    Dest::Kana(Host::Main, KanaHow::Same { timed: true }, Basis::Same)
                };
                p.groups[gi].cands[ci].dest = dest;
            } else if same_fold && !main_has {
                p.groups[gi].cands[ci].dest =
                    Dest::Kana(Host::Main, KanaHow::Same { timed: false }, Basis::Same);
            } else {
                same_left.push(ci);
            }
        }
        if !same_left.is_empty() {
            let g = &p.groups[gi];
            let need_roman = roman_col.is_some() && !has_roman(g) && mclass == TextClass::Latin;
            let miss = missing(g);
            let mut fills: Vec<usize> = Vec::new();
            if need_roman && !miss.is_empty() {
                if same_left.len() >= 2 {
                    fills.push(roman_col.unwrap_or_else(|| unreachable!()));
                }
                fills.push(miss[0]);
            } else if need_roman {
                fills.push(roman_col.unwrap_or_else(|| unreachable!()));
            } else if !miss.is_empty() {
                fills.push(miss[0]);
            }
            let mut fi = fills.into_iter().peekable();
            for ci in same_left {
                let wt = p.groups[gi].cands[ci].word_times;
                let next = fi.peek().copied();
                let ok = next.is_some_and(|col| {
                    fill_ok(p, &style_key, &columns, p.groups[gi].cands[ci].info, col)
                });
                p.groups[gi].cands[ci].dest = match next {
                    Some(col) if ok && !(columns[col].role == Role::Translation && wt) => {
                        fi.next();
                        Dest::Column(col)
                    }
                    _ => Dest::Unclassified("other"),
                };
            }
        }
        // 5. 對唱、6. 中性的行、8. 其餘
        for ci in 0..p.groups[gi].cands.len() {
            let c = &p.groups[gi].cands[ci];
            if !c.dest.open() {
                continue;
            }
            p.groups[gi].cands[ci].dest = if c.duet {
                Dest::Suggest("duet")
            } else if c.class == TextClass::Neutral {
                match missing(&p.groups[gi]).first() {
                    Some(&col) if fill_ok(p, &style_key, &columns, c.info, col) => {
                        Dest::Column(col)
                    }
                    _ => Dest::Unclassified("other"),
                }
            } else {
                Dest::Unclassified("other")
            };
        }
    }
    // ASS：同一組同一個樣式的其餘行跟著第一行的去處（進欄的沒有配對）
    for (f, leader) in &followers {
        let d = match &p.groups[leader.0].cands[leader.1].dest {
            Dest::Column(col) => Dest::Follow(*col),
            // 對齊的結果只屬於第一行：文字不同，照抄會標錯讀音、甚至超出這一行的長度。認不出，留在主軌
            Dest::Kana(..) => Dest::Unclassified("other"),
            other => other.clone(),
        };
        p.groups[f.0].cands[f.1].dest = d;
    }
    // ASS：沒有組的行，它的樣式的欄成立時搬到同一條軌（沒有配對）
    if let Some(ap) = &p.ass {
        let mut oc = Vec::new();
        for &o in &ap.orphans {
            if let Some(&k) = style_key.get(&ap.style_of[o])
                && let Some(col) = columns.iter().position(|c| c.k == k && c.established)
            {
                oc.push((o, col));
            }
        }
        p.orphan_cols = oc;
    }
    // 9. 其他行後面的假名行
    if same_fold {
        absorb_after_others(p, lines);
    }
    if dual {
        absorb_after_nonpart(p, lines, jp);
    }
    // 10. 可能分錯的提示
    let ja_tr = order
        .iter()
        .copied()
        .filter(|&c| columns[c].class == TextClass::Ja && columns[c].role == Role::Translation)
        .collect::<Vec<_>>();
    let mains: Vec<&Info> = p
        .groups
        .iter()
        .filter(|g| g.counting())
        .map(|g| &infos[g.lines[0]])
        .collect();
    let zh_main = mains.iter().filter(|i| i.class == TextClass::Zh).count();
    let latin_main: Vec<&&Info> = mains
        .iter()
        .filter(|i| i.class == TextClass::Latin)
        .collect();
    let latin_words: Vec<String> = latin_main
        .iter()
        .flat_map(|i| syllable::words(&i.text))
        .collect();
    let latin_ja = latin_words
        .iter()
        .filter(|w| syllable::fits(w, Table::Ja))
        .count();
    let swapped = (!ja_tr.is_empty() && zh_main * 2 > mains.len())
        || (latin_main.len() * 2 > mains.len()
            && !latin_words.is_empty()
            && latin_ja * 10 >= latin_words.len() * 8);
    if swapped {
        let col = ja_tr.first().or(order.first()).copied();
        p.doubts.push((Doubt::Swapped, col));
    }
    if !jp {
        for &col in &ja_tr {
            let no_han = p.groups.iter().flat_map(|g| g.cands.iter()).all(|c| {
                !matches!(c.dest, Dest::Column(x) if x == col) || !target_of(c.info, 0).has_han()
            });
            if no_han {
                columns[col].maybe_reading = true;
                p.doubts.push((Doubt::MaybeReading, Some(col)));
            }
        }
    }
    p.columns = columns;
    Ok(())
}

/// ASS 的補缺只收所在樣式就是那一欄的行，或主樣式群的行（formats/ass §6 第 5 點）。
fn fill_ok(
    p: &Plan,
    style_key: &BTreeMap<String, usize>,
    columns: &[Column],
    info: usize,
    col: usize,
) -> bool {
    let Some(ap) = &p.ass else { return true };
    if !ap.style_lines.contains(&info) {
        return true;
    }
    style_key.get(&ap.style_of[info]) == Some(&columns[col].k)
}

/// §6.7 第 9 點 (a)：留在主軌、還沒有假名行的非主行，吸收緊接在後面、開始相同、文字相同、還沒有去處的行。
fn absorb_after_others(p: &mut Plan, lines: &[Line]) {
    let infos = p.infos.clone();
    let pos_of: BTreeMap<(u32, u32, usize), usize> =
        p.order.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    for gi in 0..p.groups.len() {
        let g = &p.groups[gi];
        if !g.counting() {
            continue;
        }
        let n = g.cands.len();
        for ci in 0..n {
            let g = &p.groups[gi];
            let host = &g.cands[ci];
            // 緊接在後面＝照 §6.1 的順序，主軌的下一個歌詞行
            let next_idx = pos_of
                .get(&infos[host.info].key)
                .and_then(|&i| p.order.get(i + 1))
                .map(|k| k.2);
            let Some(ni) = g
                .cands
                .iter()
                .position(|c| Some(infos[c.info].idx) == next_idx)
            else {
                continue;
            };
            let next = &g.cands[ni];
            let is_host = |x: usize| {
                g.cands
                    .iter()
                    .any(|o| matches!(o.dest, Dest::Kana(Host::Cand(s), ..) if s == x))
            };
            if !matches!(host.dest, Dest::Suggest(_) | Dest::Unclassified(_))
                || is_host(ci)
                || is_host(ni)
                || !matches!(next.dest, Dest::Suggest(_) | Dest::Unclassified(_))
                || !same_line(&infos[host.info].text, &infos[next.info].text)
            {
                continue;
            }
            let timed = timed_diff(&lines[infos[host.info].idx], &lines[infos[next.info].idx]);
            p.groups[gi].cands[ni].dest =
                Dest::Kana(Host::Cand(ci), KanaHow::Same { timed }, Basis::Same);
        }
    }
}

/// §6.7 第 9 點 (b)：雙行檔裡，不參加的行（資訊行、製作資訊樣式的行）吸收緊接在後面、開始相同、還沒有去處的行。
fn absorb_after_nonpart(p: &mut Plan, lines: &[Line], jp: bool) {
    let follows = p.follows.clone();
    for f in follows {
        let host_line = &lines[f.host];
        let next_info = &p.infos[f.next];
        let same = same_text(&line_text(host_line), &next_info.text);
        let ok = same
            || f.aligned.as_ref().is_some_and(|(a, sk)| {
                meets(&build_target(host_line, sk.t).0, a, jp, true).is_some()
            });
        if !ok {
            continue;
        }
        // 後面那一行：是某一組的主行，或某一組還沒有去處的候選行
        let host_id = host_line.id;
        let main_of = p.groups.iter().position(|g| g.lines[0] == f.next);
        if let Some(gi) = main_of {
            // 主行：這一組的主行不能已經有假名行
            if !p.groups[gi]
                .cands
                .iter()
                .any(|c| matches!(c.dest, Dest::Kana(Host::Main, ..)))
            {
                p.absorbed_mains.push(AbsorbedMain {
                    info: f.next,
                    host: host_id,
                    same,
                    aligned: f.aligned.clone(),
                });
            }
            continue;
        }
        for g in &mut p.groups {
            let Some(ci) = g.cands.iter().position(|c| c.info == f.next) else {
                continue;
            };
            let has = g
                .cands
                .iter()
                .any(|o| matches!(o.dest, Dest::Kana(Host::Cand(s), ..) if s == ci));
            if g.cands[ci].dest.undecided() && !has {
                let how = if same {
                    KanaHow::Same {
                        timed: timed_diff(host_line, &lines[next_info.idx]),
                    }
                } else {
                    let (a, sk) = f.aligned.clone().unwrap_or_else(|| unreachable!());
                    KanaHow::Aligned(a, sk)
                };
                g.cands[ci].dest = Dest::Kana(Host::Line(host_id), how, Basis::DualOnly);
            }
            break;
        }
    }
}

/// 製作資訊區塊：照 §6.1 的順序，開始時間相同的一串行算一段；連續幾段的第一行都是製作資訊樣式（或資訊區塊的行）
/// 或「標籤：值」的形狀，而且裡面至少有一段是製作資訊樣式時，那幾段的第一行（主軌的位置）。
/// 例：「歌手：○○」後面接「アルバム：…」——專輯不是製作資訊的標籤，但在同一個區塊裡也是歌曲資訊。
fn info_region(p: &Plan, lines: &[Line]) -> BTreeSet<usize> {
    let credit = |l: &Line| l.marks.info || is_credit(&line_text(l));
    let mut heads: Vec<(usize, bool, bool)> = Vec::new();
    let mut last: Option<Option<Ms>> = None;
    for &(_, _, i) in &p.order {
        let st = line_start(&lines[i]);
        if last == Some(st) {
            continue;
        }
        last = Some(st);
        let l = &lines[i];
        heads.push((i, credit(l), label_shaped(&line_text(l))));
    }
    let mut out = BTreeSet::new();
    let mut k = 0;
    while k < heads.len() {
        let mut e = k;
        while e < heads.len() && (heads[e].1 || heads[e].2) {
            e += 1;
        }
        if e > k {
            if heads[k..e].iter().any(|h| h.1) {
                out.extend(heads[k..e].iter().map(|h| h.0));
            }
            k = e;
        } else {
            k += 1;
        }
    }
    out
}

/// 「標籤：值」的形狀：開頭 1～12 個字（不含空白）、`：` 或 `:`、值（不是空的）。
fn label_shaped(text: &str) -> bool {
    let t = text.trim_matches(crate::unicode::is_white_space);
    let Some((k, c)) = t.char_indices().find(|&(_, c)| c == '：' || c == ':') else {
        return false;
    };
    let head = &t[..k];
    let n = head.chars().count();
    (1..=12).contains(&n)
        && !head.chars().any(crate::unicode::is_white_space)
        && !t[k + c.len_utf8()..]
            .trim_matches(crate::unicode::is_white_space)
            .is_empty()
}

/// 被不參加的行吸收的主行。
#[derive(Clone, Debug)]
pub(crate) struct AbsorbedMain {
    pub info: usize,
    pub host: Id,
    pub same: bool,
    pub aligned: Option<(Aligned, Skip)>,
}

/// 照位置補判（authoring-conventions §6.20，A；`[conventions] recognize_position_fill`，預設開）：
/// 成立的欄在整首大多數的組裡都在同一個位置（組裡照 §6.1 的順序數，主行是 0）時，光看內容判不出的行——還沒有去處、
/// 而且和這一組的第一行（主行；主行被不參加的行吸收時，是吸收它的那一行）文字相同——照位置歸到那一欄。
/// 例：三行一組（原文／假名／翻譯）的檔，製作資訊那一組的翻譯照抄原文（繁中本來就是那幾個字）：原本留在主軌、
/// 被當成另一行歌詞掃光。內容判得出的行照舊；位置有兩個欄搶的不補。
pub(crate) fn fill_by_position(p: &mut Plan, lines: &[Line]) {
    // 吸收了主行的那一行（組的主行 → 主軌的位置）
    let host_of: BTreeMap<usize, Id> = p.absorbed_mains.iter().map(|a| (a.info, a.host)).collect();
    // 每一欄在一般的組裡的位置
    let mut seen: BTreeMap<usize, BTreeMap<usize, usize>> = BTreeMap::new();
    for g in p
        .groups
        .iter()
        .filter(|g| g.counting() && !host_of.contains_key(&g.lines[0]))
    {
        for (ci, c) in g.cands.iter().enumerate() {
            if let Dest::Column(col) = c.dest {
                *seen.entry(col).or_default().entry(ci + 1).or_default() += 1;
            }
        }
    }
    let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (col, counts) in &seen {
        if !p.columns.get(*col).is_some_and(|c| c.established) {
            continue;
        }
        let total: usize = counts.values().sum();
        let Some((&pos, &n)) = counts.iter().max_by_key(|(_, n)| **n) else {
            continue;
        };
        // 大多數：至少 3 組，而且三分之二以上在同一個位置
        if n >= 3 && n * 3 >= total * 2 {
            at.entry(pos).or_default().push(*col);
        }
    }
    // 假名行的位置（§6.20 的延伸，排進佇列、同一天做）：雙行檔裡主行的假名行大多數在同一個位置時，
    // 主行沒有可讀段（全假名、全英文）、照抄主行而且時間相同的行——§6.6 第 15 步要至少 3 組才成立，
    // 不到 3 組時原本留在主軌、被當成另一行歌詞掃光——在那個位置的當作主行的假名行（只存 reading_raw）
    if p.dual {
        let mut kana_at: BTreeMap<usize, usize> = BTreeMap::new();
        for g in p
            .groups
            .iter()
            .filter(|g| g.counting() && !host_of.contains_key(&g.lines[0]))
        {
            if let Some(ci) = g
                .cands
                .iter()
                .position(|c| matches!(c.dest, Dest::Kana(Host::Main, ..)))
            {
                *kana_at.entry(ci + 1).or_default() += 1;
            }
        }
        let total: usize = kana_at.values().sum();
        let kpos = kana_at
            .iter()
            .max_by_key(|(_, n)| **n)
            .filter(|(pos, n)| **n >= 3 && **n * 3 >= total * 2 && !at.contains_key(pos))
            .map(|(pos, _)| *pos);
        if let Some(kpos) = kpos {
            for g in p
                .groups
                .iter_mut()
                .filter(|g| g.counting() && !host_of.contains_key(&g.lines[0]))
            {
                let Some(c) = g.cands.get(kpos - 1) else {
                    continue;
                };
                let has = g
                    .cands
                    .iter()
                    .any(|o| matches!(o.dest, Dest::Kana(Host::Main, ..)));
                let hosts = g
                    .cands
                    .iter()
                    .any(|o| matches!(o.dest, Dest::Kana(Host::Cand(s), ..) if s == kpos - 1));
                // 主行沒有漢字（全假名、全英文）才補：有漢字的主行，照抄的那一行不會是它的讀音
                let kanji = p.infos[g.lines[0]].text.chars().any(|ch| {
                    chars::class_of(ch) == Some(chars::Class::Letter(chars::Letter::Han))
                });
                if c.same && !c.timed && c.dest.undecided() && !has && !hosts && !kanji {
                    g.cands[kpos - 1].dest =
                        Dest::Kana(Host::Main, KanaHow::Same { timed: false }, Basis::Same);
                } else if let Dest::Column(col) = c.dest
                    && c.same
                    && !c.timed
                    && !has
                    && !hosts
                    && !kanji
                    && let Some(oi) = (0..g.cands.len()).find(|&oi| {
                        let o = &g.cands[oi];
                        oi != kpos - 1
                            && o.same
                            && !o.timed
                            && o.dest.undecided()
                            && at.get(&(oi + 1)).is_some_and(|cols| cols.contains(&col))
                            && !(p.columns[col].role == Role::Translation && o.word_times)
                    })
                {
                    // 假名照抄和翻譯照抄都在（PV-438：翻譯行和主行相同時，不當成ルビ行或同時行）：
                    // 第 4 步照順序填缺的欄，先到的假名照抄拿走了翻譯欄、真正的翻譯照抄留在主軌被當成同時歌詞——
                    // 在假名位置的那一行改當主行的假名行，在那一欄平常位置上的照抄接手那一欄
                    g.cands[oi].dest = Dest::Column(col);
                    g.cands[kpos - 1].dest =
                        Dest::Kana(Host::Main, KanaHow::Same { timed: false }, Basis::Same);
                }
            }
        }
    }
    let text_of = |id: Id| lines.iter().find(|l| l.id == id).map(line_text);
    // 只補歌曲資訊（製作資訊）那幾組：主行被製作資訊樣式的行吸收的組。歌詞本體照內容判斷——
    // 合唱、對嘴冒出來的另一段和主行同一種語言，照位置補會被搬進翻譯軌（用合成檔驗過）
    let info_heads = info_region(p, lines);
    // 結尾標記那一組（PV-437：「終わり」的翻譯「-END-」被當成同時歌詞）：最後一組裡有一行是結尾標記
    // （`marks.end`，只標最後一行——這裡標的是「-END-」），或主行本身就是結尾標記的詞——和製作資訊區塊一樣照位置補，主行是 0。
    // 翻譯常照抄或換成另一種語言的結尾標記，光看內容判不出是翻譯
    let end_head: Option<usize> = p
        .groups
        .last()
        .filter(|g| {
            let marked = g
                .lines
                .iter()
                .any(|&k| lines.get(p.infos[k].idx).is_some_and(|l| l.marks.end));
            let key = end_key(&p.infos[g.lines[0]].text);
            marked || (!key.is_empty() && END_WORDS.iter().any(|w| end_key(w) == key))
        })
        .map(|g| g.lines[0]);
    for g in &mut p.groups {
        // 位置：主行被吸收時，吸收的那一行是 0、它吸收的主行是 1；製作資訊區塊裡「標籤：值」的組，主行是 0
        let shift = match host_of.get(&g.lines[0]) {
            Some(&host) if text_of(host).is_some() => 2,
            Some(_) => continue,
            None if g.counting()
                && (info_heads.contains(&p.infos[g.lines[0]].idx)
                    || end_head == Some(g.lines[0])) =>
            {
                1
            }
            None => continue,
        };
        for ci in 0..g.cands.len() {
            // 位置優先（整軌都是翻譯時，歌曲資訊的行也歸翻譯）：還沒有去處的行，
            // 不論文字和原文相不相同（標籤也被翻了、值裡有假名的也算）
            if !g.cands[ci].dest.undecided() {
                continue;
            }
            let is_host = g
                .cands
                .iter()
                .any(|o| matches!(o.dest, Dest::Kana(Host::Cand(s), ..) if s == ci));
            if is_host {
                continue;
            }
            // 這一組那一欄已經有行（內容判出來的、或前面照位置補的）就不補：一行主歌詞在一條軌上只配一行
            // （模糊測試抓到兩行配同一行）
            if let Some([col]) = at.get(&(ci + shift)).map(Vec::as_slice)
                && !(p.columns[*col].role == Role::Translation && g.cands[ci].word_times)
                && !g
                    .cands
                    .iter()
                    .any(|o| matches!(o.dest, Dest::Column(x) if x == *col))
            {
                g.cands[ci].dest = Dest::Column(*col);
            }
        }
    }
    // 不參加的行（製作資訊樣式）吸收了一組的主行時，後面同一時間、和它文字相同的行（照抄的翻譯常常也長得像
    // 製作資訊，於是自己也不參加、不在任何一組裡）：照它在這一串同時間行裡的位置歸欄，配對到吸收的那一行。
    // 位置照主軌 §6.1 的順序數：吸收的那一行是 0、它吸收的主行是 1
    let mut fills = Vec::new();
    let order: Vec<usize> = p.order.iter().map(|k| k.2).collect();
    let real = p.real_destinations();
    let mains: BTreeSet<usize> = p.groups.iter().map(|g| p.infos[g.lines[0]].idx).collect();
    // 已經配好的（欄, 主行）：組裡進欄的行配到組的主行（主行被吸收時改配吸收的那一行）
    let mut paired: BTreeSet<(usize, Id)> = BTreeSet::new();
    for g in &p.groups {
        let Some(head) = lines.get(p.infos[g.lines[0]].idx) else {
            continue;
        };
        let to = host_of.get(&g.lines[0]).copied().unwrap_or(head.id);
        for c in &g.cands {
            if let Dest::Column(col) = c.dest {
                paired.insert((col, to));
            }
        }
    }
    for a in &p.absorbed_mains {
        let Some(hi) = lines.iter().position(|l| l.id == a.host) else {
            continue;
        };
        let Some(start) = line_start(&lines[hi]) else {
            continue;
        };
        let Some(at_host) = order.iter().position(|&i| i == hi) else {
            continue;
        };
        let kana = p.infos[a.info].idx;
        let mut pos = 0usize;
        for &j in &order[at_host + 1..] {
            if line_start(&lines[j]) != Some(start) {
                break;
            }
            pos += 1;
            if j == kana || pos < 2 || real.contains(&lines[j].id) || mains.contains(&j) {
                continue;
            }
            if let Some([col]) = at.get(&pos).map(Vec::as_slice)
                && !(p.columns[*col].role == Role::Translation && word_times(&lines[j]))
                && paired.insert((*col, a.host))
            {
                fills.push((lines[j].id, *col, a.host));
            }
        }
    }
    p.paired_fills = fills;
}
