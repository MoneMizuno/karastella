//! 歌詞探索（plugin-ipc §4）：放哪首歌，就找對應的歌詞檔。全部唯讀，經沙箱（[`crate::scan`] 列名稱）。
//!
//! - **四層**（順序與開關照 `[discovery] order`）：工作目錄（只看最上層）→ 音檔旁（同資料夾）→ 歌詞資料夾（照設定含不含
//!   子資料夾；先建索引）→ 內嵌歌詞（[`Layer::Embedded`] 只是位置，取出由呼叫端做，見 `embedded`）。
//! - **只把本機路徑當檔案**（[`local_path`]）：`X:\…`、`\\server\share\…` 與它們的 `\\?\` 形式；網址、裝置命名空間、
//!   帶分軌序號的（CUE 等）跳過第 1、2 層，用「演唱者 - 曲名」找歌詞資料夾。
//! - **副檔名**：程式讀得懂的歌詞格式都算，逐字的格式在前：`.lrc`、`.kra`、外掛宣告的、`.ass`、`.ssa`、`.vtt`、
//!   `.srt`、`.txt`。
//! - **比對**：完全相符（[`exact_key`]：全形／半形的寬窄對應＋NFC、Unicode 的大小寫折疊、連續空白當一個、
//!   去頭尾空白；char-classes §8.4）優先；`fuzzy` 開著、完全相符的都沒有時，再比 [`fuzzy_key`]（去掉括號註記與語言、
//!   版本之類的後綴；和同曲多版本對齊的檔名主幹同一套規則，PV-68）。
//! - **同名的別首歌**：工作目錄與音檔旁都有、內容不是同一首時用音檔旁的（`same`）。
//! - **不從標籤拼路徑**：歌詞資料夾只和索引裡的名稱比；標籤裡檔名不能用的字換成 `_` 再比。
//! - **沒有數量與深度的上限**：
//!   在背景建索引；防呆改成不跟隨連結（避免繞圈）、只收歌詞的副檔名、略過系統資料夾（[`skipped_dir`]）。

pub mod embedded;
pub mod id3;
mod same;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use crate::scan::{self, Level};
use crate::unicode;

/// 掃描時略過的系統資料夾（資源回收筒、系統還原、Windows 的系統資料夾、macOS 與 Linux 的系統用隱藏資料夾）。
/// 比對不分大小寫；以 `.` 開頭的隱藏資料夾也略過（版本控制、快取之類，裡面不會是你的歌詞）。
#[must_use]
pub fn skipped_dir(name: &str) -> bool {
    const SYSTEM: [&str; 6] = [
        "$recycle.bin",
        "system volume information",
        "recycler",
        "$windows.~bt",
        "$windows.~ws",
        "windowsapps",
    ];
    name.starts_with('.') || SYSTEM.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// 四層。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Workdir,
    Sidecar,
    Folder,
    Embedded,
}

impl Layer {
    /// 設定裡的寫法（`[discovery] order`）。
    #[must_use]
    pub fn parse(s: &str) -> Option<Layer> {
        Some(match s {
            "workdir" => Layer::Workdir,
            "sidecar" => Layer::Sidecar,
            "folder" => Layer::Folder,
            "embedded" => Layer::Embedded,
            _ => return None,
        })
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Layer::Workdir => "workdir",
            Layer::Sidecar => "sidecar",
            Layer::Folder => "folder",
            Layer::Embedded => "embedded",
        }
    }
}

/// 一個歌詞資料夾。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub recursive: bool,
}

/// 探索的設定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub order: Vec<Layer>,
    pub folders: Vec<Folder>,
    pub fuzzy: bool,
    pub workdir: Option<PathBuf>,
    /// 擴充外掛宣告的副檔名（小寫、不含點）。
    pub plugin_exts: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            order: vec![
                Layer::Workdir,
                Layer::Sidecar,
                Layer::Folder,
                Layer::Embedded,
            ],
            folders: Vec::new(),
            fuzzy: true,
            workdir: None,
            plugin_exts: Vec::new(),
        }
    }
}

