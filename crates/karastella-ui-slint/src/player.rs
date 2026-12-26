//! 播放器的邏輯（docs/design/player.md）：資料夾瀏覽、歌詞的同步程度、播放清單（佇列）、`.m3u8` 清單。
//! 只依賴核心與標準庫、不碰畫面——Android 的新版先用，之後搬回 PC 時原樣用（player.md §0 的邊界）。
//! 畫面（`ui/player.slint`）與文字（翻譯）在接線那一層；這裡不放給人看的句子。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::formats::lrc_write::time_only;
use karastella_core::ir::{Document, Line, LineKind, Track};
use karastella_core::sandbox::Sandbox;
use karastella_core::scan;
use karastella_core::settings::Settings;

/// 認得的音檔副檔名（小寫）。和選歌清單（tablet_settings 的 PV-322）同一組。
pub const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "mp4"];
/// `.m3u8` 最大讀多少位元組、最多幾首。
pub const M3U_MAX_BYTES: u64 = 4 << 20;
pub const M3U_MAX_ITEMS: usize = 10_000;
/// 存清單的子資料夾（工作資料夾底下；經沙箱寫）。
pub const PLAYLIST_DIR: &str = "playlists";

/// 一首歌的歌詞同步到什麼程度（player.md §1.1、§1.2 的歌詞狀態）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// 逐字：至少一行裡有第二個以後的單位帶時間
    Word,
    /// 逐行：有行帶時間，但沒有逐字的
    Line,
    /// 純文字：讀得出字、沒有任何時間
    Plain,
    /// 找不到歌詞（或讀不出任何字）
    Missing,
}

/// 文件主歌詞軌的同步程度。
#[must_use]
pub fn sync_of_doc(doc: &Document) -> Sync {
    let Some(main) = doc.main_track() else {
        return Sync::Missing;
    };
    let mut any_text = false;
    let mut line_timed = false;
    for line in &main.lines {
        if line.words.iter().any(|w| !w.text.trim().is_empty()) {
            any_text = true;
        }
        if line.words.iter().skip(1).any(|w| w.start.is_some()) {
            return Sync::Word;
        }
        if line.start.is_some() || line.words.first().is_some_and(|w| w.start.is_some()) {
            line_timed = true;
        }
    }
    match (line_timed, any_text) {
        (true, _) => Sync::Line,
        (false, true) => Sync::Plain,
        (false, false) => Sync::Missing,
    }
}

/// 一份歌詞的大概（資訊分頁；design/player §5.5）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricFacts {
    pub sync: Sync,
    /// 格式代號（`a2`、`srt`、`ext:…`；讀不出來時 None）
    pub format: Option<String>,
    /// 有沒有讀音（只用來存時間、字和原文一樣的不算）、翻譯、羅馬字、同時歌詞
    pub reading: bool,
    pub translation: bool,
    pub romanization: bool,
    pub simultaneous: bool,
}

impl LyricFacts {
    fn none() -> LyricFacts {
        LyricFacts {
            sync: Sync::Missing,
            format: None,
            reading: false,
            translation: false,
            romanization: false,
            simultaneous: false,
        }
    }

    #[must_use]
    pub fn of(doc: &Document) -> LyricFacts {
        use karastella_core::ir::TrackRole;
        let has = |role: TrackRole| {
            doc.tracks
                .iter()
                .any(|t| t.role == role && t.lines.iter().any(|l| !l.words.is_empty()))
        };
        let reading = doc.main_track().is_some_and(|t| {
            t.lines.iter().any(|l| {
                l.reading_unaligned.is_some()
                    || l.words
                        .iter()
                        .enumerate()
                        .any(|(i, w)| w.readings.iter().any(|r| !time_only(l, i, r)))
            })
        });
        LyricFacts {
            sync: sync_of_doc(doc),
            format: doc.source.as_ref().map(|s| s.format.to_string()),
            reading,
            translation: has(TrackRole::Translation),
            romanization: has(TrackRole::Romanization),
            simultaneous: has(TrackRole::Simultaneous)
                || doc.main_track().is_some_and(sung_together),
        }
    }
}

/// 主歌詞軌裡有同時開始的第二行（內建格式的同時歌詞讀進來就留在主歌詞軌；顯示時也照這樣排）。
/// 對照檔照抄兩次的製作資訊不算。
fn sung_together(main: &Track) -> bool {
    let text = |l: &Line| -> String { l.words.iter().map(|w| w.text.as_str()).collect() };
    let start = |l: &Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
    let mut first: Option<&Line> = None;
    main.lines
        .iter()
        .filter(|l| l.kind == LineKind::Lyric && !text(l).trim().is_empty())
        .any(|l| match (first, start(l)) {
            (Some(f), Some(s)) if start(f) == Some(s) => {
                !(f.marks.info && text(f).trim() == text(l).trim())
            }
            (_, Some(_)) => {
                first = Some(l);
                false
            }
            _ => false,
        })
}

/// 歌詞檔的位元組 → 同步程度（`ext`：副檔名，小寫不含點；偵測加分用）。讀不出來＝Missing。
#[must_use]
pub fn sync_of_bytes(bytes: &[u8], ext: &str) -> Sync {
    facts_of_bytes(bytes, ext).sync
}

/// 歌詞檔的位元組 → 大概；讀不出來時同步是 Missing、其他都沒有。
#[must_use]
pub fn facts_of_bytes(bytes: &[u8], ext: &str) -> LyricFacts {
    let req = OpenRequest {
        bytes: bytes.to_vec(),
        ext: ext.to_ascii_lowercase(),
        ..OpenRequest::default()
    };
    match crate::ext::with_host(|host| open_lyrics(host, &Settings::default(), &req)) {
        Ok(opened) => LyricFacts::of(&opened.read.document),
        Err(_) => LyricFacts::none(),
    }
}

impl Sync {
    /// 記著用的一個字（[`karastella_core::facts`]）。
    fn code(self) -> &'static str {
        match self {
            Sync::Word => "w",
            Sync::Line => "l",
            Sync::Plain => "p",
            Sync::Missing => "m",
        }
    }
}

/// 這一份候選同步到什麼程度；讀不到（或音檔裡沒有內嵌歌詞）時 None。檔案沒變就用記得的，不重新解析。
/// 外掛格式每次都重讀：外掛可能換過。
#[must_use]
pub fn sync_of_candidate(c: &karastella_core::discovery::Candidate) -> Option<Sync> {
    let work =
        || crate::song::read_candidate(c).map_or("x", |f| sync_of_bytes(&f.bytes, &f.ext).code());
    let (kind, file) = match (&c.path, &c.audio) {
        (Some(p), _) => ("sync-1", p),
        (None, Some(a)) => ("embedded-sync-1", a),
        (None, None) => return None,
    };
    let known = c.path.is_none() || lyric_rank(file).is_some();
    let code = if known {
        karastella_core::facts::shared().get_or(kind, file, || work().to_string())
    } else {
        work().to_string()
    };
    match code.as_str() {
        "w" => Some(Sync::Word),
        "l" => Some(Sync::Line),
        "p" => Some(Sync::Plain),
        "m" => Some(Sync::Missing),
        _ => None,
    }
}

/// 一份歌詞檔同步到什麼程度（只有歌詞、沒有音檔的那幾列用）。
#[must_use]
pub fn sync_of_file(lyric: &Path) -> Sync {
    sync_of_candidate(&karastella_core::discovery::Candidate {
        layer: karastella_core::discovery::Layer::Sidecar,
        path: Some(lyric.to_path_buf()),
        audio: None,
        fuzzy: false,
    })
    .unwrap_or(Sync::Missing)
}

/// 資料夾裡的一項（player.md §1.2）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// 子資料夾（`songs`：往下數到的音檔數；`None`＝還沒數——[`browse`] 不數，
    /// 由呼叫端在背景用 [`count_folder`] 數好再補上，免得大的資料夾卡住畫面：Android 平板的 ANR）
    Folder { path: PathBuf, songs: Option<usize> },
    /// 一首歌（`lyric`：音檔旁同主檔名的歌詞檔；歌詞資料夾、內嵌的由歌詞探索另外找）。
    /// 子資料夾裡只有一首歌時，那一列直接是這首（`path` 在子資料夾裡）。
    Song {
        path: PathBuf,
        lyric: Option<PathBuf>,
    },
    /// 只有歌詞、沒有音檔（資料夾裡沒有音檔、只有一份歌詞時那一列直接是它）
    LyricOnly { path: PathBuf },
    /// 播放清單檔（`.m3u8`、`.m3u`；點了整份換上，player.md §1.3）
    Playlist { path: PathBuf },
}

