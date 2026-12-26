//! 假名行的對齊（authoring-conventions §6.5）。
//!
//! T（對象：主行或前面的候選行）切成可讀段（連續的漢字、諺文、一個拉丁或其他文字的詞、連續的數字）與
//! 字面段（假名、標點、符號、空白）；C（候選行）的每個字都要有著落：假名對到字面段的假名或可讀段的讀音，
//! 漢字與其他字母要是 T 的字原樣出現，標點、符號、空白可以多。用動態規劃找對法：先比同值錨點的個數、
//! 再比落在單位邊界上的標籤個數；一樣好的對法有好幾種時，取它們共同的分界，兩個分界之間不只一種對法的
//! 合成一份讀音（不猜分界）。依據 (c) 在一樣好的對法裡找「每一段漢字都符合」的那一種。
//!
//! 字的單位是純量值（§6 的字數）；組合符號跟著前一個字分類（chars）。

use std::collections::BTreeMap;

use unicode_normalization::UnicodeNormalization;

use crate::chars::{self, Class, Letter};
use crate::ir::Ms;
use crate::unicode;

/// T 的字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TK {
    /// 字面段的假名。
    Kana,
    /// 字面段的標點、符號、空白。
    Neutral,
    /// 可讀段。
    Read(RK),
}

/// 可讀段的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RK {
    Han,
    Hangul,
    Word,
    Digit,
}

impl RK {
    /// 一個字最多對到幾個假名（§6.5）。
    fn limit(self) -> usize {
        match self {
            RK::Han => 6,
            RK::Hangul | RK::Digit => 4,
            RK::Word => 5,
        }
    }
}

/// C 的字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CK {
    Kana,
    Neutral,
    /// 漢字、字母、數字：只能原樣出現。
    Other,
}

/// 對齊的對象（T）。
#[derive(Clone, Debug)]
pub(crate) struct Target {
    chars: Vec<char>,
    kinds: Vec<TK>,
    /// 可讀段的字所在那一段的結尾（不含）；字面段的字是自己的下一個位置。
    run_end: Vec<usize>,
    /// 每個字屬於第幾個單位。
    unit_of: Vec<usize>,
    /// 這個字是單位的錨點：單位裡第一個不是標點、符號、空白的字（單位的開始屬於第一個發聲的字，
    /// ir-reference §12 IR-13）；整個單位都是標點、符號、空白時沒有錨點。
    anchor: Vec<bool>,
    /// 從這個字起、同一段可讀段裡第一個可以檢查依據 (c) 的漢字（不含 `々`）的位置。
    next_han: Vec<Option<usize>>,
    /// 每個單位的有效開始（標籤座標）。
    unit_value: Vec<Option<Ms>>,
}

/// 被對齊的行（C）。
#[derive(Clone, Debug)]
pub(crate) struct Cand {
    chars: Vec<char>,
    kinds: Vec<CK>,
    /// 算在這個字上的開始標籤（落在多出來的標點、符號、空白上的，算在下一個字上）。
    tag: Vec<Option<Ms>>,
    /// 從這個字起的讀音的第一拍（依據 (c) 用；開頭是 `ー` 或 `っ` 的是 None）。
    mora: Vec<Option<String>>,
}

/// 小寫的「和前一拍合成一拍」的假名（char-classes §4.1，換成平假名之後）。
fn small_joining(c: char) -> bool {
    matches!(
        c as u32,
        0x3083 | 0x3085 | 0x3087 | 0x308E
            | 0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049
            | 0x1B132 | 0x1B150..=0x1B152 | 0x31F0..=0x31FF | 0x1B167
    )
}

/// 讀音不會用這個字開頭：撥音、促音、長音、小寫的拗音與捨て仮名（全半形、平片假名都算）。
fn bad_reading_start(c: char) -> bool {
    let k: String = kana_key(c);
    let Some(h) = k.chars().next() else {
        return false;
    };
    matches!(h, 'ん' | 'っ' | 'ー') || small_joining(h)
}

/// 比較假名用：NFKC、換成平假名（§6.5 字面段的比法）。
fn kana_key(c: char) -> String {
    std::iter::once(c).nfkc().map(chars::to_hiragana).collect()
}

fn nfkc(c: char) -> String {
    std::iter::once(c).nfkc().collect()
}

