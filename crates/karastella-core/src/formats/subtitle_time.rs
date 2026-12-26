//! 字幕的時間行外形（`docs/spec/formats/srt.md` §3.2；WebVTT 共用同一個外形判斷）。
//!
//! ```text
//! 時間行 = 空白* 時間 空白* "-->" 空白* 時間 其餘
//! 時間   = "-"? 數字+ ":" 數字+ ":" 數字+ 小數?   （有小時）
//!        | "-"? 數字+ ":" 數字+ 小數              （沒有小時，一定要有小數）
//! 小數   = ("," | ".") 數字*
//! 其餘   = 空的，或以空白開頭的任何文字
//! ```

fn is_ws(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn digits(b: &[u8], i: &mut usize) -> usize {
    let s = *i;
    while *i < b.len() && b[*i].is_ascii_digit() {
        *i += 1;
    }
    *i - s
}

/// 從 `i` 讀一個時間的外形；成立時把 `i` 移到時間之後。
fn time_shape(b: &[u8], i: &mut usize) -> bool {
    let mut j = *i;
    if b.get(j) == Some(&b'-') {
        j += 1;
    }
    if digits(b, &mut j) == 0 || b.get(j) != Some(&b':') {
        return false;
    }
    j += 1;
    if digits(b, &mut j) == 0 {
        return false;
    }
    let has_hours = b.get(j) == Some(&b':') && b.get(j + 1).is_some_and(u8::is_ascii_digit);
    if has_hours {
        j += 1;
        digits(b, &mut j);
    }
    let has_fraction = matches!(b.get(j), Some(b',' | b'.'));
    if has_fraction {
        j += 1;
        digits(b, &mut j);
    } else if !has_hours {
        return false;
    }
    *i = j;
    true
}

/// 這一行是不是字幕的時間行（不含壞掉的）。
pub fn is_time_line(line: &str) -> bool {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if !time_shape(b, &mut i) {
        return false;
    }
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if !b[i..].starts_with(b"-->") {
        return false;
    }
    i += 3;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if !time_shape(b, &mut i) {
        return false;
    }
    i == b.len() || is_ws(b[i])
}

/// 序號行：去掉頭尾的半形空白與 Tab 之後只有 ASCII 數字（至少一個；srt §3.3）。
pub fn is_index_line(line: &str) -> bool {
    let t = crate::lines::trim_ws(line);
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        for ok in [
            "00:00:01,000 --> 00:00:02,000",
            "00:01.000 --> 00:02.000 align:start",
            "  1:2:3.5-->1:2:4",
            "0:01,5 --> 0:02,",
        ] {
            assert!(is_time_line(ok), "{ok}");
        }
        for bad in [
            "00:01 --> 00:02",
            "00:00:01,000 -> 00:00:02,000",
            "[00:01.00]x",
            "00:00:01,000 --> 00:00:02,000x",
        ] {
            assert!(!is_time_line(bad), "{bad}");
        }
        assert!(is_index_line(" 12 "));
        assert!(!is_index_line("1a"));
    }
}
