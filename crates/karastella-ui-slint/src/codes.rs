//! 代碼的句子（diagnostics §4；Qt 版 `karastella_qt.texts.code_text`）：會失去的、匯出被擋下的原因、讀檔的提示……畫面上顯示的
//! 一句話。代碼表（參數、選句參數）由 `cargo xtask i18n` 從 diagnostics.md 產生（`codes_data.rs`）；句子照 Qt 版的
//! `apps/i18n/codes_<語言>.ts`（build.rs 讀進來，繁中也是查表）。查不到句子時照 §4.4 顯示代碼本身。

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use karastella_core::diag::ArgValue;

include!("codes_data.rs");
// （鍵, [繁中, 日文, 英文, 韓文] 各自的每一形）：build.rs 從 codes_*.ts 產生
include!(concat!(env!("OUT_DIR"), "/codes_tr.rs"));

/// 目前的介面語言（[`crate::select_language`] 設；0＝繁中、1＝日文、2＝英文、3＝韓文）。
static LANG: AtomicU8 = AtomicU8::new(0);

/// 設定代碼句子用的語言（介面語言的值：`zh-Hant-TW`／`ja`／`en`／`ko`）。
pub fn set_language(lang: &str) {
    LANG.store(
        match lang {
            "ja" => 1,
            "en" => 2,
            "ko" => 3,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// 目前的介面語言（[`set_language`] 設的；`zh-Hant-TW`／`ja`／`en`／`ko`）。
#[must_use]
pub fn language() -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        1 => "ja",
        2 => "en",
        3 => "ko",
        _ => "zh-Hant-TW",
    }
}

fn table() -> &'static HashMap<&'static str, &'static [&'static [&'static str]; 4]> {
    static T: OnceLock<HashMap<&'static str, &'static [&'static [&'static str]; 4]>> =
        OnceLock::new();
    T.get_or_init(|| CODES_TR.iter().map(|(k, v)| (*k, v)).collect())
}

/// 查一個鍵（代碼、`代碼#label`、`代碼#參數=值`）；`n` 是次數（沒有時 -1）。查不到時 None。
fn lookup(key: &str, n: i64) -> Option<String> {
    let forms = table().get(key)?[usize::from(LANG.load(Ordering::Relaxed))];
    let pick = if forms.len() >= 2 && n != 1 { 1 } else { 0 };
    forms
        .get(pick)
        .or_else(|| forms.first())
        .filter(|s| !s.is_empty())
        .map(|s| (*s).to_string())
}

/// 整數加千分位（Qt 的 `QLocale().toString(int)`；四種介面語言都是「,」）。
fn grouped(v: i64) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 { format!("-{out}") } else { out }
}

/// 內建的格式：（格式 id, 名稱, 副檔名）；和 Qt 版 `texts.FORMATS` 一樣。
pub const FORMATS: [(&str, &str, &str); 7] = [
    ("a2", "A2 LRC", "lrc"),
    ("spec", "タイムタグ仕様書", "lrc"),
    ("dot", "LRC（[mm:ss.xxx]）", "lrc"),
    ("simple", "Simple LRC", "lrc"),
    ("srt", "SRT", "srt"),
    ("vtt", "WebVTT", "vtt"),
    ("ass", "ASS", "ass"),
];

/// 顯示名稱＝語言或地區加正式名稱（encoding-detection §4.1、§7.1）；存的是 WHATWG 標籤。
#[must_use]
pub fn encoding_name(label: &str) -> String {
    let n = match label {
        "utf-8" => "Unicode（UTF-8）",
        "utf-16le" => "Unicode（UTF-16LE）",
        "utf-16be" => "Unicode（UTF-16BE）",
        "shift_jis" => "日文（Shift_JIS）",
        "euc-jp" => "日文（EUC-JP）",
        "iso-2022-jp" => "日文（ISO-2022-JP）",
        "gbk" => "簡體中文（GBK）",
        "gb18030" => "簡體中文（GB18030）",
        "big5" => "繁體中文（Big5）",
        "euc-kr" => "韓文（EUC-KR）",
        "windows-1252" => "西歐（Windows-1252）",
        "windows-1250" => "中歐（Windows-1250）",
        "windows-1251" => "西里爾（Windows-1251）",
        "windows-1253" => "希臘（Windows-1253）",
        "windows-1254" => "土耳其（Windows-1254）",
        "windows-1255" => "希伯來（Windows-1255）",
        "windows-1256" => "阿拉伯（Windows-1256）",
        "windows-1257" => "波羅的海（Windows-1257）",
        "windows-1258" => "越南（Windows-1258）",
        "windows-874" => "泰文（Windows-874）",
        _ => {
            return if label.starts_with("iso-")
                || label.starts_with("koi8")
                || label.starts_with("ibm")
            {
                label.to_uppercase()
            } else {
                label.to_string()
            };
        }
    };
    crate::tc("Encoding", "", n)
}

