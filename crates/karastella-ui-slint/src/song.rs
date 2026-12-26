//! 程式自己播的歌：讀音檔、找它的歌詞。全部唯讀，經核心的沙箱閘門。
//!
//! 歌詞照核心的歌詞探索：工作目錄 → 音檔旁的同名檔 → 歌詞資料夾 → 內嵌標籤。
//! 讀內嵌標籤的那一段和 `karastella-py` 的 `AudioTags` 相同（兩邊各有一份）。

use std::path::{Path, PathBuf};

use karastella_audio::player::Pcm;
use karastella_core::discovery::{self, Candidate, Index, Layer, Song, embedded};
use karastella_core::settings::Layer as Settings;

/// 音檔與解開後的上限（各 2 GiB）。
pub const AUDIO_MAX_BYTES: u64 = 2 << 30;
/// 每個標籤最多讀多少（和 karastella-py 相同）。
pub(crate) const TAG_BYTES: usize = 1 << 20;
/// 歌詞檔的上限（和示範讀歌詞檔相同）。
pub const LYRICS_MAX_BYTES: u64 = 4 << 20;

/// 讀整個音檔並解碼。
pub fn load_audio(path: &Path) -> Result<Pcm, String> {
    load_audio_at(path, None).map(|(pcm, _)| pcm)
}

/// 同 [`load_audio`]；給了 `target` 時解出來就是那個取樣率（邊解碼邊轉）。回傳（PCM, 音檔本身的取樣率）。
pub fn load_audio_at(path: &Path, target: Option<u32>) -> Result<(Pcm, u32), String> {
    let bytes = karastella_core::sandbox::read_any(path, AUDIO_MAX_BYTES)
        .map_err(|e| format!("讀不到音檔：{e:?}"))?;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let max_samples = usize::try_from(AUDIO_MAX_BYTES / 4).unwrap_or(usize::MAX);
    let ext = ext.as_deref();
    match target {
        Some(t) => karastella_audio::decode::decode_at(bytes, ext, max_samples, t, &mut |_| true),
        None => karastella_audio::decode::decode_with(bytes, ext, max_samples, &mut |_| true),
    }
    .map(|d| (d.pcm, d.source_rate))
    .map_err(|e| e.to_string())
}

struct AudioTags;

impl embedded::TagReader for AudioTags {
    fn lyrics_tags(&self, path: &Path) -> Vec<embedded::TagText> {
        let Ok(file) = karastella_core::sandbox::open_read_any(path) else {
            return Vec::new();
        };
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        karastella_audio::tags::lyric_tags(Box::new(file), ext.as_deref(), TAG_BYTES)
            .into_iter()
            .map(|t| embedded::TagText {
                key: t.key,
                std_lyrics: t.std_lyrics,
                text: t.text,
                lang: t.lang,
                desc: t.desc,
            })
            .collect()
    }
}

/// 找到的歌詞：位元組、從哪裡來（印給人看）、副檔名（給格式偵測當提示）。
#[derive(Clone)]
pub struct Found {
    pub bytes: Vec<u8>,
    pub from: String,
    pub ext: String,
    /// 是哪一個候選（「在編輯器開啟目前歌詞」照它開哪個檔）
    pub candidate: Candidate,
}

/// 找這個音檔的歌詞（第一個讀得到的候選）。`workdir`：工作目錄（第 1 層；None＝略過）。
pub fn find_lyrics(audio: &Path, workdir: Option<PathBuf>) -> Option<Found> {
    candidates_near(audio, workdir)
        .iter()
        .find_map(read_candidate)
}

/// [`find_lyrics`] 的候選（工作目錄、音檔旁、內嵌標籤）。
pub(crate) fn candidates_near(audio: &Path, workdir: Option<PathBuf>) -> Vec<Candidate> {
    let song = Song {
        path: Some(audio.to_string_lossy().into_owned()),
        ..Song::default()
    };
    let opts = discovery::Options {
        workdir,
        ..discovery::Options::default()
    };
    candidates(&song, &opts, &Index::default(), None)
}

/// 找一首歌的歌詞（播放器送來的曲目：路徑、演唱者、曲名）：照探索的順序，第一個讀得到的候選。
pub fn find_song(song: &Song, opts: &discovery::Options, index: &Index) -> Option<Found> {
    find_song_with(song, opts, index, None)
}