/// 單位的文字與開始，建 T。`unit_value` 是各單位的有效開始。
pub(crate) fn target(units: &[&str], unit_value: &[Option<Ms>]) -> Target {
    let mut chars = Vec::new();
    let mut unit_of = Vec::new();
    for (u, text) in units.iter().enumerate() {
        for c in text.chars() {
            chars.push(c);
            unit_of.push(u);
        }
    }
    let classes = chars::classes(&chars.iter().collect::<String>());
    let mut kinds: Vec<TK> = classes
        .iter()
        .zip(&chars)
        .map(|(k, &c)| match k {
            Class::Letter(Letter::Kana) if matches!(c, 'ヶ' | 'ヵ' | 'ゕ' | 'ゖ') => {
                TK::Read(RK::Han)
            }
            Class::Letter(Letter::Kana) => TK::Kana,
            Class::Letter(Letter::Han) => TK::Read(RK::Han),
            Class::Letter(Letter::Hangul) => TK::Read(RK::Hangul),
            Class::Letter(Letter::Latin | Letter::Other(_)) => TK::Read(RK::Word),
            Class::Number => TK::Read(RK::Digit),
            Class::Neutral => TK::Neutral,
        })
        .collect();
    // 詞中的 `'` 與 `-`（char-classes §6.2）、和字母緊接的數字算詞的一部分
    let word = |k: Option<&TK>| matches!(k, Some(TK::Read(RK::Word)));
    for i in 1..chars.len().saturating_sub(1) {
        if matches!(chars[i], '\'' | '’' | '-' | '‐' | '‑')
            && word(kinds.get(i - 1))
            && word(kinds.get(i + 1))
        {
            kinds[i] = TK::Read(RK::Word);
        }
    }
    loop {
        let mut changed = false;
        for i in 0..chars.len() {
            if kinds[i] == TK::Read(RK::Digit)
                && ((i > 0 && word(kinds.get(i - 1))) || word(kinds.get(i + 1)))
            {
                kinds[i] = TK::Read(RK::Word);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let n = chars.len();
    let mut anchor = vec![false; n];
    let mut seen_unit: Option<usize> = None;
    for i in 0..n {
        if kinds[i] != TK::Neutral && seen_unit != Some(unit_of[i]) {
            anchor[i] = true;
            seen_unit = Some(unit_of[i]);
        }
    }
    let mut run_end = vec![0; n];
    let mut i = n;
    while i > 0 {
        i -= 1;
        run_end[i] = match kinds[i] {
            TK::Read(rk) if i + 1 < n && kinds[i + 1] == TK::Read(rk) => run_end[i + 1],
            _ => i + 1,
        };
    }
    let mut next_han = vec![None; n];
    for i in (0..n).rev() {
        let here = kinds[i] == TK::Read(RK::Han)
            && chars[i] != '々'
            && chars::class_of(chars[i]) == Some(Class::Letter(Letter::Han));
        next_han[i] = if here {
            Some(i)
        } else if i + 1 < run_end[i] {
            next_han[i + 1]
        } else {
            None
        };
    }
    Target {
        chars,
        kinds,
        run_end,
        unit_of,
        anchor,
        next_han,
        unit_value: unit_value.to_vec(),
    }
}

/// [`cand`] 把落在標點、符號、空白上的標籤算到下一個字上時，被同一個字上後來的標籤蓋掉的那些：（原本所在的字, 值）。
pub(crate) fn overwritten(text: &str, tags: &[(usize, Ms)]) -> Vec<(char, Ms)> {
    let chars: Vec<char> = text.chars().collect();
    let neutral: Vec<bool> = chars::classes(text)
        .into_iter()
        .map(|k| matches!(k, Class::Neutral))
        .collect();
    let mut at: BTreeMap<usize, Vec<(char, Ms)>> = BTreeMap::new();
    for &(p, v) in tags {
        let mut q = p;
        while q < chars.len() && neutral[q] {
            q += 1;
        }
        if q < chars.len()
            && let Some(&ch) = chars.get(p)
        {
            at.entry(q).or_default().push((ch, v));
        }
    }
    at.into_values()
        .flat_map(|mut v| {
            v.pop();
            v
        })
        .collect()
}

/// 候選行：字與標籤（`tags`：純量值位置 → 開始標籤的值，位置照遞增排）。
pub(crate) fn cand(text: &str, tags: &[(usize, Ms)]) -> Cand {
    let chars: Vec<char> = text.chars().collect();
    let kinds: Vec<CK> = chars::classes(text)
        .into_iter()
        .map(|k| match k {
            Class::Letter(Letter::Kana) => CK::Kana,
            Class::Neutral => CK::Neutral,
            _ => CK::Other,
        })
        .collect();
    let mut tag = vec![None; chars.len()];
    for &(p, v) in tags {
        // 落在多出來的標點、符號、空白上的，算在下一個字上；後面沒有字的是行尾（這裡不算）
        let mut q = p;
        while q < chars.len() && kinds[q] == CK::Neutral {
            q += 1;
        }
        if q < chars.len() {
            tag[q] = Some(v);
        }
    }
    let norm: Vec<char> = chars
        .iter()
        .map(|&ch| {
            let s: String = std::iter::once(unicode::width_fold(ch))
                .collect::<String>()
                .nfd()
                .filter(|&x| x != '\u{3099}' && x != '\u{309A}')
                .collect();
            s.chars().next().map_or(ch, chars::to_hiragana)
        })
        .collect();
    let mora = (0..chars.len())
        .map(|j| {
            let first = norm[j];
            if matches!(first, 'ー' | 'っ') {
                return None;
            }
            let mut m = String::from(first);
            if let Some(&nx) = norm.get(j + 1)
                && kinds.get(j + 1) == Some(&CK::Kana)
                && small_joining(nx)
            {
                m.push(nx);
            }
            Some(m)
        })
        .collect();
    Cand {
        chars,
        kinds,
        tag,
        mora,
    }
}

impl Target {
    pub(crate) fn len(&self) -> usize {
        self.chars.len()
    }

    /// 有可讀段。
    pub(crate) fn has_readable(&self) -> bool {
        self.kinds.iter().any(|k| matches!(k, TK::Read(_)))
    }

    /// 字面段裡有假名。
    pub(crate) fn has_literal_kana(&self) -> bool {
        self.kinds.contains(&TK::Kana)
    }

    /// 有漢字。
    pub(crate) fn has_han(&self) -> bool {
        self.kinds.contains(&TK::Read(RK::Han))
    }

    /// 字面段的假名（比較用的寫法）。
    pub(crate) fn literal_kana(&self) -> Vec<String> {
        self.chars
            .iter()
            .zip(&self.kinds)
            .filter(|(_, k)| **k == TK::Kana)
            .map(|(&c, _)| kana_key(c))
            .collect()
    }

    fn han(&self) -> Vec<String> {
        self.chars
            .iter()
            .zip(&self.kinds)
            .filter(|(_, k)| **k == TK::Read(RK::Han))
            .map(|(&c, _)| nfkc(c))
            .collect()
    }

    /// 單位的錨點（見 `anchor`）。
    pub(crate) fn is_anchor(&self, i: usize) -> bool {
        self.anchor[i]
    }
}

impl Cand {
    pub(crate) fn len(&self) -> usize {
        self.chars.len()
    }

    fn kana_count(&self) -> usize {
        self.kinds.iter().filter(|k| **k == CK::Kana).count()
    }

    fn han(&self) -> Vec<String> {
        self.chars
            .iter()
            .zip(chars::classes(&self.chars.iter().collect::<String>()))
            .filter(|(_, k)| *k == Class::Letter(Letter::Han))
            .map(|(&c, _)| nfkc(c))
            .collect()
    }

    /// 算在第 q 個字上的開始標籤。
    pub(crate) fn tag(&self, q: usize) -> Option<Ms> {
        self.tag.get(q).copied().flatten()
    }

    /// 第 a～b 個字（不含 b）。
    pub(crate) fn slice(&self, a: usize, b: usize) -> String {
        self.chars[a..b].iter().collect()
    }

    /// C 的假名（比較用的寫法）。
    pub(crate) fn kana(&self) -> Vec<String> {
        self.chars
            .iter()
            .zip(&self.kinds)
            .filter(|(_, k)| **k == CK::Kana)
            .map(|(&c, _)| kana_key(c))
            .collect()
    }
}

/// 對齊結果的一段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Elem {
    /// T 的範圍。
    pub t: (usize, usize),
    /// C 的範圍。
    pub c: (usize, usize),
    pub kind: ElemKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ElemKind {
    /// 字面段的假名對到假名（平片假名、全半形的差異不存，§6.12 A-1）。
    Literal,
    /// 可讀段原樣出現（不建讀音）。
    Verbatim,
    /// 讀音：T 的範圍讀成 C 的範圍。
    Reading,
    /// 對不上（部分對齊才有）：T 的範圍與 C 的範圍都不配對，不建讀音（
    /// 整行假名有一處對不上時，對得上的照常標、只有對不上的那一段不標）。
    Unresolved,
}

/// 對齊成功的結果。
#[derive(Clone, Debug)]
pub(crate) struct Aligned {
    pub elems: Vec<Elem>,
    /// 依據 (a)。
    pub a: bool,
    /// 依據 (b)。
    pub b: bool,
    /// 依據 (c)（還沒看「日文為主」）。
    pub c: bool,
    /// 對不上的那幾段在 T 裡的文字（部分對齊才有；辨識結果列出來給你看）。
    pub unresolved: Vec<String>,
}

/// （對不上的字數的負值、同值錨點數、邊界上的標籤數）：照順序比，越大越好。完整對齊時第一項永遠是 0。
type Score = (i64, u32, u32);

/// 路線的一步：起點、這一步建的段（種類與終點）、終點。
type Step = (
    usize,
    usize,
    Option<(ElemKind, usize, usize)>,
    (usize, usize),
);

fn add(s: Score, g: Score) -> Score {
    (s.0 + g.0, s.1 + g.1, s.2 + g.2)
}

/// 一步。
#[derive(Clone, Copy, Debug)]
struct Move {
    to: (usize, usize, usize),
    gain: Score,
    elem: Option<(ElemKind, usize, usize)>,
    /// 這一步是不是第一個漢字段（給 (c) 的限制版用）：Some(符合)。
    han_ok: Option<bool>,
}

const P1: u64 = (1 << 61) - 1;
const P2: u64 = 1_000_000_007;

fn mulmod(a: u64, b: u64, p: u64) -> u64 {
    u64::try_from((u128::from(a) * u128::from(b)) % u128::from(p)).unwrap_or(0)
}

struct Dp<'a> {
    t: &'a Target,
    c: &'a Cand,
    /// 部分對齊：多一種「對不上」的步驟（[`align_partial`]）。
    partial: bool,
    /// 必須和對面配對的標點（不是空白、兩行裡出現的次數一樣）：不能各自略過，免得讀音跨過標點
    /// （例：「前線！故郷(くに)」把「せん」挪過「！」配給「故郷」）。
    must_t: Vec<bool>,
    must_c: Vec<bool>,
}

impl<'a> Dp<'a> {
    fn new(t: &'a Target, c: &'a Cand, partial: bool) -> Self {
        use std::collections::BTreeMap;
        let mut nt: BTreeMap<String, usize> = BTreeMap::new();
        let mut nc: BTreeMap<String, usize> = BTreeMap::new();
        for (&ch, &k) in t.chars.iter().zip(&t.kinds) {
            if k == TK::Neutral && !ch.is_whitespace() {
                *nt.entry(nfkc(ch)).or_default() += 1;
            }
        }
        for (&ch, &k) in c.chars.iter().zip(&c.kinds) {
            if k == CK::Neutral && !ch.is_whitespace() {
                *nc.entry(nfkc(ch)).or_default() += 1;
            }
        }
        let paired = |ch: char| {
            let k = nfkc(ch);
            !ch.is_whitespace() && nt.get(&k).is_some_and(|a| nc.get(&k) == Some(a))
        };
        let must_t = t
            .chars
            .iter()
            .zip(&t.kinds)
            .map(|(&ch, &k)| k == TK::Neutral && paired(ch))
            .collect();
        let must_c = c
            .chars
            .iter()
            .zip(&c.kinds)
            .map(|(&ch, &k)| k == CK::Neutral && paired(ch))
            .collect();
        Dp {
            t,
            c,
            partial,
            must_t,
            must_c,
        }
    }
}

/// 部分對齊的「對不上」一段的上限：T 最多幾個字、C 最多幾個字（擋住把整行都當成對不上）。
const GAP_T: usize = 8;
const GAP_C: usize = 12;

impl Dp<'_> {
    fn idx(&self, i: usize, j: usize, f: usize) -> usize {
        ((i * (self.c.len() + 1)) + j) * 2 + f
    }

    fn tag_gain(&self, i: usize, j: usize) -> Score {
        if !self.t.anchor[i] {
            return (0, 0, 0);
        }
        match self.c.tag[j] {
            None => (0, 0, 0),
            Some(v) => (
                0,
                u32::from(self.t.unit_value[self.t.unit_of[i]] == Some(v)),
                1,
            ),
        }
    }

    fn split_ok(&self, i: usize, j: usize) -> bool {
        self.t.anchor[i]
            && self.c.tag[j].is_some()
            && self.c.tag[j] == self.t.unit_value[self.t.unit_of[i]]
    }

    /// (c)：漢字段的讀音第一拍和第一個漢字的 kJapanese 讀音的第一拍相同。None＝沒有可以檢查的漢字。
    fn c_check(&self, i: usize, i2: usize, j: usize) -> Option<bool> {
        let h = self.t.next_han[i].filter(|&h| h < i2)?;
        Some(
            self.c.mora[j]
                .as_deref()
                .is_some_and(|m| unicode::first_morae(self.t.chars[h]).contains(&m)),
        )
    }

    fn moves(&self, i: usize, j: usize, f: usize, out: &mut Vec<Move>) {
        let (n, m) = (self.t.len(), self.c.len());
        out.clear();
        let tk = self.t.kinds.get(i).copied();
        let ck = self.c.kinds.get(j).copied();
        let must_t = i < n && self.must_t[i];
        let must_c = j < m && self.must_c[j];
        if tk == Some(TK::Neutral) && !must_t {
            out.push(Move {
                to: (i + 1, j, 0),
                gain: (0, 0, 0),
                elem: None,
                han_ok: None,
            });
        }
        // 兩邊同一個必須配對的標點：一起走
        if must_t && must_c && nfkc(self.t.chars[i]) == nfkc(self.c.chars[j]) {
            out.push(Move {
                to: (i + 1, j + 1, 0),
                gain: (0, 0, 0),
                elem: None,
                han_ok: None,
            });
        }
        if ck == Some(CK::Neutral) && !must_c && (i == n || tk != Some(TK::Neutral) || must_t) {
            out.push(Move {
                to: (i, j + 1, f),
                gain: (0, 0, 0),
                elem: None,
                han_ok: None,
            });
        }
        if i < n && j < m {
            if tk == Some(TK::Kana)
                && ck == Some(CK::Kana)
                && f == 0
                && kana_key(self.t.chars[i]) == kana_key(self.c.chars[j])
            {
                out.push(Move {
                    to: (i + 1, j + 1, 0),
                    gain: self.tag_gain(i, j),
                    elem: Some((ElemKind::Literal, i + 1, j + 1)),
                    han_ok: None,
                });
            }
            if let Some(TK::Read(_)) = tk
                && nfkc(self.t.chars[i]) == nfkc(self.c.chars[j])
            {
                out.push(Move {
                    to: (i + 1, j + 1, 0),
                    gain: self.tag_gain(i, j),
                    elem: Some((ElemKind::Verbatim, i + 1, j + 1)),
                    han_ok: None,
                });
            }
            // 讀音不能用「ん」「っ」「ー」或小寫假名開頭（日文的讀音不會這樣開始）：標點可以兩邊各自略過，
            // 不擋的話會把「ん」挪過「！」配給後面的詞（例：「前線！故郷(くに)」讀成「線〔せ〕」「故郷〔ん〕」）
            if let Some(TK::Read(rk)) = tk
                && ck == Some(CK::Kana)
                && !bad_reading_start(self.c.chars[j])
                && (f == 0 || self.split_ok(i, j))
            {
                let end = self.t.run_end[i];
                let mut lim = 0usize;
                for i2 in i + 1..=end {
                    lim += rk.limit();
                    let nf = usize::from(i2 < end);
                    // 讀音裡可以夾空白（C 可以多空白，§6.5；例：名字的讀音「やまもと はなこ」）：空白不算假名數、
                    // 讀音的頭尾不能是空白，讀音文字不含空白（讀音段建出來時拿掉，apply.rs）
                    let mut j2 = j + 1;
                    let mut kana = 0usize;
                    while j2 <= m {
                        let k = self.c.kinds[j2 - 1];
                        if k == CK::Kana {
                            kana += 1;
                            if kana > lim {
                                break;
                            }
                            let han_ok = if rk == RK::Han {
                                self.c_check(i, i2, j)
                            } else {
                                None
                            };
                            out.push(Move {
                                to: (i2, j2, nf),
                                gain: self.tag_gain(i, j),
                                elem: Some((ElemKind::Reading, i2, j2)),
                                han_ok,
                            });
                        } else if !(k == CK::Neutral
                            && self.c.chars[j2 - 1].is_whitespace()
                            && self.c.kinds.get(j2) == Some(&CK::Kana))
                        {
                            break;
                        }
                        j2 += 1;
                    }
                }
            }
        }
        if self.partial && f == 0 {
            self.gap_moves(i, j, out);
        }
    }

    /// 部分對齊的「對不上」：從可讀段的開頭起，T 的一段或幾段（到某一段的結尾、最多 GAP_T 個字）配 C 的
    /// 0～GAP_C 個字，都不配對。代價是兩邊的字數。
    fn gap_moves(&self, i: usize, j: usize, out: &mut Vec<Move>) {
        let (n, m) = (self.t.len(), self.c.len());
        let starts_run = matches!(self.t.kinds.get(i), Some(TK::Read(_)))
            && (i == 0
                || self.t.run_end[i - 1] != self.t.run_end[i]
                || self.t.kinds[i - 1] != self.t.kinds[i]);
        if !starts_run {
            return;
        }
        let mut i2 = self.t.run_end[i];
        while i2 <= n && i2 - i <= GAP_T {
            for j2 in j..=m.min(j + GAP_C) {
                out.push(Move {
                    to: (i2, j2, 0),
                    gain: (-(((i2 - i) + (j2 - j)) as i64), 0, 0),
                    elem: Some((ElemKind::Unresolved, i2, j2)),
                    han_ok: None,
                });
            }
            if i2 >= n {
                break;
            }
            i2 = self.t.run_end[i2];
        }
    }

    /// 實際工作量的上界：每個可讀字能延伸的段長總和 × C 每個假名能接的假名段長總和。
    fn work(&self) -> u64 {
        let tr: u64 = (0..self.t.len())
            .filter(|&i| matches!(self.t.kinds[i], TK::Read(_)))
            .map(|i| (self.t.run_end[i] - i) as u64)
            .sum();
        let mut ck: u64 = 0;
        let mut run = 0u64;
        for k in self.c.kinds.iter().rev() {
            run = if *k == CK::Kana { run + 1 } else { 0 };
            ck += run;
        }
        tr.saturating_mul(ck.max(1))
    }
}

/// 對齊；不合前提、對不上都回 None。`work_cap` 是實際工作量（轉移數的上界，只由輸入決定）的上限：
/// 超過時當作對不上——§6.1「兩行字數相乘」不能代表可讀段很長時的實際花費，這一條擋住病態的長行。
pub(crate) fn align(t: &Target, c: &Cand, work_cap: u64) -> Option<Aligned> {
    align_inner(t, c, work_cap, false)
}

/// 部分對齊（authoring-conventions §6.6 第 5 步）：完整對齊失敗時，允許幾段「對不上」，
/// 其他照完整對齊的規則；對不上的字數最少的對法優先。成立的條件：至少有一段讀音對上，而且對不上的可讀字
/// 不超過 T 全部可讀字的一半。不成立回 None（照舊整行放進 reading_unaligned）。
pub(crate) fn align_partial(t: &Target, c: &Cand, work_cap: u64) -> Option<Aligned> {
    let a = align_inner(t, c, work_cap.saturating_mul(4), true)?;
    let readable = t.kinds.iter().filter(|k| matches!(k, TK::Read(_))).count();
    let gap_readable: usize = a
        .elems
        .iter()
        .filter(|e| e.kind == ElemKind::Unresolved)
        .map(|e| {
            (e.t.0..e.t.1)
                .filter(|&k| matches!(t.kinds[k], TK::Read(_)))
                .count()
        })
        .sum();
    let any_reading = a.elems.iter().any(|e| e.kind == ElemKind::Reading);
    (any_reading && gap_readable > 0 && gap_readable * 2 <= readable).then_some(a)
}

/// 只為了指出哪裡對不上（「輸入整行假名」）：同部分對齊，不看對不上的比例。
pub(crate) fn align_loosely(t: &Target, c: &Cand, work_cap: u64) -> Option<Aligned> {
    align_inner(t, c, work_cap.saturating_mul(4), true)
}

/// 對齊的表最多幾格（兩行字數相乘）：和一對行的計算量上限相同（[`super::Budget`] 的 `pair`）。
/// 一格要一百多位元組，兩行各兩萬字就是幾十 GB；呼叫的地方通常先記帳，這裡是底線。
const MAX_CELLS: usize = 1_000_000;

fn align_inner(t: &Target, c: &Cand, work_cap: u64, partial: bool) -> Option<Aligned> {
    // 前提：T 有可讀段；完整對齊時 C 的漢字依序是 T 的漢字的子序列（部分對齊時 C 的漢字可以落在對不上的段裡）
    if !t.has_readable() || (!partial && !subsequence(&c.han(), &t.han())) {
        return None;
    }
    if t.len().saturating_mul(c.len()) > MAX_CELLS {
        return None;
    }
    let dp = Dp::new(t, c, partial);
    if dp.work() > work_cap {
        return None;
    }
    let mut buf: Vec<Move> = Vec::new();
    let (n, m) = (t.len(), c.len());
    let size = (n + 1) * (m + 1) * 2;
    let start = dp.idx(0, 0, 0);
    let end_nodes = [dp.idx(n, m, 0), dp.idx(n, m, 1)];

    // 前向：最好的分數與路數
    let mut fwd: Vec<Option<Score>> = vec![None; size];
    fwd[start] = Some((0, 0, 0));
    for i in 0..=n {
        for j in 0..=m {
            for f in 0..2 {
                let s = dp.idx(i, j, f);
                let Some(fs) = fwd[s] else { continue };
                dp.moves(i, j, f, &mut buf);
                for mo in &buf {
                    let t2 = dp.idx(mo.to.0, mo.to.1, mo.to.2);
                    let cand = add(fs, mo.gain);
                    if fwd[t2].is_none_or(|x| cand > x) {
                        fwd[t2] = Some(cand);
                    }
                }
            }
        }
    }
    let best = end_nodes.iter().filter_map(|&e| fwd[e]).max()?;
    // 後向
    let mut bwd: Vec<Option<Score>> = vec![None; size];
    for &e in &end_nodes {
        if fwd[e] == Some(best) {
            bwd[e] = Some((0, 0, 0));
        }
    }
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            for f in 0..2 {
                let s = dp.idx(i, j, f);
                if fwd[s].is_none() {
                    continue;
                }
                dp.moves(i, j, f, &mut buf);
                for mo in &buf {
                    let t2 = dp.idx(mo.to.0, mo.to.1, mo.to.2);
                    if let Some(b) = bwd[t2] {
                        let cand = add(b, mo.gain);
                        if bwd[s].is_none_or(|x| cand > x) {
                            bwd[s] = Some(cand);
                        }
                    }
                }
            }
        }
    }
    let on = |s: usize| matches!((fwd[s], bwd[s]), (Some(a), Some(b)) if add(a, b) == best);
    let opt_edge = |s: usize, mo: &Move| {
        let t2 = dp.idx(mo.to.0, mo.to.1, mo.to.2);
        on(s) && matches!((fwd[s], bwd[t2]), (Some(a), Some(b)) if add(add(a, mo.gain), b) == best)
    };
    // 路數（兩個模數）
    let mut nf = vec![(0u64, 0u64); size];
    nf[start] = (1, 1);
    for i in 0..=n {
        for j in 0..=m {
            for f in 0..2 {
                let s = dp.idx(i, j, f);
                if !on(s) || nf[s] == (0, 0) {
                    continue;
                }
                dp.moves(i, j, f, &mut buf);
                for mo in &buf {
                    if opt_edge(s, mo) {
                        let t2 = dp.idx(mo.to.0, mo.to.1, mo.to.2);
                        nf[t2] = ((nf[t2].0 + nf[s].0) % P1, (nf[t2].1 + nf[s].1) % P2);
                    }
                }
            }
        }
    }
    let mut nb = vec![(0u64, 0u64); size];
    for &e in &end_nodes {
        if on(e) {
            nb[e] = (1, 1);
        }
    }
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            for f in 0..2 {
                let s = dp.idx(i, j, f);
                if !on(s) {
                    continue;
                }
                let mut acc = nb[s];
                dp.moves(i, j, f, &mut buf);
                for mo in &buf {
                    if opt_edge(s, mo) {
                        let t2 = dp.idx(mo.to.0, mo.to.1, mo.to.2);
                        acc = ((acc.0 + nb[t2].0) % P1, (acc.1 + nb[t2].1) % P2);
                    }
                }
                nb[s] = acc;
            }
        }
    }
    let total = nb[start];
    // 每一條最佳路線都經過的 (i, j)
    let must = |i: usize, j: usize| {
        let mut sum = (0u64, 0u64);
        for f in 0..2 {
            let s = dp.idx(i, j, f);
            if on(s) {
                sum = (
                    (sum.0 + mulmod(nf[s].0, nb[s].0, P1)) % P1,
                    (sum.1 + mulmod(nf[s].1, nb[s].1, P2)) % P2,
                );
            }
        }
        sum == total
    };
    // 取一條最佳路線（照 moves 的順序取第一個）
    let mut path: Vec<Step> = Vec::new();
    let (mut i, mut j, mut f) = (0usize, 0usize, 0usize);
    while !(i == n && j == m) {
        let s = dp.idx(i, j, f);
        dp.moves(i, j, f, &mut buf);
        let mo = *buf.iter().find(|mo| opt_edge(s, mo))?;
        path.push((i, j, mo.elem, (mo.to.0, mo.to.1)));
        (i, j, f) = mo.to;
    }
    // 兩個共同分界之間：只有一步就照用，不只一步（有別的對法）就合成一份讀音
    let mut elems: Vec<Elem> = Vec::new();
    let mut k = 0usize;
    let mut literal = 0usize;
    while k < path.len() {
        let mut e = k;
        while !must(path[e].3.0, path[e].3.1) {
            e += 1;
        }
        let steps = &path[k..=e];
        let parts: Vec<Elem> = steps
            .iter()
            .filter_map(|&(i0, j0, el, _)| {
                el.map(|(kind, i2, j2)| Elem {
                    t: (i0, i2),
                    c: (j0, j2),
                    kind,
                })
            })
            .collect();
        if e == k
            || parts
                .iter()
                .all(|p| p.kind != ElemKind::Reading && p.kind != ElemKind::Unresolved)
        {
            literal += parts.iter().filter(|p| p.kind == ElemKind::Literal).count();
            elems.extend(parts);
        } else if let (Some(first), Some(last)) = (parts.first(), parts.last()) {
            // 不只一種對法：合成一份讀音；其中有對不上的，整段算對不上（不猜）
            let kind = if parts.iter().any(|p| p.kind == ElemKind::Unresolved) {
                ElemKind::Unresolved
            } else {
                ElemKind::Reading
            };
            elems.push(Elem {
                t: (first.t.0, last.t.1),
                c: (first.c.0, last.c.1),
                kind,
            });
        }
        k = e + 1;
    }
    // 依據
    let kana = c.kana_count();
    let a = literal >= 2 || (kana > 0 && literal * 10 >= kana * 3);
    let b = boundary_anchors(t, c, &elems) >= 2;
    let cc = c_holds(&dp, best);
    let unresolved = elems
        .iter()
        .filter(|e| e.kind == ElemKind::Unresolved)
        .map(|e| t.chars[e.t.0..e.t.1].iter().collect())
        .collect();
    Some(Aligned {
        elems,
        a,
        b,
        c: cc,
        unresolved,
    })
}