/// 播放器送來的曲目。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Song {
    /// 播放器送來的路徑或網址（原樣）。
    pub path: Option<String>,
    pub subsong: Option<u32>,
    pub artist: Option<String>,
    pub title: Option<String>,
}

/// 一個候選。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub layer: Layer,
    /// 歌詞檔；內嵌的是 `None`（音檔在 [`Candidate::audio`]）。
    pub path: Option<PathBuf>,
    /// 內嵌歌詞的音檔。
    pub audio: Option<PathBuf>,
    /// 是模糊比對找到的（提示寫「模糊比對」）。
    pub fuzzy: bool,
}

/// 只接受本機的絕對路徑；網址、相對路徑、控制字元都不算。
/// - Windows：`X:\…`、`\\server\share\…`，以及 `\\?\X:\…`、`\\?\UNC\server\share\…`；
///   `\\.\`、`\\?\GLOBALROOT` 等裝置命名空間不算。
/// - 其他平台：`/` 開頭的絕對路徑；`/dev`、`/proc`、`/sys` 底下（裝置與系統的虛擬檔案，等同 Windows 的裝置命名空間）
///   不算（暫定，PV-93： 在 Linux 測試環境上發現原本只認 Windows 的寫法，Linux 上一首都找不到）。
#[must_use]
pub fn local_path(s: &str) -> Option<PathBuf> {
    if s.chars().any(char::is_control) || s.contains('\0') {
        return None;
    }
    let ok = if cfg!(windows) {
        windows_local(s)
    } else {
        posix_local(s)
    };
    ok.then(|| PathBuf::from(s))
}

/// Linux、macOS 等的本機絕對路徑（只看字串，每個平台都測得到）。含 `.`、`..` 段落的不收：
/// 沒有正規化，免得 `/music/../dev/x` 繞過裝置資料夾的排除。
fn posix_local(s: &str) -> bool {
    if !s.starts_with('/') || s.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    let first = s.trim_start_matches('/').split('/').next().unwrap_or("");
    !first.is_empty() && !matches!(first, "dev" | "proc" | "sys")
}

/// Windows 的本機絕對路徑（只看字串，每個平台都測得到）。
fn windows_local(s: &str) -> bool {
    let drive = |t: &str| {
        let b = t.as_bytes();
        b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/')
    };
    let unc = |t: &str| {
        let rest = t.strip_prefix(r"\\")?;
        let mut parts = rest.split('\\');
        let server = parts.next()?;
        let share = parts.next()?;
        (!server.is_empty() && !share.is_empty() && server != "." && server != "?").then_some(())
    };
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if let Some(u) = rest.strip_prefix("UNC\\") {
            unc(&format!(r"\\{u}")).is_some()
        } else {
            drive(rest)
        }
    } else if s.starts_with(r"\\.\") {
        false
    } else {
        drive(s) || unc(s).is_some()
    }
}

/// 這首在 `records/audio.json` 的鍵（settings §9.1；和 Qt 版 `finder.audio_key` 同一個寫法，
/// 兩個程式記的「這首的漢字當作」「這首的間奏門檻」「改選的歌詞」才是同一筆）：
/// 路徑不是網址時照路徑（Python 的 `os.path.normcase(os.path.normpath(...))`）＋分軌；沒有路徑時照演唱者與曲名。
#[must_use]
pub fn audio_record_key(song: &Song) -> serde_json::Map<String, serde_json::Value> {
    use serde_json::Value;
    let mut key = serde_json::Map::new();
    match song.path.as_deref() {
        Some(p)
            if !p.is_empty()
                && !p.to_ascii_lowercase().starts_with("http")
                && !p.contains("://") =>
        {
            key.insert("path".into(), Value::String(norm_path(p, cfg!(windows))));
            if let Some(s) = song.subsong {
                key.insert("subsong".into(), Value::from(s));
            }
        }
        _ => {
            key.insert(
                "artist".into(),
                Value::String(song.artist.clone().unwrap_or_default()),
            );
            key.insert(
                "title".into(),
                Value::String(song.title.clone().unwrap_or_default()),
            );
        }
    }
    key
}

