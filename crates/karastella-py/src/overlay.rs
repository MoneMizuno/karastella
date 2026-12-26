//! 桌面歌詞用的核心：顯示時間軸、歌詞探索與索引、內嵌歌詞。重活都在 Rust、建的時候釋放 GIL。
//!
//! - [`Display`]：整首的顯示時間軸（`Session.display(...)` 建；建好之後不再變，換設定就再建一份）。
//! - [`LyricsIndex`]：歌詞資料夾的索引（啟動時與「重新搜尋歌詞」時在背景建）。
//! - [`discover`]：照四層的順序列出候選（第一個就是要用的）。
//! - [`embedded_lyrics`]：音檔的內嵌歌詞（ID3 的 `USLT` 核心自己讀；其他格式經 Symphonia 僅讀取標籤）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use karastella_core::discovery::{self, Candidate, Folder, Index, Layer, Song};
use karastella_core::display::Display as CoreDisplay;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

/// 歌詞探索會不會把這個檔名當成這個音檔的歌詞（第 1、2 層的比對；dialogs §3.1「桌面歌詞會找到」）：
/// `exact`＝完全相符、`fuzzy`＝只有模糊比對對得上、`name`＝主檔名對不上、`ext`＝不是讀得懂的歌詞格式。
#[pyfunction]
#[pyo3(signature = (audio_name, lyric_name, plugin_exts=Vec::new()))]
pub fn discovery_match(
    audio_name: &str,
    lyric_name: &str,
    plugin_exts: Vec<String>,
) -> &'static str {
    let stem = |n: &str| n.rsplit_once('.').map_or(n, |(s, _)| s).to_owned();
    let ext = lyric_name.rsplit_once('.').map_or("", |(_, e)| e);
    if discovery::ext_rank(ext, &plugin_exts).is_none() {
        return "ext";
    }
    let (a, l) = (stem(audio_name), stem(lyric_name));
    if discovery::exact_key(&a) == discovery::exact_key(&l) {
        "exact"
    } else if discovery::fuzzy_key(&a) == discovery::fuzzy_key(&l) {
        "fuzzy"
    } else {
        "name"
    }
}

/// 標籤最多讀多少位元組（暫定，PV-72）。
const TAG_BYTES: usize = 1024 * 1024;

/// 整首的顯示時間軸。
#[pyclass(module = "karastella", frozen)]
pub struct Display {
    inner: Arc<CoreDisplay>,
}

impl Display {
    pub fn from_core(d: CoreDisplay) -> Display {
        Display { inner: Arc::new(d) }
    }
}

#[pymethods]
impl Display {
    /// 時刻 `t`（毫秒，歌曲的時間）的顯示視圖：（scene 的 JSON（第 2 版）, 適用範圍的開始, 結束）；範圍沒有邊時是 None。
    pub fn scene_at(&self, t: i64) -> PyResult<(String, Option<i64>, Option<i64>)> {
        let sc = self.inner.scene_at(t);
        let json = serde_json::to_string(&sc)
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
        Ok((
            json,
            (sc.valid_from != i64::MIN).then_some(sc.valid_from),
            (sc.valid_until != i64::MAX).then_some(sc.valid_until),
        ))
    }

    /// `t` 之後下一次內容會變的時刻。
    pub fn next_change(&self, t: i64) -> Option<i64> {
        self.inner.next_change(t)
    }

    /// 點一下對齊（核心 `Display::align_offset`）：按下時歌曲的位置與當時的總偏移 →
    /// （那一句的開頭, 對齊之後的總偏移）；附近沒有一句的開頭時 None。
    pub fn align_offset(&self, song_pos: i64, offset: i64) -> Option<(i64, i64)> {
        self.inner.align_offset(song_pos, offset)
    }

    /// 同時歌詞超過預留的列數（多的那幾行不顯示；提示一次）。
    #[getter]
    pub fn overflow(&self) -> bool {
        self.inner.overflow
    }

    /// 整首超過上限（整首不顯示，提示「歌詞超過上限」）。
    #[getter]
    pub fn too_large(&self) -> bool {
        self.inner.too_large
    }

    /// 歌詞裡有沒有標演唱者（singer-display §4 S-1：沒有時設定視窗寫一句提示）。
    #[getter]
    pub fn singers_marked(&self) -> bool {
        self.inner.singers_marked
    }
}

/// 歌詞資料夾的索引。`folders`：[(路徑, 含子資料夾)]；`plugin_exts`：擴充外掛宣告的副檔名。
#[pyclass(module = "karastella", frozen)]
pub struct LyricsIndex {
    inner: Arc<Index>,
}