impl Entry {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Entry::Folder { path, .. }
            | Entry::Song { path, .. }
            | Entry::LyricOnly { path }
            | Entry::Playlist { path } => path,
        }
    }
    /// 排序與顯示用的名稱：資料夾名或檔名（一首歌的子資料夾用資料夾名，和檔案管理員看到的一樣）。
    #[must_use]
    pub fn name(&self, dir: &Path) -> String {
        let p = self.path();
        let top = p.strip_prefix(dir).ok().and_then(|r| r.components().next());
        match top {
            Some(c) => c.as_os_str().to_string_lossy().into_owned(),
            None => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

fn ext_lower(p: &Path) -> Option<String> {
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

#[must_use]
pub fn is_audio(p: &Path) -> bool {
    ext_lower(p).is_some_and(|e| AUDIO_EXTS.contains(&e.as_str()))
}

/// 播放清單檔（`.m3u8`、`.m3u`）。
#[must_use]
pub fn is_playlist(p: &Path) -> bool {
    ext_lower(p).is_some_and(|e| e == "m3u8" || e == "m3u")
}

fn lyric_rank(p: &Path) -> Option<usize> {
    ext_lower(p).and_then(|e| karastella_core::discovery::ext_rank(&e, &[]))
}

/// 一層的內容（讀不了的資料夾＝空）：子資料夾、檔案，各照名稱排；略過隱藏的。沒變過的資料夾不重讀（[`scan`]）。
fn read_level(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let Ok(l) = scan::shared().level(dir) else {
        return (Vec::new(), Vec::new());
    };
    let dirs = l.dirs.iter().filter(|n| shown(n));
    (dirs.map(|n| dir.join(n)).collect(), files_of(dir, &l))
}

/// 不是隱藏的名稱。
fn shown(name: &str) -> bool {
    !name.starts_with('.')
}

/// 一層的檔（含連結到檔的；略過隱藏的），照名稱排。
fn files_of(dir: &Path, l: &scan::Level) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = l
        .files
        .iter()
        .chain(&l.links)
        .filter(|n| shown(n))
        .map(|n| dir.join(n))
        .collect();
    v.sort();
    v
}

/// 主檔名（不分大小寫）：音檔和歌詞檔配對用。
pub(crate) fn stem_key(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// 同一層的歌詞檔：主檔名 → 副檔名排名最前的那一份。先整理好再查，資料夾裡有幾萬個檔也不必每一首重看一遍。
pub(crate) fn sidecars(files: &[PathBuf]) -> HashMap<String, PathBuf> {
    let mut best: HashMap<String, (usize, &PathBuf)> = HashMap::new();
    for f in files {
        let Some(rank) = lyric_rank(f) else { continue };
        let slot = best.entry(stem_key(f)).or_insert((rank, f));
        if (rank, f) < *slot {
            *slot = (rank, f);
        }
    }
    best.into_iter().map(|(k, (_, f))| (k, f.clone())).collect()
}

/// 同一層裡的歌（照檔案的順序）：音檔與旁邊的歌詞，後面接沒有同名音檔的歌詞。
fn songs_in(files: &[PathBuf]) -> Vec<Entry> {
    let lyrics = sidecars(files);
    let mut out = Vec::new();
    let mut audio: HashSet<String> = HashSet::new();
    for f in files.iter().filter(|f| is_audio(f)) {
        let key = stem_key(f);
        out.push(Entry::Song {
            path: f.clone(),
            lyric: lyrics.get(&key).cloned(),
        });
        audio.insert(key);
    }
    out.extend(
        files
            .iter()
            .filter(|f| lyric_rank(f).is_some() && !audio.contains(&stem_key(f)))
            .map(|f| Entry::LyricOnly { path: f.clone() }),
    );
    out
}

/// 從 `root` 往下走每一層資料夾（好幾條執行緒一起讀，沒變過的不重讀；不限層數，不跟隨連結，略過隱藏的），
/// 每一層的檔案交給 `each`。`stop` 回 true 就不再往下走（換了資料夾、改了搜尋的字）；回傳有沒有走完。
pub(crate) fn walk(
    root: &Path,
    stop: &(dyn Fn() -> bool + std::marker::Sync),
    mut each: impl FnMut(&[PathBuf]),
) -> bool {
    let Ok(tree) = scan::shared().walk(root, true, &shown, stop) else {
        // 讀不了的資料夾＝空
        return true;
    };
    let Some(tree) = tree else { return false };
    for (dir, l) in &tree.levels {
        each(&files_of(dir, l));
    }
    true
}

/// 一個子資料夾裡有幾首（含更深的）。會讀很多層資料夾：在背景執行緒呼叫；中途停下來時回 `None`。
#[must_use]
pub fn count_folder(dir: &Path, stop: &(dyn Fn() -> bool + std::marker::Sync)) -> Option<usize> {
    let mut n = 0;
    walk(dir, stop, |files| {
        n += files.iter().filter(|f| is_audio(f)).count();
    })
    .then_some(n)
}

/// 清單在背景補資料時，隔多久更新一次畫面：越長的清單越疏（一萬項約一秒），短的清單補一個就更新。
#[must_use]
pub fn update_every(rows: usize) -> Duration {
    Duration::from_millis((rows as u64 / 10).min(2_000))
}

/// 列出一個資料夾（只這一層；player.md §1.2 的資料夾瀏覽）：子資料夾、音檔、沒有音檔的歌詞，照名稱排。
/// 子資料夾裡（不含更深）只有一首歌時直接列那首；沒有音檔、只有一份歌詞時直接列那份歌詞。
#[must_use]
pub fn browse(dir: &Path) -> Vec<Entry> {
    let (dirs, files) = read_level(dir);
    let mut out = Vec::new();
    for d in dirs {
        let (sub_dirs, sub_files) = read_level(&d);
        let audios: Vec<&PathBuf> = sub_files.iter().filter(|f| is_audio(f)).collect();
        if sub_dirs.is_empty() && audios.len() == 1 {
            out.push(Entry::Song {
                path: audios[0].clone(),
                lyric: sidecars(&sub_files).remove(&stem_key(audios[0])),
            });
            continue;
        }
        let lyrics: Vec<&PathBuf> = sub_files
            .iter()
            .filter(|f| lyric_rank(f).is_some())
            .collect();
        if sub_dirs.is_empty() && audios.is_empty() && lyrics.len() == 1 {
            out.push(Entry::LyricOnly {
                path: lyrics[0].clone(),
            });
            continue;
        }
        out.push(Entry::Folder {
            songs: None,
            path: d,
        });
    }
    // 這一層的檔：音檔＋旁邊的歌詞；沒有同名音檔的歌詞另列
    out.extend(songs_in(&files));
    for f in files.iter().filter(|f| is_playlist(f)) {
        out.push(Entry::Playlist { path: f.clone() });
    }
    out.sort_by_cached_key(|e| e.name(dir).to_lowercase());
    out
}

/// 搜尋用（design/player §5.10）：`root` 底下所有的歌（含子資料夾，不限層數與首數；走法見 [`walk`]）。
/// 音檔帶旁邊的歌詞；沒有同名音檔的歌詞另列。照路徑排序。要讀整棵資料夾：在背景執行緒呼叫；中途停下來時回空的。
#[must_use]
pub fn walk_songs(root: &Path, stop: &(dyn Fn() -> bool + std::marker::Sync)) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    if !walk(root, stop, |files| out.extend(songs_in(files))) {
        return Vec::new();
    }
    out.sort_by_cached_key(|e| e.path().to_string_lossy().to_lowercase());
    out
}

/// 一層裡所有的歌（照列出來的順序；「播放」＝把這一層排進清單，player.md §1.3）。
#[must_use]
pub fn songs_of(entries: &[Entry]) -> Vec<PathBuf> {
    entries
        .iter()
        .filter_map(|e| match e {
            Entry::Song { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// 重播（player.md §1.1：一顆鈕輪替 不重播 → 單曲 → 清單）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}

impl Repeat {
    #[must_use]
    pub fn cycle(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::One,
            Repeat::One => Repeat::All,
            Repeat::All => Repeat::Off,
        }
    }
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::One => "one",
            Repeat::All => "all",
        }
    }
    #[must_use]
    pub fn from_key(s: &str) -> Repeat {
        match s {
            "one" => Repeat::One,
            "all" => Repeat::All,
            _ => Repeat::Off,
        }
    }
}

/// 「上一首」在這個位置以後按＝回到這首開頭（主流播放器的慣例）。
pub const PREV_RESTART_MS: i64 = 3000;

/// 播放清單（佇列）。只管順序與目前那首；播放本身在接線那一層。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Queue {
    pub items: Vec<PathBuf>,
    pub current: Option<usize>,
    pub repeat: Repeat,
    /// 隨機播放（design/player §5.9）：清單本身不動，打亂的是播放的順序；一輪走完才重洗，同一輪不重複
    pub shuffle: bool,
    /// 隨機時這一輪的播放順序（清單的索引；目前那首在 `pos`）
    order: Vec<usize>,
    pos: usize,
    /// 洗牌用的亂數狀態（xorshift；0＝還沒給，第一次用時給固定值，測試可預期）
    seed: u64,
    /// 正在播的那首已經從清單移除：（接著要播的是第幾首，正在播的是哪一首）；後面沒有了時第幾首＝清單的長度。
    /// 這時 `current` 停在接著要播的那首（後面沒有了＝最後一首）
    gone: Option<(usize, PathBuf)>,
}

/// 下一個亂數（xorshift64*）。
fn next_rand(state: &mut u64) -> u64 {
    if *state == 0 {
        *state = 0x9E37_79B9_7F4A_7C15;
    }
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

impl Queue {
    /// 開關隨機播放；`seed` 是洗牌的種子（接線那一層給時間，測試給固定值；0＝沿用現在的）。開了就從目前那首起重洗一輪。
    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if seed != 0 {
            self.seed = seed;
        }
        self.shuffle = on;
        self.reshuffle(false);
    }

    /// 重洗這一輪：目前那首排第一（`fresh`＝新的一輪，剛播完的那首不排第一，避免連播兩次）。
    fn reshuffle(&mut self, fresh: bool) {
        if !self.shuffle || self.items.is_empty() {
            self.order.clear();
            self.pos = 0;
            return;
        }
        let n = self.items.len();
        let mut rest: Vec<usize> = (0..n)
            .filter(|&i| fresh || Some(i) != self.current)
            .collect();
        // Fisher–Yates
        for i in (1..rest.len()).rev() {
            let j = usize::try_from(next_rand(&mut self.seed) % (i as u64 + 1)).unwrap_or(0);
            rest.swap(i, j);
        }
        if fresh {
            if let (Some(c), true) = (self.current, rest.len() > 1)
                && rest[0] == c
            {
                rest.swap(0, 1);
            }
            self.order = rest;
        } else {
            self.order = self.current.into_iter().chain(rest).collect();
        }
        self.pos = 0;
    }

    /// 清單改了（加、移除、拖拉）：隨機時從目前那首起重洗剩下的。
    fn reorder(&mut self) {
        if self.shuffle {
            self.reshuffle(false);
        }
    }

    /// 目前這首標成 `p`；清單裡沒有時回 false。已經停在它身上就不動：同一首在清單裡出現兩次時，
    /// 從頭找會跳回第一次出現的地方，播不到後面。
    pub fn mark(&mut self, p: &Path) -> bool {
        if self.now().is_some_and(|x| x == p) {
            return true;
        }
        let here = |c: &usize| self.items.get(*c).is_some_and(|x| x == p);
        let at = self
            .current
            .filter(here)
            .or_else(|| self.items.iter().position(|x| x == p));
        if at.is_some() {
            self.current = at;
            self.gone = None;
        }
        at.is_some()
    }

    /// 換歌沒換成，還在播 `p`：標回它。它不在清單裡（移除了、換了別的清單）時，接著的還是剛才沒換成的那首。
    pub fn stay(&mut self, p: &Path) {
        if !self.mark(p)
            && let Some(c) = self.current
        {
            self.gone = Some((c, p.to_path_buf()));
        }
    }

    /// 換到第 `i` 首（點清單裡的一首）；隨機時從它起重洗剩下的。
    pub fn go(&mut self, i: usize) {
        self.current = Some(i);
        self.gone = None;
        self.reorder();
    }

    /// 「播放」：清單換成 `items`，從第 `start` 首開始（超出範圍＝第一首）。
    pub fn play(&mut self, items: Vec<PathBuf>, start: usize) {
        self.current = if items.is_empty() {
            None
        } else {
            Some(start.min(items.len() - 1))
        };
        self.items = items;
        self.gone = None;
        self.reorder();
    }

    /// 清單的第 `c` 首在 `items`（同樣的歌、別的順序）裡是第幾首。同一首出現好幾次時照第幾次對；
    /// `items` 裡沒有那麼多次時是第一次。
    fn place_of(&self, c: usize, items: &[PathBuf]) -> Option<usize> {
        let p = self.items.get(c)?;
        let nth = self.items[..c].iter().filter(|x| *x == p).count();
        let mut at = (0..items.len()).filter(|&i| items[i] == *p);
        let first = at.next()?;
        Some(if nth == 0 {
            first
        } else {
            at.nth(nth - 1).unwrap_or(first)
        })
    }

    /// 正在播的那首在 `items`（清單檔的順序）裡是第幾首：同一首放了好幾次時只有一個。
    #[must_use]
    pub fn playing_in(&self, items: &[PathBuf]) -> Option<usize> {
        match self.playing() {
            Some(c) => self.place_of(c, items),
            None => {
                let p = self.now()?;
                items.iter().position(|x| x == p)
            }
        }
    }

    /// 換成重新排過的清單：目前那首跟著走。
    pub fn arrange(&mut self, items: Vec<PathBuf>) {
        self.current = self
            .current
            .and_then(|c| self.place_of(c, &items))
            .or((!items.is_empty()).then_some(0));
        if let Some((k, _)) = &mut self.gone {
            if *k < self.items.len() {
                *k = self.current.unwrap_or(0);
            } else {
                *k = items.len();
                self.current = items.len().checked_sub(1);
            }
        }
        self.items = items;
        self.reorder();
    }

    /// 「下一首播放」（design/player §5.9）：排在目前那首後面（清單是空的就成為目前那首）。隨機時從目前那首起重洗剩下的。
    pub fn insert_next(&mut self, add: &[PathBuf]) {
        if add.is_empty() {
            return;
        }
        let at = match (&self.gone, self.current) {
            (Some((k, _)), _) => *k,
            (None, Some(c)) => c + 1,
            (None, None) => self.items.len(),
        };
        for (k, p) in add.iter().enumerate() {
            self.items.insert(at + k, p.clone());
        }
        if self.current.is_none() || self.gone.is_some() {
            self.current = Some(at);
        }
        self.reorder();
    }

    /// 「加到播放清單」：排到最後（清單原本是空的就成為目前那首）。
    pub fn add(&mut self, p: PathBuf) {
        let at = self.items.len();
        self.items.push(p);
        // 正在播的那首移除了、後面本來沒有歌：接著的就是它
        let waited = self.gone.as_ref().is_some_and(|(k, _)| *k == at);
        if self.current.is_none() || waited {
            self.current = Some(at);
        }
        self.reorder();
    }

    /// 移除第 `i` 首。移除的是正在播的那首時照樣播完，接著播原本排在它後面的那首（[`Queue::playing`]＝None）。
    pub fn remove(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        let p = self.items.remove(i);
        if let Some((k, _)) = &mut self.gone {
            *k -= usize::from(i < *k);
        } else if self.current == Some(i) {
            self.gone = Some((i, p));
        }
        let last = self.items.len().checked_sub(1);
        self.current = match (&self.gone, self.current) {
            (Some((k, _)), _) => last.map(|n| n.min(*k)),
            (None, Some(c)) => Some(c - usize::from(c > i)),
            (None, None) => None,
        };
        self.reorder();
    }

    /// 拖拉排序：第 `from` 首移到 `to` 的位置；目前那首跟著它走。
    pub fn move_item(&mut self, from: usize, to: usize) {
        let n = self.items.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let tail = self.gone.as_ref().is_some_and(|(k, _)| *k == n);
        let p = self.items.remove(from);
        self.items.insert(to, p);
        self.current = self.current.map(|c| {
            if c == from {
                to
            } else if from < c && c <= to {
                c - 1
            } else if to <= c && c < from {
                c + 1
            } else {
                c
            }
        });
        if tail {
            self.current = Some(n - 1);
        } else if let (Some((k, _)), Some(c)) = (&mut self.gone, self.current) {
            *k = c;
        }
        self.reorder();
    }

    /// 隨機時順序裡的下一首（`wrap`＝走完一輪時重洗、從新的一輪的第一首開始；否則到底回 None）。
    fn shuffle_next(&mut self, wrap: bool) -> Option<usize> {
        if self.order.len() != self.items.len() {
            self.reshuffle(false);
        }
        if self.pos + 1 < self.order.len() {
            self.pos += 1;
        } else if wrap {
            self.reshuffle(true);
        } else {
            return None;
        }
        let next = self.order.get(self.pos).copied();
        self.current = next;
        next
    }

    /// 正在播的那首（從清單移除了也還是它，播完才換）。
    #[must_use]
    pub fn now(&self) -> Option<&PathBuf> {
        match &self.gone {
            Some((_, p)) => Some(p),
            None => self.current.and_then(|c| self.items.get(c)),
        }
    }

    /// 正在播的是清單裡的第幾首；已經從清單移除時 None。
    #[must_use]
    pub fn playing(&self) -> Option<usize> {
        self.current.filter(|_| self.gone.is_none())
    }

    /// 正在播的那首已經從清單移除：接著的是第 `at` 首（隨機時是重洗過的第一首）；後面沒有了時 `wrap` 才從頭。
    fn leave_gone(&mut self, at: usize, wrap: bool) -> Option<usize> {
        let next = if self.shuffle {
            self.current?
        } else if at < self.items.len() {
            at
        } else if wrap && !self.items.is_empty() {
            0
        } else {
            return None;
        };
        self.current = Some(next);
        self.gone = None;
        Some(next)
    }

    /// 這首播完了：照重播決定下一首（單曲＝同一首；清單＝繞回第一首；不重播＝到底就停，回 None）。
    pub fn finished(&mut self) -> Option<usize> {
        if let Some(k) = self.gone.as_ref().map(|g| g.0) {
            return self.leave_gone(k, self.repeat == Repeat::All);
        }
        let c = self.current?;
        if self.shuffle && self.repeat != Repeat::One {
            return self.shuffle_next(self.repeat == Repeat::All);
        }
        let next = match self.repeat {
            Repeat::One => Some(c),
            Repeat::All => Some((c + 1) % self.items.len()),
            Repeat::Off => (c + 1 < self.items.len()).then_some(c + 1),
        };
        if next.is_some() {
            self.current = next;
        }
        next
    }

    /// 按「下一首」：單曲重播也往下走（只有自然播完才重播同一首）；到底時清單重播繞回，否則不動（回 None）。
    pub fn skip_next(&mut self) -> Option<usize> {
        if let Some(k) = self.gone.as_ref().map(|g| g.0) {
            return self.leave_gone(k, self.repeat == Repeat::All);
        }
        let c = self.current?;
        if self.shuffle {
            return self.shuffle_next(self.repeat == Repeat::All);
        }
        let next = if c + 1 < self.items.len() {
            Some(c + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        };
        if next.is_some() {
            self.current = next;
        }
        next
    }

    /// 按「上一首」：播超過 PREV_RESTART_MS 就回這首開頭（回目前的索引）；否則前一首（第一首時清單重播繞到最後，否則回這首開頭）。
    /// 回這首開頭時 [`Queue::playing`] 不變。
    pub fn skip_prev(&mut self, position_ms: i64) -> Option<usize> {
        if let Some(k) = self.gone.as_ref().map(|g| g.0) {
            let wrap = self.items.len().checked_sub(1);
            let prev = k
                .checked_sub(1)
                .or(wrap.filter(|_| self.repeat == Repeat::All))
                .filter(|_| !self.shuffle && position_ms <= PREV_RESTART_MS);
            if prev.is_some() {
                self.current = prev;
                self.gone = None;
            }
            return self.current;
        }
        let c = self.current?;
        if position_ms > PREV_RESTART_MS {
            return Some(c);
        }
        // 隨機：照這一輪的順序回前一首（這一輪的第一首時回這首開頭）
        if self.shuffle && self.order.len() == self.items.len() {
            if self.pos > 0 {
                self.pos -= 1;
            }
            let prev = self.order.get(self.pos).copied().unwrap_or(c);
            self.current = Some(prev);
            return Some(prev);
        }
        let prev = if c > 0 {
            c - 1
        } else if self.repeat == Repeat::All {
            self.items.len() - 1
        } else {
            c
        };
        self.current = Some(prev);
        Some(prev)
    }
}

/// 一首歌的長度（毫秒）與「演唱者 - 曲名」（`#EXTINF` 用；不知道就 None）。
pub type InfoFn<'a> = &'a dyn Fn(&Path) -> Option<(Option<i64>, String)>;

/// `.m3u8` 的一項的路徑寫法：在清單所在資料夾底下就寫相對路徑（正斜線），否則寫完整路徑。
fn m3u_path(p: &Path, base: &Path) -> String {
    match p.strip_prefix(base) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => p.to_string_lossy().into_owned(),
    }
}

/// 播放清單 → `.m3u8` 的內容（UTF-8、`#EXTM3U` 開頭；`#EXTINF` 只在知道長度或名稱時寫；換行 LF）。
/// `info(path)`：那首的長度（毫秒）與「演唱者 - 曲名」，不知道就 None。
#[must_use]
pub fn to_m3u8(items: &[PathBuf], base: &Path, info: InfoFn<'_>) -> String {
    let mut s = String::from("#EXTM3U\n");
    for p in items {
        if let Some((ms, title)) = info(p) {
            let secs = ms.map_or(-1, |m| (m + 500) / 1000);
            let title = title.replace(['\r', '\n'], " ");
            s.push_str(&format!("#EXTINF:{secs},{title}\n"));
        }
        s.push_str(&m3u_path(p, base));
        s.push('\n');
    }
    s
}

/// 路徑裡的 `.` 與 `..` 照字面整理掉（不碰檔案系統、不跟連結；開頭的 `..` 留著）。
fn tidy(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `.m3u8`／`.m3u` 的內容 → 路徑（相對路徑照清單所在資料夾 `base` 解開；網址與 `#` 開頭的行略過；
/// 去掉 BOM；最多 M3U_MAX_ITEMS 首）。檔案在不在由呼叫端看（找不到的標「找不到」、不默默略過，player.md §1.3）。
#[must_use]
pub fn from_m3u8(text: &str, base: &Path) -> Vec<PathBuf> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(rest) = l.strip_prefix("file://") {
            out.push(PathBuf::from(rest));
        } else if l.contains("://") {
            continue;
        } else {
            let p = Path::new(l);
            // 完整路徑照原樣（Windows 的磁碟代號、或斜線開頭的根目錄寫法——Windows 上不算 is_absolute，但不是相對路徑）
            let windows_abs = l.len() > 2 && l.as_bytes()[1] == b':';
            let rooted = l.starts_with(['/', '\\']);
            out.push(if p.is_absolute() || windows_abs || rooted {
                p.to_path_buf()
            } else {
                tidy(&base.join(l.replace('\\', "/")))
            });
        }
        if out.len() >= M3U_MAX_ITEMS {
            break;
        }
    }
    out
}

/// 讀 `.m3u8`（任何位置唯讀；大小有上限）。
pub fn read_m3u8(path: &Path) -> Result<Vec<PathBuf>, String> {
    let bytes = karastella_core::sandbox::read_any(path, M3U_MAX_BYTES).map_err(|e| match e {
        karastella_core::sandbox::ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
        karastella_core::sandbox::ReadFailure::Io(io) => io.code.to_string(),
    })?;
    let text = String::from_utf8_lossy(&bytes);
    let base = path.parent().unwrap_or(Path::new(""));
    Ok(from_m3u8(&text, base))
}

/// 存成清單：寫到 `<workdir>/playlists/<name>.m3u8`（經沙箱、整檔原子替換；路徑寫成相對於 playlists/ 的相對路徑或完整路徑）。
/// `name` 只取檔名的部分（去掉路徑分隔與不能當檔名的字）。回寫好的路徑。
pub fn save_m3u8(
    workdir: &Path,
    name: &str,
    items: &[PathBuf],
    info: InfoFn<'_>,
) -> Result<PathBuf, String> {
    let clean = clean_list_name(name).ok_or_else(|| "empty-name".to_string())?;
    let sandbox = Sandbox::open(workdir, &Default::default()).map_err(|e| e.code.to_string())?;
    let dir = workdir.join(PLAYLIST_DIR);
    sandbox
        .create_dir_all(&dir)
        .map_err(|e| e.code.to_string())?;
    let path = dir.join(format!("{clean}.m3u8"));
    let text = to_m3u8(items, &dir, info);
    sandbox
        .write_atomic(&path, text.as_bytes())
        .map_err(|e| e.code.to_string())?;
    Ok(path)
}

/// 清單名稱 → 檔名可以用的寫法（不能用的字換成 `_`、去掉頭尾空白與 `.m3u8`）；空的回 None。
#[must_use]
pub fn clean_list_name(name: &str) -> Option<String> {
    let clean: String = name
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim().trim_end_matches(".m3u8").trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

/// 清單檔的路徑（`playlists/<名稱>.m3u8`）。
#[must_use]
pub fn list_path(workdir: &Path, name: &str) -> PathBuf {
    workdir.join(PLAYLIST_DIR).join(format!("{name}.m3u8"))
}

/// 沒有被用掉的清單名稱：`base` 沒有就用它，否則「base (2)」「base (3)」…（檔名不分大小寫比）。
#[must_use]
pub fn unique_list_name(workdir: &Path, base: &str) -> String {
    let taken: Vec<String> = list_files(workdir)
        .into_iter()
        .map(|(n, _)| n.to_lowercase())
        .collect();
    if !taken.contains(&base.to_lowercase()) {
        return base.to_string();
    }
    (2..)
        .map(|k| format!("{base} ({k})"))
        .find(|n| !taken.contains(&n.to_lowercase()))
        .unwrap_or_else(|| base.to_string())
}

/// 清單檔原樣複製到新名稱（保留 `#EXTINF`）。目標已經有＝`exists`。
fn write_list_bytes(workdir: &Path, from: &Path, to_name: &str) -> Result<PathBuf, String> {
    let to = list_path(workdir, to_name);
    if to.exists() {
        return Err("exists".to_string());
    }
    let bytes = karastella_core::sandbox::read_any(from, M3U_MAX_BYTES).map_err(|e| match e {
        karastella_core::sandbox::ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
        karastella_core::sandbox::ReadFailure::Io(io) => io.code.to_string(),
    })?;
    let sandbox = Sandbox::open(workdir, &Default::default()).map_err(|e| e.code.to_string())?;
    sandbox
        .write_atomic(&to, &bytes)
        .map_err(|e| e.code.to_string())?;
    Ok(to)
}

/// 清單改名（design/player §5.9）：寫新檔、再刪舊檔（工作目錄沒有一般的改名；sandbox-paths §3.6）。回新的名稱。
/// 名稱沒變回原名；新名稱已經有別的清單＝`exists`；名稱是空的＝`empty-name`。
pub fn rename_list(workdir: &Path, old: &str, new: &str) -> Result<String, String> {
    let new = clean_list_name(new).ok_or_else(|| "empty-name".to_string())?;
    if new == old {
        return Ok(new);
    }
    let from = list_path(workdir, old);
    // 只差大小寫（Windows 上是同一個檔）：先改到暫時的名稱再改回來
    if new.to_lowercase() == old.to_lowercase() {
        let tmp = unique_list_name(workdir, &format!("{new}.renaming"));
        rename_list(workdir, old, &tmp)?;
        return rename_list(workdir, &tmp, &new);
    }
    write_list_bytes(workdir, &from, &new)?;
    delete_list(workdir, old)?;
    Ok(new)
}

/// 複製清單（design/player §5.9）：新名稱「名稱 (2)」…。回新的名稱。
pub fn copy_list(workdir: &Path, name: &str) -> Result<String, String> {
    let to = unique_list_name(workdir, name);
    write_list_bytes(workdir, &list_path(workdir, name), &to)?;
    Ok(to)
}

/// 刪除清單（design/player §5.9；畫面先確認）：經沙箱的具名刪除 `RemoveOp::Playlist`。
pub fn delete_list(workdir: &Path, name: &str) -> Result<(), String> {
    let sandbox = Sandbox::open(workdir, &Default::default()).map_err(|e| e.code.to_string())?;
    sandbox
        .remove(&karastella_core::sandbox::RemoveOp::Playlist(
            PathBuf::from(format!("{name}.m3u8")),
        ))
        .map_err(|e| e.code.to_string())
}

/// 把幾首加到清單的最後（清單還沒有就建一個；design/player §5.9「加到清單…」）。回加了幾首。
pub fn append_to_list(workdir: &Path, name: &str, add: &[PathBuf]) -> Result<usize, String> {
    let path = list_path(workdir, name);
    let mut items = if path.exists() {
        read_m3u8(&path)?
    } else {
        Vec::new()
    };
    let room = M3U_MAX_ITEMS.saturating_sub(items.len());
    let n = add.len().min(room);
    items.extend(add.iter().take(n).cloned());
    save_m3u8(workdir, name, &items, &|_| None)?;
    Ok(n)
}

/// 排序的鍵（design/player §5.9「排序…」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Title,
    Artist,
    Album,
    Path,
    Length,
    Sync,
}

/// 排序要用的一首歌的資料（標籤在背景讀；沒有的欄位空的）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length_ms: Option<u64>,
    pub sync: Option<Sync>,
}

