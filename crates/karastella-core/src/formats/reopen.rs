//! 寫出後的偵測（formats/README §8.5；encoding-detection §8.5 的重開檢查）。
//!
//! 每個輸出檔（含另存的翻譯檔）各跑一次：
//! - **格式**：用寫出的編碼跑 sniffer。認不出 → `export.reopen_unknown`；認成別的格式、而且照兩種格式
//!   讀到的 IR 不同（同格式的比對，ir-reference §10）→ `export.reopen_other_format`。
//! - **編碼**：不指定編碼、照寫出的格式跑編碼決定（§3.3 第 2、5、6 步）得到 E′；E′ 和寫出的編碼不同、
//!   而且照 E′ 解出的文字不同 → `export.reopen_encoding`。
//!
//! 走原檔位元組捷徑時不做（呼叫端判斷）。不計時，只用 reader 的資源上限（README §8.4）。

use crate::compare::{CompareOptions, compare};
use crate::diag::{Diagnostic, Severity};
use crate::encoding::{self, Method, Options};

use super::read::ReadOptions;
use super::sniff::detect_with;
use super::write::WriteOutput;
use super::{FormatId, read_as};

/// 對每個輸出檔做兩項檢查，提示加進 `out.notices`。
pub(crate) fn check(
    out: &mut WriteOutput,
    format: FormatId,
    written: &'static encoding_rs::Encoding,
) {
    let mut notices = Vec::new();
    for (i, f) in out.files.iter().enumerate() {
        let file = i64::try_from(i).unwrap_or(i64::MAX);
        if let Some(n) = check_format(&f.bytes, &f.ext, format, written, file) {
            notices.push(n);
        }
        if let Some(n) = check_encoding(&f.bytes, format.requires_utf8(), written, file) {
            notices.push(n);
        }
    }
    out.notices.extend(notices);
}

fn notice(code: &str, message: &str) -> Diagnostic {
    Diagnostic::new(Severity::Info, code, message)
}

fn check_format(
    bytes: &[u8],
    ext: &str,
    format: FormatId,
    written: &'static encoding_rs::Encoding,
    file: i64,
) -> Option<Diagnostic> {
    let specified = Some((written, Method::Specified));
    let det = detect_with(
        bytes,
        ext,
        Options {
            specified,
            format_requires_utf8: false,
        },
    );
    let Some(found) = det.format else {
        return Some(
            notice(
                "export.reopen_unknown",
                "this output file will not be recognized when reopened; the format must be specified",
            )
            .arg("file", file),
        );
    };
    if found == format {
        return None;
    }
    let opts = ReadOptions {
        encoding: specified,
        ..ReadOptions::default()
    };
    // 讀不出來（資源上限）的那一邊沒辦法比：不提示
    let as_written = read_as(format, bytes, &opts)?.ok()?;
    let as_found = read_as(found, bytes, &opts)?.ok()?;
    let diffs = compare(
        &as_written.document,
        &as_found.document,
        &CompareOptions::default(),
    );
    (!diffs.is_empty()).then(|| {
        notice(
            "export.reopen_other_format",
            "this output file will be recognized as another format when reopened, with different content",
        )
        .arg("file", file)
        .arg("format", found.to_string())
    })
}

/// 編碼的檢查（encoding-detection §8.5）；外掛格式也用（`requires_utf8` 是 false）。
pub(crate) fn check_encoding(
    bytes: &[u8],
    requires_utf8: bool,
    written: &'static encoding_rs::Encoding,
    file: i64,
) -> Option<Diagnostic> {
    let mut again = encoding::decide(bytes, Options::default());
    encoding::apply_format_rule(&mut again, requires_utf8);
    if again.encoding == written {
        return None;
    }
    let mine = encoding::decide(
        bytes,
        Options {
            specified: Some((written, Method::Specified)),
            format_requires_utf8: false,
        },
    );
    let a = encoding::decode(bytes, &mine, true).text;
    let b = encoding::decode(bytes, &again, true).text;
    (a != b).then(|| {
        notice(
            "export.reopen_encoding",
            "this output file may be decoded with another encoding when reopened",
        )
        .arg("file", file)
        .arg("detected", encoding::label(again.encoding))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::write::{FileRole, OutFile};
    use encoding_rs::{SHIFT_JIS, UTF_8, WINDOWS_1252};

    fn codes(
        bytes: &[u8],
        ext: &'static str,
        format: FormatId,
        enc: &'static encoding_rs::Encoding,
    ) -> Vec<String> {
        let mut out = WriteOutput {
            files: vec![OutFile {
                role: FileRole::Main,
                ext: ext.into(),
                suffix: None,
                bytes: bytes.to_vec(),
            }],
            losses: Vec::new(),
            notices: Vec::new(),
        };
        check(&mut out, format, enc);
        out.notices.into_iter().map(|d| d.code).collect()
    }

    #[test]
    fn same_ir_is_quiet() {
        // 沒有逐字標籤的 A2 會被認成 Simple LRC，但讀出來的 IR 相同：不提示（README §8.5 的例）
        assert!(codes(b"[00:01.00]a\n[00:02.00]b\n", "lrc", FormatId::A2, UTF_8).is_empty());
        assert!(
            codes(
                b"[00:01.00]<00:01.00>a<00:01.50>b\n",
                "lrc",
                FormatId::A2,
                UTF_8
            )
            .is_empty()
        );
    }

    #[test]
    fn unknown_format() {
        assert_eq!(
            // 沒有任何行的文件寫出來是空檔：重開時認不出（純文字照 README §7 算 Simple LRC，不是這種）
            codes(b"", "lrc", FormatId::Simple, UTF_8),
            vec!["export.reopen_unknown"]
        );
    }

    #[test]
    fn other_format_with_different_ir() {
        // 每一行都是 [H][S]X 的點毫秒檔會被認成 Simple LRC，重開時每一行變成兩份（lrc-family §10）
        let dot = b"[00:01.000][00:01.500]a\n[00:02.000][00:02.500]b\n[00:03.000][00:03.500]c\n";
        assert_eq!(
            codes(dot, "lrc", FormatId::Dot, UTF_8),
            vec!["export.reopen_other_format"]
        );
    }

    #[test]
    fn encoding_misread() {
        // windows-1252 寫出、位元組剛好是合法的 UTF-8：重開時會照 UTF-8 解，字不同
        let (w, _, _) = WINDOWS_1252.encode("[00:01.00]\u{c3}\u{a9}t\u{c3}\u{a9}\n");
        assert_eq!(
            codes(&w, "lrc", FormatId::Simple, WINDOWS_1252),
            vec!["export.reopen_encoding"]
        );
        // 偵測得對的 Shift_JIS、全 ASCII 的都不提示
        let (sjis, _, _) = SHIFT_JIS.encode("[00:01.00]あいうえお\n[00:02.00]かきくけこ\n");
        assert!(codes(&sjis, "lrc", FormatId::Simple, SHIFT_JIS).is_empty());
        assert!(codes(b"[00:01.00]a\n", "lrc", FormatId::Simple, SHIFT_JIS).is_empty());
    }
}
