//! 一首歌的歌詞：找、讀、建顯示時間軸、這首記住的設定，以及 `[overlay]` 的幾個鍵與樣式包（和視窗無關的部分）。
//!
//! 從 `players.rs` 抽出來（Android 的浮動歌詞：`:overlay` 行程和 PC 的桌面歌詞共用同一套找歌詞與建時間軸，
//! 兩邊的行為一定一致）。規則照 Qt 版 `apps/karastella_lyrics/app.py`、`finder.py`。

// 有幾個只有電腦版用（例：每秒重找歌詞）
#![cfg_attr(target_os = "android", allow(dead_code))]

use karastella_core::bridge::PlayState;
use karastella_core::diag::Severity;
use karastella_core::display::Display;
use karastella_core::settings::Layer;
use karastella_view::follow::State;
use karastella_view::shown::{Shown, hint_texts};

/// 讀好的一份歌詞。
#[derive(Clone)]
pub struct Loaded {
    pub display: Display,
    /// 讀檔的問題數（錯誤與警告，不含編碼的提示；Qt 版 `finder._problems`）
    pub problems: usize,
    /// 這首記住的還原有幾項對不回來
    pub unmatched: usize,
    /// 超出曲長的時間：（最早的那一個, 有幾行）；只寫進記錄檔（lyrics-ui §5）
    pub beyond: Option<(i64, usize)>,
    /// 「改選歌詞…」記住的那一份不見了，照搜尋順序另外找的
    pub chosen_missing: bool,
}

/// 找不到或讀不了：代碼（`overlay.lyrics_not_found`、`format.*`、`limit.*`…）與記錄用的細節。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: String,
    pub detail: String,
    /// 句子裡要填的（擴充外掛的名稱、原因；診斷的 args）
    pub args: std::collections::BTreeMap<String, karastella_core::diag::ArgValue>,
    /// 「改選歌詞…」記住的那一份不見了，照搜尋順序也沒有找到能讀的
    pub chosen_missing: bool,
}

impl Failure {
    fn new(code: &str, detail: impl Into<String>) -> Failure {
        Failure {
            code: code.into(),
            detail: detail.into(),
            args: std::collections::BTreeMap::new(),
            chosen_missing: false,
        }
    }

    #[must_use]
    pub fn not_found(&self) -> bool {
        self.code == "overlay.lyrics_not_found"
    }

    /// 給人看的原因（Qt 版 `_failure_text`）。
    #[must_use]
    pub fn text(&self) -> String {
        let t = |s: &str| crate::tc("Lyrics", "", s);
        match self.code.as_str() {
            "overlay.lyrics_not_found" => t("找不到歌詞"),
            "format.plugin_required" => {
                t("需要擴充外掛才能讀取：請至 Studio 的「工具 ▸ 擴充外掛…」設定")
            }
            "format.unknown" => t("無法辨識歌詞檔的格式"),
            // 兩種分開寫，帶外掛的名稱與原因（lyrics-ui §5 表後）
            c @ ("plugin.invalid_output" | "plugin.read_failed") => {
                crate::codes::code_text(c, &self.args)
            }
            "limit.timeout" => t("解析逾時"),
            c if c.starts_with("limit.") => t("歌詞檔超過上限"),
            _ => t("無法讀取歌詞檔"),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}：{}", self.code, self.detail)
    }
}

/// 讀歌詞超過時間上限時，同一首最多再試幾次（PV-573）。
const SLOW_RETRIES: u32 = 3;

/// 這次讀不了是超過時間上限（多半是裝置正忙），還可以再試嗎；可以就把次數加一。
pub(crate) fn try_again(r: &Result<Loaded, Failure>, tries: &mut u32) -> bool {
    let slow = *tries < SLOW_RETRIES && matches!(r, Err(w) if w.code == "limit.timeout");
    *tries += u32::from(slow);
    slow
}

/// 找到、讀好的：歌詞、指紋與是哪個候選。
pub(crate) type Found = (Loaded, u64, karastella_core::discovery::Candidate);