/// Python 的 `os.path.normcase(os.path.normpath(p))`：`windows` 時照 ntpath（`/` 換成 `\`、去掉 `.` 與多餘的分隔、
/// `..` 吃掉前一段、整串小寫），否則照 posixpath（去掉 `.` 與多餘的 `/`、`..` 吃掉前一段；大小寫不動）。
fn norm_path(p: &str, windows: bool) -> String {
    let sep = if windows { '\\' } else { '/' };
    let s: String = if windows {
        p.replace('/', "\\")
    } else {
        p.to_string()
    };
    // 開頭：Windows 的磁碟代號或網路路徑的 \\server\share；posix 的 / 或 //（Python 保留恰好兩個）
    let (prefix, rest) = if windows {
        if let Some(r) = s.strip_prefix(r"\\") {
            let mut it = r.splitn(3, '\\');
            let server = it.next().unwrap_or("");
            let share = it.next().unwrap_or("");
            let tail = it.next().unwrap_or("");
            (format!(r"\\{server}\{share}\"), tail.to_string())
        } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
            let (d, r) = s.split_at(2);
            if r.starts_with('\\') {
                (format!("{d}\\"), r.trim_start_matches('\\').to_string())
            } else {
                (d.to_string(), r.to_string())
            }
        } else if s.starts_with('\\') {
            ("\\".to_string(), s.trim_start_matches('\\').to_string())
        } else {
            (String::new(), s.clone())
        }
    } else if s.starts_with("//") && !s.starts_with("///") {
        ("//".to_string(), s[2..].to_string())
    } else if s.starts_with('/') {
        ("/".to_string(), s.trim_start_matches('/').to_string())
    } else {
        (String::new(), s.clone())
    };
    let rooted = prefix.ends_with(sep);
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split(sep) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            x => parts.push(x),
        }
    }
    let mut out = prefix;
    out.push_str(&parts.join(&sep.to_string()));
    if out.is_empty() {
        out.push('.');
    }
    if windows { out.to_lowercase() } else { out }
}

/// 完全相符用的鍵（char-classes §8.4「歌詞探索」：全半形是、大小寫是）。
#[must_use]
pub fn exact_key(s: &str) -> String {
    let folded: String = s
        .chars()
        .map(unicode::width_fold)
        .collect::<String>()
        .nfc()
        .collect();
    let folded = unicode::case_fold(&folded);
    folded
        .split(|c: char| unicode::is_white_space(c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

const OPEN: &[char] = &[
    '(', '（', '[', '［', '【', '〔', '｛', '{', '<', '＜', '〈', '《',
];
const CLOSE: &[char] = &[
    ')', '）', ']', '］', '】', '〕', '｝', '}', '>', '＞', '〉', '》',
];
/// 檔名主幹去掉的後綴（PV-68；和同曲多版本對齊同一份清單）。
const SUFFIXES: &[&str] = &[
    "ja",
    "jp",
    "jpn",
    "zh",
    "tw",
    "cn",
    "hk",
    "chs",
    "cht",
    "en",
    "eng",
    "ko",
    "kr",
    "romaji",
    "kana",
    "translation",
    "trans",
    "tv",
    "full",
    "short",
    "ver",
    "version",
    "inst",
    "instrumental",
    "offvocal",
    "karaoke",
    "lyrics",
];

/// 模糊比對用的鍵：[`exact_key`] 之後去掉括號裡的註記，再從後面去掉語言、版本之類的後綴（至少留一段）。
#[must_use]
pub fn fuzzy_key(s: &str) -> String {
    let k = exact_key(s);
    let mut bare = String::with_capacity(k.len());
    let mut depth = 0usize;
    for c in k.chars() {
        if OPEN.contains(&c) {
            depth += 1;
            bare.push(' ');
        } else if CLOSE.contains(&c) && depth > 0 {
            depth -= 1;
            bare.push(' ');
        } else if depth == 0 {
            bare.push(c);
        }
    }
    let mut tokens: Vec<&str> = bare
        .split(|c: char| c == '.' || c == '_' || c == '-' || unicode::is_white_space(c))
        .filter(|t| !t.is_empty())
        .collect();
    while tokens.len() > 1 && tokens.last().is_some_and(|t| SUFFIXES.contains(t)) {
        tokens.pop();
    }
    tokens.join(" ")
}

/// 副檔名的順位（小的優先）；不是歌詞格式回傳 `None`。
#[must_use]
pub fn ext_rank(ext: &str, plugin_exts: &[String]) -> Option<usize> {
    let e = ext.to_ascii_lowercase();
    match e.as_str() {
        "lrc" => Some(0),
        "kra" => Some(1),
        "ass" => Some(3),
        "ssa" => Some(4),
        "vtt" => Some(5),
        "srt" => Some(6),
        "txt" => Some(7),
        _ if plugin_exts.iter().any(|p| p.eq_ignore_ascii_case(&e)) => Some(2),
        _ => None,
    }
}

fn split_name(name: &str) -> Option<(&str, &str)> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then_some((stem, ext))
}

/// 「演唱者 - 曲名」：檔名不能用的字先換掉（只和索引裡的名稱比，不拼路徑）。
fn artist_title(song: &Song) -> Option<String> {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    || c.is_control()
                {
                    '_'
                } else {
                    c
                }
            })
            .collect()
    };
    let t = song.title.as_deref().filter(|t| !t.trim().is_empty())?;
    Some(
        match song.artist.as_deref().filter(|a| !a.trim().is_empty()) {
            Some(a) => format!("{} - {}", clean(a), clean(t)),
            None => clean(t),
        },
    )
}

