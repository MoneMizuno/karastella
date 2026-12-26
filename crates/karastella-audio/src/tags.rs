//! 僅讀取音檔的標籤、找可能是歌詞的那幾個：桌面歌詞的內嵌歌詞、Studio 的「匯入內嵌歌詞」用。
//!
//! - 不解碼音訊；`limit_tag_bytes`、`limit_visual_bytes` 照樣設上限，但程式庫 0.6.1 實際上兩個都沒有套用（讀取器不看這兩個值）：
//!   標籤與封面都會整份讀進記憶體，所以封面在這裡另外設上限（[`COVER_MAX_BYTES`]，超過就不用）。
//! - 檔案由呼叫端經核心的沙箱打開（`sandbox::open_read_any`）再交進來；這裡不碰路徑。
//! - 程式庫遇到異常的檔可能 panic：整段包在 `catch_unwind` 裡，出事就回傳空的（robustness-and-safety §3）。
//! - ID3v2 的 `USLT` 由核心自己讀原始幀（Latin-1 的救援）；這裡收的是其他格式與程式庫認得的歌詞標籤。
//! - 歌曲資訊（[`song_info`]）用另一個探測器，多登記 ID3v2 的讀取器（MP3 的曲名、演出者、封面）。播放用的預設探測器
//!   不登記：讀到壞掉的 ID3v2 時整個探測失敗，標籤壞掉的檔會播不了；另開一個探測器，MP3 的資訊與封面才讀得到。

use std::sync::{Arc, LazyLock};
use symphonia::core::common::Limit;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::probe::{Hint, Probe};

/// 同一個來源給兩次探測用（第一次失敗時跳回開頭再交給預設的探測器）。
#[derive(Clone)]
struct Shared(Arc<std::sync::Mutex<Box<dyn MediaSource>>>);

impl Shared {
    fn with<T>(&self, f: impl FnOnce(&mut Box<dyn MediaSource>) -> T) -> T {
        // 鎖被中途 panic 的一方弄髒時照樣用：整段在 catch_unwind 裡、出事就整個丟掉
        let mut g = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut g)
    }
}

impl std::io::Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.with(|s| s.read(buf))
    }
}

impl std::io::Seek for Shared {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.with(|s| s.seek(pos))
    }
}

impl MediaSource for Shared {
    fn is_seekable(&self) -> bool {
        self.with(|s| s.is_seekable())
    }

    fn byte_len(&self) -> Option<u64> {
        self.with(|s| s.byte_len())
    }
}

/// 讀歌曲資訊的探測器：啟用的格式＋ID3v2 的讀取器（見檔頭）。
static INFO_PROBE: LazyLock<Probe> = LazyLock::new(|| {
    let mut p = Probe::default();
    symphonia::default::register_enabled_formats(&mut p);
    p.register_metadata::<symphonia_metadata::id3v2::Id3v2Reader<'_>>();
    p
});
pub use symphonia::core::io::MediaSource;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{
    MetadataOptions, RawValue, StandardTag, StandardVisualKey, Tag, Visual,
};

/// 封面的上限（位元組）：超過就當作沒有封面（通知、鎖定畫面用的縮圖，不需要更大的）。
pub const COVER_MAX_BYTES: usize = 8 * 1024 * 1024;

/// 音檔內嵌的一張封面（原始的編碼資料，例 JPEG、PNG；design/player §5.2）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cover {
    /// 標籤記的媒體類型（例 "image/jpeg"；可能沒有）
    pub media_type: Option<String>,
    pub data: Vec<u8>,
}

/// 一個可能是歌詞的標籤。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricTag {
    /// 原始的鍵。
    pub key: String,
    /// 程式庫認定這是標準的歌詞標籤。
    pub std_lyrics: bool,
    pub text: String,
    pub lang: Option<String>,
    pub desc: Option<String>,
}

fn text_of(v: &RawValue) -> Option<String> {
    match v {
        RawValue::String(s) => Some(s.as_str().to_owned()),
        RawValue::StringList(l) => Some(l.join("\n")),
        _ => None,
    }
}

fn convert(tag: &Tag) -> Option<LyricTag> {
    let text = text_of(&tag.raw.value)?;
    let std_lyrics = matches!(tag.std, Some(StandardTag::Lyrics(_)));
    let mut lang = None;
    let mut desc = None;
    for f in tag.raw.sub_fields.iter().flat_map(|s| s.iter()) {
        let name = f.field.to_ascii_uppercase();
        if name.contains("LANG") {
            lang = text_of(&f.value);
        } else if name.contains("DESC") {
            desc = text_of(&f.value);
        }
    }
    Some(LyricTag {
        key: tag.raw.key.clone(),
        std_lyrics,
        text,
        lang,
        desc,
    })
}