/// 讀一首歌的歌詞並建顯示時間軸；找不到或讀不了時 Err。
pub(crate) fn lyrics_for(
    song: &karastella_core::discovery::Song,
    duration_ms: Option<u64>,
    layer: Option<&Layer>,
    found: (
        &karastella_core::discovery::Options,
        &karastella_core::discovery::Index,
    ),
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
) -> Result<Found, Failure> {
    // 「改選歌詞…」記住的那一份優先（和 Qt 版共用 records/audio.json 的同一筆）
    let chosen = chosen_of(cfg, song);
    let gone = chosen.as_ref().is_some_and(crate::song::Chosen::missing);
    let marked = |mut why: Failure| {
        why.chosen_missing = gone;
        why
    };
    let f = crate::song::find_song_why(song, found.0, found.1, chosen.as_ref()).map_err(|why| {
        marked(match why {
            // 有歌詞檔、但讀不了（超過上限、沒有權限）：和「找不到」分開
            Some(code) => Failure::new(&code, "a lyrics file was found but could not be read"),
            None => Failure::new(
                "overlay.lyrics_not_found",
                format!(
                    "no lyrics found (searched: {})",
                    crate::song::searched(found.0)
                ),
            ),
        })
    })?;
    crate::say!("歌詞：{}", f.from);
    let sig = signature(&f);
    let mut loaded = build(&f, song, duration_ms, layer, cfg).map_err(marked)?;
    loaded.chosen_missing = gone;
    Ok((loaded, sig, f.candidate))
}

/// 背景讀歌詞的工作：換曲／停止後再播放／設定改了＝讀這首；每秒重找＝內容或來源變了才重建。
#[derive(Clone, Copy, Debug)]
pub(crate) enum LyricsJob {
    /// `flash`：找不到時閃「找不到歌詞」（換曲時）
    Load { flash: bool },
    /// `old`：目前這一份的指紋
    Check { old: Option<u64> },
}

/// 背景讀完的結果。
pub(crate) enum Got {
    Loaded(Result<Found, Failure>),
    /// 有變：（新的指紋, 重建的結果）；沒找到或沒變時 None
    Checked(
        Option<(
            u64,
            Result<Loaded, Failure>,
            karastella_core::discovery::Candidate,
        )>,
    ),
}

pub(crate) type LyricsDone = (u64, LyricsJob, Got);

/// 在背景執行緒做一件讀歌詞的工作，做完把（序號, 工作, 結果）送回畫面執行緒。設定資料夾在那條執行緒自己開
/// （開歌詞時讀「這首記住的設定」）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_lyrics(
    tx: std::sync::mpsc::Sender<LyricsDone>,
    seq: u64,
    job: LyricsJob,
    song: karastella_core::discovery::Song,
    duration_ms: Option<u64>,
    layer: Option<Layer>,
    dopts: karastella_core::discovery::Options,
    index: crate::lyric_index::IndexFrom,
    cfg: Option<std::path::PathBuf>,
) {
    std::thread::spawn(move || {
        let index = index.get(&dopts);
        let cd = cfg.and_then(|p| karastella_core::sandbox::ConfigDir::open(&p, false).ok());
        let got = match job {
            LyricsJob::Load { .. } => Got::Loaded(lyrics_for(
                &song,
                duration_ms,
                layer.as_ref(),
                (&dopts, &index),
                cd.as_ref(),
            )),
            LyricsJob::Check { old } => {
                let chosen = chosen_of(cd.as_ref(), &song);
                Got::Checked(
                    crate::song::find_song_with(&song, &dopts, &index, chosen.as_ref()).and_then(
                        |f| {
                            let s = signature(&f);
                            (Some(s) != old).then(|| {
                                let mut r =
                                    build(&f, &song, duration_ms, layer.as_ref(), cd.as_ref());
                                if let Ok(l) = &mut r {
                                    l.chosen_missing =
                                        chosen.as_ref().is_some_and(crate::song::Chosen::missing);
                                }
                                (s, r, f.candidate.clone())
                            })
                        },
                    ),
                )
            }
        };
        let _ = tx.send((seq, job, got));
    });
}

/// 找到的歌詞的指紋（從哪裡來＋內容）：重找時用來判斷改了沒。
pub(crate) fn signature(f: &crate::song::Found) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    f.from.hash(&mut h);
    f.bytes.hash(&mut h);
    h.finish()
}

