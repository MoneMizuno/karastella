//! 演唱者的標示（singer-display §4）：整首算一次每位演唱者的順序與顏色，
//! 每一列帶名牌（名字、顏色）與這一句的已唱色。只是顯示，不寫進歌詞檔。
//!
//! - 順序：主歌詞軌裡唱最多句的是第一位（用你的已唱色）；句數相同照出場順序；其他人照句數由多到少依序用色盤。
//!   在「管理演唱者」改過順序的（`by_list`）照演唱者表的順序，不看句數。
//! - 顏色的優先順序（§3.2）：演唱者表裡設的（專案、這首記住的設定）＞你的「名字 → 顏色」表＞「全員」那一類用合唱色＞
//!   第一位用已唱色、其餘照色盤。
//! - 一句有兩位以上、或演唱者是「全員」那一類：這一句的已唱色用合唱色；合成一個名牌時名字用「・」接、用合唱色。
//! - 整首只有一位演唱者時預設不標（`single` 打開才標）。
//! - 名字的比對：相容分解（全形半形）、不分大小寫、前後空白去掉（§3.6.1）。

use std::collections::BTreeMap;

use unicode_normalization::UnicodeNormalization;

use crate::ir::{Document, Id, SingerKind, TrackRole};

/// 怎麼標（`[overlay] singer_style`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// 名牌＋顏色（預設）
    #[default]
    PlateColor,
    /// 只有名牌
    Plate,
    /// 只用顏色（已唱色換成演唱者的顏色）
    Color,
    /// 照原文字：句首放回「名字：」，跟著第一個單位掃
    Text,
}

impl Style {
    #[must_use]
    pub fn from_key(v: Option<&str>) -> Style {
        match v {
            Some("plate") => Style::Plate,
            Some("color") => Style::Color,
            Some("text") => Style::Text,
            _ => Style::PlateColor,
        }
    }

    /// 高對比時：演唱者不用顏色區分，換成不靠顏色也分得出的標示（名牌＋顏色→只有名牌、只用顏色→依原文字；PV-358）。
    #[must_use]
    pub fn without_colors(self) -> Style {
        match self {
            Style::PlateColor => Style::Plate,
            Style::Color => Style::Text,
            s => s,
        }
    }

    fn plates(self) -> bool {
        matches!(self, Style::PlateColor | Style::Plate)
    }

    fn colors(self) -> bool {
        matches!(self, Style::PlateColor | Style::Color)
    }
}

/// 內建色盤（第一位以外的演唱者依序用；和第一位、合唱色太接近的跳過；PV-171）。
pub const PALETTE: [&str; 7] = [
    "#e05ba5", "#2bb673", "#9b6bff", "#00b5c8", "#3d8bfd", "#ff7a1a", "#8a9a2b",
];

/// 兩個 `#rrggbb` 的距離（RGB 的歐氏距離；不合格式的當作很遠）。
fn distance(a: &str, b: &str) -> f64 {
    let rgb = |s: &str| -> Option<[f64; 3]> {
        let h = s.strip_prefix('#')?;
        let v = u32::from_str_radix(h, 16).ok()?;
        Some([
            f64::from((v >> 16) & 255),
            f64::from((v >> 8) & 255),
            f64::from(v & 255),
        ])
    };
    match (rgb(a), rgb(b)) {
        (Some(x), Some(y)) => {
            ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt()
        }
        _ => f64::MAX,
    }
}

/// 和第一位、合唱色分得開的那幾色（太接近的跳過；全部都太接近時用整份）。
fn usable(o: &Singers) -> Vec<String> {
    let v: Vec<String> = o
        .palette
        .iter()
        .filter(|c| distance(c, &o.first) >= 90.0 && distance(c, &o.chorus) >= 90.0)
        .cloned()
        .collect();
    if v.is_empty() { o.palette.clone() } else { v }
}
/// 合唱色的預設（PV-171）。
pub const CHORUS_DEFAULT: &str = "#ffc20e";

/// 演唱者標示的選項（顯示時間軸的 [`super::Options`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Singers {
    pub style: Style,
    /// 整首只有一位演唱者時也標（V-2 的開關，預設關）
    pub single: bool,
    /// 多人同唱時合成一個名牌（預設各自一個）
    pub merged: bool,
    /// 第一位的顏色（你的已唱色）
    pub first: String,
    pub chorus: String,
    /// 你的「名字 → 顏色」表（鍵是 [`name_key`] 之後的）
    pub table: BTreeMap<String, String>,
    pub palette: Vec<String>,
    /// 照演唱者表的順序（「管理演唱者」改過順序），不照唱的句數
    pub by_list: bool,
}