/// 除了第一個單位，單位邊界上 C 有同值標籤的個數（依據 (b)）。
fn boundary_anchors(t: &Target, c: &Cand, elems: &[Elem]) -> usize {
    elems
        .iter()
        .filter(|e| {
            // 對到空範圍的段（例如 C 這邊在最後一個字之後）起點會等於長度：那裡沒有字、也沒有標籤
            // （模糊測試抓到越界）
            let i = e.t.0;
            let Some(&tag) = c.tag.get(e.c.0) else {
                return false;
            };
            t.anchor.get(i).copied().unwrap_or(false)
                && t.unit_of[i] > 0
                && tag.is_some()
                && t.unit_value.get(t.unit_of[i]).is_some_and(|v| *v == tag)
        })
        .count()
}

/// (c)：一樣好的對法裡，有一種的每一段漢字都符合（至少要有一段可以檢查）。
fn c_holds(dp: &Dp<'_>, best: Score) -> bool {
    let (n, m) = (dp.t.len(), dp.c.len());
    // 狀態多一維：已經檢查過至少一段漢字
    let size = (n + 1) * (m + 1) * 2 * 2;
    let id = |i: usize, j: usize, f: usize, h: usize| dp.idx(i, j, f) * 2 + h;
    let mut fwd: Vec<Option<Score>> = vec![None; size];
    let mut buf: Vec<Move> = Vec::new();
    fwd[id(0, 0, 0, 0)] = Some((0, 0, 0));
    for i in 0..=n {
        for j in 0..=m {
            for f in 0..2 {
                for h in 0..2 {
                    let Some(fs) = fwd[id(i, j, f, h)] else {
                        continue;
                    };
                    dp.moves(i, j, f, &mut buf);
                    for mo in buf.iter().copied() {
                        let h2 = match mo.han_ok {
                            Some(false) => continue,
                            Some(true) => 1,
                            None => h,
                        };
                        let t2 = id(mo.to.0, mo.to.1, mo.to.2, h2);
                        let cand = add(fs, mo.gain);
                        if fwd[t2].is_none_or(|x| cand > x) {
                            fwd[t2] = Some(cand);
                        }
                    }
                }
            }
        }
    }
    (0..2).any(|f| fwd[id(n, m, f, 1)] == Some(best))
}