/// 讀好的歌詞建顯示時間軸。開檔和 Qt 版的 `Session.open` 走同一條路（核心的 `open_lyrics_with`）：偵測、讀檔、
/// 讀完之後的辨識（自動分軌：同一個時間的假名行、翻譯行認成讀音與翻譯，照設定的 `[recognize]`）、這首記住的設定
/// （設定資料夾的 records/lyrics.json）。外掛格式照 [`crate::ext`]。
pub fn build(
    f: &crate::song::Found,
    song: &karastella_core::discovery::Song,
    duration_ms: Option<u64>,
    layer: Option<&Layer>,
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
) -> Result<Loaded, Failure> {
    use karastella_core::edit::open::{OpenFailure, OpenRequest, open_lyrics_with};
    use karastella_core::edit::songrecord::SongRecord;
    use karastella_core::settings::files::{RecordKind, load_records};
    let title = song.title.as_deref().unwrap_or("");
    let artist = song.artist.as_deref().unwrap_or("");
    let settings =
        karastella_core::settings::Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    let records = cfg.map(|d| load_records(d, RecordKind::Lyrics));
    let lookup = |key: &serde_json::Map<String, serde_json::Value>| {
        records
            .as_ref()
            .and_then(|r| r.get(key))
            .and_then(|e| SongRecord::from_value(&e.value))
    };
    let req = OpenRequest {
        bytes: f.bytes.clone(),
        file_name: std::path::Path::new(&f.from)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()),
        ext: f.ext.clone(),
        ..OpenRequest::default()
    };
    let session =
        match crate::ext::with_host(|host| open_lyrics_with(host, &settings, &req, &lookup)) {
            Ok(o) => {
                // 和 Qt 版一樣建成工作階段：這首記住的「還原過的辨識」與間奏標記由核心套上
                let s = karastella_core::edit::session::Session::from_opened(o, f.bytes.clone());
                // 分軌的結果（診斷用）：例「主歌詞 75 行、翻譯 75 行」
                let tracks: Vec<String> = s
                    .document()
                    .tracks
                    .iter()
                    .map(|t| {
                        let ruby = t
                            .lines
                            .iter()
                            .filter(|l| l.words.iter().any(|w| !w.readings.is_empty()))
                            .count();
                        format!("{:?} {} 行（有讀音 {ruby} 行）", t.role, t.lines.len())
                    })
                    .collect();
                crate::say!("分軌：{}", tracks.join("、"));
                s
            }
            Err(OpenFailure::Unknown(ds)) => {
                let plugin = ds.iter().any(|d| d.code == "format.plugin_required");
                return Err(Failure::new(
                    if plugin {
                        "format.plugin_required"
                    } else {
                        "format.unknown"
                    },
                    f.from.clone(),
                ));
            }
            Err(OpenFailure::Read(e)) => {
                return Err(Failure {
                    args: e.args,
                    ..Failure::new(&e.code, e.message)
                });
            }
            Err(OpenFailure::Unavailable { format, .. }) => {
                return Err(Failure::new("format.plugin_required", format));
            }
        };
    let doc = session.document();
    let interlude = session.song_interlude();
    let mut shown = Shown::from_settings(layer);
    if crate::contrast_on(layer) {
        shown.singers.style = shown.singers.style.without_colors();
    }
    let hints = hint_texts(shown.hint, &shown.hint_text, title, artist, &|s: &str| {
        crate::tc("InterludeHint", "", s)
    });
    let dur = duration_ms.and_then(|d| i64::try_from(d).ok());
    let (cjk, gap) = song_prefs(cfg, song);
    let song_cjk = cjk_of(&cjk);
    // 門檻：桌面歌詞這邊依音檔記的 → Studio 依歌詞檔記的 → 設定
    let mut opts = shown.options(
        doc,
        dur,
        song_cjk,
        gap.or(interlude.gap_ms),
        hints,
        interlude.marks.clone(),
    );
    if let Some(o) = opts.singers.as_mut() {
        o.by_list = session.singers_by_list();
    }
    let d = Display::build(doc, &opts);
    crate::note_singers_marked(d.singers_marked);
    crate::note_translation_tracks(doc);
    Ok(Loaded {
        problems: session
            .read_diagnostics()
            .iter()
            .filter(|x| {
                matches!(x.severity, Severity::Error | Severity::Warning)
                    && !x.code.starts_with("text.encoding_")
            })
            .count(),
        unmatched: session.record_report().map_or(0, |r| r.unmatched),
        beyond: dur.and_then(|d| karastella_core::timecheck::beyond_audio(doc, d)),
        chosen_missing: false,
        display: d,
    })
}

/// 「這首的間奏門檻 ▸」的選項（Qt 版 `SONG_GAPS`）：（指令 ID 的尾巴, 毫秒；None＝照設定, 字）。
pub const SONG_GAPS: [(&str, Option<i64>, &str); 7] = [
    ("default", None, "依設定(&D)"),
    ("3", Some(3000), "3 秒(&3)"),
    ("5", Some(5000), "5 秒(&5)"),
    ("8", Some(8000), "8 秒(&8)"),
    ("10", Some(10000), "10 秒(&0)"),
    ("15", Some(15000), "15 秒(&L)"),
    ("20", Some(20000), "20 秒(&2)"),
];