#[pymethods]
impl LyricsIndex {
    #[new]
    #[pyo3(signature = (folders=Vec::new(), plugin_exts=Vec::new()))]
    pub fn new(py: Python<'_>, folders: Vec<(PathBuf, bool)>, plugin_exts: Vec<String>) -> Self {
        let folders: Vec<Folder> = folders
            .into_iter()
            .map(|(path, recursive)| Folder { path, recursive })
            .collect();
        let inner = py.detach(|| Index::build(&folders, &plugin_exts));
        LyricsIndex {
            inner: Arc::new(inner),
        }
    }

    pub fn __len__(&self) -> usize {
        self.inner.len()
    }
}

fn opt_str(d: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<String>> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => Ok(Some(v.extract()?)),
        _ => Ok(None),
    }
}

/// 照四層找歌詞（plugin-ipc §4）：回傳候選 [{layer, path, audio, fuzzy}]，第一個就是要用的。
/// 播放器送來的路徑是不是這個平台的本機絕對路徑（核心 `discovery::local_path`，PV-93）；是就回路徑。
#[pyfunction]
pub fn local_path(path: &str) -> Option<std::path::PathBuf> {
    karastella_core::discovery::local_path(path)
}

/// `song`：{path?, subsong?, artist?, title?}（`now_playing` 的欄位）；`order`：層的順序（關掉的不列）。
#[pyfunction]
#[pyo3(signature = (song, order, fuzzy=true, workdir=None, plugin_exts=Vec::new(), index=None))]
pub fn discover<'py>(
    py: Python<'py>,
    song: &Bound<'py, PyDict>,
    order: Vec<String>,
    fuzzy: bool,
    workdir: Option<PathBuf>,
    plugin_exts: Vec<String>,
    index: Option<Py<LyricsIndex>>,
) -> PyResult<Bound<'py, PyList>> {
    let song = Song {
        path: opt_str(song, "path")?,
        subsong: match song.get_item("subsong")? {
            Some(v) if !v.is_none() => Some(v.extract()?),
            _ => None,
        },
        artist: opt_str(song, "artist")?,
        title: opt_str(song, "title")?,
    };
    let order: Vec<Layer> = order.iter().filter_map(|s| Layer::parse(s)).collect();
    let opts = discovery::Options {
        order,
        folders: Vec::new(),
        fuzzy,
        workdir,
        plugin_exts,
    };
    let empty = Arc::new(Index::default());
    let idx = index.map_or(empty, |i| i.get().inner.clone());
    let found: Vec<Candidate> = py.detach(|| discovery::find(&song, &opts, &idx));
    let out = PyList::empty(py);
    for c in found {
        let d = PyDict::new(py);
        d.set_item("layer", c.layer.name())?;
        d.set_item("path", c.path)?;
        d.set_item("audio", c.audio)?;
        d.set_item("fuzzy", c.fuzzy)?;
        out.append(d)?;
    }
    Ok(out)
}

/// 用 Symphonia 讀音檔的標籤（僅讀取標籤、有大小上限、例外包起來；`karastella-audio` 的 `lyric_tags`）。
struct AudioTags;

impl discovery::embedded::TagReader for AudioTags {
    fn lyrics_tags(&self, path: &Path) -> Vec<discovery::embedded::TagText> {
        let Ok(file) = karastella_core::sandbox::open_read_any(path) else {
            return Vec::new();
        };
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        karastella_audio::tags::lyric_tags(Box::new(file), ext.as_deref(), TAG_BYTES)
            .into_iter()
            .map(|t| discovery::embedded::TagText {
                key: t.key,
                std_lyrics: t.std_lyrics,
                text: t.text,
                lang: t.lang,
                desc: t.desc,
            })
            .collect()
    }
}

/// 音檔的內嵌歌詞：（位元組, 語言（BCP 47）或 None）；沒有時 None。`prefer`：偏好的語言（一個檔有好幾份 `USLT` 時）。
#[pyfunction]
#[pyo3(signature = (audio, prefer=None))]
pub fn embedded_lyrics(
    py: Python<'_>,
    audio: PathBuf,
    prefer: Option<String>,
) -> Option<(Vec<u8>, Option<String>)> {
    py.detach(|| {
        discovery::embedded::extract(&audio, &AudioTags, prefer.as_deref())
            .map(|e| (e.bytes, e.lang))
    })
}