/// 一層的檔名整理成找歌詞用的鍵。跟著那一層一起記著（[`crate::scan::Level`]），資料夾沒變就只算一次——
/// 一個資料夾裡有上千首歌時，每一首都把整層的檔名重算一遍會慢到以分鐘計。
#[derive(Debug, Default)]
pub(crate) struct Names {
    list: Vec<Name>,
    exact: HashMap<String, Vec<usize>>,
    fuzzy: HashMap<String, Vec<usize>>,
}

#[derive(Debug)]
struct Name {
    exact: String,
    fuzzy: String,
    /// 在 `Level::files` 的位置
    file: usize,
}

impl Names {
    fn of(files: &[String]) -> Names {
        let mut n = Names::default();
        for (file, name) in files.iter().enumerate() {
            let Some((stem, _)) = split_name(name) else {
                continue;
            };
            let (exact, fuzzy) = (exact_key(stem), fuzzy_key(stem));
            let at = n.list.len();
            n.exact.entry(exact.clone()).or_default().push(at);
            if !fuzzy.is_empty() {
                n.fuzzy.entry(fuzzy.clone()).or_default().push(at);
            }
            n.list.push(Name { exact, fuzzy, file });
        }
        n
    }
}

fn names(level: &Level) -> &Names {
    level.lyrics.get_or_init(|| Names::of(&level.files))
}

/// 這個檔名的歌詞副檔名順位（不是歌詞檔時 None）。
fn rank_of(name: &str, plugin_exts: &[String]) -> Option<usize> {
    split_name(name).and_then(|(_, ext)| ext_rank(ext, plugin_exts))
}

/// 歌詞資料夾的索引（啟動時與「重新搜尋歌詞」時建；換曲時只查它）。
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// 歌詞檔（副檔名順位, 路徑），照這兩項排
    entries: Vec<(usize, PathBuf)>,
    /// 完全相符的鍵、模糊的鍵 → `entries` 的位置（由小到大）
    exact: HashMap<String, Vec<usize>>,
    fuzzy: HashMap<String, Vec<usize>>,
}

