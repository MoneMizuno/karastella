//! 兩個歌詞檔是不是同一首。
//!
//! 工作目錄與音檔旁都有同名的歌詞檔時，工作目錄的優先——那裡常是加了翻譯、羅馬字、重新斷句、改過字的版本。但檔名是
//! 「01」這種時，工作目錄的可能是別張專輯的「01」。所以比內容：不看時間、不看空白，看連續三個字有多少一樣
//! （整行比的話，重新斷句過的就認不得了）。

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::edit::open::{OpenRequest, open_lyrics};
use crate::ir::LineKind;
use crate::plugins::host::{Host, NoCalls};
use crate::settings::Settings;

/// 比對時讀的上限；更大的不比（一首的歌詞連逐字時間、翻譯、讀音也只有幾十到兩百 KB；問的常是畫面的執行緒，不可以停太久）。
const MAX_BYTES: u64 = 512 << 10;
/// 每一份至少要有幾行、較短的一份至少要有幾組三個字，才判斷：太短的剛好一樣或剛好不一樣的機會太大。
const MIN_LINES: usize = 5;
const MIN_TRIPLES: usize = 30;
/// 較短的一份在另一份裡找得到的不到幾分之一才算別首歌（這一邊錯了，你改過的歌詞會被換掉，所以寧可當成同一首）。
const OTHER_SONG_BELOW: usize = 8;
/// 記住幾對檔的結果。
const KEPT: usize = 256;

type Triples = HashSet<[char; 3]>;

/// 兩個檔比出來的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Compared {
    Same,
    Other,
    /// 分不出來：太短、太大、不是內建的格式、讀不了
    Unsure,
    /// 第一個、第二個是空的（沒有歌詞）：顯示時也會跳過它
    FirstEmpty,
    SecondEmpty,
}

/// 一個檔裡的歌詞。
enum Text {
    Empty,
    Unsure,
    Words(Triples),
}

/// 一個檔現在的樣子：路徑、大小、修改時間。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp(PathBuf, u64, Option<SystemTime>);

impl Stamp {
    fn of(p: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(p).ok()?;
        Some(Stamp(p.to_path_buf(), m.len(), m.modified().ok()))
    }
}

/// 比過的（舊的在前面）：桌面歌詞每秒重找一次、手機的清單每一列都會問，檔案沒變就不重讀。
static KNOWN: Mutex<VecDeque<(Stamp, Stamp, Compared)>> = Mutex::new(VecDeque::new());

fn known() -> std::sync::MutexGuard<'static, VecDeque<(Stamp, Stamp, Compared)>> {
    KNOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 是不是同一首。
pub(super) fn same_song(a: &Path, b: &Path) -> Compared {
    let (Some(sa), Some(sb)) = (Stamp::of(a), Stamp::of(b)) else {
        return Compared::Unsure;
    };
    if let Some(k) = known().iter().find(|k| k.0 == sa && k.1 == sb) {
        return k.2;
    }
    let same = compare(a, b);
    let mut k = known();
    // 改過的檔：舊的那一筆不會再用到
    k.retain(|k| k.0.0 != sa.0 || k.1.0 != sb.0);
    while k.len() >= KEPT {
        k.pop_front();
    }
    k.push_back((sa, sb, same));
    same
}

fn compare(a: &Path, b: &Path) -> Compared {
    let (a, b) = match (triples(a), triples(b)) {
        (Text::Empty, _) => return Compared::FirstEmpty,
        (_, Text::Empty) => return Compared::SecondEmpty,
        (Text::Words(a), Text::Words(b)) => (a, b),
        _ => return Compared::Unsure,
    };
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() < MIN_TRIPLES {
        return Compared::Unsure;
    }
    let found = short.intersection(&long).count();
    if found * OTHER_SONG_BELOW >= short.len() {
        Compared::Same
    } else {
        Compared::Other
    }
}

/// 每一行（每一軌；拿掉空白，寬窄與大小寫照檔名比對的規則）裡連續的三個字，不跨行。只認內建格式。
fn triples(p: &Path) -> Text {
    let (Ok(bytes), Some(ext)) = (crate::sandbox::read_any(p, MAX_BYTES), p.extension()) else {
        return Text::Unsure;
    };
    // 只有空白與檔頭的位元組順序記號
    let blank =
        |b: &u8| b.is_ascii_whitespace() || matches!(b, 0 | 0xEF | 0xBB | 0xBF | 0xFE | 0xFF);
    if bytes.iter().all(blank) {
        return Text::Empty;
    }
    let ext = ext.to_string_lossy().to_ascii_lowercase();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let req = OpenRequest {
        bytes,
        file_name: None,
        ext,
        format: None,
        encoding: None,
        remembered: false,
        plugin_options: Vec::new(),
    };
    let Ok(opened) = open_lyrics(&host, &Settings::default(), &req) else {
        return Text::Unsure;
    };
    let doc = opened.read.document;
    let mut out = Triples::new();
    let mut n = 0;
    for l in doc.tracks.iter().flat_map(|t| &t.lines) {
        // 作詞、作曲這種資訊行，同一張專輯的每一首都一樣：不比
        if l.kind != LineKind::Lyric || l.marks.info {
            continue;
        }
        let s: String = l.words.iter().map(|w| w.text.as_str()).collect();
        let s: Vec<char> = super::exact_key(&s).chars().filter(|c| *c != ' ').collect();
        n += usize::from(!s.is_empty());
        out.extend(s.windows(3).map(|w| [w[0], w[1], w[2]]));
    }
    match n {
        0 => Text::Empty,
        _ if n < MIN_LINES => Text::Unsure,
        _ => Text::Words(out),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    clippy::disallowed_types
)]
mod tests {
    use super::*;

