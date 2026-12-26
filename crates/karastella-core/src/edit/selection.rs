//! 選取（studio-ui §1.9；tap-flow §2.1）。打點模式中游標就是選取。
//!
//! 一個「站」：哪一條軌、哪一行、行頭／第 i 個單位的起點／行尾；延伸選取時另有錨點（同一條軌，studio-ui §1.9），
//! 範圍是錨點到目前的站（[`crate::edit::session::Session::range`]）。

use crate::ir::Id;

/// 一行裡的站（tap-flow §2.1）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Station {
    /// 行頭
    #[default]
    Head,
    /// 第 i 個單位的起點
    Unit(usize),
    /// 行尾（明寫的結束）
    End,
    /// 假名行上的第 k 站（讀音行打點；只在假名行時間獨立的行，[`crate::edit::actions::reading_stops`]）
    Reading(usize),
    /// 假名行的行尾（`Line.reading_end`）
    ReadingEnd,
    /// 照全假名打點的第 k 站（[`crate::edit::actions::kana_stops`]；一站寫讀音與單位的那一組，tap-flow §2.7）
    Kana(usize),
    /// 照全假名打點的行尾（行的結束；獨立的行連同假名行的行尾）
    KanaEnd,
}

/// 目前的選取：沒有時 `line` 是 None。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// （軌 id, 行 id）
    pub line: Option<(Id, Id)>,
    pub station: Station,
    /// 延伸選取的錨點：（行 id, 站），和 `line` 同一條軌；沒有延伸時 None
    pub anchor: Option<(Id, Station)>,
}

impl Selection {
    pub fn at(track: Id, line: Id, station: Station) -> Selection {
        Selection {
            line: Some((track, line)),
            station,
            anchor: None,
        }
    }
}