impl Default for Singers {
    fn default() -> Self {
        Singers {
            style: Style::PlateColor,
            single: false,
            merged: false,
            first: "#40b0ff".to_string(),
            chorus: CHORUS_DEFAULT.to_string(),
            table: BTreeMap::new(),
            palette: PALETTE.iter().map(|x| (*x).to_string()).collect(),
            by_list: false,
        }
    }
}

/// 名字比對用的鍵：相容分解、小寫、前後空白去掉；中點類、`'` 與 `’` 各視為同一個。
#[must_use]
pub fn name_key(name: &str) -> String {
    name.trim()
        .nfkc()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '’' => '\'',
            c if crate::chars::is_middle_dot(c) => '・',
            c => c,
        })
        .collect()
}

/// `#rrggbb`（小寫）；不合的回 None。
#[must_use]
pub fn hex(s: &str) -> Option<String> {
    let s = s.trim();
    let h = s.strip_prefix('#')?;
    (h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

/// 一個名牌。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Plate {
    pub name: String,
    pub color: String,
    /// 名字的字型分段（照文字系統；名牌用字型表，否則會用系統預設字型）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<super::Run>,
    /// 名字的讀音照字分段（singer-display §3.7 藍圖）：漢字那幾段帶讀音、假名照原樣不標；
    /// 演唱者表沒有讀音、或讀音和名字一樣時是空的
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ruby: Vec<PlateSeg>,
}

/// 名牌名字的一段（[`Plate::ruby`]）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PlateSeg {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rt: Option<String>,
}

fn is_kanji(c: char) -> bool {
    matches!(c, '々' | '〆' | 'ヶ' | 'ヵ')
        || crate::chars::class_of(c) == Some(crate::chars::Class::Letter(crate::chars::Letter::Han))
}

/// 平假名、片假名當成一樣（一個字對一個字，位置不變）。
fn fold(c: char) -> char {
    match c {
        '\u{30A1}'..='\u{30F6}' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

/// 名字照讀音分段：名字切成漢字段與其他段，其他段（假名等）在讀音裡當錨點對上，漢字段拿錨點之間的讀音。
/// 對不上（讀音不是照名字唸的）時整個名字一段、帶整段讀音；讀音和名字一樣（平假名、片假名當成一樣）時沒有讀音。
#[must_use]
pub fn ruby_segments(name: &str, reading: &str) -> Vec<PlateSeg> {
    let key =
        |s: &str| -> Vec<char> { s.chars().filter(|c| !c.is_whitespace()).map(fold).collect() };
    let rd: Vec<char> = reading.chars().filter(|c| !c.is_whitespace()).collect();
    let rk: Vec<char> = rd.iter().copied().map(fold).collect();
    if rk.is_empty() || key(name) == rk {
        return Vec::new();
    }
    // 名字的段：（文字, 是不是漢字）
    let mut runs: Vec<(String, bool)> = Vec::new();
    for c in name.chars() {
        let k = is_kanji(c);
        match runs.last_mut() {
            Some((t, kk)) if *kk == k || c.is_whitespace() => t.push(c),
            _ => runs.push((c.to_string(), k)),
        }
    }
    if !runs.iter().any(|r| r.1) {
        return Vec::new();
    }
    // 回溯找每一段在讀音裡的起點（名字很短，直接試）
    fn place(
        runs: &[(String, bool)],
        i: usize,
        p: usize,
        rk: &[char],
        cut: &mut Vec<usize>,
    ) -> bool {
        if i == runs.len() {
            return p == rk.len();
        }
        let (t, kanji) = &runs[i];
        if *kanji {
            // 漢字段至少一個讀音字；結束點由下一段（假名錨點）決定，最後一段吃到底
            if i + 1 == runs.len() {
                if p < rk.len() {
                    cut.push(rk.len());
                    return true;
                }
                return false;
            }
            for q in p + 1..rk.len() {
                cut.push(q);
                if place(runs, i + 1, q, rk, cut) {
                    return true;
                }
                cut.pop();
            }
            false
        } else {
            let k: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).map(fold).collect();
            if rk.len() >= p + k.len() && rk[p..p + k.len()] == k[..] {
                cut.push(p + k.len());
                if place(runs, i + 1, p + k.len(), rk, cut) {
                    return true;
                }
                cut.pop();
            }
            false
        }
    }
    let mut cut = Vec::new();
    if !place(&runs, 0, 0, &rk, &mut cut) {
        return vec![PlateSeg {
            text: name.to_string(),
            rt: Some(rd.iter().collect()),
        }];
    }
    let mut p = 0;
    runs.into_iter()
        .zip(cut)
        .map(|((t, kanji), q)| {
            let seg = PlateSeg {
                text: t,
                rt: kanji.then(|| rd[p..q].iter().collect()),
            };
            p = q;
            seg
        })
        .collect()
}

#[cfg(test)]
mod ruby_tests {
    use super::*;

    fn show(v: &[PlateSeg]) -> String {
        v.iter()
            .map(|s| match &s.rt {
                Some(r) => format!("{}({r})", s.text),
                None => s.text.clone(),
            })
            .collect()
    }

    #[test]
    fn only_kanji_get_the_reading() {
        assert_eq!(
            show(&ruby_segments("星川ミオ", "ほしかわミオ")),
            "星川(ほしかわ)ミオ"
        );
        assert_eq!(
            show(&ruby_segments("星川ミオ", "ほしかわみお")),
            "星川(ほしかわ)ミオ"
        );
        assert_eq!(
            show(&ruby_segments("春風リコ", "はるかぜリコ")),
            "春風(はるかぜ)リコ"
        );
        assert_eq!(show(&ruby_segments("月影", "つきかげ")), "月影(つきかげ)");
        assert_eq!(
            show(&ruby_segments("夏野 ユキ", "なつの ゆき")),
            "夏野 (なつの)ユキ"
        );
        assert_eq!(show(&ruby_segments("さゐ子", "さいこ")), "さゐ子(さいこ)");
        // 讀音和名字一樣、或名字沒有漢字：不標
        assert!(ruby_segments("ミオ", "みお").is_empty());
        assert!(ruby_segments("YUKI", "ゆき").is_empty());
    }
}

/// 一位演唱者的顏色從哪來（管理演唱者的顏色欄）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// 演唱者表裡設的（專案、這首記住的設定）
    Own,
    /// 你的「名字 → 顏色」表（桌面歌詞設定）
    Table,
    /// 第一位：你的已唱色
    First,
    /// 色盤的第 n 色（從 1 數）
    Palette(usize),
    /// 「全員」那一類：合唱色
    Chorus,
}