/// 介面語言用的地區（時間的寫法照它；Qt 版用 `QLocale` 的短格式）。
pub(crate) fn locale_name() -> &'static str {
    match language() {
        "ja" => "ja-JP",
        "en" => "en-US",
        "ko" => "ko-KR",
        _ => "zh-TW",
    }
}

/// 1970 起的秒數 → 本地時間的短格式（Windows、Android 照介面語言的地區寫法；其他平台寫成 UTC 的 `YYYY-MM-DD HH:MM`）。
#[must_use]
pub fn local_text(unix: i64) -> String {
    #[cfg(windows)]
    if let Some(t) = karastella_shell::locale::short_datetime(unix, locale_name()) {
        return t;
    }
    #[cfg(target_os = "android")]
    if let Some(t) = crate::intent::local_text(unix, Some(locale_name())) {
        return t;
    }
    let _ = locale_name;
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // days_from_civil 的反函數
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
}

/// 格式的名稱：內建的，或外掛描述檔裡寫的；不認得的照代號。
#[must_use]
pub fn format_name(id: &str) -> String {
    match FORMATS.iter().find(|(f, ..)| *f == id) {
        Some((_, name, _)) => (*name).to_string(),
        None => crate::ext::format_name(id).unwrap_or_else(|| id.to_string()),
    }
}

/// 外掛的名稱（描述檔裡寫的）；沒載入、沒寫名稱的照代號。
#[must_use]
pub fn plugin_name(id: &str) -> String {
    crate::ext::plugin_name(id).unwrap_or_else(|| id.to_string())
}

/// 播放器的名稱；不認得的照代號。
#[must_use]
pub fn player_name(id: &str) -> &str {
    match id {
        "fb2k" => "foobar2000",
        "vlc" => "VLC",
        "winamp" => "Winamp",
        "aimp" => "AIMP",
        "rhythmbox" => "Rhythmbox",
        "elisa" => "Elisa",
        _ => id,
    }
}

/// 參數照型別顯示（Qt 版 `_value`）。
fn value(kind: &str, v: &ArgValue) -> String {
    match (kind, v) {
        ("count" | "int", ArgValue::Int(i)) => grouped(*i),
        ("time", ArgValue::Int(i)) => crate::studio_table::time_text(*i),
        ("duration", ArgValue::Int(i)) if i.abs() < 60_000 => {
            crate::tf("Texts", "{0} 秒", &[&format!("{:.1}", *i as f64 / 1000.0)])
        }
        ("duration", ArgValue::Int(i)) => crate::studio_table::time_text(*i),
        ("bytes", ArgValue::Int(i)) => data_size(*i),
        ("string", ArgValue::Str(s)) => crate::tf("Texts", "「{0}」", &[s]),
        ("string", ArgValue::Int(i)) => crate::tf("Texts", "「{0}」", &[&i.to_string()]),
        ("code", ArgValue::Str(s)) => {
            lookup(&format!("{s}#label"), -1).unwrap_or_else(|| s.clone())
        }
        ("encoding", ArgValue::Str(s)) => encoding_name(s),
        ("encodings", ArgValue::Str(s)) => s
            .split(',')
            .map(encoding_name)
            .collect::<Vec<_>>()
            .join(&crate::tc("LyricsTable", "", "、")),
        ("format", ArgValue::Str(s)) => format_name(s),
        ("plugin", ArgValue::Str(s)) => plugin_name(s),
        ("player", ArgValue::Str(s)) => player_name(s).to_string(),
        (_, ArgValue::Int(i)) => i.to_string(),
        (_, ArgValue::Str(s)) => s.clone(),
    }
}