/// 「這首的漢字當作 ▸」的選項：（指令 ID 的尾巴, 記錄裡的值, 字）。
pub const SONG_CJKS: [(&str, &str, &str); 4] = [
    ("auto", "auto", "自動(&A)"),
    ("ja", "ja", "日文(&J)"),
    ("zhHant", "zh-Hant", "中文（繁）(&T)"),
    ("zhHans", "zh-Hans", "中文（簡）(&S)"),
];

/// 「漢字當作」的設定值 → 照哪一種漢字（`auto` 是 None：自己判斷）。
pub(crate) fn cjk_of(v: &str) -> Option<karastella_core::fontrun::Cjk> {
    use karastella_core::fontrun::Cjk;
    match v {
        "ja" => Some(Cjk::Ja),
        "zh-Hant" => Some(Cjk::ZhHant),
        "zh-Hans" => Some(Cjk::ZhHans),
        _ => None,
    }
}

/// 這首記住的「漢字當作」（`auto`、`ja`、`zh-Hant`、`zh-Hans`）與「間奏門檻」（毫秒；None＝照設定）：
/// 設定資料夾的 records/audio.json，鍵照 [`karastella_core::discovery::audio_record_key`]（和 Qt 版同一筆）。
pub(crate) fn song_prefs(
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
    song: &karastella_core::discovery::Song,
) -> (String, Option<i64>) {
    let rec = cfg.and_then(|d| song_record(d, song));
    let cjk = rec
        .as_ref()
        .and_then(|r| r.get("cjk"))
        .and_then(serde_json::Value::as_str)
        .filter(|v| matches!(*v, "ja" | "zh-Hant" | "zh-Hans"))
        .unwrap_or("auto")
        .to_string();
    let gap = rec
        .as_ref()
        .and_then(|r| r.get("interlude_gap_ms"))
        .and_then(serde_json::Value::as_i64);
    (cjk, gap)
}

/// 這首「改選歌詞…」記住的那一份（沒有時 None）。
pub(crate) fn chosen_of(
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
    song: &karastella_core::discovery::Song,
) -> Option<crate::song::Chosen> {
    let chosen = cfg
        .and_then(|d| song_record(d, song))
        .and_then(|r| crate::song::Chosen::from_record(&r));
    #[cfg(target_os = "android")]
    let chosen = chosen.and_then(in_shared);
    chosen
}

/// 記的是共用歌詞資料夾改名以前的位置：換成現在的（shared_lyrics）。正在改名時當成沒有記，改完會重新載入。
#[cfg(target_os = "android")]
fn in_shared(mut c: crate::song::Chosen) -> Option<crate::song::Chosen> {
    use crate::shared_lyrics::{NEW, OLD, SHARED};
    if let Some(p) = c.path.take() {
        c.path = Some(SHARED.now_at(&p, OLD, NEW)?);
    }
    Some(c)
}

/// 同 [`chosen_of`]，照已經讀進來的紀錄找：一批歌共用一份，不必一首讀一次檔。
#[cfg(all(target_os = "android", feature = "app-next"))]
pub(crate) fn chosen_in(
    records: &karastella_core::settings::files::Records,
    song: &karastella_core::discovery::Song,
) -> Option<crate::song::Chosen> {
    records
        .get(&karastella_core::discovery::audio_record_key(song))
        .and_then(|r| crate::song::Chosen::from_record(&r.value))
        .and_then(in_shared)
}

/// 紀錄的鍵（[`karastella_core::discovery::audio_record_key`]）。
#[cfg(feature = "app-next")]
type RecordKey = serde_json::Map<String, serde_json::Value>;

/// 改選過歌詞的歌：（一共改選過幾次, 每首最後一次是第幾次）。清單在背景一批一批算同步程度，算到一半改選了某一首時，
/// 照舊的選擇算好的結果不能蓋掉它。
#[cfg(feature = "app-next")]
static CHOICES: std::sync::Mutex<(u64, Vec<(RecordKey, u64)>)> =
    std::sync::Mutex::new((0, Vec::new()));