/// 讀標籤（`source`：經沙箱打開的檔案）；`extension` 幫忙猜格式，`limit_bytes` 是每個標籤的上限。讀不到或程式庫出錯時回傳空的。
#[must_use]
pub fn lyric_tags(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
    limit_bytes: usize,
) -> Vec<LyricTag> {
    let ext = extension.map(str::to_owned);
    // 來源只在這個閉包裡用、出事就整個丟掉（不會留下半壞的狀態），所以可以當作 unwind-safe
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(e) = &ext {
            hint.with_extension(e);
        }
        let meta = MetadataOptions::default()
            .limit_tag_bytes(Limit::Maximum(limit_bytes))
            .limit_visual_bytes(Limit::Maximum(1));
        let Ok(mut format) =
            symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), meta)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut m = format.metadata();
        loop {
            if let Some(rev) = m.current() {
                let tracks = rev.per_track.iter().flat_map(|t| t.metadata.tags.iter());
                out.extend(rev.media.tags.iter().chain(tracks).filter_map(convert));
            }
            if m.pop().is_none() {
                break;
            }
        }
        out
    }))
    .unwrap_or_default()
}

/// 一首歌的資訊（播放器的「資訊」分頁，design/player §5.5 E）：標籤的值照原樣、多個值各自一項；格式參數來自容器與編碼。
/// 沒有的欄位是空的（不猜，也不從歌詞檔推）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongInfo {
    pub title: Vec<String>,
    pub artist: Vec<String>,
    pub album_artist: Vec<String>,
    pub album: Vec<String>,
    pub lyricist: Vec<String>,
    pub composer: Vec<String>,
    pub arranger: Vec<String>,
    /// 發行日期（沒有時錄音日期、年份）
    pub date: Option<String>,
    pub track: Option<u64>,
    pub track_total: Option<u64>,
    pub disc: Option<u64>,
    pub disc_total: Option<u64>,
    pub genre: Vec<String>,
    pub replaygain_track: Option<String>,
    pub replaygain_album: Option<String>,
    pub label: Vec<String>,
    pub copyright: Vec<String>,
    pub isrc: Vec<String>,
    pub bpm: Option<u64>,
    pub comment: Vec<String>,
    /// 容器（程式庫的長名稱，例 "Free Lossless Audio Codec Native"）與短名稱（例 "flac"）
    pub container: Option<(String, String)>,
    /// 編碼（短名稱，例 "flac"、"mp3"、"aac"）
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bits: Option<u32>,
    pub channels: Option<u16>,
    /// 長度（毫秒；容器有記總取樣數時）
    pub duration_ms: Option<u64>,
    /// 標籤格式（例 "ID3v2"、"Vorbis Comment"、"iTunes"；可能不只一種）
    pub tag_formats: Vec<String>,
    /// 封面：只取一張（有「封面正面」用它，沒有用第一張；超過 [`COVER_MAX_BYTES`] 或空的不用）。共用一份，複製不搬資料。
    pub cover: Option<Arc<Cover>>,
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    let s = s.trim();
    if !s.is_empty() && !v.iter().any(|x| x == s) {
        v.push(s.to_owned());
    }
}

/// 挑封面：已有「封面正面」就不換；否則第一張可用的，之後遇到「封面正面」再換成它。
fn take_cover(info: &mut SongInfo, front: &mut bool, v: &Visual) {
    if *front || v.data.is_empty() || v.data.len() > COVER_MAX_BYTES {
        return;
    }
    let is_front = v.usage == Some(StandardVisualKey::FrontCover);
    if info.cover.is_none() || is_front {
        info.cover = Some(Arc::new(Cover {
            media_type: v.media_type.clone(),
            data: v.data.to_vec(),
        }));
        *front = is_front;
    }
}