/// 位元組數（Qt 的 `formattedDataSize` 預設：1024 進位、兩位小數、IEC 單位）。
pub fn data_size(b: i64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KiB", "MiB", "GiB", "TiB"];
    if b.unsigned_abs() < 1024 {
        return format!("{b} bytes");
    }
    let mut v = b as f64;
    let mut u = 0;
    while v.abs() >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.2} {}", UNITS[u])
}

/// 讀不到檔案時的（代碼, 給人看的說明）：讀寫錯誤照 `io.*`，太大時寫出實際大小與上限。
#[must_use]
pub fn read_failure(
    e: &karastella_core::sandbox::ReadFailure,
    path: &std::path::Path,
) -> (&'static str, String) {
    use karastella_core::sandbox::ReadFailure;
    let size = |v: u64| ArgValue::Int(i64::try_from(v).unwrap_or(i64::MAX));
    let mut args = BTreeMap::from([(
        "path".to_string(),
        ArgValue::Str(path.display().to_string()),
    )]);
    let code = match e {
        ReadFailure::TooLarge { limit, actual } => {
            args.insert("limit".to_string(), size(*limit));
            args.insert("actual".to_string(), size(*actual));
            "limit.file_size"
        }
        ReadFailure::Io(e) => e.code,
    };
    (code, code_text(code, &args))
}

/// 代碼的一句話（查不到翻譯時照 diagnostics §4.4 顯示代碼）。句子要填的參數少了的時候改用代碼的短名，不讓句子空一格。
#[must_use]
pub fn code_text(code: &str, args: &BTreeMap<String, ArgValue>) -> String {
    let Some((_, params, select)) = CODES.iter().find(|(c, ..)| *c == code) else {
        return code.to_string();
    };
    // 句子裡的次數參數當複數形的 n
    let n = params
        .iter()
        .find_map(|(name, kind, sentence, _)| {
            match (*sentence && *kind == "count", args.get(*name)) {
                (true, Some(ArgValue::Int(i))) => Some(*i),
                _ => None,
            }
        })
        .unwrap_or(-1);
    let by_select = select.and_then(|sel| {
        let v = match args.get(sel)? {
            ArgValue::Str(s) => s.clone(),
            ArgValue::Int(i) => i.to_string(),
        };
        lookup(&format!("{code}#{sel}={v}"), n)
    });
    let Some(text) = by_select.or_else(|| lookup(code, n)) else {
        return code.to_string();
    };
    let short = params
        .iter()
        .any(|(name, _, sentence, optional)| {
            *sentence
                && !*optional
                && !args.contains_key(*name)
                && text.contains(&format!("{{{name}}}"))
        })
        .then(|| lookup(&format!("{code}#label"), -1))
        .flatten();
    if let Some(short) = short {
        return karastella_core::brand::substitute(&short).into_owned();
    }
    // 先代入產品名稱的佔位（核心 `brand`），再填參數：參數（例如路徑）裡剛好有 `{app}` 字樣也不會被換掉
    let text = karastella_core::brand::substitute(&text).into_owned();
    let values: Vec<(&str, String)> = params
        .iter()
        .filter(|p| p.2)
        .map(|(name, kind, ..)| {
            (
                *name,
                args.get(*name).map(|a| value(kind, a)).unwrap_or_default(),
            )
        })
        .collect();
    fill(&text, &values)
}

