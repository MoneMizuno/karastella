//! 讀音自動推測（docs/design/auto-reading.md）。
//!
//! 這裡是不靠辭典的部分：一個詞照送假名切出漢字塊（§2.2，沿用 authoring-conventions §6.5 的對齊），
//! 再用逐字讀音資料拆到每個字（§2.7）；我的讀音表（§2.5，[`table`]）。斷詞與辭典另外接（要先加套件，§2.6）。

pub mod blocks;
pub mod engine;
pub mod furigana;
pub mod guess;
pub mod scan;
pub mod table;

pub use blocks::{Block, Piece, split_word};
pub use furigana::Furigana;

/// 一個詞（寫法、讀音）的漢字塊；有逐字讀音資料時，兩個字以上的漢字塊再拆到每個字（§2.2「再拆到每個字」）。
/// 讀音和送假名對不起來＝None（預覽列「沒有建議」）。
#[must_use]
pub fn blocks_for(surface: &str, reading: &str, furigana: Option<&Furigana>) -> Option<Vec<Block>> {
    let mut out = split_word(surface, reading)?;
    if let Some(f) = furigana
        && out.iter().any(|b| b.to - b.from >= 2)
        && let Some(pieces) = f.pieces(surface, reading)
    {
        for b in &mut out {
            if b.to - b.from >= 2 {
                b.refine(&pieces);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refine_with_furigana_data() {
        let f = Furigana::parse("出会い|であい|0:で;1:あ\n今日|きょう|0-1:きょう\n");
        let b = blocks_for("出会い", "であい", Some(&f)).expect("對得上");
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].reading, "であ");
        assert_eq!(
            b[0].parts,
            vec![
                Piece {
                    from: 0,
                    to: 1,
                    reading: "で".into()
                },
                Piece {
                    from: 1,
                    to: 2,
                    reading: "あ".into()
                },
            ]
        );
        // 熟字訓：資料本身是整段，照整段（不拆）
        let b = blocks_for("今日", "きょう", Some(&f)).expect("對得上");
        assert!(b[0].parts.is_empty());
        // 資料裡沒有的組合（你改的讀音）：整塊一份，不猜
        let b = blocks_for("出会い", "めぐりあい", Some(&f));
        assert!(
            b.is_none()
                || b.as_ref()
                    .is_some_and(|v| v.iter().all(|x| x.parts.is_empty()))
        );
        // 沒有資料：整塊一份
        let b = blocks_for("出会い", "であい", None).expect("對得上");
        assert!(b[0].parts.is_empty());
    }
}
