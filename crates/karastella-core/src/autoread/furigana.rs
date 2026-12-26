//! 逐字讀音資料（design/auto-reading §2.7）。
//!
//! 來源是 JmdictFurigana 的文字版（CC BY-SA 4.0）：一行一個詞，`寫法|讀音|段;段;…`，段是 `字的位置:讀音`
//! 或 `起-迄:讀音`（位置是寫法裡的字〔純量值〕索引，迄含）。程式資料夾裡放的是 xtask 轉好的同格式檔，
//! 使用前核對雜湊（§2.6）；這裡仍當外部資料：壞行略過、有上限，不 panic。

use std::collections::HashMap;

use super::blocks::{Piece, hiragana};

/// 一行的上限（字元數）；更長的略過。
const MAX_LINE: usize = 1024;
/// 詞數上限（JmdictFurigana 約 22 萬詞；留餘裕）。
pub const MAX_ENTRIES: usize = 1_000_000;

/// 查表：（寫法, 讀音〔平假名〕）→ 段。
#[derive(Clone, Debug, Default)]
pub struct Furigana {
    map: HashMap<(String, String), Vec<Piece>>,
    /// 略過的壞行數（說明用）。
    pub skipped: usize,
}

impl Furigana {
    /// 解析整個檔（UTF-8 文字；開頭的 BOM 略過）。
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut f = Self::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            if f.map.len() >= MAX_ENTRIES {
                f.skipped += 1;
                continue;
            }
            match parse_line(line) {
                Some((k, v)) => {
                    f.map.entry(k).or_insert(v);
                }
                None => f.skipped += 1,
            }
        }
        f
    }

    /// 詞數。
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// 這個詞（寫法、讀音）的段；沒有這一組＝None。
    #[must_use]
    pub fn pieces(&self, surface: &str, reading: &str) -> Option<Vec<Piece>> {
        self.map
            .get(&(surface.to_string(), hiragana(reading)))
            .cloned()
    }
}

fn parse_line(line: &str) -> Option<((String, String), Vec<Piece>)> {
    if line.chars().count() > MAX_LINE {
        return None;
    }
    let mut it = line.split('|');
    let surface = it.next()?;
    let reading = it.next()?;
    let segs = it.next()?;
    if it.next().is_some() || surface.is_empty() || reading.is_empty() || segs.is_empty() {
        return None;
    }
    let n = surface.chars().count();
    let mut out: Vec<Piece> = Vec::new();
    for seg in segs.split(';') {
        let (pos, r) = seg.split_once(':')?;
        let (a, b) = match pos.split_once('-') {
            Some((a, b)) => (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?),
            None => {
                let a = pos.parse::<usize>().ok()?;
                (a, a)
            }
        };
        if a > b || b >= n || r.is_empty() {
            return None;
        }
        // 段要照順序、不重疊
        if out.last().is_some_and(|p| p.to > a) {
            return None;
        }
        out.push(Piece {
            from: a,
            to: b + 1,
            reading: hiragana(r),
        });
    }
    Some(((surface.to_string(), hiragana(reading)), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_and_skips_bad_ones() {
        let f = Furigana::parse(
            "\u{feff}出会い|であい|0:で;1:あ\n今日|きょう|0-1:きょう\n壞行\n海|うみ|5:うみ\n逆|ぎゃく|0:ぎゃく;0:ぎゃく\n星屑|ホシクズ|0:ホシ;1:クズ\r\n",
        );
        assert_eq!(f.len(), 3);
        assert_eq!(f.skipped, 3);
        let p = f.pieces("出会い", "であい").expect("有");
        assert_eq!(p.len(), 2);
        assert_eq!((p[1].from, p[1].to, p[1].reading.as_str()), (1, 2, "あ"));
        let p = f.pieces("今日", "キョウ").expect("讀音換成平假名再查");
        assert_eq!((p[0].from, p[0].to), (0, 2));
        assert_eq!(f.pieces("星屑", "ほしくず").expect("有")[1].reading, "くず");
        assert!(f.pieces("出会い", "めぐりあい").is_none());
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let junk =
            "|||\n:\n0-:\n-1:a\n99999999999999999999:x\n字|よみ|0:\n字|よみ|1:よみ\n".repeat(100);
        let f = Furigana::parse(&junk);
        assert!(f.is_empty());
        let long = format!("{}|よみ|0:よみ", "字".repeat(MAX_LINE + 1));
        assert!(Furigana::parse(&long).is_empty());
    }
}