/// 這首的演唱者：id → （名字, 顏色, 是不是「全員」）。
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub by_id: BTreeMap<Id, (String, String, bool)>,
    /// 名字照讀音的分段（讀音和名字不同的那幾位；singer-display §3.7 藍圖）
    pub ruby: BTreeMap<Id, Vec<PlateSeg>>,
    /// 每位的顏色從哪來；沒唱到的不在裡面（還沒有顏色）
    pub sources: BTreeMap<Id, Source>,
    /// 要不要標（整首只有一位、又沒開「也標」時不標）
    pub shown: bool,
}

/// 主歌詞與同時歌詞軌的行：每位唱了幾句、第一次出場的位置。
fn lines_sung(doc: &Document) -> BTreeMap<Id, (usize, usize)> {
    let mut count: BTreeMap<Id, (usize, usize)> = BTreeMap::new();
    let mut seen = 0usize;
    for t in &doc.tracks {
        if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
            continue;
        }
        for l in &t.lines {
            for id in &l.singers {
                let e = count.entry(*id).or_insert((0, seen));
                e.0 += 1;
                seen += 1;
            }
        }
    }
    count
}

/// 照唱的句數排的名次：唱過的個人與團體在前，沒唱到的與「全員」照表裡的順序接在後面。
#[must_use]
pub fn ranked(doc: &Document) -> Vec<Id> {
    let count = lines_sung(doc);
    let (mut sung, rest): (Vec<_>, Vec<_>) = doc
        .singers
        .iter()
        .partition(|s| s.kind != SingerKind::All && count.contains_key(&s.id));
    sung.sort_by_key(|s| {
        let (n, first) = count.get(&s.id).copied().unwrap_or_default();
        (std::cmp::Reverse(n), first)
    });
    sung.into_iter().chain(rest).map(|s| s.id).collect()
}

