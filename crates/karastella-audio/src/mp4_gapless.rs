//! MP4（ISO BMFF）裡音軌的 gapless 資訊：開頭要丟掉幾個取樣（AAC 編碼器的 priming）、總共留幾個。
//!
//! Symphonia 0.6 讀 MP4 時不套用這些資訊（SP3 量到 AAC 整體晚了 1024 個取樣），由這裡補：
//! 1. 音軌的 edit list（`moov/trak/edts/elst`）：第一個非空的編輯，`media_time` 是開頭要丟的量
//!    （音軌的時間單位），`segment_duration` 是要留的長度（影片的時間單位）。FFmpeg 等寫這個。
//! 2. 沒有 edit list 時看 iTunes 的 `iTunSMPB` 標籤（十六進位欄位：延遲、補白、原始長度）。
//!
//! 僅讀取位元組、有界限檢查，壞掉的盒子一律當作沒有資訊。

/// 開頭要丟幾個取樣、總共留幾個（以音軌的取樣率計）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gapless {
    pub skip: u64,
    pub keep: Option<u64>,
}

/// 從檔案讀到的原始數值（還沒換成取樣數；解碼前先讀，解碼後才知道取樣率）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raw {
    /// edit list：開頭丟 `media_time`（音軌的時間單位），留 `duration`（影片的時間單位；0 是沒說）。
    EditList {
        media_time: u64,
        media_scale: u64,
        duration: u64,
        movie_scale: u64,
    },
    /// iTunSMPB：已經是取樣數。
    Samples { skip: u64, keep: u64 },
}

impl Raw {
    pub fn at_rate(&self, rate: u32) -> Gapless {
        match *self {
            Self::EditList {
                media_time,
                media_scale,
                duration,
                movie_scale,
            } => {
                let r = u128::from(rate);
                Gapless {
                    skip: (u128::from(media_time) * r / u128::from(media_scale)) as u64,
                    keep: (duration > 0)
                        .then(|| (u128::from(duration) * r / u128::from(movie_scale)) as u64),
                }
            }
            Self::Samples { skip, keep } => Gapless {
                skip,
                keep: (keep > 0).then_some(keep),
            },
        }
    }
}

/// 找第一條音軌（`hdlr` 是 `soun`）的 gapless 資訊，換成 `sample_rate` 的取樣數。
pub fn find(bytes: &[u8], sample_rate: u32) -> Option<Gapless> {
    scan(bytes).map(|r| r.at_rate(sample_rate))
}

/// 讀出原始數值。
pub fn scan(bytes: &[u8]) -> Option<Raw> {
    let moov = boxes(bytes).find(|(t, _)| t == b"moov")?.1;
    let movie_scale = boxes(moov)
        .find(|(t, _)| t == b"mvhd")
        .and_then(|(_, b)| timescale(b, 12, 20))?;
    for (t, trak) in boxes(moov) {
        if &t != b"trak" {
            continue;
        }
        let Some(mdia) = child(trak, b"mdia") else {
            continue;
        };
        let is_audio = child(mdia, b"hdlr").and_then(|h| h.get(8..12)) == Some(b"soun".as_slice());
        if !is_audio {
            continue;
        }
        let media_scale = child(mdia, b"mdhd").and_then(|b| timescale(b, 12, 20))?;
        if let Some(g) = child(trak, b"edts")
            .and_then(|e| child(e, b"elst"))
            .and_then(|e| from_elst(e, movie_scale, media_scale))
        {
            return Some(g);
        }
        break;
    }
    itunsmpb(moov)
}

/// 盒子的內容（不含標頭）逐一列出；大小不合理就停。
fn boxes(mut b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        if b.len() < 8 {
            return None;
        }
        let size = u32::from_be_bytes(b[0..4].try_into().ok()?) as u64;
        let typ: [u8; 4] = b[4..8].try_into().ok()?;
        let (hdr, size) = match size {
            0 => (8, b.len() as u64),
            1 => (16, u64::from_be_bytes(b.get(8..16)?.try_into().ok()?)),
            s => (8, s),
        };
        let size = usize::try_from(size).ok()?;
        if size < hdr || size > b.len() {
            return None;
        }
        let body = &b[hdr..size];
        b = &b[size..];
        Some((typ, body))
    })
}

fn child<'a>(b: &'a [u8], typ: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(b).find(|(t, _)| t == typ).map(|(_, body)| body)
}

/// `mvhd`／`mdhd` 的時間單位：版本 0 在第 `v0` 個位元組、版本 1 在第 `v1` 個。
fn timescale(b: &[u8], v0: usize, v1: usize) -> Option<u64> {
    let at = if *b.first()? == 1 { v1 } else { v0 };
    let s = u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?);
    (s > 0).then_some(u64::from(s))
}