/// 「改選歌詞…」記住的那一份（records/audio.json 這首的 `lyrics`：`{layer, path?}`；Qt 版 `finder.remember_choice`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    pub layer: String,
    pub path: Option<PathBuf>,
}

impl Chosen {
    /// 從這首的那一筆讀出來（沒有或格式不對時 None）。
    #[must_use]
    pub fn from_record(rec: &serde_json::Map<String, serde_json::Value>) -> Option<Chosen> {
        let l = rec.get("lyrics")?.as_object()?;
        Some(Chosen {
            layer: l.get("layer")?.as_str()?.to_string(),
            path: l
                .get("path")
                .and_then(serde_json::Value::as_str)
                .map(PathBuf::from),
        })
    }

    /// 記住的那個檔已經不在了（搬走、刪掉、磁碟沒接上；內嵌的沒有路徑，不算）。
    #[must_use]
    pub fn missing(&self) -> bool {
        self.path.as_ref().is_some_and(|p| !p.is_file())
    }

    /// 記進這首那一筆的值（和 Qt 版同一個寫法）。
    #[must_use]
    pub fn of(c: &Candidate) -> Chosen {
        Chosen {
            layer: c.layer.name().to_string(),
            path: c.path.clone(),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        m.insert("layer".into(), self.layer.clone().into());
        if let Some(p) = &self.path {
            m.insert("path".into(), p.to_string_lossy().into_owned().into());
        }
        serde_json::Value::Object(m)
    }
}

/// Windows 的路徑比對不分大小寫與斜線方向（Python 的 `os.path.normcase`）。
fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        let s = p.to_string_lossy();
        if cfg!(windows) {
            s.replace('/', "\\").to_lowercase()
        } else {
            s.into_owned()
        }
    };
    n(a) == n(b)
}

/// 這首的候選，記住的那一份排第一（Qt 版 `finder._work`）：內嵌的照層；有路徑的照路徑比；探索沒找到、檔還在時照樣用它。
#[must_use]
pub fn candidates(
    song: &Song,
    opts: &discovery::Options,
    index: &Index,
    chosen: Option<&Chosen>,
) -> Vec<Candidate> {
    chosen_first(discovery::find(song, opts, index), chosen)
}

/// 這首有幾份候選（「改選歌詞…」有兩份以上才能點）。只照檔名找、不讀檔：在畫面執行緒叫也不會停一下。
#[must_use]
pub fn count(
    song: &Song,
    opts: &discovery::Options,
    index: &Index,
    chosen: Option<&Chosen>,
) -> usize {
    chosen_first(discovery::find_by_name(song, opts, index), chosen).len()
}

/// 記住的那一份排第一。
fn chosen_first(mut cands: Vec<Candidate>, chosen: Option<&Chosen>) -> Vec<Candidate> {
    let Some(ch) = chosen else {
        return cands;
    };
    let hit: Vec<Candidate> = match &ch.path {
        None if ch.layer == "embedded" => cands
            .iter()
            .filter(|c| c.layer == Layer::Embedded)
            .cloned()
            .collect(),
        Some(p) => {
            let h: Vec<Candidate> = cands
                .iter()
                .filter(|c| c.path.as_deref().is_some_and(|cp| same_path(cp, p)))
                .cloned()
                .collect();
            if h.is_empty() && p.is_file() {
                vec![Candidate {
                    layer: Layer::parse(&ch.layer).unwrap_or(Layer::Folder),
                    path: Some(p.clone()),
                    audio: None,
                    fuzzy: false,
                }]
            } else {
                h
            }
        }
        None => Vec::new(),
    };
    cands.retain(|c| !hit.contains(c));
    let mut out = hit;
    out.append(&mut cands);
    out
}

/// 找這首的歌詞（第一個讀得到的候選），記住的那一份優先。
pub fn find_song_with(
    song: &Song,
    opts: &discovery::Options,
    index: &Index,
    chosen: Option<&Chosen>,
) -> Option<Found> {
    find_song_why(song, opts, index, chosen).ok()
}

/// 同 [`find_song_with`]；有候選但都讀不了時回第一個的原因（代碼：`limit.file_size`、`io.*`），
/// 和「找不到」（None）分開（lyrics-ui §5）。
pub fn find_song_why(
    song: &Song,
    opts: &discovery::Options,
    index: &Index,
    chosen: Option<&Chosen>,
) -> Result<Found, Option<String>> {
    let mut why = None;
    for c in candidates(song, opts, index, chosen) {
        match try_candidate(&c) {
            Ok(f) => return Ok(f),
            Err(e) => why = why.or(e),
        }
    }
    Err(why)
}