/// 照鍵排序（穩定排序；字串不分大小寫；`reverse`＝反過來）。沒有值的（空字串、不知道長度或歌詞狀態）一律排在最後。
/// 曲名沒有標籤時用檔名。
pub fn sort_items(
    items: &mut [PathBuf],
    key: SortKey,
    reverse: bool,
    meta: &dyn Fn(&Path) -> SortMeta,
) {
    use std::cmp::Ordering;
    let sync_rank = |s: Option<Sync>| match s {
        Some(Sync::Word) => Some(0u8),
        Some(Sync::Line) => Some(1),
        Some(Sync::Plain) => Some(2),
        Some(Sync::Missing) => Some(3),
        None => None,
    };
    let mut keyed: Vec<(Option<String>, Option<u64>, PathBuf)> = items
        .iter()
        .map(|p| {
            let m = meta(p);
            let text = |s: String| (!s.trim().is_empty()).then(|| s.to_lowercase());
            match key {
                SortKey::Title => {
                    let t = if m.title.trim().is_empty() {
                        p.file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    } else {
                        m.title
                    };
                    (text(t), None, p.clone())
                }
                SortKey::Artist => (text(m.artist), None, p.clone()),
                SortKey::Album => (text(m.album), None, p.clone()),
                SortKey::Path => (Some(p.to_string_lossy().to_lowercase()), None, p.clone()),
                SortKey::Length => (None, m.length_ms, p.clone()),
                SortKey::Sync => (None, sync_rank(m.sync).map(u64::from), p.clone()),
            }
        })
        .collect();
    keyed.sort_by(|a, b| {
        let (ka, kb) = (
            a.0.as_ref()
                .map(|s| (s.clone(), 0))
                .or(a.1.map(|n| (String::new(), n))),
            b.0.as_ref()
                .map(|s| (s.clone(), 0))
                .or(b.1.map(|n| (String::new(), n))),
        );
        match (ka, kb) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(x), Some(y)) => {
                let o = x.cmp(&y);
                if reverse { o.reverse() } else { o }
            }
        }
    });
    for (slot, (_, _, p)) in items.iter_mut().zip(keyed) {
        *slot = p;
    }
}