impl Resolved {
    /// 整首算一次。
    #[must_use]
    pub fn build(doc: &Document, o: &Singers) -> Resolved {
        let count = lines_sung(doc);
        let kind_of = |id: &Id| doc.singers.iter().find(|s| s.id == *id);
        let mut people: Vec<(Id, usize, usize)> = count
            .iter()
            .filter(|(id, _)| kind_of(id).is_some_and(|s| s.kind != SingerKind::All))
            .map(|(id, (n, first))| (*id, *n, *first))
            .collect();
        if o.by_list {
            people.sort_by_key(|p| doc.singers.iter().position(|s| s.id == p.0));
        } else {
            people.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
        }
        let distinct = count.len();
        let mut by_id = BTreeMap::new();
        let mut ruby = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let mut next = 0usize;
        let palette = usable(o);
        // 自己設的＞「名字 → 顏色」表
        let given = |s: &crate::ir::Singer| {
            s.color
                .as_deref()
                .and_then(hex)
                .map(|c| (c, Source::Own))
                .or_else(|| {
                    o.table
                        .get(&name_key(&s.name))
                        .and_then(|c| hex(c))
                        .map(|c| (c, Source::Table))
                })
        };
        for (rank, (id, _, _)) in people.iter().enumerate() {
            let Some(s) = kind_of(id) else { continue };
            let (color, source) = given(s).unwrap_or_else(|| {
                if rank == 0 {
                    (o.first.clone(), Source::First)
                } else {
                    let c = palette.get(next % palette.len().max(1)).cloned();
                    next += 1;
                    match c {
                        Some(c) => (c, Source::Palette(next)),
                        None => (o.first.clone(), Source::First),
                    }
                }
            });
            let segs = s
                .reading
                .as_deref()
                .map(|r| ruby_segments(&s.name, r))
                .unwrap_or_default();
            if !segs.is_empty() {
                ruby.insert(*id, segs);
            }
            by_id.insert(*id, (s.name.clone(), color, false));
            sources.insert(*id, source);
        }
        for id in count.keys() {
            if let Some(s) = kind_of(id)
                && s.kind == SingerKind::All
            {
                let (color, source) =
                    given(s).unwrap_or_else(|| (o.chorus.clone(), Source::Chorus));
                let segs = s
                    .reading
                    .as_deref()
                    .map(|r| ruby_segments(&s.name, r))
                    .unwrap_or_default();
                if !segs.is_empty() {
                    ruby.insert(*id, segs);
                }
                by_id.insert(*id, (s.name.clone(), color, true));
                sources.insert(*id, source);
            }
        }
        Resolved {
            by_id,
            ruby,
            sources,
            shown: distinct >= 2 || (distinct == 1 && o.single),
        }
    }

    /// 一行的標示：（名牌, 這一句的已唱色, 照原文字時句首的字）。
    #[must_use]
    pub fn row(&self, ids: &[Id], o: &Singers) -> (Vec<Plate>, Option<String>, Option<String>) {
        if !self.shown || ids.is_empty() {
            return (Vec::new(), None, None);
        }
        let who: Vec<&(String, String, bool)> =
            ids.iter().filter_map(|id| self.by_id.get(id)).collect();
        let segs: Vec<Option<&Vec<PlateSeg>>> = ids
            .iter()
            .filter(|id| self.by_id.contains_key(id))
            .map(|id| self.ruby.get(id))
            .collect();
        if who.is_empty() {
            return (Vec::new(), None, None);
        }
        let chorus = who.len() >= 2 || who.iter().any(|w| w.2);
        if o.style == Style::Text {
            let names: Vec<&str> = who.iter().map(|w| w.0.as_str()).collect();
            return (Vec::new(), None, Some(format!("{}：", names.join("・"))));
        }
        let sung = o.style.colors().then(|| {
            if chorus {
                o.chorus.clone()
            } else {
                who[0].1.clone()
            }
        });
        let plates = if !o.style.plates() {
            Vec::new()
        } else if o.merged && who.len() >= 2 {
            vec![Plate {
                name: who
                    .iter()
                    .map(|w| w.0.as_str())
                    .collect::<Vec<_>>()
                    .join("・"),
                color: o.chorus.clone(),
                runs: Vec::new(),
                // 合成一個名牌：各位的分段用「・」接起來（沒有讀音的那位整個名字不標）
                ruby: if segs.iter().any(Option::is_some) {
                    let mut v: Vec<PlateSeg> = Vec::new();
                    for (k, (w, s)) in who.iter().zip(&segs).enumerate() {
                        if k > 0 {
                            v.push(PlateSeg {
                                text: "・".into(),
                                rt: None,
                            });
                        }
                        match s {
                            Some(s) => v.extend(s.iter().cloned()),
                            None => v.push(PlateSeg {
                                text: w.0.clone(),
                                rt: None,
                            }),
                        }
                    }
                    v
                } else {
                    Vec::new()
                },
            }]
        } else {
            who.iter()
                .zip(&segs)
                .map(|(w, s)| Plate {
                    name: w.0.clone(),
                    color: w.1.clone(),
                    runs: Vec::new(),
                    ruby: s.cloned().unwrap_or_default(),
                })
                .collect()
        };
        (plates, sung, None)
    }
}
