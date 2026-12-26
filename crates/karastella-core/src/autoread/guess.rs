//! 推測與套用（design/auto-reading §2.2、§2.3；PV-457、PV-458）。
//!
//! 斷詞引擎經 [`Analyzer`] 接進來（Lindera＋IPADIC，§2.6；這裡不綁引擎，測試用假的）。
//! 一行 → 詞 → 漢字塊（[`super::blocks_for`]）→ 預覽的一列（[`Item`]）；套用（[`apply`]）把讀音掛到單位上：
//! 單位內的一部分用 `base`、剛好蓋住幾個單位用 `span`；跨到單位一半的不套，回原因。

use super::blocks::{Piece, hiragana};
use super::furigana::Furigana;
use super::scan::At;
use super::table::{Entry, Table};
use crate::chars::{self, Class, Letter};
use crate::ir::{Base, Document, Line, Reading};

/// 斷詞的一個詞：在這一行文字裡的字（純量值）範圍、辭典的讀音（片假名或平假名；辭典沒有的詞＝None）、
/// 辭典裡同寫法的其他讀音（6.2.0 沒有多個候選，用「同寫法有幾種讀法」代替；§2.2）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Token {
    pub from: usize,
    pub to: usize,
    pub reading: Option<String>,
    pub alternatives: Vec<String>,
}

/// 斷詞引擎。回 None＝引擎出錯（辭典壞了等；預覽說明原因）。
pub trait Analyzer {
    fn analyze(&self, text: &str) -> Option<Vec<Token>>;
}

/// 把握（§2.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    High,
    Mid,
    Low,
}

/// 第一個建議怎麼來的（預覽的「怎麼來的」欄）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// 辭典；`kinds`＝同寫法有幾種讀法。
    Dictionary { kinds: usize },
    /// 我的讀音表；`same_song`＝這一首學到的。
    MyTable { same_song: bool },
    /// 沒有建議（辭典沒有的詞、讀音和送假名對不起來）。
    None,
}

/// 預覽的一列：一個漢字塊。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub at: At,
    /// 在這一行文字裡的字範圍。
    pub from: usize,
    pub to: usize,
    pub surface: String,
    /// 候選讀音（第一個是建議；空＝沒有建議）。
    pub candidates: Vec<String>,
    /// 第一個候選拆到每個字的結果（範圍相對於這一塊；空＝整塊一份）。
    pub parts: Vec<Piece>,
    pub confidence: Confidence,
    pub source: Source,
}

impl Item {
    /// 預設勾不勾（只勾把握高的）。
    #[must_use]
    pub fn checked_by_default(&self) -> bool {
        self.confidence == Confidence::High && !self.candidates.is_empty()
    }
}