/// 到現在改選過幾次（算一批之前記下來，給 [`chosen_since`]）。
#[cfg(feature = "app-next")]
pub(crate) fn choices() -> u64 {
    CHOICES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .0
}

/// `at`（[`choices`]）之後，這個音檔改選過歌詞嗎。
#[cfg(feature = "app-next")]
pub(crate) fn chosen_since(audio: &std::path::Path, at: u64) -> bool {
    let song = karastella_core::discovery::Song {
        path: Some(audio.to_string_lossy().into_owned()),
        ..karastella_core::discovery::Song::default()
    };
    let key = karastella_core::discovery::audio_record_key(&song);
    CHOICES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .1
        .iter()
        .any(|(k, n)| *n > at && *k == key)
}

/// 這首（紀錄的鍵）剛改選了歌詞。
#[cfg(all(feature = "app-next", any(target_os = "android", test)))]
fn choice_made(key: RecordKey) {
    let mut g = CHOICES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    g.0 += 1;
    let n = g.0;
    g.1.retain(|(k, _)| *k != key);
    g.1.push((key, n));
}

/// 記住這首用哪一份歌詞（「改選歌詞…」的那一筆；和 Qt 版 `remember_choice` 同一個寫法）。寫不了回原因。
#[cfg(target_os = "android")]
pub(crate) fn remember_lyrics(
    cd: &karastella_core::sandbox::ConfigDir,
    song: &karastella_core::discovery::Song,
    chosen: &crate::song::Chosen,
) -> Result<(), String> {
    use karastella_core::settings::files::{RecordKind, put_record};
    let key = karastella_core::discovery::audio_record_key(song);
    let mut rec = song_record(cd, song).unwrap_or_default();
    let new = chosen.to_json();
    if rec.get("lyrics") == Some(&new) {
        return Ok(());
    }
    rec.insert("lyrics".into(), new);
    let now = std::time::SystemTime::now();
    put_record(cd, RecordKind::Audio, key.clone(), rec, now).map_err(|e| format!("{e:?}"))?;
    #[cfg(feature = "app-next")]
    choice_made(key);
    Ok(())
}

/// 這首在 records/audio.json 的那一筆（沒有時 None）。
pub(crate) fn song_record(
    cfg: &karastella_core::sandbox::ConfigDir,
    song: &karastella_core::discovery::Song,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    use karastella_core::settings::files::{RecordKind, load_records};
    let key = karastella_core::discovery::audio_record_key(song);
    load_records(cfg, RecordKind::Audio)
        .get(&key)
        .map(|e| e.value.clone())
}

/// 記住這首的「漢字當作」與「間奏門檻」（`None`＝那一項不動；門檻的 `Some(None)`＝照設定）。寫不了回 false。
#[cfg(target_os = "android")]
pub(crate) fn write_song_prefs(
    cd: &karastella_core::sandbox::ConfigDir,
    song: &karastella_core::discovery::Song,
    cjk: Option<&str>,
    gap: Option<Option<i64>>,
) -> bool {
    use karastella_core::settings::files::{RecordKind, put_record};
    let key = karastella_core::discovery::audio_record_key(song);
    let mut rec = song_record(cd, song).unwrap_or_default();
    if let Some(v) = cjk {
        rec.insert("cjk".into(), v.into());
    }
    match gap {
        Some(Some(ms)) => {
            rec.insert("interlude_gap_ms".into(), ms.into());
        }
        Some(None) => {
            rec.remove("interlude_gap_ms");
        }
        None => {}
    }
    let now = std::time::SystemTime::now();
    match put_record(cd, RecordKind::Audio, key, rec, now) {
        Ok(()) => true,
        Err(e) => {
            crate::say!("這首的設定記不住（{e:?}）");
            false
        }
    }
}

/// 記住（`Some`）或忘掉（`None`）這首的微調（這首記住的設定 `nudge_ms`，依音檔）。寫不了回 false。
pub(crate) fn write_song_nudge(
    cd: &karastella_core::sandbox::ConfigDir,
    song: &karastella_core::discovery::Song,
    value: Option<i64>,
) -> bool {
    use karastella_core::settings::files::{RecordKind, put_record};
    let key = karastella_core::discovery::audio_record_key(song);
    let mut rec = song_record(cd, song).unwrap_or_default();
    match value {
        Some(v) => {
            rec.insert("nudge_ms".into(), v.into());
        }
        None => {
            rec.remove("nudge_ms");
        }
    }
    match put_record(
        cd,
        RecordKind::Audio,
        key,
        rec,
        std::time::SystemTime::now(),
    ) {
        Ok(()) => true,
        Err(e) => {
            println!("這首的微調記不住（{e:?}）");
            false
        }
    }
}