impl Index {
    /// 掃描歌詞資料夾（不跟隨連結、略過系統資料夾；沒有數量與深度的上限）。讀不到的資料夾略過。
    /// 走法同 [`crate::scan`]：沒變過的資料夾不重讀，變過的一定重讀。
    #[must_use]
    pub fn build(folders: &[Folder], plugin_exts: &[String]) -> Index {
        let mut all: Vec<(usize, PathBuf, String, String)> = Vec::new();
        for f in folders {
            let enter = |n: &str| !skipped_dir(n);
            let Ok(Some(tree)) = scan::shared().walk(&f.path, f.recursive, &enter, &|| false)
            else {
                continue;
            };
            for (dir, level) in &tree.levels {
                for n in &names(level).list {
                    let file = &level.files[n.file];
                    if let Some(rank) = rank_of(file, plugin_exts) {
                        all.push((rank, dir.join(file), n.exact.clone(), n.fuzzy.clone()));
                    }
                }
            }
        }
        all.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut idx = Index::default();
        for (i, (rank, path, exact, fuzzy)) in all.into_iter().enumerate() {
            idx.entries.push((rank, path));
            idx.exact.entry(exact).or_default().push(i);
            if !fuzzy.is_empty() {
                idx.fuzzy.entry(fuzzy).or_default().push(i);
            }
        }
        idx
    }

    /// 索引裡有幾個歌詞檔。
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn find(&self, keys: &[String], fuzzy: bool) -> Vec<(PathBuf, bool)> {
        let pick = |map: &HashMap<String, Vec<usize>>, keys: &[String], fuzzy: bool| {
            let mut at: Vec<usize> = keys
                .iter()
                .filter_map(|k| map.get(k))
                .flatten()
                .copied()
                .collect();
            at.sort_unstable();
            at.dedup();
            at.into_iter()
                .map(|i| (self.entries[i].1.clone(), fuzzy))
                .collect::<Vec<_>>()
        };
        let exact = pick(&self.exact, keys, false);
        if !exact.is_empty() || !fuzzy {
            return exact;
        }
        let fk: Vec<String> = keys.iter().map(|k| fuzzy_key(k)).collect();
        pick(&self.fuzzy, &fk, true)
    }
}

/// 一個資料夾的最上層裡、主檔名對得上的歌詞檔（完全相符優先；沒有才模糊）。
fn in_dir(dir: &Path, stem: &str, o: &Options) -> Vec<(PathBuf, bool)> {
    let Ok(level) = scan::shared().level(dir) else {
        return Vec::new();
    };
    let names = names(&level);
    let pick = |at: Option<&Vec<usize>>, fuzzy: bool| -> Vec<(PathBuf, bool)> {
        let mut v: Vec<(usize, PathBuf)> = at
            .into_iter()
            .flatten()
            .map(|&i| &level.files[names.list[i].file])
            .filter_map(|f| rank_of(f, &o.plugin_exts).map(|r| (r, dir.join(f))))
            .collect();
        v.sort();
        v.into_iter().map(|(_, p)| (p, fuzzy)).collect()
    };
    let exact = pick(names.exact.get(&exact_key(stem)), false);
    if !exact.is_empty() || !o.fuzzy {
        return exact;
    }
    pick(names.fuzzy.get(&fuzzy_key(stem)), true)
}

fn push(out: &mut Vec<Candidate>, layer: Layer, found: Vec<(PathBuf, bool)>) {
    for (p, fuzzy) in found {
        if !out.iter().any(|c| c.path.as_deref() == Some(p.as_path())) {
            out.push(Candidate {
                layer,
                path: Some(p),
                audio: None,
                fuzzy,
            });
        }
    }
}

/// 工作目錄與音檔旁各自會顯示的那一份是不是別首歌。排在前面的是空檔時看下一份（顯示時也會跳過）；分不出來（剛開始編、
/// 只有兩行）就停在那裡，當作不是。
fn another_song(out: &[Candidate]) -> bool {
    use same::Compared;
    let of = |l: Layer| {
        out.iter()
            .filter(move |c| c.layer == l)
            .filter_map(|c| c.path.as_deref())
    };
    for a in of(Layer::Workdir) {
        for b in of(Layer::Sidecar) {
            match same::same_song(a, b) {
                Compared::Other => return true,
                Compared::Same | Compared::Unsure => return false,
                Compared::FirstEmpty => break,
                Compared::SecondEmpty => {}
            }
        }
    }
    false
}