/// 這首有本機的檔名可以比對（工作目錄、同名檔那兩層用得到）；網址、分軌（CUE）都沒有（Qt 版 `kotonoha_local`）。
#[must_use]
pub fn has_local_name(song: &Song) -> bool {
    song.subsong.is_none_or(|n| n == 0)
        && song
            .path
            .as_deref()
            .is_some_and(|p| discovery::local_path(p).is_some())
}

/// 找過哪些地方（寫進記錄檔；只寫是哪幾層，不寫路徑）。
#[must_use]
pub fn searched(opts: &discovery::Options) -> String {
    let names: Vec<String> = opts
        .order
        .iter()
        .map(|l| match l {
            Layer::Folder => format!("folder x{}", opts.folders.len()),
            l => l.name().to_string(),
        })
        .collect();
    names.join(", ")
}

/// 設定裡的歌詞探索（Qt 版 `finder.py`）：`[discovery] order`（認不得的略過；沒寫＝四層照預設）、`lyric_folders`
/// （`{ path, recursive }` 的清單）、`fuzzy_match`（預設開）；工作目錄是 `[general] workdir`。
pub fn discovery_from(layer: Option<&Settings>) -> discovery::Options {
    use karastella_core::settings::Value;
    let get = |t: &str, k: &str| -> Option<&Value> {
        let l = layer?;
        l.get(&[t, k]).or_else(|| match l.get(&[t]) {
            Some(Value::Table(m)) => m.get(k),
            _ => None,
        })
    };
    let mut o = discovery::Options::default();
    if let Some(Value::List(items)) = get("discovery", "order") {
        o.order = items
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Layer::parse(s),
                _ => None,
            })
            .collect();
    }
    if let Some(Value::List(items)) = get("discovery", "lyric_folders") {
        o.folders = items
            .iter()
            .filter_map(|v| match v {
                Value::Table(t) => match (t.get("path"), t.get("recursive")) {
                    (Some(Value::Str(p)), r) => Some(discovery::Folder {
                        path: PathBuf::from(p),
                        recursive: matches!(r, Some(Value::Bool(true))),
                    }),
                    _ => None,
                },
                _ => None,
            })
            .collect();
    }
    if let Some(Value::Bool(b)) = get("discovery", "fuzzy_match") {
        o.fuzzy = *b;
    }
    if let Some(Value::Str(w)) = get("general", "workdir") {
        o.workdir = Some(PathBuf::from(w));
    }
    // 能讀的外掛格式的副檔名也算歌詞
    o.plugin_exts = crate::ext::read_extensions();
    o
}

/// 音檔的內嵌歌詞（沒有時 None）。
#[must_use]
pub fn embedded_bytes(audio: &Path) -> Option<Vec<u8>> {
    embedded::extract(audio, &AudioTags, None).map(|e| e.bytes)
}

/// 讀一份候選（讀不到時 None）。
pub(crate) fn read_candidate(c: &Candidate) -> Option<Found> {
    try_candidate(c).ok()
}

/// 讀一份候選；讀不了時回代碼（內嵌標籤裡沒有歌詞時 None）。
fn try_candidate(c: &Candidate) -> Result<Found, Option<String>> {
    use karastella_core::sandbox::ReadFailure;
    match (&c.path, &c.audio) {
        (Some(p), _) => {
            let bytes = karastella_core::sandbox::read_any(p, LYRICS_MAX_BYTES).map_err(|e| {
                Some(match e {
                    ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
                    ReadFailure::Io(e) => e.code.to_string(),
                })
            })?;
            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            Ok(Found {
                bytes,
                from: format!("{}（{}）", p.display(), c.layer.name()),
                ext,
                candidate: c.clone(),
            })
        }
        (None, Some(a)) if c.layer == Layer::Embedded => {
            let e = embedded::extract(a, &AudioTags, None).ok_or(None)?;
            Ok(Found {
                bytes: e.bytes,
                from: format!("{} 的內嵌歌詞", a.display()),
                ext: "lrc".to_string(),
                candidate: c.clone(),
            })
        }
        _ => Err(None),
    }
}