fn is_han(c: char) -> bool {
    matches!(chars::class_of(c), Some(Class::Letter(Letter::Han)))
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

/// 這一行的文字（單位接起來）。
#[must_use]
pub fn line_text(line: &Line) -> String {
    line.words.iter().map(|w| w.text.as_str()).collect()
}

/// 推一行（`at` 是這一行在文件裡的位置）。
#[must_use]
pub fn guess_line(
    at: At,
    line: &Line,
    analyzer: &dyn Analyzer,
    table: &Table,
    song: Option<&str>,
    furigana: Option<&Furigana>,
) -> Option<Vec<Item>> {
    let text = line_text(line);
    let cs: Vec<char> = text.chars().collect();
    let tokens = analyzer.analyze(&text)?;
    let mut out = Vec::new();
    for tok in tokens {
        if tok.from >= tok.to || tok.to > cs.len() {
            continue;
        }
        let surface: String = cs[tok.from..tok.to].iter().collect();
        if !surface.chars().any(is_han) {
            continue;
        }
        // 數字＋量詞（PV-457）：緊接在數字後面的漢字塊跳過
        let after_digit = tok.from > 0 && is_digit(cs[tok.from - 1]);
        let blocks = tok
            .reading
            .as_deref()
            .and_then(|r| super::blocks_for(&surface, r, furigana));
        match blocks {
            Some(bs) => {
                for b in bs {
                    if after_digit && b.from == 0 {
                        continue;
                    }
                    let bsurf: String = cs[tok.from + b.from..tok.from + b.to].iter().collect();
                    let dict_alts: Vec<String> = tok
                        .alternatives
                        .iter()
                        .filter_map(|alt| {
                            super::blocks_for(&surface, alt, None)?
                                .into_iter()
                                .find(|x| x.from == b.from && x.to == b.to)
                                .map(|x| x.reading)
                        })
                        .collect();
                    let mut dict = vec![b.reading.clone()];
                    dict.extend(dict_alts);
                    dedup(&mut dict);
                    out.push(item(
                        at,
                        tok.from + b.from,
                        tok.from + b.to,
                        bsurf,
                        &dict,
                        b.parts,
                        table,
                        song,
                    ));
                }
            }
            None => {
                // 辭典沒有的詞、或讀音和送假名對不起來：第一個漢字到最後一個漢字一列，只有我的讀音表能給建議
                let first = cs[tok.from..tok.to]
                    .iter()
                    .position(|c| is_han(*c))
                    .unwrap_or(0);
                let last = cs[tok.from..tok.to]
                    .iter()
                    .rposition(|c| is_han(*c))
                    .unwrap_or(0);
                if after_digit && first == 0 {
                    continue;
                }
                let bsurf: String = cs[tok.from + first..=tok.from + last].iter().collect();
                let mut it = item(
                    at,
                    tok.from + first,
                    tok.from + last + 1,
                    bsurf,
                    &[],
                    Vec::new(),
                    table,
                    song,
                );
                it.confidence = Confidence::Low;
                out.push(it);
            }
        }
    }
    Some(out)
}

fn dedup(v: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    v.retain(|x| seen.insert(x.clone()));
}

#[allow(clippy::too_many_arguments)]
fn item(
    at: At,
    from: usize,
    to: usize,
    surface: String,
    dict: &[String],
    parts: Vec<Piece>,
    table: &Table,
    song: Option<&str>,
) -> Item {
    let mine: Vec<&Entry> = table.lookup(&surface);
    let same_song = |e: &&Entry| song.is_some_and(|s| e.recent.iter().any(|r| r == s));
    let mut candidates: Vec<String> = Vec::new();
    // 這一首學到的排最前，再來是別首歌學到的，最後是辭典
    candidates.extend(
        mine.iter()
            .filter(|e| same_song(e))
            .map(|e| e.reading.clone()),
    );
    candidates.extend(
        mine.iter()
            .filter(|e| !same_song(e))
            .map(|e| e.reading.clone()),
    );
    candidates.extend(dict.iter().map(|r| hiragana(r)));
    dedup(&mut candidates);
    let (confidence, source) = if mine.iter().any(same_song) {
        (Confidence::High, Source::MyTable { same_song: true })
    } else if !mine.is_empty() {
        (Confidence::Mid, Source::MyTable { same_song: false })
    } else if dict.is_empty() {
        (Confidence::Low, Source::None)
    } else if dict.len() == 1 {
        (Confidence::High, Source::Dictionary { kinds: 1 })
    } else {
        (Confidence::Mid, Source::Dictionary { kinds: dict.len() })
    };
    // 拆法只對應辭典的第一個讀音；第一個候選不是它時整塊一份
    let parts = if candidates.first() == dict.first().map(|r| hiragana(r)).as_ref() {
        parts
    } else {
        Vec::new()
    };
    Item {
        at,
        from,
        to,
        surface,
        candidates,
        parts,
        confidence,
        source,
    }
}

// ───────────────────────── 套用

/// 要套用的一列：哪一行、字範圍、讀音，以及拆到每個字的結果（相對於這一塊；空＝整塊一份）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub at: At,
    pub from: usize,
    pub to: usize,
    pub reading: String,
    pub parts: Vec<Piece>,
}

/// 套不上的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// 行不見了、範圍超出。
    Gone,
    /// 這段字已經被讀音蓋住（含只存時間的讀音；既有時間不自動更改）。
    Covered,
    /// 範圍跨到單位的一半。
    SplitsUnit,
}

/// 一段字範圍落在哪裡：(單位, base 或 None＝整個單位, span)。
fn place(line: &Line, from: usize, to: usize) -> Result<(usize, Option<Base>, u32), Refused> {
    let mut starts = Vec::with_capacity(line.words.len());
    let mut at = 0usize;
    for w in &line.words {
        starts.push(at);
        at += w.text.chars().count();
    }
    if from >= to || to > at {
        return Err(Refused::Gone);
    }
    let wi = starts
        .iter()
        .rposition(|s| *s <= from)
        .ok_or(Refused::Gone)?;
    let wlen = line.words[wi].text.chars().count();
    if to <= starts[wi] + wlen {
        let (a, b) = (from - starts[wi], to - starts[wi]);
        let base = if a == 0 && b == wlen {
            None
        } else {
            Some(Base {
                from: u32::try_from(a).map_err(|_| Refused::Gone)?,
                to: u32::try_from(b).map_err(|_| Refused::Gone)?,
            })
        };
        return Ok((wi, base, 1));
    }
    // 跨單位：要從單位開頭起、在單位結尾止
    if from != starts[wi] {
        return Err(Refused::SplitsUnit);
    }
    let last = starts.iter().rposition(|s| *s < to).ok_or(Refused::Gone)?;
    let end = starts[last] + line.words[last].text.chars().count();
    if end != to {
        return Err(Refused::SplitsUnit);
    }
    let span = u32::try_from(last - wi + 1).map_err(|_| Refused::Gone)?;
    Ok((wi, None, span))
}

