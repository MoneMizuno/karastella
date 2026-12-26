//! 僅讀取 ID3v2 的 `USLT`（不同步歌詞）原始幀，以及描述是歌詞的 `TXXX`。
//!
//! 為什麼自己讀：日、中的標籤軟體常把 Shift_JIS、Big5、GBK 的內容標成 Latin-1；Symphonia 解 Latin-1 時把 0x80～0x9F
//! 換成 U+FFFD，也不告訴呼叫端這一幀原本的編碼，事後救不回來。這裡把標成 Latin-1 的幀照**原始位元組**交出去，
//! 由核心的編碼偵測判斷；其他編碼（UTF-16、UTF-16BE、UTF-8）解成 UTF-8。
//!
//! - 支援 v2.3、v2.4（v2.2 的三字元幀名不讀）。整個標籤的 unsynchronisation（v2.3）與逐幀的 unsynchronisation、
//!   資料長度指示（v2.4）照規範還原；壓縮、加密、群組的幀略過。延伸標頭跳過。
//! - **外部資料，全函式**：任何長度不對、截斷、不合規的地方都停下來，回傳已經讀到的；不 panic、不配置超過輸入的大小。
//! - 上限：標籤最多 [`MAX_TAG`] 位元組、最多 [`MAX_FRAMES`] 幀、`USLT` 最多 [`MAX_USLT`] 份。

/// 標籤（不含 10 位元組的標頭）最多幾位元組（1 MiB）。
pub const MAX_TAG: usize = 1 << 20;
/// 最多看幾幀。
pub const MAX_FRAMES: usize = 4_096;
/// 最多收幾份 `USLT`。
pub const MAX_USLT: usize = 16;

/// `USLT` 的歌詞本文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    /// 標成 Latin-1 的：原始位元組（交給編碼偵測）。
    Raw(Vec<u8>),
    /// 其他編碼：解好的 UTF-8。
    Utf8(String),
}

/// 一份 `USLT`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uslt {
    /// ISO 639-2 的三字母語言碼（原樣；不合規的換成空字串）。
    pub lang: String,
    pub desc: String,
    pub text: Text,
    /// 是描述為歌詞的 `TXXX`，不是 `USLT`（排在 `USLT` 之後）。
    pub txxx: bool,
}

fn syncsafe(b: &[u8]) -> Option<usize> {
    if b.len() < 4 || b.iter().take(4).any(|x| x & 0x80 != 0) {
        return None;
    }
    Some(
        (usize::from(b[0]) << 21)
            | (usize::from(b[1]) << 14)
            | (usize::from(b[2]) << 7)
            | usize::from(b[3]),
    )
}

fn be32(b: &[u8]) -> Option<usize> {
    let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(a)).ok()
}