fn take(info: &mut SongInfo, tag: &Tag) {
    use StandardTag as S;
    let Some(std) = &tag.std else { return };
    match std {
        S::TrackTitle(s) => push_unique(&mut info.title, s),
        S::Artist(s) => push_unique(&mut info.artist, s),
        S::AlbumArtist(s) => push_unique(&mut info.album_artist, s),
        S::Album(s) => push_unique(&mut info.album, s),
        S::Lyricist(s) => push_unique(&mut info.lyricist, s),
        S::Composer(s) => push_unique(&mut info.composer, s),
        S::Arranger(s) => push_unique(&mut info.arranger, s),
        S::ReleaseDate(s) => info.date = Some(s.as_str().to_owned()),
        S::RecordingDate(s) if info.date.is_none() => info.date = Some(s.as_str().to_owned()),
        S::ReleaseYear(y) | S::RecordingYear(y) if info.date.is_none() => {
            info.date = Some(y.to_string());
        }
        S::TrackNumber(n) => info.track = Some(*n),
        S::TrackTotal(n) => info.track_total = Some(*n),
        S::DiscNumber(n) => info.disc = Some(*n),
        S::DiscTotal(n) => info.disc_total = Some(*n),
        S::Genre(s) => push_unique(&mut info.genre, s),
        S::ReplayGainTrackGain(s) => info.replaygain_track = Some(s.as_str().to_owned()),
        S::ReplayGainAlbumGain(s) => info.replaygain_album = Some(s.as_str().to_owned()),
        S::Label(s) => push_unique(&mut info.label, s),
        S::Copyright(s) => push_unique(&mut info.copyright, s),
        S::IdentIsrc(s) => push_unique(&mut info.isrc, s),
        S::Bpm(n) => info.bpm = Some(*n),
        S::Comment(s) => push_unique(&mut info.comment, s),
        _ => {}
    }
}

/// 讀一首歌的資訊（不解碼音訊；封面只留一張，見 [`SongInfo::cover`]；`limit_bytes` 是每個標籤的上限）。讀不到或程式庫出錯時回傳預設（全空）。
#[must_use]
pub fn song_info(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
    limit_bytes: usize,
) -> SongInfo {
    use symphonia::core::formats::TrackType;
    let ext = extension.map(str::to_owned);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut hint = Hint::new();
        if let Some(e) = &ext {
            hint.with_extension(e);
        }
        let meta = MetadataOptions::default()
            .limit_tag_bytes(Limit::Maximum(limit_bytes))
            .limit_visual_bytes(Limit::Maximum(1));
        // 先用含 ID3v2 的探測器；ID3v2 壞掉而探測失敗時，從頭用預設的再探一次（格式參數照樣有、標籤是空的）
        let shared = Shared(Arc::new(std::sync::Mutex::new(source)));
        let first = MediaSourceStream::new(Box::new(shared.clone()), Default::default());
        let probed = INFO_PROBE
            .probe(&hint, first, FormatOptions::default(), meta)
            .or_else(|_| {
                std::io::Seek::seek(&mut shared.clone(), std::io::SeekFrom::Start(0))?;
                let again = MediaSourceStream::new(Box::new(shared), Default::default());
                symphonia::default::get_probe().probe(&hint, again, FormatOptions::default(), meta)
            });
        let Ok(mut format) = probed else {
            return SongInfo::default();
        };
        let mut info = SongInfo::default();
        let fi = format.format_info();
        info.container = Some((fi.long_name.to_owned(), fi.short_name.to_owned()));
        if let Some(track) = format.default_track(TrackType::Audio)
            && let Some(p) = track.codec_params.as_ref().and_then(|p| p.audio())
        {
            info.codec = symphonia::default::get_codecs()
                .get_audio_decoder(p.codec)
                .map(|d| d.codec.info.short_name.to_owned());
            info.sample_rate = p.sample_rate;
            info.bits = p.bits_per_sample;
            info.channels = p
                .channels
                .as_ref()
                .and_then(|c| u16::try_from(c.count()).ok());
            if let (Some(n), Some(r)) = (track.num_frames.filter(|n| *n > 0), p.sample_rate)
                && r > 0
            {
                info.duration_ms = Some(n.saturating_mul(1000) / u64::from(r));
            }
        }
        let mut m = format.metadata();
        let mut front = false;
        loop {
            if let Some(rev) = m.current() {
                push_unique(&mut info.tag_formats, rev.info.long_name);
                let tracks = rev.per_track.iter().flat_map(|t| t.metadata.tags.iter());
                for t in rev.media.tags.iter().chain(tracks) {
                    take(&mut info, t);
                }
                let pics = rev.per_track.iter().flat_map(|t| t.metadata.visuals.iter());
                for v in rev.media.visuals.iter().chain(pics) {
                    take_cover(&mut info, &mut front, v);
                }
            }
            if m.pop().is_none() {
                break;
            }
        }
        info
    }))
    .unwrap_or_default()
}