/// 一次填好全部的參數。逐一取代的話，填進去的值（例如檔名）剛好有 `{format}` 這種字時會再被換一次。
pub(crate) fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let hit = tail.find('}').and_then(|j| {
            let v = values.iter().find(|(n, _)| *n == &tail[1..j])?;
            Some((j, &v.1))
        });
        match hit {
            Some((j, v)) => {
                out.push_str(v);
                rest = &tail[j + 1..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 代碼的短名（diagnostics §4.1 的 `代碼#label`，例：「讀音的逐字時間」）；沒有短名時寫代碼本身。
#[must_use]
pub fn code_label(code: &str) -> String {
    lookup(&format!("{code}#label"), -1).map_or_else(
        || code.to_string(),
        |s| karastella_core::brand::substitute(&s).into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 值裡剛好有別的參數的寫法（檔名「{b}.lrc」）：照原樣留著。
    #[test]
    fn values_are_not_filled_again() {
        let v = [("a", "{b}.lrc".to_string()), ("b", "LRC".to_string())];
        assert_eq!(
            fill("「{a}」是 {b}、{c}、{", &v),
            "「{b}.lrc」是 LRC、{c}、{"
        );
    }

    #[test]
    fn every_loss_has_a_short_name() {
        for code in ["loss.word_time", "loss.reading_time", "loss.duration_cap"] {
            assert_ne!(code_label(code), code);
        }
        assert_eq!(code_label("no.such_code"), "no.such_code");
    }

    #[test]
    fn groups_and_sizes() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(grouped(-1000), "-1,000");
        assert_eq!(data_size(512), "512 bytes");
        assert_eq!(data_size(1536), "1.50 KiB");
    }

    #[test]
    fn known_and_unknown_codes() {
        set_language("zh-Hant-TW");
        let none = BTreeMap::new();
        assert_eq!(code_text("loss.reading", &none), "此格式無法寫出讀音。");
        assert_eq!(code_text("沒有這個代碼", &none), "沒有這個代碼");
        set_language("en");
        assert_ne!(code_text("loss.reading", &none), "此格式無法寫出讀音。");
        set_language("zh-Hant-TW");
    }

    /// 編碼、格式、播放器寫名稱，不寫內部代號
    #[test]
    fn sentences_name_things_instead_of_ids() {
        set_language("zh-Hant-TW");
        let args = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(k, x)| ((*k).to_string(), ArgValue::Str((*x).to_string())))
                .collect::<BTreeMap<_, _>>()
        };
        let guessed = code_text("text.encoding_guessed", &args(&[("encoding", "shift_jis")]));
        assert!(guessed.contains("日文（Shift_JIS）"), "{guessed}");
        let other = code_text(
            "export.reopen_other_format",
            &args(&[("file", "song.vtt"), ("format", "vtt")]),
        );
        assert!(
            other.contains("song.vtt") && other.contains("WebVTT"),
            "{other}"
        );
        let gone = code_text("ipc.timeout", &args(&[("player", "fb2k")]));
        assert!(gone.contains("foobar2000"), "{gone}");
        assert_eq!(
            value("encodings", &ArgValue::Str("shift_jis,euc-jp".into())),
            "日文（Shift_JIS）、日文（EUC-JP）"
        );
        // 不認得的照原樣
        assert_eq!(format_name("ext:x:y"), "ext:x:y");
        assert_eq!(plugin_name("x"), "x");
        assert_eq!(player_name("other"), "other");
        assert_eq!(encoding_name("iso-8859-2"), "ISO-8859-2");
    }

    /// 讀不到檔案：太大時寫出兩個數字；參數少了用短名，不留空格
    #[test]
    fn read_failures_say_the_sizes() {
        use karastella_core::sandbox::ReadFailure;
        set_language("zh-Hant-TW");
        let p = std::path::Path::new("x.lrc");
        let e = ReadFailure::TooLarge {
            limit: 64 << 20,
            actual: 96 << 20,
        };
        assert_eq!(
            read_failure(&e, p),
            (
                "limit.file_size",
                "檔案過大（96.00 MiB，上限 64.00 MiB）。".to_string()
            )
        );
        assert_eq!(code_text("limit.file_size", &BTreeMap::new()), "檔案過大");
        let missing = karastella_core::sandbox::read_any(std::path::Path::new("沒有這個檔.lrc"), 1)
            .expect_err("沒有這個檔");
        let (code, text) = read_failure(&missing, p);
        assert_eq!(code, "io.not_found");
        assert!(text.contains("x.lrc"), "{text}");
    }

    #[test]
    fn product_name_is_substituted_before_the_arguments() {
        // 產品名稱的佔位（docs/design/branding.md）；測試不是官方建置。參數裡的 `{app}` 字樣不換
        set_language("zh-Hant-TW");
        let mut args = BTreeMap::new();
        args.insert(
            "path".to_string(),
            ArgValue::Str("D:\\{app}\\x.lrc".to_string()),
        );
        let text = code_text("io.sandbox_denied", &args);
        assert!(
            text.contains("Lyric Studio 只會將檔案寫入工作目錄"),
            "{text}"
        );
        assert!(text.contains("{app}"), "參數原樣：{text}");
    }
}