/// unsynchronisation 還原：`FF 00` → `FF`。
fn unsync(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        out.push(b[i]);
        if b[i] == 0xFF && b.get(i + 1) == Some(&0x00) {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// 照編碼切出「以 null 結尾的描述」與後面的本文。
fn split_terminated(enc: u8, b: &[u8]) -> (&[u8], &[u8]) {
    if enc == 1 || enc == 2 {
        // UTF-16：兩個位元組的 null，對齊在偶數位置
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == 0 && b[i + 1] == 0 {
                return (&b[..i], &b[i + 2..]);
            }
            i += 2;
        }
        (b, &[])
    } else {
        match b.iter().position(|&x| x == 0) {
            Some(i) => (&b[..i], &b[i + 1..]),
            None => (b, &[]),
        }
    }
}

fn utf16(b: &[u8], big_endian_default: bool) -> String {
    let (mut be, mut body) = (big_endian_default, b);
    if b.len() >= 2 {
        match (b[0], b[1]) {
            (0xFE, 0xFF) => {
                be = true;
                body = &b[2..];
            }
            (0xFF, 0xFE) => {
                be = false;
                body = &b[2..];
            }
            _ => {}
        }
    }
    let units: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| {
            if be {
                u16::from_be_bytes(c)
            } else {
                u16::from_le_bytes(c)
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode(enc: u8, b: &[u8]) -> Option<String> {
    match enc {
        0 => Some(b.iter().map(|&c| char::from(c)).collect()),
        1 => Some(utf16(b, false)),
        2 => Some(utf16(b, true)),
        3 => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

fn parse_uslt(body: &[u8]) -> Option<Uslt> {
    let enc = *body.first()?;
    if enc > 3 {
        return None;
    }
    let lang_bytes = body.get(1..4)?;
    let lang = if lang_bytes.iter().all(u8::is_ascii_alphabetic) {
        String::from_utf8_lossy(lang_bytes).to_ascii_lowercase()
    } else {
        String::new()
    };
    let (desc, text) = split_terminated(enc, body.get(4..)?);
    let desc = decode(enc, desc)?;
    let text = if enc == 0 {
        // 標成 Latin-1 的：原始位元組（結尾的 null 拿掉）
        let mut t = text.to_vec();
        while t.last() == Some(&0) {
            t.pop();
        }
        Text::Raw(t)
    } else {
        let mut s = decode(enc, text)?;
        while s.ends_with('\0') {
            s.pop();
        }
        Text::Utf8(s)
    };
    Some(Uslt {
        lang,
        desc,
        text,
        txxx: false,
    })
}

/// 從檔頭讀 `USLT`。`head` 是檔案開頭（至少要含整個 ID3v2 標籤才讀得到全部；截斷的只回已讀到的）。
#[must_use]
pub fn uslt(head: &[u8]) -> Vec<Uslt> {
    let mut out = Vec::new();
    if head.len() < 10 || &head[..3] != b"ID3" {
        return out;
    }
    let major = head[3];
    if major != 3 && major != 4 {
        return out;
    }
    let flags = head[5];
    let Some(size) = syncsafe(&head[6..10]) else {
        return out;
    };
    if size > MAX_TAG {
        return out;
    }
    let end = (10 + size).min(head.len());
    let raw = &head[10..end];
    // v2.3 的整個標籤 unsynchronisation
    let tag: Vec<u8> = if major == 3 && flags & 0x80 != 0 {
        unsync(raw)
    } else {
        raw.to_vec()
    };
    let mut pos = 0usize;
    // 延伸標頭
    if flags & 0x40 != 0 {
        let ext = if major == 4 {
            syncsafe(&tag)
        } else {
            be32(&tag).map(|n| n + 4)
        };
        match ext {
            Some(n) if n <= tag.len() => pos = n,
            _ => return out,
        }
    }
    let mut frames = 0;
    while pos + 10 <= tag.len() && frames < MAX_FRAMES && out.len() < MAX_USLT {
        frames += 1;
        let id = &tag[pos..pos + 4];
        if id[0] == 0 {
            break; // 補白
        }
        if !id
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            break;
        }
        let fsize = if major == 4 {
            syncsafe(&tag[pos + 4..pos + 8])
        } else {
            be32(&tag[pos + 4..pos + 8])
        };
        let Some(fsize) = fsize else { break };
        let fflags = u16::from_be_bytes([tag[pos + 8], tag[pos + 9]]);
        let start = pos + 10;
        let Some(stop) = start.checked_add(fsize).filter(|&s| s <= tag.len()) else {
            break;
        };
        pos = stop;
        if id != b"USLT" && id != b"TXXX" {
            continue;
        }
        let mut body: Vec<u8> = tag[start..stop].to_vec();
        if major == 4 {
            // 群組 0x0040、壓縮 0x0008、加密 0x0004 的幀略過；資料長度指示 0x0001 去掉前 4 位元組；unsync 0x0002 還原
            if fflags & 0x004C != 0 {
                continue;
            }
            if fflags & 0x0001 != 0 {
                if body.len() < 4 {
                    continue;
                }
                body.drain(..4);
            }
            if fflags & 0x0002 != 0 {
                body = unsync(&body);
            }
        } else if fflags & 0x00E0 != 0 {
            // v2.3：壓縮 0x0080、加密 0x0040、群組 0x0020
            continue;
        }
        let parsed = if id == b"USLT" {
            parse_uslt(&body)
        } else {
            parse_txxx(&body)
        };
        if let Some(u) = parsed {
            out.push(u);
        }
    }
    // USLT 在前、TXXX 的歌詞在後（同類照出現的順序）
    out.sort_by_key(|u| u.txxx);
    out
}

/// 描述是歌詞的 `TXXX`（使用者自訂的文字幀）：`LYRICS`、`UNSYNCEDLYRICS`、`UNSYNCED LYRICS`、`USLT`，或
/// `lyrics-<語言>`（有些工具這樣寫）。語言從 `lyrics-` 後面取。
fn parse_txxx(body: &[u8]) -> Option<Uslt> {
    let enc = *body.first()?;
    if enc > 3 {
        return None;
    }
    let (desc, text) = split_terminated(enc, body.get(1..)?);
    let desc = decode(enc, desc)?;
    let d = desc.trim().to_ascii_lowercase();
    let lang = match d.as_str() {
        "lyrics" | "unsyncedlyrics" | "unsynced lyrics" | "uslt" => String::new(),
        _ => match d.strip_prefix("lyrics-") {
            Some(l) if l.len() == 3 && l.chars().all(|c| c.is_ascii_lowercase()) => l.to_owned(),
            _ => return None,
        },
    };
    let text = if enc == 0 {
        let mut t = text.to_vec();
        while t.last() == Some(&0) {
            t.pop();
        }
        Text::Raw(t)
    } else {
        let mut s = decode(enc, text)?;
        while s.ends_with('\0') {
            s.pop();
        }
        Text::Utf8(s)
    };
    Some(Uslt {
        lang,
        desc: String::new(),
        text,
        txxx: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(major: u8, frames: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, data) in frames {
            body.extend_from_slice(*id);
            let n = data.len();
            if major == 4 {
                body.extend_from_slice(&[
                    (n >> 21) as u8 & 0x7F,
                    (n >> 14) as u8 & 0x7F,
                    (n >> 7) as u8 & 0x7F,
                    n as u8 & 0x7F,
                ]);
            } else {
                body.extend_from_slice(&u32::try_from(n).unwrap_or(0).to_be_bytes());
            }
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(data);
        }
        let n = body.len();
        let mut out = b"ID3".to_vec();
        out.extend_from_slice(&[major, 0, 0]);
        out.extend_from_slice(&[
            (n >> 21) as u8 & 0x7F,
            (n >> 14) as u8 & 0x7F,
            (n >> 7) as u8 & 0x7F,
            n as u8 & 0x7F,
        ]);
        out.extend_from_slice(&body);
        out
    }

    fn uslt_body(enc: u8, lang: &[u8; 3], desc: &[u8], text: &[u8]) -> Vec<u8> {
        let mut b = vec![enc];
        b.extend_from_slice(lang);
        b.extend_from_slice(desc);
        b.extend_from_slice(if enc == 1 || enc == 2 { &[0, 0] } else { &[0] });
        b.extend_from_slice(text);
        b
    }

    #[test]
    fn latin1_frames_keep_the_raw_bytes() {
        // Shift_JIS の「あ」＝ 82 A0：0x80 以上の位元組がそのまま残る
        let sjis = [0x82u8, 0xA0, b'\n'];
        let t = tag(
            3,
            &[
                (b"TIT2", vec![0, b'x']),
                (b"USLT", uslt_body(0, b"jpn", b"", &sjis)),
            ],
        );
        let got = uslt(&t);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].lang, "jpn");
        assert_eq!(got[0].text, Text::Raw(sjis.to_vec()));
    }

    #[test]
    fn utf16_and_utf8_frames_decode() {
        let mut le = vec![0xFF, 0xFE];
        for u in "歌詞".encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        let t = tag(
            4,
            &[
                (b"USLT", uslt_body(1, b"eng", &[0xFF, 0xFE, b'd', 0], &le)),
                (b"USLT", uslt_body(3, b"zho", b"", "中文".as_bytes())),
            ],
        );
        let got = uslt(&t);
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].desc.as_str(), &got[0].text),
            ("d", &Text::Utf8("歌詞".into()))
        );
        assert_eq!(got[1].text, Text::Utf8("中文".into()));
    }

    #[test]
    fn malformed_tags_never_panic() {
        assert!(uslt(b"").is_empty());
        assert!(uslt(b"ID3\x03\x00\x00\x7f\x7f\x7f\x7f").is_empty());
        // 幀的大小超過標籤：停下來
        let mut t = tag(3, &[(b"USLT", uslt_body(0, b"jpn", b"", b"abc"))]);
        t.truncate(t.len() - 2);
        assert!(uslt(&t).is_empty());
        // 編碼位元不合規、語言碼不是字母
        let t = tag(3, &[(b"USLT", vec![9, b'j', b'p', b'n', 0, b'a'])]);
        assert!(uslt(&t).is_empty());
        let t = tag(3, &[(b"USLT", uslt_body(0, b"\x01\x02\x03", b"", b"a"))]);
        assert_eq!(uslt(&t)[0].lang, "");
        // 隨便的位元組
        for n in 0..64u8 {
            let mut b = b"ID3\x04\x00".to_vec();
            b.extend((0..40u8).map(|k| k.wrapping_mul(n).wrapping_add(n)));
            let _ = uslt(&b);
        }
    }

    mod props {
        use super::super::*;
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig { cases: 2_000, ..ProptestConfig::default() })]

            /// 任意位元組：不 panic、份數不超過上限、Raw 不會比輸入長（robustness-and-safety §7）。
            #[test]
            fn any_bytes_are_safe(major in 3u8..5, flags in any::<u8>(), body in prop::collection::vec(any::<u8>(), 0..2_048)) {
                let mut b = b"ID3".to_vec();
                b.extend_from_slice(&[major, 0, flags]);
                let n = body.len();
                b.extend_from_slice(&[(n >> 21) as u8 & 0x7F, (n >> 14) as u8 & 0x7F, (n >> 7) as u8 & 0x7F, n as u8 & 0x7F]);
                b.extend_from_slice(&body);
                let got = uslt(&b);
                prop_assert!(got.len() <= MAX_USLT);
                for u in got {
                    if let Text::Raw(r) = u.text {
                        prop_assert!(r.len() <= b.len());
                    }
                }
                let _ = uslt(&body);
            }
        }
    }
}
