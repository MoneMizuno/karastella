//! 一個詞照送假名切出漢字塊（design/auto-reading §2.2；PV-458）。
//!
//! 沿用整行假名的對齊（authoring-conventions §6.5，`recognize::align`）：把詞的寫法當對象、讀音當候選行，
//! 對得上時每一段「可讀段讀成某段假名」就是一個漢字塊（連續的漢字整塊一份，不猜分界）。
//! 對不上時退一步：從第一個漢字到最後一個漢字整段一份（前後的假名要和讀音的頭尾相同）；還是不行＝None。

use crate::chars::{self, Class, Letter};
use crate::recognize::align::{self, ElemKind};

/// 對齊的工作量上限（一個詞很短，這是保險）。
const WORK_CAP: u64 = 200_000;

/// 詞的寫法上限（字數）；更長的不推（不是一個詞）。
pub const MAX_WORD_CHARS: usize = 32;

/// 一個字或幾個字的讀音（逐字讀音資料拆出來的一段）。範圍是詞裡的字（純量值）索引，`to` 不含。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub from: usize,
    pub to: usize,
    pub reading: String,
}

/// 一個漢字塊（預覽的一列）：詞裡的字範圍、整塊的讀音（平假名），以及拆到每個字的結果（空＝整塊一份）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub from: usize,
    pub to: usize,
    pub reading: String,
    pub parts: Vec<Piece>,
}

impl Block {
    /// 用逐字讀音資料的幾段拆這一塊：落在這一塊裡的段要剛好鋪滿這一塊、讀音接起來等於整塊的讀音，
    /// 而且至少有兩段；不然維持整塊一份（§2.7：查不到的不猜）。
    pub(crate) fn refine(&mut self, pieces: &[Piece]) {
        let inside: Vec<&Piece> = pieces
            .iter()
            .filter(|p| p.from >= self.from && p.to <= self.to)
            .collect();
        if inside.len() < 2 {
            return;
        }
        let mut at = self.from;
        let mut joined = String::new();
        for p in &inside {
            if p.from != at || p.to <= p.from {
                return;
            }
            at = p.to;
            joined.push_str(&p.reading);
        }
        if at != self.to || joined != self.reading {
            return;
        }
        self.parts = inside.into_iter().cloned().collect();
    }
}

fn is_han(c: char) -> bool {
    matches!(chars::class_of(c), Some(Class::Letter(Letter::Han)))
}

/// 片假名換成平假名（辭典的讀音欄是片假名；§2.2）。
#[must_use]
pub fn hiragana(s: &str) -> String {
    s.chars().map(chars::to_hiragana).collect()
}

/// `surface` 讀成 `reading`（平假名或片假名）時的漢字塊。沒有漢字＝空的；讀音和送假名對不起來＝None。
#[must_use]
pub fn split_word(surface: &str, reading: &str) -> Option<Vec<Block>> {
    let cs: Vec<char> = surface.chars().collect();
    if !cs.iter().copied().any(is_han) {
        return Some(Vec::new());
    }
    let reading = hiragana(reading);
    if cs.len() > MAX_WORD_CHARS
        || reading.is_empty()
        || reading.chars().count() > MAX_WORD_CHARS * 6
    {
        return None;
    }
    let t = align::target(&[surface], &[None]);
    let c = align::cand(&reading, &[]);
    if let Some(a) = align::align(&t, &c, WORK_CAP) {
        let rc: Vec<char> = reading.chars().collect();
        let out: Vec<Block> = a
            .elems
            .iter()
            .filter(|e| e.kind == ElemKind::Reading && cs[e.t.0..e.t.1].iter().copied().any(is_han))
            .map(|e| Block {
                from: e.t.0,
                to: e.t.1,
                reading: rc[e.c.0..e.c.1].iter().collect(),
                parts: Vec::new(),
            })
            .collect();
        if covers(&cs, &out) {
            return Some(out);
        }
    }
    whole(&cs, &reading).map(|b| vec![b])
}

/// 每個漢字都在某一塊裡。
fn covers(cs: &[char], blocks: &[Block]) -> bool {
    cs.iter()
        .enumerate()
        .filter(|(_, c)| is_han(**c))
        .all(|(i, _)| blocks.iter().any(|b| b.from <= i && i < b.to))
}

/// 從第一個漢字到最後一個漢字整段一份；前後的字要和讀音的頭尾相同（換成平假名比）。
fn whole(cs: &[char], reading: &str) -> Option<Block> {
    let first = cs.iter().position(|c| is_han(*c))?;
    let last = cs.iter().rposition(|c| is_han(*c))?;
    let head: String = cs[..first].iter().map(|c| chars::to_hiragana(*c)).collect();
    let tail: String = cs[last + 1..]
        .iter()
        .map(|c| chars::to_hiragana(*c))
        .collect();
    let mid = reading
        .strip_prefix(head.as_str())?
        .strip_suffix(tail.as_str())?;
    if mid.is_empty() {
        return None;
    }
    Some(Block {
        from: first,
        to: last + 1,
        reading: mid.to_string(),
        parts: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(from: usize, to: usize, r: &str) -> Block {
        Block {
            from,
            to,
            reading: r.into(),
            parts: Vec::new(),
        }
    }

    #[test]
    fn okurigana_splits_kanji_blocks() {
        assert_eq!(split_word("海", "うみ"), Some(vec![b(0, 1, "うみ")]));
        assert_eq!(split_word("見る", "みる"), Some(vec![b(0, 1, "み")]));
        // 連續的漢字整塊一份
        assert_eq!(split_word("出会い", "であい"), Some(vec![b(0, 2, "であ")]));
        // 兩個漢字塊（中間的假名對得上）
        assert_eq!(
            split_word("取り扱い", "とりあつかい"),
            Some(vec![b(0, 1, "と"), b(2, 3, "あつか")])
        );
        // 辭典的讀音欄是片假名
        assert_eq!(
            split_word("星屑", "ホシクズ"),
            Some(vec![b(0, 2, "ほしくず")])
        );
    }

    #[test]
    fn no_kanji_or_mismatch() {
        assert_eq!(split_word("ありがとう", "ありがとう"), Some(Vec::new()));
        // 送假名和讀音對不起來
        assert_eq!(split_word("見る", "みた"), None);
        assert_eq!(split_word("海", ""), None);
        // 太長的不推
        let long: String = std::iter::repeat_n('海', MAX_WORD_CHARS + 1).collect();
        assert_eq!(split_word(&long, "うみ"), None);
    }

    #[test]
    fn refine_needs_exact_cover() {
        let mut x = b(0, 2, "であ");
        x.refine(&[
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
        ]);
        assert_eq!(x.parts.len(), 2);
        // 讀音接起來不同：不拆
        let mut y = b(0, 2, "であ");
        y.refine(&[
            Piece {
                from: 0,
                to: 1,
                reading: "で".into(),
            },
            Piece {
                from: 1,
                to: 2,
                reading: "あい".into(),
            },
        ]);
        assert!(y.parts.is_empty());
        // 只有一段（熟字訓）：不拆
        let mut z = b(0, 2, "きょう");
        z.refine(&[Piece {
            from: 0,
            to: 2,
            reading: "きょう".into(),
        }]);
        assert!(z.parts.is_empty());
    }
}