fn subsequence(needle: &[String], hay: &[String]) -> bool {
    let mut it = hay.iter();
    needle.iter().all(|x| it.any(|y| y == x))
}

/// 最長共同子序列的長度（§6.4 第 4 點「M 的字面段假名依序出現在 C 裡的個數」）。
pub(crate) fn lcs(a: &[String], b: &[String]) -> usize {
    let mut row = vec![0usize; b.len() + 1];
    for x in a {
        let mut prev = 0;
        for (k, y) in b.iter().enumerate() {
            let cur = row[k + 1];
            row[k + 1] = if x == y {
                prev + 1
            } else {
                row[k + 1].max(row[k])
            };
            prev = cur;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u32) -> Ms {
        Ms::new(v).expect("範圍內")
    }

    fn readings(t: &Target, c: &Cand, a: &Aligned) -> Vec<(String, String)> {
        a.elems
            .iter()
            .filter(|e| e.kind == ElemKind::Reading)
            .map(|e| {
                (
                    t.chars[e.t.0..e.t.1].iter().collect(),
                    c.chars[e.c.0..e.c.1].iter().collect(),
                )
            })
            .collect()
    }

    #[test]
    fn partial_alignment_reads_what_it_can_and_names_the_rest() {
        // 漢字行自己用括號寫了讀音「彼方(かなた)」：括號是歌詞內容，完整對齊不成立；部分對齊時
        // 「夜空」照常讀成「よぞら」，「彼方」對不上
        let t = target(&["夜空の　彼方(かなた)まで"], &[Some(ms(0))]);
        let c = cand("よぞらの　かなたまで", &[(0, ms(0))]);
        assert!(align(&t, &c, u64::MAX).is_none());
        let a = align_partial(&t, &c, u64::MAX).expect("部分對齊成立");
        assert_eq!(
            readings(&t, &c, &a),
            vec![("夜空".to_owned(), "よぞら".to_owned())]
        );
        assert_eq!(a.unresolved, vec!["彼方".to_owned()]);
    }

    #[test]
    fn a_reading_never_starts_with_n_or_a_small_kana() {
        // 「前線！故郷(くに)の」對「ぜんせん！くにの」：原本兩邊的「！」各自略過，讀成「前線〔ぜん〕」「故郷〔せん〕」
        // （或把「ん」挪過「！」）。兩行的「！」一樣多就必須彼此配對、讀音不用「ん」開頭之後，
        // 完整對齊不成立，部分對齊讀出「前線〔ぜんせん〕」、「故郷」對不上
        let t = target(&["前線！故郷(くに)の"], &[Some(ms(0))]);
        let c = cand("ぜんせん！くにの", &[(0, ms(0))]);
        assert!(align(&t, &c, u64::MAX).is_none());
        let a = align_partial(&t, &c, u64::MAX).expect("部分對齊成立");
        let r = readings(&t, &c, &a);
        assert!(r.iter().all(|(_, k)| !k.starts_with('ん')), "{r:?}");
        assert!(
            r.contains(&("前線".to_owned(), "ぜんせん".to_owned())),
            "{r:?}"
        );
        assert_eq!(a.unresolved, vec!["故郷".to_owned()]);
        for ch in ['ん', 'ン', 'っ', 'ー', 'ゃ', 'ｯ'] {
            assert!(bad_reading_start(ch), "{ch}");
        }
        assert!(!bad_reading_start('か'));
    }

    #[test]
    fn partial_alignment_refuses_a_mostly_unmatched_line() {
        // 對不上的可讀字超過一半：不成立（照舊整行放進 reading_unaligned，不硬對）
        let t = target(&["海を見る"], &[Some(ms(0))]);
        let c = cand("そらがあおい", &[(0, ms(0))]);
        assert!(align_partial(&t, &c, u64::MAX).is_none());
    }

    #[test]
    fn partial_alignment_does_not_change_a_line_that_aligns() {
        let t = target(
            &["漢字", "の", "本"],
            &[Some(ms(0)), Some(ms(500)), Some(ms(900))],
        );
        let c = cand("かんじのほん", &[(0, ms(0)), (3, ms(500)), (4, ms(900))]);
        let full = align(&t, &c, u64::MAX).expect("對得上");
        assert!(full.unresolved.is_empty());
        // 完整對得上的行，部分對齊不成立（沒有對不上的段；呼叫端只在完整對齊失敗時才試）
        assert!(align_partial(&t, &c, u64::MAX).is_none());
    }

    #[test]
    fn a_reading_may_contain_spaces() {
        // 名字的讀音中間有空白（C 可以多空白，§6.5）：「山本花子・田中一郎」對「やまもと はなこ・たなか いちろう」
        // （原本讀音要連續的假名，夾了空白就整行對不上、被當成同時歌詞）
        let t = target(&["作詞：山本花子・田中一郎"], &[Some(ms(0))]);
        let c = cand("さくし：やまもと はなこ・たなか いちろう", &[(0, ms(0))]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert_eq!(
            readings(&t, &c, &a),
            vec![
                ("作詞".to_owned(), "さくし".to_owned()),
                ("山本花子".to_owned(), "やまもと はなこ".to_owned()),
                ("田中一郎".to_owned(), "たなか いちろう".to_owned()),
            ]
        );
        // 讀音的頭尾不能是空白
        assert!(
            readings(&t, &c, &a)
                .iter()
                .all(|(_, r)| !r.starts_with(' ') && !r.ends_with(' '))
        );
    }

    #[test]
    fn simple_reading() {
        let t = target(
            &["漢字", "の", "本"],
            &[Some(ms(0)), Some(ms(500)), Some(ms(900))],
        );
        let c = cand("かんじのほん", &[(0, ms(0)), (3, ms(500)), (4, ms(900))]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert_eq!(
            readings(&t, &c, &a),
            vec![
                ("漢字".into(), "かんじ".into()),
                ("本".into(), "ほん".into())
            ]
        );
        assert!(a.b, "兩個單位邊界有同值標籤");
        assert!(!a.a, "只有一個字面段的假名");
        assert!(a.c, "か、ほ 都是讀音的第一拍");
    }

    #[test]
    fn ambiguous_split_merges() {
        // 兩個單位、中間沒有同值標籤：不猜分界，合成一份
        let t = target(&["漢", "字"], &[Some(ms(0)), Some(ms(500))]);
        let c = cand("かんじ", &[]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert_eq!(readings(&t, &c, &a), vec![("漢字".into(), "かんじ".into())]);
        // 有同值標籤時照分
        let c = cand("かんじ", &[(2, ms(500))]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert_eq!(
            readings(&t, &c, &a),
            vec![("漢".into(), "かん".into()), ("字".into(), "じ".into())]
        );
    }

    #[test]
    fn verbatim_and_extra_punctuation() {
        let t = target(&["今日も", "晴れ"], &[Some(ms(0)), Some(ms(800))]);
        // 晴 原樣出現、C 多一個「、」
        let c = cand("きょうも、晴れ", &[(5, ms(800))]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert_eq!(readings(&t, &c, &a), vec![("今日".into(), "きょう".into())]);
        assert!(a.elems.iter().any(|e| e.kind == ElemKind::Verbatim));
    }

    #[test]
    fn mismatches() {
        let t = target(&["漢字"], &[Some(ms(0))]);
        // C 的漢字不在 T 裡
        assert!(align(&t, &cand("かん字字", &[]), u64::MAX).is_none());
        // 一個漢字最多 6 個假名
        assert!(align(&t, &cand("あいうえおかきくけこさしすせ", &[]), u64::MAX).is_none());
        // T 沒有可讀段
        let t = target(&["かな"], &[Some(ms(0))]);
        assert!(align(&t, &cand("かな", &[]), u64::MAX).is_none());
    }

    #[test]
    fn literal_kana_and_basis_a() {
        let t = target(&["花が", "咲く"], &[Some(ms(0)), Some(ms(600))]);
        let c = cand("ハナガサク", &[]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        // が、く 兩個字面段的假名 → (a)
        assert!(a.a);
        assert!(!a.b);
    }

    #[test]
    fn unit_starting_with_a_space() {
        // 單位以空白開頭：邊界算在第一個發聲的字（IR-13），同值的標籤照樣算 (b)
        let t = target(
            &["漢字", " の", " 本"],
            &[Some(ms(0)), Some(ms(500)), Some(ms(900))],
        );
        let c = cand("かんじ の ほん", &[(3, ms(500)), (5, ms(900))]);
        let a = align(&t, &c, u64::MAX).expect("對得上");
        assert!(a.b);
    }

    #[test]
    fn pathological_line_hits_the_work_cap() {
        // 很長的連續漢字對上「一個漢字、一個假名」交錯的行：字數相乘不大，實際工作量很大
        let han: String = "漢".repeat(400);
        let t = target(&[han.as_str()], &[Some(ms(0))]);
        let alt: String = "漢か".repeat(200);
        let c = cand(&alt, &[]);
        let dp = Dp::new(&t, &c, false);
        assert!(dp.work() > 4_000_000);
        assert!(align(&t, &c, 4_000_000).is_none());
    }

    #[test]
    fn longest_common_subsequence() {
        let s = |x: &str| x.chars().map(|c| c.to_string()).collect::<Vec<_>>();
        assert_eq!(lcs(&s("abcde"), &s("ace")), 3);
        assert_eq!(lcs(&s("abc"), &s("xyz")), 0);
    }
}