fn from_elst(b: &[u8], movie_scale: u64, media_scale: u64) -> Option<Raw> {
    let v1 = *b.first()? == 1;
    let n = u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let entry = if v1 { 20 } else { 12 };
    // 只看第一個編輯：開頭的 priming 就在這裡
    if n == 0 {
        return None;
    }
    let e = b.get(8..8 + entry)?;
    let (dur, media_time) = if v1 {
        (
            u64::from_be_bytes(e[0..8].try_into().ok()?),
            i64::from_be_bytes(e[8..16].try_into().ok()?),
        )
    } else {
        (
            u64::from(u32::from_be_bytes(e[0..4].try_into().ok()?)),
            i64::from(i32::from_be_bytes(e[4..8].try_into().ok()?)),
        )
    };
    // 空的編輯（開頭插入靜音，media_time 是 −1）：不常見，不處理，當作沒有資訊
    let media_time = u64::try_from(media_time).ok()?;
    Some(Raw::EditList {
        media_time,
        media_scale,
        duration: dur,
        movie_scale,
    })
}

/// `iTunSMPB`：「 00000000 延遲 補白 原始長度 …」（十六進位）。
fn itunsmpb(moov: &[u8]) -> Option<Raw> {
    let at = find_bytes(moov, b"iTunSMPB")?;
    let rest = &moov[at..];
    let data = find_bytes(rest, b"data")?;
    // data 盒子：類型 4 位元組＋語系 4 位元組之後是文字
    let text = rest.get(data + 12..)?;
    let end = text
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(text.len().min(128));
    let s = std::str::from_utf8(text.get(..end)?).ok()?;
    let f: Vec<u64> = s
        .split_whitespace()
        .filter_map(|x| u64::from_str_radix(x, 16).ok())
        .collect();
    Some(Raw::Samples {
        skip: *f.get(1)?,
        keep: *f.get(3)?,
    })
}

fn find_bytes(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn bx(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(typ);
        v.extend_from_slice(body);
        v
    }

    fn mp4(elst: Option<(u32, i32)>, smpb: Option<&str>) -> Vec<u8> {
        let mut mvhd = vec![0u8; 12];
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&[0; 80]);
        let mut mdhd = vec![0u8; 12];
        mdhd.extend_from_slice(&44_100u32.to_be_bytes());
        mdhd.extend_from_slice(&[0; 8]);
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0; 13]);
        let mdia = [bx(b"mdhd", &mdhd), bx(b"hdlr", &hdlr)].concat();
        let mut trak = Vec::new();
        if let Some((dur, mt)) = elst {
            let mut e = vec![0u8; 4];
            e.extend_from_slice(&1u32.to_be_bytes());
            e.extend_from_slice(&dur.to_be_bytes());
            e.extend_from_slice(&mt.to_be_bytes());
            e.extend_from_slice(&[0, 1, 0, 0]);
            trak.extend(bx(b"edts", &bx(b"elst", &e)));
        }
        trak.extend(bx(b"mdia", &mdia));
        let mut moov = [bx(b"mvhd", &mvhd), bx(b"trak", &trak)].concat();
        if let Some(s) = smpb {
            let mut data = vec![0u8; 8];
            data.extend_from_slice(s.as_bytes());
            let ilst = [bx(b"name", b"iTunSMPB"), bx(b"data", &data)].concat();
            moov.extend(bx(b"udta", &ilst));
        }
        [bx(b"ftyp", b"M4A \0\0\0\0"), bx(b"moov", &moov)].concat()
    }

    #[test]
    fn edit_list_gives_priming_and_length() {
        let g = find(&mp4(Some((40_000, 1024)), None), 44_100).unwrap();
        assert_eq!(
            g,
            Gapless {
                skip: 1024,
                keep: Some(1_764_000)
            }
        );
    }

    #[test]
    fn itunsmpb_is_the_fallback() {
        let s = " 00000000 00000840 000001CA 00000000001AEB00 00000000";
        let g = find(&mp4(None, Some(s)), 44_100).unwrap();
        assert_eq!(
            g,
            Gapless {
                skip: 0x840,
                keep: Some(0x1A_EB00)
            }
        );
    }

    #[test]
    fn broken_or_missing_boxes_mean_no_information() {
        assert_eq!(find(&mp4(None, None), 44_100), None);
        assert_eq!(find(&mp4(Some((40_000, -1)), None), 44_100), None);
        let mut b = mp4(Some((40_000, 1024)), None);
        b.truncate(b.len() - 10);
        assert_eq!(find(&b, 44_100), None);
        assert_eq!(find(&[], 44_100), None);
        assert_eq!(find(&[0, 0, 0, 1, b'm', b'o', b'o', b'v'], 44_100), None);
    }
}