pub(crate) fn state_of(s: PlayState) -> State {
    match s {
        PlayState::Play => State::Play,
        PlayState::Pause => State::Pause,
        PlayState::Stop => State::Stop,
    }
}

/// `[overlay]` 底下一個字串鍵。
pub(crate) fn overlay_str(layer: Option<&Layer>, key: &str) -> Option<String> {
    match layer?.get(&["overlay"])? {
        karastella_core::settings::Value::Table(t) => match t.get(key)? {
            karastella_core::settings::Value::Str(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// `[overlay]` 底下一個整數鍵。
pub(crate) fn overlay_int(layer: Option<&Layer>, key: &str) -> Option<i64> {
    match layer?.get(&["overlay"])? {
        karastella_core::settings::Value::Table(t) => match t.get(key)? {
            karastella_core::settings::Value::Int(i) => Some(*i),
            _ => None,
        },
        _ => None,
    }
}

/// `[overlay]` 底下一個布林鍵。
pub(crate) fn overlay_bool(layer: Option<&Layer>, key: &str) -> Option<bool> {
    match layer?.get(&["overlay"])? {
        karastella_core::settings::Value::Table(t) => match t.get(key)? {
            karastella_core::settings::Value::Bool(b) => Some(*b),
            _ => None,
        },
        _ => None,
    }
}

/// `[overlay] source`：`auto`（或沒寫）＝None；其他＝那個播放器的 `hello.player`。
pub(crate) fn pinned_source(layer: Option<&Layer>) -> Option<String> {
    match layer?.get(&["overlay"])? {
        karastella_core::settings::Value::Table(t) => match t.get("source")? {
            karastella_core::settings::Value::Str(s) if s != "auto" => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 讀設定檔的內容（壞檔照內建，診斷印出來）。
pub(crate) fn parse_config(bytes: &[u8]) -> Layer {
    let loaded = karastella_core::settings::parse_global(bytes);
    for d in &loaded.diagnostics {
        crate::say!("設定檔：{} {}", d.code, d.message);
    }
    loaded.layer
}

/// 照代號載入樣式包（設定的 `[overlay] skin`）；找不到、驗證不過時印出原因、回 None（照內建預設；Qt 版同樣不改寫設定）。
/// 樣式包用不了的（代碼, 樣式包的代號, 細節）：桌面歌詞的主迴圈拿去記錄、通知一次。
pub(crate) static SKIN_PROBLEMS: std::sync::Mutex<Vec<(&'static str, String, String)>> =
    std::sync::Mutex::new(Vec::new());

fn skin_problem(code: &'static str, id: &str, detail: &str) {
    if let Ok(mut v) = SKIN_PROBLEMS.lock() {
        v.push((code, id.to_string(), detail.to_string()));
    }
}

pub(crate) fn load_skin_id(
    id: &str,
    layer: Option<&Layer>,
) -> Option<karastella_core::settings::Value> {
    let Some(dir) = crate::skin_dir(id, layer) else {
        crate::say!("樣式包：找不到 {id}，照內建預設");
        skin_problem("skin.not_found", id, "");
        return None;
    };
    match crate::load_skin(&dir) {
        Ok(o) => Some(o),
        Err(e) => {
            crate::say!("{e}；照內建預設");
            skin_problem("skin.rejected", id, &e);
            None
        }
    }
}

#[cfg(all(test, feature = "app-next"))]
mod tests {
    use super::*;

    /// 算到一半改選了某一首：之前開始的那一批不能寫那一首，別首與之後開始的照寫。
    #[test]
    fn a_song_chosen_again_is_newer_than_the_batch() {
        let (a, b) = (
            std::path::Path::new("D:/songs/a.flac"),
            std::path::Path::new("D:/songs/b.flac"),
        );
        let key = |p: &std::path::Path| {
            karastella_core::discovery::audio_record_key(&karastella_core::discovery::Song {
                path: Some(p.to_string_lossy().into_owned()),
                ..karastella_core::discovery::Song::default()
            })
        };
        let before = choices();
        assert!(!chosen_since(a, before));
        choice_made(key(a));
        assert!(chosen_since(a, before) && !chosen_since(b, before));
        assert!(!chosen_since(a, choices()));
        choice_made(key(a));
        assert!(chosen_since(a, before + 1));
    }
}