/// 工作資料夾 `playlists/` 裡的清單（design/player §5.3 C1：每個清單一個 `.m3u8`）：名稱（檔名去掉副檔名）與路徑，照名稱排序。
/// 資料夾不存在或讀不了＝沒有清單。
#[must_use]
pub fn list_files(workdir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(workdir.join(PLAYLIST_DIR)) else {
        return Vec::new();
    };
    let mut v: Vec<(String, PathBuf)> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_playlist(p))
        .filter_map(|p| {
            let name = p.file_stem()?.to_string_lossy().into_owned();
            Some((name, p))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// 清單與目前位置記成 JSON（App 重開後還原，player.md §1.3；記在設定資料夾的記住紀錄，由接線那一層寫）。
#[must_use]
pub fn queue_to_json(q: &Queue, position_ms: i64) -> serde_json::Value {
    serde_json::json!({
        "items": q.items.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        "current": q.current,
        "repeat": q.repeat.key(),
        "shuffle": q.shuffle,
        "position_ms": position_ms,
    })
}

/// 從記住的 JSON 還原（壞掉或缺欄位＝空清單）。回清單與位置（毫秒）。
#[must_use]
pub fn queue_from_json(v: &serde_json::Value) -> (Queue, i64) {
    let items: Vec<PathBuf> = v["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str())
                .map(PathBuf::from)
                .take(M3U_MAX_ITEMS)
                .collect()
        })
        .unwrap_or_default();
    let current = v["current"]
        .as_u64()
        .and_then(|c| usize::try_from(c).ok())
        .filter(|&c| c < items.len());
    let mut q = Queue {
        current: if items.is_empty() {
            None
        } else {
            current.or(Some(0))
        },
        repeat: Repeat::from_key(v["repeat"].as_str().unwrap_or("")),
        items,
        ..Queue::default()
    };
    // 隨機的開關記住；這一輪的順序不記（重開從目前那首起重洗）
    q.set_shuffle(v["shuffle"].as_bool().unwrap_or(false), 0);
    let pos = v["position_ms"].as_i64().unwrap_or(0).max(0);
    (q, pos)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    #[test]
    fn list_files_are_the_m3u8_in_playlists_sorted_by_name() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp/list-files");
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join(super::PLAYLIST_DIR);
        std::fs::create_dir_all(&dir).expect("建資料夾");
        for n in ["通勤.m3u8", "A.m3u8", "notes.txt"] {
            std::fs::write(dir.join(n), "").expect("寫檔");
        }
        let names: Vec<String> = super::list_files(&root)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(names, ["A", "通勤"]);
        assert!(super::list_files(&root.join("沒有")).is_empty());
    }

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        // 工作區的 target/tmp/ 底下（不用系統暫存資料夾）
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/player")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn walk_songs_goes_into_subfolders() {
        let root = tmp("walk");
        touch(&root.join("a.flac"), "x");
        touch(&root.join("a.lrc"), "x");
        touch(&root.join("sub/b.mp3"), "x");
        touch(&root.join("sub/deep/c.lrc"), "x");
        touch(&root.join(".hidden/d.mp3"), "x");
        let got: Vec<String> = walk_songs(&root, &|| false)
            .iter()
            .map(|e| e.path().file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(got, ["a.flac", "b.mp3", "c.lrc"]);
        assert!(matches!(
            &walk_songs(&root, &|| false)[0],
            Entry::Song { lyric: Some(_), .. }
        ));
        // 中途停下來（改了搜尋的字）：不回一半的結果
        assert!(walk_songs(&root, &|| true).is_empty());
        assert_eq!(count_folder(&root, &|| true), None);
    }

    #[test]
    fn list_files_rename_copy_delete_and_append() {
        let wd = tmp("listops");
        let a = wd.join("a.flac");
        let b = wd.join("b.flac");
        save_m3u8(&wd, "通勤", std::slice::from_ref(&a), &|_| None).unwrap();
        // 加到清單：有的接在後面，沒有的新建
        assert_eq!(
            append_to_list(&wd, "通勤", std::slice::from_ref(&b)).unwrap(),
            1
        );
        assert_eq!(
            read_m3u8(&list_path(&wd, "通勤")).unwrap(),
            vec![a.clone(), b.clone()]
        );
        assert_eq!(
            append_to_list(&wd, "新的", std::slice::from_ref(&a)).unwrap(),
            1
        );
        // 複製：名稱 (2)
        assert_eq!(copy_list(&wd, "通勤").unwrap(), "通勤 (2)");
        assert_eq!(
            read_m3u8(&list_path(&wd, "通勤 (2)")).unwrap(),
            vec![a.clone(), b.clone()]
        );
        // 改名：新名稱已經有別的清單時拒絕；名稱沒變照舊；只差大小寫也能改
        assert_eq!(rename_list(&wd, "通勤", "新的").unwrap_err(), "exists");
        assert_eq!(rename_list(&wd, "通勤", "  通勤 ").unwrap(), "通勤");
        assert_eq!(rename_list(&wd, "通勤", "上班").unwrap(), "上班");
        assert!(!list_path(&wd, "通勤").exists());
        assert_eq!(
            read_m3u8(&list_path(&wd, "上班")).unwrap(),
            vec![a.clone(), b.clone()]
        );
        save_m3u8(&wd, "mix", std::slice::from_ref(&a), &|_| None).unwrap();
        assert_eq!(rename_list(&wd, "mix", "Mix").unwrap(), "Mix");
        assert!(list_files(&wd).iter().any(|(n, _)| n == "Mix"));
        assert_eq!(rename_list(&wd, "上班", "  ").unwrap_err(), "empty-name");
        // 刪除
        delete_list(&wd, "新的").unwrap();
        let names: Vec<String> = list_files(&wd).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, vec!["Mix", "上班", "通勤 (2)"]);
    }

    #[test]
    fn sorting_keeps_empty_values_last() {
        let p = |s: &str| PathBuf::from(format!("/m/{s}.flac"));
        let meta = |x: &Path| {
            let n = x.file_stem().unwrap().to_string_lossy().into_owned();
            match n.as_str() {
                "c" => SortMeta {
                    artist: "Beta".into(),
                    length_ms: Some(200),
                    sync: Some(Sync::Line),
                    ..SortMeta::default()
                },
                "a" => SortMeta {
                    artist: "alpha".into(),
                    length_ms: Some(300),
                    sync: Some(Sync::Word),
                    ..SortMeta::default()
                },
                _ => SortMeta::default(),
            }
        };
        let base = vec![p("b"), p("c"), p("a")];
        let mut v = base.clone();
        sort_items(&mut v, SortKey::Artist, false, &meta);
        assert_eq!(v, vec![p("a"), p("c"), p("b")]);
        sort_items(&mut v, SortKey::Artist, true, &meta);
        assert_eq!(v, vec![p("c"), p("a"), p("b")], "反過來時沒有值的仍在最後");
        let mut v = base.clone();
        sort_items(&mut v, SortKey::Title, false, &meta);
        assert_eq!(v, vec![p("a"), p("b"), p("c")], "沒有曲名標籤用檔名");
        let mut v = base.clone();
        sort_items(&mut v, SortKey::Length, false, &meta);
        assert_eq!(v, vec![p("c"), p("a"), p("b")]);
        let mut v = base;
        sort_items(&mut v, SortKey::Sync, false, &meta);
        assert_eq!(v, vec![p("a"), p("c"), p("b")]);
    }

    #[test]
    fn play_next_goes_right_after_the_current_song() {
        let mut q = Queue::default();
        q.play(
            vec![PathBuf::from("0"), PathBuf::from("1"), PathBuf::from("2")],
            1,
        );
        q.insert_next(&[PathBuf::from("x"), PathBuf::from("y")]);
        let names: Vec<String> = q
            .items
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["0", "1", "x", "y", "2"]);
        assert_eq!(q.current, Some(1));
        assert_eq!(q.skip_next(), Some(2));
        let mut e = Queue::default();
        e.insert_next(&[PathBuf::from("z")]);
        assert_eq!(e.current, Some(0));
    }

    #[test]
    fn sync_levels_from_bytes() {
        let word = "[00:01.00]<00:01.00>春<00:01.50>の<00:02.00>雨\n";
        let line = "[00:01.00]春の雨\n[00:03.00]白い傘\n";
        let plain = "春の雨\n白い傘\n";
        assert_eq!(sync_of_bytes(word.as_bytes(), "lrc"), Sync::Word);
        assert_eq!(sync_of_bytes(line.as_bytes(), "lrc"), Sync::Line);
        assert_eq!(sync_of_bytes(plain.as_bytes(), "txt"), Sync::Plain);
        assert_eq!(sync_of_bytes(b"", "lrc"), Sync::Missing);
    }

    #[test]
    fn browse_flattens_single_song_folders_and_lists_lyric_only() {
        let d = tmp("browse");
        touch(&d.join("01 A/01 A.flac"), "");
        touch(&d.join("01 A/01 A.lrc"), "");
        touch(&d.join("02 B/x.mp3"), "");
        touch(&d.join("02 B/y.mp3"), "");
        touch(&d.join("03 C/only.lrc"), "");
        touch(&d.join(".hidden/z.mp3"), "");
        touch(&d.join("04 loose.m4a"), "");
        touch(&d.join("04 loose.LRC"), "");
        touch(&d.join("05 text.txt"), "");
        touch(&d.join("notes.pdf"), "");
        touch(&d.join("06 list.m3u8"), "#EXTM3U\n");
        let e = browse(&d);
        // 歌曲數另外數（背景用）
        assert_eq!(count_folder(&d.join("02 B"), &|| false), Some(2));
        assert_eq!(
            e,
            vec![
                Entry::Song {
                    path: d.join("01 A/01 A.flac"),
                    lyric: Some(d.join("01 A/01 A.lrc"))
                },
                Entry::Folder {
                    path: d.join("02 B"),
                    songs: None
                },
                Entry::LyricOnly {
                    path: d.join("03 C/only.lrc")
                },
                Entry::Song {
                    path: d.join("04 loose.m4a"),
                    lyric: Some(d.join("04 loose.LRC"))
                },
                Entry::LyricOnly {
                    path: d.join("05 text.txt")
                },
                Entry::Playlist {
                    path: d.join("06 list.m3u8")
                },
            ]
        );
        assert_eq!(
            songs_of(&e),
            vec![d.join("01 A/01 A.flac"), d.join("04 loose.m4a")]
        );
        assert_eq!(e[1].name(&d), "02 B");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn q(n: usize, cur: usize, repeat: Repeat) -> Queue {
        let mut q = Queue {
            repeat,
            ..Queue::default()
        };
        q.play(
            (0..n).map(|i| PathBuf::from(format!("{i}.mp3"))).collect(),
            cur,
        );
        q
    }

    #[test]
    fn shuffle_plays_every_song_once_per_round() {
        let mut q = q(6, 2, Repeat::Off);
        q.set_shuffle(true, 12345);
        let mut seen = vec![2];
        while let Some(i) = q.finished() {
            seen.push(i);
        }
        // 不重播：一輪走完就停，每首剛好一次、從目前那首開始
        let mut sorted = seen.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4, 5], "{seen:?}");
        assert_eq!(seen[0], 2);
        assert_ne!(seen, vec![2, 3, 4, 5, 0, 1], "應該打亂");
        // 清單重播：走完一輪重洗、繼續；新的一輪第一首不是剛播完那首
        let mut q2 = super::Queue {
            repeat: Repeat::All,
            ..q.clone()
        };
        q2.set_shuffle(true, 7);
        let mut last = q2.current.unwrap();
        for _ in 0..30 {
            let n = q2.skip_next().unwrap();
            assert_ne!(n, last, "連播同一首");
            last = n;
        }
        // 上一首照這一輪的順序回去
        let a = q2.current.unwrap();
        let b = q2.skip_next().unwrap();
        assert_eq!(q2.skip_prev(0), Some(a));
        assert_eq!(q2.skip_next(), Some(b));
        // 單曲重播：自然播完重播同一首
        q2.repeat = Repeat::One;
        assert_eq!(q2.finished(), Some(b));
        // 關掉：回到清單順序
        q2.set_shuffle(false, 0);
        q2.repeat = Repeat::Off;
        assert_eq!(q2.skip_next(), (b + 1 < 6).then_some(b + 1));
    }

    #[test]
    fn shuffle_is_remembered_but_not_its_order() {
        let mut q = q(4, 1, Repeat::All);
        q.set_shuffle(true, 99);
        let v = super::queue_to_json(&q, 0);
        assert_eq!(v["shuffle"], true);
        let (back, _) = super::queue_from_json(&v);
        assert!(back.shuffle);
        assert_eq!(back.current, Some(1));
        let (old, _) = super::queue_from_json(&serde_json::json!({"items": ["a"], "current": 0}));
        assert!(!old.shuffle);
    }

    #[test]
    fn finished_follows_repeat() {
        let mut a = q(3, 2, Repeat::Off);
        assert_eq!(a.finished(), None);
        assert_eq!(a.current, Some(2));
        let mut b = q(3, 2, Repeat::All);
        assert_eq!(b.finished(), Some(0));
        let mut c = q(3, 1, Repeat::One);
        assert_eq!(c.finished(), Some(1));
        let mut d = q(3, 0, Repeat::Off);
        assert_eq!(d.finished(), Some(1));
    }

    #[test]
    fn next_and_prev() {
        let mut a = q(3, 1, Repeat::One);
        assert_eq!(a.skip_next(), Some(2), "單曲重播時按下一首照樣往下");
        assert_eq!(a.skip_next(), None, "到底、不是清單重播＝不動");
        assert_eq!(a.skip_prev(5000), Some(2), "播超過 3 秒＝回這首開頭");
        assert_eq!(a.skip_prev(1000), Some(1));
        let mut b = q(3, 0, Repeat::All);
        assert_eq!(b.skip_prev(0), Some(2), "清單重播時第一首往前繞到最後");
        assert_eq!(b.skip_next(), Some(0));
        let mut c = q(3, 0, Repeat::Off);
        assert_eq!(c.skip_prev(0), Some(0));
        assert_eq!(Queue::default().skip_next(), None);
    }

    #[test]
    fn remove_and_move_keep_current() {
        let mut a = q(4, 2, Repeat::Off);
        a.remove(0);
        assert_eq!(a.current, Some(1));
        assert_eq!(a.now(), Some(&PathBuf::from("2.mp3")));
        a.remove(1);
        assert_eq!(a.items[a.current.unwrap()], PathBuf::from("3.mp3"));
        a.remove(1);
        assert_eq!(a.items[a.current.unwrap()], PathBuf::from("1.mp3"));
        a.remove(0);
        assert_eq!(a.current, None);
        assert_eq!(a.now(), Some(&PathBuf::from("2.mp3")), "移除了照樣播完");
        assert_eq!(a.finished(), None);
        let mut b = q(4, 1, Repeat::Off);
        b.move_item(1, 3);
        assert_eq!(b.current, Some(3));
        b.move_item(0, 3);
        assert_eq!(b.current, Some(2));
        b.move_item(3, 0);
        assert_eq!(b.current, Some(3));
        assert_eq!(b.now(), Some(&PathBuf::from("1.mp3")));
        let mut c = Queue::default();
        c.add(PathBuf::from("x.mp3"));
        assert_eq!(c.current, Some(0));
    }

    #[test]
    fn m3u8_round_trip_relative_and_absolute() {
        let d = tmp("m3u");
        let base = d.join("playlists");
        let items = vec![
            base.join("../Music/春の歌.flac"),
            d.join("Music").join("sub").join("b.mp3"),
            PathBuf::from("/elsewhere/c.mp3"),
        ];
        let text = to_m3u8(&items, &d, &|p| {
            (p.file_name().unwrap() == "b.mp3").then(|| (Some(183_400), "歌手 - 曲名".to_string()))
        });
        assert!(text.starts_with("#EXTM3U\n"));
        assert!(text.contains("#EXTINF:183,歌手 - 曲名\nMusic/sub/b.mp3\n"));
        let back = from_m3u8(&format!("\u{feff}{text}http://x/y.mp3\n"), &d);
        assert_eq!(back.len(), 3);
        // 暫存資料夾的路徑本身帶 ../..（CARGO_MANIFEST_DIR 底下往上），期望值也照同一個規則整理再比
        assert_eq!(back[1], tidy(&d.join("Music/sub/b.mp3")));
        // 相對路徑的 .. 整理掉（清單在 playlists/、歌在上一層）
        let up = from_m3u8("../t1.wav\n./sub/./t2.wav\n", &d.join("playlists"));
        assert_eq!(
            up,
            vec![
                tidy(&d.join("t1.wav")),
                tidy(&d.join("playlists").join("sub").join("t2.wav"))
            ]
        );
        assert_eq!(back[2], PathBuf::from("/elsewhere/c.mp3"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_writes_under_playlists_through_sandbox() {
        let d = tmp("save");
        let items = vec![d.join("a.mp3")];
        let p = save_m3u8(&d, "我的/清單?", &items, &|_| None).unwrap();
        assert_eq!(p, d.join(PLAYLIST_DIR).join("我的_清單_.m3u8"));
        assert_eq!(read_m3u8(&p).unwrap(), vec![d.join("a.mp3")]);
        assert!(save_m3u8(&d, " .m3u8", &items, &|_| None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 同一首在清單裡出現兩次：播到第二次時留在第二次，才播得到後面。
    #[test]
    fn marking_the_song_keeps_its_second_appearance() {
        let of = |s: &str| PathBuf::from(s);
        let mut a = Queue::default();
        a.play(vec![of("a"), of("b"), of("a"), of("c")], 2);
        assert!(a.mark(&of("a")));
        assert_eq!(a.current, Some(2));
        assert!(a.mark(&of("b")) && a.mark(&of("a")));
        assert_eq!(a.current, Some(0));
        assert!(!a.mark(&of("z")));
        assert_eq!(a.current, Some(0));
    }

    /// 同一首出現兩次、正在播第二次：重新排過之後還是第二次，清單也只標那一列。
    #[test]
    fn sorting_keeps_the_playing_appearance_of_a_repeated_song() {
        let of = |s: &str| s.chars().map(|c| PathBuf::from(c.to_string())).collect();
        let list = |s: &str| -> Vec<PathBuf> { of(s) };
        let mut a = Queue::default();
        a.play(list("babc"), 2);
        assert_eq!(a.playing_in(&list("abbc")), Some(2));
        assert_eq!(a.playing_in(&list("cab")), Some(2), "只有一次：就是那一次");
        assert_eq!(a.playing_in(&list("ac")), None);
        a.arrange(list("abbc"));
        assert_eq!(a.current, Some(2));
        assert_eq!(a.finished(), Some(3), "接著播後面的，不會再播一次");
        a.play(list("babc"), 0);
        a.arrange(list("abbc"));
        assert_eq!(a.current, Some(1));
        // 正在播的已經從清單移除：清單檔裡還有的話標那一列
        a.play(list("abc"), 1);
        a.remove(1);
        assert_eq!(a.playing_in(&list("abc")), Some(1));
    }

    /// 移除正在播的那首：照樣播完，接著播原本排在它後面的那首，不跳過；這段時間清單裡沒有一首是「播放中」。
    #[test]
    fn removing_the_playing_song_does_not_skip_the_next_one() {
        let name = |a: &Queue| a.now().unwrap().to_string_lossy().into_owned();
        let gone = |n, at, r| {
            let mut a = q(n, at, r);
            a.remove(at);
            assert_eq!((a.playing(), name(&a)), (None, format!("{at}.mp3")));
            a
        };
        let mut a = gone(4, 1, Repeat::Off);
        assert_eq!(a.finished(), Some(1));
        assert_eq!((a.playing(), name(&a).as_str()), (Some(1), "2.mp3"));
        assert_eq!(a.finished(), Some(2));
        // 按下一首、接著的那首也移除、前面的移除、下一首播放、排過順序
        let mut a = gone(5, 1, Repeat::One);
        a.remove(1);
        a.remove(0);
        a.insert_next(&[PathBuf::from("x.mp3")]);
        a.move_item(0, 2);
        assert_eq!(a.items[2], PathBuf::from("x.mp3"));
        a.arrange(a.items.iter().rev().cloned().collect());
        assert_eq!((a.playing(), name(&a).as_str()), (None, "1.mp3"));
        assert_eq!((a.skip_next(), name(&a).as_str()), (Some(0), "x.mp3"));
        // 後面沒有了：停；清單重播時從頭；之後加進來的接著播
        assert_eq!(gone(3, 2, Repeat::Off).finished(), None);
        assert_eq!(gone(3, 2, Repeat::All).finished(), Some(0));
        let mut a = gone(1, 0, Repeat::Off);
        assert_eq!(a.finished(), None);
        a.add(PathBuf::from("x.mp3"));
        assert_eq!((a.playing(), a.finished()), (None, Some(0)));
        let mut a = gone(3, 2, Repeat::Off);
        a.add(PathBuf::from("x.mp3"));
        a.arrange(a.items.iter().rev().cloned().collect());
        assert_eq!((a.finished(), name(&a).as_str()), (Some(0), "x.mp3"));
        // 上一首：原本排在它前面的；播超過 3 秒、前面沒有時回這首開頭（還是正在播移除的那首）
        let mut a = gone(3, 2, Repeat::Off);
        a.skip_prev(5000);
        assert_eq!((a.playing(), name(&a).as_str()), (None, "2.mp3"));
        assert_eq!((a.skip_prev(0), a.playing()), (Some(1), Some(1)));
        let mut a = gone(3, 0, Repeat::Off);
        a.skip_prev(0);
        assert_eq!((a.playing(), name(&a).as_str()), (None, "0.mp3"));
        // 隨機：接著的一定是還在清單裡的，一輪不重複
        let mut a = q(6, 2, Repeat::Off);
        a.set_shuffle(true, 7);
        a.remove(2);
        let mut seen: Vec<_> = std::iter::from_fn(|| a.finished()).collect();
        seen.sort_unstable();
        assert_eq!(seen, [0, 1, 2, 3, 4]);
        // 畫面重建（還在播移除的那首）：不換；開了清單裡的一首就照它
        let mut a = gone(3, 0, Repeat::Off);
        assert!(a.mark(Path::new("0.mp3")) && a.playing().is_none());
        assert!(a.mark(Path::new("2.mp3")) && a.playing() == Some(1));
        a.remove(1);
        a.go(0);
        assert_eq!((a.playing(), name(&a).as_str()), (Some(0), "1.mp3"));
        // 接著的那首開不起來：還在播移除的那首，之後再換還是它；清單裡的照舊標回去
        let mut a = gone(3, 0, Repeat::Off);
        assert_eq!(a.skip_next(), Some(0));
        a.stay(Path::new("0.mp3"));
        assert_eq!((a.playing(), name(&a).as_str()), (None, "0.mp3"));
        assert_eq!((a.skip_next(), name(&a).as_str()), (Some(0), "1.mp3"));
        a.go(1);
        a.stay(Path::new("1.mp3"));
        assert_eq!(a.playing(), Some(0));
    }

    #[test]
    fn queue_json_round_trip_and_bad_input() {
        let mut a = q(3, 1, Repeat::All);
        a.repeat = Repeat::All;
        let (b, pos) = queue_from_json(&queue_to_json(&a, 42_000));
        assert_eq!(b, a);
        assert_eq!(pos, 42_000);
        let (c, pos) =
            queue_from_json(&serde_json::json!({"items": ["x"], "current": 9, "position_ms": -5}));
        assert_eq!(c.current, Some(0));
        assert_eq!(pos, 0);
        let (e, _) = queue_from_json(&serde_json::json!("garbage"));
        assert_eq!(e, Queue::default());
        assert_eq!(Repeat::Off.cycle().cycle().cycle(), Repeat::Off);
    }

    /// 資訊分頁的「內容」：同時開始的第二行算同時歌詞（留在主歌詞軌的也算）；字相同但時間不同的不算；有讀音的算讀音。
    #[test]
    fn the_contents_of_a_lyrics_file() {
        let of = |s: &str| facts_of_bytes(s.as_bytes(), "lrc");
        let two = of(
            "[00:01.00]<00:01.00>春<00:01.50>風<00:02.00>\n[00:01.00]<00:01.00>夏<00:01.50>雲<00:02.00>\n[00:03.00]<00:03.00>秋<00:04.00>\n",
        );
        assert_eq!(two.sync, Sync::Word);
        assert!(two.simultaneous && !two.reading, "{two:?}");
        let one = of("[00:01.00]春風\n[00:02.00]夏雲\n[00:03.00]夏雲\n");
        assert!(!one.simultaneous && !one.translation, "{one:?}");
        let ruby = of("[00:01.00]春風\n@Ruby1=春,はる\n");
        assert!(ruby.reading && !ruby.simultaneous, "{ruby:?}");
    }
}