    const SONG: [&str; 6] = [
        "あおい空を見ていた朝の窓辺で",
        "しろい雲が屋根をこえて流れる",
        "とおい町の灯りがひとつ消えた",
        "ちいさな声で歌うきみの横顔",
        "ひろった貝がらが机で光る",
        "帰りぎわに笑って手をふる",
    ];
    const OTHER: [&str; 6] = [
        "夜の駅でひとり最後の電車を待つ",
        "つめたい雨のなか傘もささずに",
        "古い手紙を何度も読みかえして",
        "約束の時計は止まったままだ",
        "かばんの切符を何度も確かめて",
        "ホームのはしで風だけが鳴る",
    ];

    fn dir(name: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/same-song")
            .join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: &Path, lines: &[String]) {
        let row = |(i, l): (usize, &String)| format!("[00:{:02}.00]{l}\n", i * 2 + 1);
        let s: String = lines.iter().enumerate().map(row).collect();
        std::fs::write(p, s).unwrap();
    }

    fn owned(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| (*s).to_string()).collect()
    }

    /// 重新斷句過的照樣是同一首：每句拆成兩句、兩句併成一句。
    #[test]
    fn a_song_split_or_joined_into_other_lines_is_still_the_same() {
        let d = dir("split");
        let (a, b) = (d.join("a.lrc"), d.join("b.lrc"));
        put(&a, &owned(&SONG));
        let split: Vec<String> = SONG
            .iter()
            .flat_map(|l| {
                let c: Vec<char> = l.chars().collect();
                let (x, y) = c.split_at(c.len() / 2);
                [x.iter().collect::<String>(), y.iter().collect()]
            })
            .collect();
        put(&b, &split);
        assert_eq!(compare(&a, &b), Compared::Same, "拆成兩句");
        // 併起來行數要夠：拆過的兩句兩句併回去、再多併一句
        let twice: Vec<String> = SONG
            .iter()
            .chain(&OTHER)
            .map(|s| (*s).to_string())
            .collect();
        put(&a, &twice);
        let joined: Vec<String> = twice.chunks(2).map(<[String]>::concat).collect();
        put(&b, &joined);
        assert_eq!(compare(&a, &b), Compared::Same, "兩句併成一句");
        put(&a, &owned(&SONG));
        put(&b, &owned(&OTHER));
        assert_eq!(compare(&a, &b), Compared::Other, "別首歌");
        assert_eq!(compare(&b, &a), Compared::Other, "順序對調也一樣");
        put(&b, &owned(&["あ", "い", "う", "え", "お", "か"]));
        assert_eq!(compare(&a, &b), Compared::Unsure, "字太少");
        put(&b, &[]);
        assert_eq!(compare(&a, &b), Compared::SecondEmpty);
        assert_eq!(compare(&b, &a), Compared::FirstEmpty);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 檔案沒變就用記住的結果；大小或時間變了才重讀。
    #[test]
    fn a_pair_is_read_again_only_after_it_changes() {
        let d = dir("kept");
        let (a, b) = (d.join("a.lrc"), d.join("b.lrc"));
        put(&a, &owned(&SONG));
        put(&b, &owned(&OTHER));
        let at = std::fs::metadata(&b).unwrap().modified().unwrap();
        assert_eq!(same_song(&a, &b), Compared::Other);
        // 內容換掉、大小與時間照舊：沒有重讀
        let mut bytes = std::fs::read(&a).unwrap();
        let len = std::fs::metadata(&b).unwrap().len() as usize;
        bytes.resize(len.max(bytes.len()), b'\n');
        let grown = bytes.len() != len;
        std::fs::write(&b, &bytes).unwrap();
        let touch = |t| {
            let f = std::fs::OpenOptions::new().write(true).open(&b).unwrap();
            f.set_modified(t).unwrap();
        };
        touch(at);
        assert!(!grown, "樣本：第二首要比第一首長，大小才能湊成一樣");
        assert_eq!(same_song(&a, &b), Compared::Other, "用記住的");
        touch(at + std::time::Duration::from_secs(5));
        assert_eq!(same_song(&a, &b), Compared::Same, "時間變了：重讀");
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(same_song(&a, &b), Compared::Unsure, "檔案不在了");
    }
}