/// 工作目錄的那一份是同名的別首歌（別張專輯的「01」）：音檔旁的排到它前面。
fn sidecar_first_if_another_song(out: &mut [Candidate]) {
    let at = |l: Layer| out.iter().position(|c| c.layer == l);
    let (Some(w), Some(s)) = (at(Layer::Workdir), at(Layer::Sidecar)) else {
        return;
    };
    if w > s {
        return;
    }
    if another_song(out) {
        let n = out[s..]
            .iter()
            .take_while(|c| c.layer == Layer::Sidecar)
            .count();
        out[w..s + n].rotate_right(n);
    }
}

/// 依順序找出候選（第一個就是要用的）。內嵌歌詞只是位置（音檔是本機的才列），取出由呼叫端做。
#[must_use]
pub fn find(song: &Song, o: &Options, index: &Index) -> Vec<Candidate> {
    let mut out = find_by_name(song, o, index);
    sidecar_first_if_another_song(&mut out);
    out
}

/// 同 [`find`]，只照檔名找、不讀檔：候選是同一批，但工作目錄的那一份可能是同名的別首歌、還排在前面。只要知道有幾份時用它。
#[must_use]
pub fn find_by_name(song: &Song, o: &Options, index: &Index) -> Vec<Candidate> {
    let audio = song
        .path
        .as_deref()
        .and_then(local_path)
        .filter(|_| song.subsong.is_none());
    let stem = audio
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned());
    let mut out: Vec<Candidate> = Vec::new();
    for &layer in &o.order {
        match layer {
            Layer::Workdir => {
                if let (Some(w), Some(s)) = (&o.workdir, &stem) {
                    push(&mut out, layer, in_dir(w, s, o));
                }
            }
            Layer::Sidecar => {
                if let (Some(a), Some(s)) = (&audio, &stem)
                    && let Some(dir) = a.parent()
                {
                    push(&mut out, layer, in_dir(dir, s, o));
                }
            }
            Layer::Folder => {
                let mut keys: Vec<String> = Vec::new();
                if let Some(s) = &stem {
                    keys.push(exact_key(s));
                }
                if let Some(at) = artist_title(song) {
                    keys.push(exact_key(&at));
                }
                if !keys.is_empty() {
                    push(&mut out, layer, index.find(&keys, o.fuzzy));
                }
            }
            Layer::Embedded => {
                if let Some(a) = &audio {
                    out.push(Candidate {
                        layer,
                        path: None,
                        audio: Some(a.clone()),
                        fuzzy: false,
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_keys_match_python_normcase_normpath() {
        // 期望值是 Python 3.13 的 ntpath／posixpath 算出來的（Qt 版 finder.audio_key 用它們）
        for (p, want) in [
            (r"D:/Music/a/../B.flac", r"d:\music\b.flac"),
            (r"\\srv\share\x\.\Y.mp3", r"\\srv\share\x\y.mp3"),
            (r"C:\A\\b\..\..\..\c.m4a", r"c:\c.m4a"),
            (r"C:rel\\x\..\..\..\y", r"c:..\y"),
            (r"\root\x", r"\root\x"),
            (r"D:\音樂\Ａ.flac", r"d:\音樂\ａ.flac"),
        ] {
            assert_eq!(norm_path(p, true), want, "{p}");
        }
        for (p, want) in [
            ("/music//a/./b/../c.flac", "/music/a/c.flac"),
            ("//net/x", "//net/x"),
            ("///x/y", "/x/y"),
            ("/../a", "/a"),
            ("rel/../../x", "../x"),
        ] {
            assert_eq!(norm_path(p, false), want, "{p}");
        }
        // 網址、沒有路徑：照演唱者與曲名
        let s = Song {
            path: Some("http://x/a.mp3".into()),
            artist: Some("甲".into()),
            title: Some("歌".into()),
            subsong: None,
        };
        let k = audio_record_key(&s);
        assert_eq!(k.get("artist").and_then(|v| v.as_str()), Some("甲"));
        assert_eq!(k.get("title").and_then(|v| v.as_str()), Some("歌"));
        assert!(!k.contains_key("path"));
        let s = Song {
            path: Some("/m/a.cue".into()),
            subsong: Some(3),
            ..Song::default()
        };
        let k = audio_record_key(&s);
        assert_eq!(
            k.get("subsong").and_then(serde_json::Value::as_u64),
            Some(3)
        );
    }

    #[test]
    fn only_local_paths_are_files() {
        // Windows 的寫法（只看字串，每個平台都測）
        assert!(windows_local(r"C:\Music\a.mp3"));
        assert!(windows_local(r"\\server\share\a.mp3"));
        assert!(windows_local(r"\\?\C:\Music\a.mp3"));
        assert!(windows_local(r"\\?\UNC\server\share\a.mp3"));
        assert!(!windows_local(r"\\.\pipe\x"));
        assert!(!windows_local(r"\\?\GLOBALROOT\Device\x"));
        assert!(!windows_local("http://example.com/a.mp3"));
        assert!(!windows_local("relative\\a.mp3"));
        assert!(!windows_local("/home/u/a.mp3"));
        // Linux、macOS 的寫法（PV-93）
        assert!(posix_local("/home/u/Music/a.mp3"));
        assert!(posix_local("/media/usb/曲.flac"));
        assert!(posix_local("/devices-music/a.mp3"));
        assert!(!posix_local(r"C:\Music\a.mp3"));
        assert!(!posix_local("relative/a.mp3"));
        assert!(!posix_local("http://example.com/a.mp3"));
        assert!(!posix_local("/"));
        for dev in [
            "/dev/null",
            "/proc/self/fd/0",
            "/sys/x",
            "//dev/x",
            "/music/../dev/x",
            "/./dev/x",
        ] {
            assert!(!posix_local(dev), "{dev}");
        }
        // local_path 依平台選其中一套；控制字元一律不收
        let (here, there) = if cfg!(windows) {
            (r"C:\Music\a.mp3", "/home/u/a.mp3")
        } else {
            ("/home/u/a.mp3", r"C:\Music\a.mp3")
        };
        assert!(local_path(here).is_some());
        assert!(local_path(there).is_none());
        assert!(local_path("C:\\a\u{7}.mp3").is_none());
        assert!(local_path("/home/a\u{7}.mp3").is_none());
    }

    #[test]
    fn keys_follow_char_classes() {
        // 全形 → 半形、大小寫折疊、空白收斂；不用整個 NFKC（① 不變成 1）
        assert_eq!(exact_key("ＳＯＮＧ　 Title"), "song title");
        assert_eq!(exact_key("曲①"), "曲①");
        // 模糊：去掉括號註記與後綴，至少留一段
        assert_eq!(fuzzy_key("Song (TV size)"), "song");
        assert_eq!(fuzzy_key("song_jp"), "song");
        assert_eq!(fuzzy_key("song.translation"), "song");
        assert_eq!(fuzzy_key("tv"), "tv");
    }

    #[test]
    fn extension_order_puts_word_timed_formats_first() {
        let p = vec!["xyz".to_owned()];
        assert!(ext_rank("lrc", &p) < ext_rank("kra", &p));
        assert!(ext_rank("kra", &p) < ext_rank("xyz", &p));
        assert!(ext_rank("XYZ", &p) < ext_rank("ass", &p));
        assert!(ext_rank("srt", &p) < ext_rank("txt", &p));
        assert_eq!(ext_rank("mp3", &p), None);
    }

    #[test]
    fn artist_title_never_builds_a_path() {
        let s = Song {
            artist: Some("A/B".into()),
            title: Some("..\\x".into()),
            ..Song::default()
        };
        assert_eq!(artist_title(&s).as_deref(), Some("A_B - .._x"));
    }
}
