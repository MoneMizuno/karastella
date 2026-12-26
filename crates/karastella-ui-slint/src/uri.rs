//! 網址裡的 `%XX`（Android 的文件網址；別的 App 給的不保證編碼過）。

/// 解開 `%XX`。後面不是兩個十六進位字的「%」照原樣留著：「%」後面接中日文字、結尾單獨一個「%」都不會出錯。
pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |i: usize| {
        b.get(i)
            .and_then(|c| char::from(*c).to_digit(16))
            .and_then(|v| u8::try_from(v).ok())
    };
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(hi), Some(lo)) = (hex(i + 1), hex(i + 2))
        {
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// 別的 App 交來的網址讀不讀：只收 `content://`（內容由對方提供、照對方給的權限）。`file://` 會用這個 App 自己的權限去讀，
/// 一律不收——不然別的 App 可以叫這個 App 去讀它自己讀不到的檔。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn may_read(uri: &str) -> bool {
    uri.get(..10)
        .is_some_and(|s| s.eq_ignore_ascii_case("content://"))
}

/// 讀到上限就停的讀取：來源比上限大時回錯誤（[`Capped::over`]），不是當成讀完了——不然會留下半個檔。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct Capped<R> {
    inner: R,
    left: u64,
    over: bool,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl<R> Capped<R> {
    pub(crate) fn new(inner: R, max: u64) -> Capped<R> {
        Capped {
            inner,
            left: max,
            over: false,
        }
    }

    /// 停下來是因為超過上限。
    pub(crate) fn over(&self) -> bool {
        self.over
    }

    pub(crate) fn inner(&self) -> &R {
        &self.inner
    }
}

impl<R: std::io::Read> std::io::Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        match self.left.checked_sub(n as u64) {
            Some(left) => {
                self.left = left;
                Ok(n)
            }
            None => {
                self.over = true;
                Err(std::io::Error::other("over the size limit"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn only_two_hex_digits_are_decoded() {
        for (src, want) in [
            ("primary%3AMusic%2FAnime", "primary:Music/Anime"),
            ("100%春風", "100%春風"),
            ("a%", "a%"),
            ("a%4", "a%4"),
            // `from_str_radix` 收正號：「%+a」不是編碼
            ("%+a", "%+a"),
            ("%E6%98%A5", "春"),
        ] {
            assert_eq!(String::from_utf8(percent_decode(src)).as_deref(), Ok(want));
        }
    }

    /// 剛好到上限的收得完整；多一個位元組就是錯誤，不會被當成讀完了。
    #[test]
    fn a_file_over_the_limit_is_an_error_not_a_short_file() {
        let copy = |len: usize, max: u64| {
            let data = vec![7u8; len];
            let mut src = std::io::BufReader::with_capacity(64, super::Capped::new(&data[..], max));
            let mut out = Vec::new();
            let r = std::io::copy(&mut src, &mut out);
            (r.ok(), src.get_ref().over())
        };
        assert_eq!(copy(1_000, 1_000), (Some(1_000), false));
        assert_eq!(copy(1_001, 1_000), (None, true));
        assert_eq!(copy(0, 1_000), (Some(0), false));
    }

    #[test]
    fn only_content_addresses_are_read_for_others() {
        for ok in ["content://media/external/audio/1", "Content://a.b/c?d#e"] {
            assert!(super::may_read(ok), "{ok}");
        }
        for no in [
            "file:///storage/emulated/0/Music/a%20b.mp3",
            "file:///sdcard/a.lrc?x#y",
            "file:data/x",
            "http://a/b.mp3",
            "/storage/a.lrc",
            "歌詞內容://",
            "content",
            "",
        ] {
            assert!(!super::may_read(no), "{no}");
        }
    }
}