/// 這段字已經被讀音蓋住（含只存時間的讀音；既有時間不自動更改）。
#[must_use]
pub fn is_covered(line: &Line, from: usize, to: usize) -> bool {
    let mut starts = Vec::with_capacity(line.words.len());
    let mut at = 0usize;
    for w in &line.words {
        starts.push(at);
        at += w.text.chars().count();
    }
    line.words.iter().enumerate().any(|(wi, w)| {
        w.readings.iter().any(|r| {
            let s = starts[wi];
            let (a, b) = match (r.base, r.span) {
                (Some(bs), _) => (s + bs.from as usize, s + bs.to as usize),
                (None, sp) => {
                    let last = (wi + sp.max(1) as usize - 1).min(line.words.len() - 1);
                    (s, starts[last] + line.words[last].text.chars().count())
                }
            };
            a < to && from < b
        })
    })
}

fn reading(text: &str, base: Option<Base>, span: u32) -> Reading {
    Reading {
        text: text.to_string(),
        base,
        span,
        segments: Vec::new(),
    }
}

/// 放好位置的一份讀音：(單位, base, span, 讀音)。
type Placed<'a> = (usize, Option<Base>, u32, &'a str);

/// 套用（一個復原步驟由呼叫端包；§2.3）。回傳每一列的結果（同 `picks` 的順序）。
pub fn apply(doc: &mut Document, picks: &[Pick]) -> Vec<Result<(), Refused>> {
    picks
        .iter()
        .map(|p| {
            let line = doc
                .tracks
                .get_mut(p.at.0)
                .and_then(|t| t.lines.get_mut(p.at.1))
                .ok_or(Refused::Gone)?;
            if is_covered(line, p.from, p.to) {
                return Err(Refused::Covered);
            }
            // 先試拆到每個字；有一段放不上就整塊一份
            let pieces: Option<Vec<Placed<'_>>> = if p.parts.len() >= 2 {
                p.parts
                    .iter()
                    .map(|x| {
                        place(line, p.from + x.from, p.from + x.to)
                            .ok()
                            .map(|(w, b, s)| (w, b, s, x.reading.as_str()))
                    })
                    .collect()
            } else {
                None
            };
            let pieces = match pieces {
                Some(v) => v,
                None => {
                    let (w, b, s) = place(line, p.from, p.to)?;
                    vec![(w, b, s, p.reading.as_str())]
                }
            };
            for (w, b, s, t) in pieces {
                let rs = &mut line.words[w].readings;
                rs.push(reading(t, b, s));
                // 一個單位的幾份讀音照範圍排序（ir-reference §4.7）
                rs.sort_by_key(|r| r.base.map_or(0, |b| b.from));
            }
            Ok(())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Id, Track, TrackRole, Word};

    /// 假的斷詞：照事先給的表切。
    struct Fake(Vec<(&'static str, Option<&'static str>, Vec<&'static str>)>);

    impl Analyzer for Fake {
        fn analyze(&self, text: &str) -> Option<Vec<Token>> {
            let mut out = Vec::new();
            let mut at = 0;
            let mut rest = text;
            for (s, r, alts) in &self.0 {
                let pos = rest.find(s)?;
                at += rest[..pos].chars().count();
                let n = s.chars().count();
                out.push(Token {
                    from: at,
                    to: at + n,
                    reading: r.map(str::to_string),
                    alternatives: alts.iter().map(|x| (*x).to_string()).collect(),
                });
                at += n;
                rest = &rest[pos + s.len()..];
            }
            Some(out)
        }
    }

    fn id(n: u32) -> Id {
        Id::new(n).unwrap_or_else(|| unreachable!())
    }

    fn line(units: &[&str]) -> Line {
        let mut l = Line::new(id(1));
        for (i, u) in units.iter().enumerate() {
            l.words
                .push(Word::new(id(10 + u32::try_from(i).unwrap_or(0)), *u));
        }
        l
    }

    #[test]
    fn confidence_and_candidates() {
        let l = line(&["星が", "明日", "煌めく", "2人"]);
        let fake = Fake(vec![
            ("星", Some("ホシ"), vec![]),
            ("明日", Some("アシタ"), vec!["アス", "ミョウニチ"]),
            ("煌めく", None, vec![]),
            ("人", Some("ニン"), vec![]),
        ]);
        let items = guess_line((0, 0), &l, &fake, &Table::default(), None, None).expect("有結果");
        let s: Vec<(&str, Confidence, Vec<&str>)> = items
            .iter()
            .map(|i| {
                (
                    i.surface.as_str(),
                    i.confidence,
                    i.candidates.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            s,
            vec![
                ("星", Confidence::High, vec!["ほし"]),
                (
                    "明日",
                    Confidence::Mid,
                    vec!["あした", "あす", "みょうにち"]
                ),
                ("煌", Confidence::Low, vec![]),
                // 數字＋量詞：跳過（PV-457）
            ]
        );
        assert!(items[0].checked_by_default());
        assert!(!items[1].checked_by_default());
        assert!(!items[2].checked_by_default());
    }

    #[test]
    fn my_table_ranks_first() {
        let l = line(&["宇宙"]);
        let fake = Fake(vec![("宇宙", Some("ウチュウ"), vec![])]);
        let mut t = Table::default();
        t.entries.push(Entry {
            surface: "宇宙".into(),
            reading: "そら".into(),
            how: super::super::table::How::Edited,
            songs: 1,
            recent: vec!["song-a".into()],
            last: "2000-01-01T00:00:00Z".into(),
        });
        let other = guess_line((0, 0), &l, &fake, &t, Some("song-b"), None).expect("有");
        assert_eq!(other[0].candidates, vec!["そら", "うちゅう"]);
        assert_eq!(other[0].confidence, Confidence::Mid);
        assert_eq!(other[0].source, Source::MyTable { same_song: false });
        let same = guess_line((0, 0), &l, &fake, &t, Some("song-a"), None).expect("有");
        assert_eq!(same[0].confidence, Confidence::High);
    }

    fn doc_of(l: Line) -> Document {
        let mut d = Document::new_empty();
        let mut t = Track::new(id(1), TrackRole::Main);
        t.lines = vec![l];
        d.tracks = vec![t];
        d
    }

    #[test]
    fn apply_places_base_span_and_refuses() {
        // 單位：「出会」「い」「の」「海」「を見る」
        let mut d = doc_of(line(&["出会", "い", "の", "海", "を見る"]));
        let pick = |from, to, r: &str, parts: Vec<Piece>| Pick {
            at: (0, 0),
            from,
            to,
            reading: r.into(),
            parts,
        };
        let res = apply(
            &mut d,
            &[
                // 拆到每個字：「出」「会」各一份（單位內用 base）
                pick(
                    0,
                    2,
                    "であ",
                    vec![
                        Piece {
                            from: 0,
                            to: 1,
                            reading: "で".into(),
                        },
                        Piece {
                            from: 1,
                            to: 2,
                            reading: "あ".into(),
                        },
                    ],
                ),
                // 剛好一個單位：不用 base
                pick(4, 5, "うみ", vec![]),
                // 單位內的一部分
                pick(6, 7, "み", vec![]),
                // 已經被蓋住
                pick(4, 5, "かい", vec![]),
            ],
        );
        assert_eq!(res, vec![Ok(()), Ok(()), Ok(()), Err(Refused::Covered)]);
        let w = &d.tracks[0].lines[0].words;
        assert_eq!(w[0].readings.len(), 2);
        assert_eq!(w[0].readings[1].base, Some(Base { from: 1, to: 2 }));
        assert_eq!(w[3].readings[0].base, None);
        assert_eq!(w[4].readings[0].base, Some(Base { from: 1, to: 2 }));
        // 跨單位：剛好蓋住兩個單位用 span；跨到一半不套
        let mut d = doc_of(line(&["星", "屑", "が光", "る"]));
        let res = apply(
            &mut d,
            &[pick(0, 2, "ほしくず", vec![]), pick(1, 3, "くずが", vec![])],
        );
        assert_eq!(res[0], Ok(()));
        assert_eq!(d.tracks[0].lines[0].words[0].readings[0].span, 2);
        assert_eq!(res[1], Err(Refused::Covered));
        let mut d = doc_of(line(&["星", "屑", "が光", "る"]));
        assert_eq!(
            apply(&mut d, &[pick(1, 3, "x", vec![])]),
            vec![Err(Refused::SplitsUnit)]
        );
    }
}
