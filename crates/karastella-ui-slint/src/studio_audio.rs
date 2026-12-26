//! Studio Rust 版的音檔與播放（studio-ui §1.5；Qt 版 `transport.py`）。
//! - 載入（讀檔經沙箱的 `read_any`、雜湊、解碼、轉成裝置的取樣率）照 Python 綁定 `AudioLoad.run` 的同一條路，
//!   上限也一樣（音檔 2 GiB、解出來的取樣 2 GiB）；有進度、可以取消，在背景執行緒跑。
//! - 播放器是 `karastella-audio` 的（時鐘在 Rust）。
//!
//! 輸出裝置照設定的 `[audio] output_device`（沒選＝系統預設）；速度、循環、點擊音、波形與延遲校正由 `studio_app.rs` 接。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use karastella_audio::decode::{decode_at, decode_with};
use karastella_audio::{
    Command, DecodeError, MAX_RESAMPLED, Pcm, Player, output_format, resample, resampled_len,
};
use karastella_core::diag::ArgValue;
use karastella_core::edit::session::Session;
use karastella_core::project::audio::sha256_hex;
use karastella_core::sandbox::{ReadFailure, read_any};

/// 音檔的大小上限（和 Python 綁定相同）。
pub(crate) const MAX_FILE_BYTES: u64 = 2 << 30;
/// 解出來的取樣數上限（f32 個數；＝2 GiB）。
const MAX_PCM_SAMPLES: usize = 1 << 29;
/// 時鐘的錨點保留多久（tech-stack §2）。
const KEEP: Duration = Duration::from_secs(10);

/// 系統預設輸出裝置的 id（延遲校正量照它記；karastella-audio 的裝置 id，和 Qt 版 Studio 同一套）。
/// Android 的 AAudio 不給預設裝置的 id：改問系統目前大概走哪一種輸出（藍牙、USB、有線、喇叭；PV-155）；
/// 都認不出時用 `default`。平板的打點畫面與 Studio 共用。
#[must_use]
pub fn default_device_id() -> Option<String> {
    #[cfg(target_os = "android")]
    if let Some(r) = crate::intent::output_route() {
        return Some(r);
    }
    karastella_audio::player::devices()
        .ok()
        .and_then(|v| v.into_iter().find(|d| d.is_default).map(|d| d.id))
        .or_else(|| Some("default".to_string()))
}

/// 設定裡選的輸出裝置（`[audio] output_device`；沒選＝跟著系統預設）。
#[must_use]
pub fn chosen_device(layer: Option<&karastella_core::settings::Layer>) -> Option<String> {
    match layer?.get(&["audio", "output_device"]) {
        Some(karastella_core::settings::Value::Str(d)) if !d.is_empty() => Some(d.clone()),
        _ => None,
    }
}

/// 「播放 ▸ 輸出裝置 ▸」的一項：（裝置 id；系統預設是 `None`, 選單上的字）。
pub type DeviceItem = (Option<String>, String);

/// 目前的輸出裝置。
#[derive(Clone, Debug, Default)]
pub struct Devices {
    /// 「播放 ▸ 輸出裝置 ▸」的內容
    pub items: Vec<DeviceItem>,
    /// 系統預設是哪一個（裝置 id）
    pub default: Option<String>,
}

impl Devices {
    /// 問系統（Qt 版 transport.py 的 `_fill_devices`）：第一項是「系統預設」，再來是每一個裝置；裝置名稱的 `&` 寫成 `&&`。
    /// 會花一點時間、驅動卡住時可能很久，一律在背景叫。
    #[must_use]
    pub fn ask() -> Devices {
        let t = |s: &str| crate::tc("Transport", "", s);
        let mut out = Devices {
            items: vec![(None, t("系統預設"))],
            default: None,
        };
        for d in karastella_audio::player::devices().unwrap_or_default() {
            let name = if d.name.is_empty() { &d.id } else { &d.name };
            let mut text = name.replace('&', "&&");
            if d.is_default {
                text = t("{0}（系統預設）").replace("{0}", &text);
                out.default = Some(d.id.clone());
            }
            out.items.push((Some(d.id), text));
        }
        out
    }
}

/// 拖曳時試聽多長（毫秒；Qt 版 `AUDITION_MS`）。
pub const AUDITION_MS: f64 = 160.0;
/// 拖曳中至少隔多久才換一段（毫秒）。
pub const AUDITION_EVERY_MS: u128 = 80;

/// 路徑的檔名（畫面用）。
#[must_use]
pub fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 「無法開啟輸出裝置…」：`why` 是 `audio.output_failed` 的 `reason`（[`Transport::open`]）。
#[must_use]
pub fn output_failed_text(why: &str) -> String {
    let mut args = std::collections::BTreeMap::new();
    args.insert("reason".to_string(), ArgValue::Str(why.to_string()));
    crate::codes::code_text("audio.output_failed", &args)
}

/// 長度差這麼多毫秒以內算一樣長（Qt 版 `SAME_LENGTH_MS`）。
const SAME_LENGTH_MS: u64 = 5;
/// 超出新曲長的行最多列幾行（其餘寫「另有 n 行」）。
const BEYOND_LIST: usize = 10;

/// 音檔和專案記的不同時要說的話（dialogs §3；Qt 版 `confirm_mismatch`）：一樣長時可能是重新編碼，不一樣長時列出
/// 超出新曲長的行；最後問要不要仍然綁定。
#[must_use]
pub fn mismatch_text(s: &Session, path: &Path, actual_ms: u64) -> String {
    let t = |x: &str| crate::tc("Transport", "", x);
    let ms = |x: u64| ArgValue::Int(i64::try_from(x).unwrap_or(i64::MAX));
    let mut args = std::collections::BTreeMap::new();
    args.insert(
        "path".to_string(),
        ArgValue::Str(path.to_string_lossy().into_owned()),
    );
    let expected = s.audio().and_then(|a| a.duration_ms);
    let (code, info) = match expected.filter(|e| e.abs_diff(actual_ms) > SAME_LENGTH_MS) {
        None => (
            "audio.hash_mismatch",
            t("可能是重新編碼（時間可能相差數十毫秒），或是不同版本（可能完全無法對應）。"),
        ),
        Some(e) => {
            args.insert("expected".to_string(), ms(e));
            args.insert("actual".to_string(), ms(actual_ms));
            let mut info = t("長度不同：時間可能不一致。");
            let beyond = times_beyond(s, i64::try_from(actual_ms).unwrap_or(i64::MAX));
            if !beyond.is_empty() {
                info = format!("{info}\n{}\n{}", t("超出新曲長的時間："), beyond.join("\n"));
            }
            ("audio.length_mismatch", info)
        }
    };
    format!("{}\n\n{info}", crate::codes::code_text(code, &args))
}

/// 有時間超出 `limit` 的行（「第 n 行：時間」）；最多列 [`BEYOND_LIST`] 行，其餘寫「另有 n 行」。
/// 歌詞有沒有任何時間（全都沒有時，換音檔不必比對）。
#[must_use]
pub fn has_times(s: &Session) -> bool {
    !times_beyond(s, -1).is_empty()
}

fn times_beyond(s: &Session, limit: i64) -> Vec<String> {
    let mut out = Vec::new();
    let mut more = 0i64;
    for r in 0..s.row_count() {
        let Some(row) = s.row_view(r) else { continue };
        let last = [row.head, row.end]
            .into_iter()
            .chain(row.units.iter().map(|u| u.start))
            .flatten()
            .max();
        let Some(last) = last.filter(|x| *x > limit) else {
            continue;
        };
        if out.len() >= BEYOND_LIST {
            more += 1;
            continue;
        }
        let no = row.number.to_string();
        let place = match &row.label {
            None => crate::tc("Editing", "", "第 {0} 行").replace("{0}", &no),
            Some(l) => crate::tc("LyricsTable", "", "〈{0}〉 #{1}")
                .replace("{1}", &no)
                .replace("{0}", &crate::studio_table::track_name(l)),
        };
        out.push(
            crate::tc("Transport", "", "{0}：{1}")
                .replace("{1}", &crate::studio_table::time_text(last))
                .replace("{0}", &place),
        );
    }
    if more > 0 {
        out.push(crate::tn("Transport", "另有 %n 行", more));
    }
    out
}

/// 設定裡這個裝置記著的延遲校正量（毫秒；`[audio] calibration`，和 Qt 版 Studio 同一個鍵）。
#[must_use]
pub fn stored_calibration(
    layer: Option<&karastella_core::settings::Layer>,
    device: &str,
) -> Option<f64> {
    use karastella_core::settings::Value;
    let Some(Value::List(entries)) = layer?.get(&["audio", "calibration"]) else {
        return None;
    };
    entries.iter().find_map(|e| {
        let Value::Table(t) = e else {
            return None;
        };
        if !matches!(t.get("device"), Some(Value::Str(d)) if d == device) {
            return None;
        }
        match t.get("offset_ms") {
            Some(Value::Float(f)) => Some(*f),
            Some(Value::Int(i)) => Some(*i as f64),
            _ => None,
        }
    })
}

/// 音訊的檔案類型（Qt 版 `AUDIO_PATTERNS`）與「載入音訊」對話框的位置 id（`AUDIO_GUID`）。
pub const AUDIO_PATTERNS: [&str; 8] = [
    "*.wav", "*.flac", "*.mp3", "*.m4a", "*.mp4", "*.aac", "*.ogg", "*.oga",
];
pub const AUDIO_GUID: u128 = 0x6B6F746F_6E6F_6861_0005_000000000001;

/// 解好的音檔。
pub struct Loaded {
    pub path: PathBuf,
    pub sha256: String,
    pub duration_ms: u64,
    /// 原始的取樣率（Hz）
    pub rate: u32,
    /// 壞掉、略過的片段數（那裡是靜音）
    pub skipped_packets: u64,
    /// 已經轉成裝置取樣率的
    pub ready: Pcm,
    /// 時間軸的波形（峰值金字塔；載入時在背景執行緒建好）
    pub peaks: std::sync::Arc<karastella_audio::peaks::Peaks>,
}

/// 載入的進度與取消（主執行緒看進度、可以取消；背景執行緒跑 [`load`]）。
#[derive(Default)]
pub struct Job {
    /// f64 的位元；負的＝不知道
    progress: AtomicU64,
    cancel: AtomicBool,
}

impl Job {
    #[must_use]
    pub fn progress(&self) -> Option<f64> {
        let v = f64::from_bits(self.progress.load(Ordering::Relaxed));
        (v >= 0.0).then_some(v)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    fn set(&self, v: f64) {
        self.progress.store(v.to_bits(), Ordering::Relaxed);
    }
    fn go(&self) -> bool {
        !self.cancel.load(Ordering::Relaxed)
    }
}

/// 載入失敗：（代碼, 給人看的細節）。取消時代碼是 `cancelled`。
pub type LoadError = (String, String);

/// 嵌入會讓專案檔大多少（位元組）：已經嵌入的那一份，或找得到的音檔的大小；沒有音檔、找不到時 None。
pub fn embed_size(s: &Session, project: Option<&Path>) -> Option<u64> {
    if let Some((_, b)) = s.embedded_audio() {
        return Some(b.len() as u64);
    }
    s.audio()?
        .candidates(project)
        .iter()
        .find_map(|p| std::fs::metadata(p).ok().filter(|m| m.is_file()))
        .map(|m| m.len())
}

/// 轉成 `device`（None＝系統預設）的取樣率；選的裝置找不到時照系統預設，都沒有就照原樣（開播放器時再報錯）。
/// 取樣率不同時會花一點時間：在背景叫。
pub fn for_device(pcm: &Pcm, device: Option<&str>) -> Result<Pcm, String> {
    match device_rate(device) {
        Some(rate) if resampled_len(pcm, rate) > MAX_RESAMPLED => Err(DecodeError::TooLarge {
            limit_samples: MAX_RESAMPLED,
        }
        .to_string()),
        Some(rate) => resample(pcm, rate).map_err(|e| e.to_string()),
        None => Ok(pcm.clone()),
    }
}

/// `device`（None＝系統預設）的取樣率；選的裝置找不到時看系統預設，都沒有就 None。
fn device_rate(device: Option<&str>) -> Option<u32> {
    let got = output_format(device).or_else(|_| output_format(None));
    got.ok().map(|(rate, _)| rate)
}

/// 載入一個音檔（會阻塞；在背景執行緒呼叫）。`embedded`：專案檔裡嵌入的內容（這時 `path` 只是名稱，不讀檔）。
/// `device`：用來播的輸出裝置（先轉成它的取樣率）。
pub fn load(
    path: &Path,
    embedded: Option<&std::sync::Arc<Vec<u8>>>,
    device: Option<&str>,
    job: &Job,
) -> Result<Loaded, LoadError> {
    let cancelled = || ("cancelled".to_string(), String::new());
    let bytes = match embedded {
        Some(b) => b.as_ref().clone(),
        None => read_any(path, MAX_FILE_BYTES).map_err(|e| match e {
            ReadFailure::TooLarge { limit, .. } => {
                ("audio.too_large".into(), format!("{limit} bytes"))
            }
            ReadFailure::Io(e) => (e.code.to_string(), e.to_string()),
        })?,
    };
    if !job.go() {
        return Err(cancelled());
    }
    // 進度：雜湊佔一成、解碼九成
    let sha = sha256_hex(&bytes, &mut |p| {
        job.set(p * 0.1);
        job.go()
    })
    .ok_or_else(cancelled)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    // 邊解碼邊轉成輸出裝置的取樣率：原本取樣率的那一份不留（裝置都找不到時照原樣，開播放器時再報錯）
    let mut progress = |p: Option<f64>| {
        job.set(p.map_or(-1.0, |v| 0.1 + v * 0.9));
        job.go()
    };
    let ext = ext.as_deref();
    let decoded = match device_rate(device) {
        Some(rate) => decode_at(bytes, ext, MAX_PCM_SAMPLES, rate, &mut progress),
        None => decode_with(bytes, ext, MAX_PCM_SAMPLES, &mut progress),
    }
    .map_err(|e| match e {
        DecodeError::Cancelled => cancelled(),
        DecodeError::TooLarge { .. } => ("audio.too_large".into(), e.to_string()),
        other => ("audio.decode_failed".into(), other.to_string()),
    })?;
    if !job.go() {
        return Err(cancelled());
    }
    let ready = decoded.pcm;
    let duration_ms =
        (decoded.source_frames as f64 * 1000.0 / f64::from(decoded.source_rate)).round() as u64;
    job.set(1.0);
    Ok(Loaded {
        peaks: std::sync::Arc::new(karastella_audio::peaks::Peaks::build(&ready)),
        path: path.to_path_buf(),
        sha256: sha,
        duration_ms,
        rate: decoded.source_rate,
        skipped_packets: u64::from(decoded.skipped_packets),
        ready,
    })
}

/// 播放器（載入好的一首）。
pub struct Transport {
    player: Player,
    /// 已經轉好的取樣（輸出流被外部停掉時照它重開；共用同一份，不複製）
    ready: Pcm,
    pub duration_ms: u64,
    rate: u32,
    /// 開的是哪一個輸出裝置（系統預設的 id；校正量照它查）
    pub device: String,
    /// 這次播放從哪裡開始（毫秒）：按「停止」回到這裡（studio-ui §2.2）
    start_ms: std::cell::Cell<f64>,
    /// 剛送出的跳轉：音訊時鐘差一個輸出延遲才走到，在那之前位置照這裡回
    target: std::cell::Cell<Option<Target>>,
}

/// 剛送出的跳轉（毫秒）、送出的時刻、是不是「停止」帶的（時鐘還說在播，但接著就停了）。
#[derive(Clone, Copy)]
struct Target {
    to: f64,
    at: std::time::Instant,
    stopping: bool,
}

/// 送出跳到 `to` 的指令 `waited` 之後，時鐘的位置 `pos` 是不是已經跳到了。`speed`＝播放中的速率（停著是 None：時鐘不會
/// 往前走，剛好在目標上才算）。播放中最多只會走到「目標＋送出後過的時間」（外加一點誤差）：比它後面的是還沒跳之前的位置，
/// 往回跳一兩秒時就會這樣。過了一秒還沒到就信時鐘。
fn arrived(to: f64, pos: f64, waited: Duration, speed: Option<f64>) -> bool {
    let ahead = speed.map_or(1.0, |v| 120.0 + waited.as_secs_f64() * 1_000.0 * v);
    waited > Duration::from_secs(1) || (to - 1.0..=to + ahead).contains(&pos)
}

impl Transport {
    /// 現在開著的輸出裝置名稱（狀態列的裝置欄）。
    #[must_use]
    pub fn device_name(&self) -> String {
        self.player.current_device_name()
    }

    /// 用 `device`（None＝系統預設）播 `ready`。選的裝置找不到時改用系統預設（回的第二個值是 `true`；設定不改，
    /// 插回來時照用）。都開不了時回原因（`audio.output_failed` 的 `reason`）與細節。
    pub fn open(
        ready: &Pcm,
        duration_ms: u64,
        device: Option<&str>,
    ) -> Result<(Transport, bool), (&'static str, String)> {
        use karastella_audio::player::AudioError;
        let start = |device: Option<&str>| {
            let events = std::sync::Arc::new(karastella_audio::events::Events::new(None));
            Player::open(ready.clone(), device, KEEP, events).map(|player| Transport {
                // 取樣率和裝置不同時播放器自己轉過：照它的算
                rate: player.sample_rate(),
                player,
                ready: ready.clone(),
                duration_ms,
                device: device
                    .map(str::to_string)
                    .or_else(default_device_id)
                    .unwrap_or_default(),
                start_ms: std::cell::Cell::new(0.0),
                target: std::cell::Cell::new(None),
            })
        };
        let failed = |e: AudioError| {
            let why = match e {
                AudioError::NoOutputDevice => "no_device",
                AudioError::DeviceNotFound(_) => "device_not_found",
                _ => "backend",
            };
            (why, e.to_string())
        };
        match start(device) {
            Ok(t) => Ok((t, false)),
            Err(AudioError::DeviceNotFound(_)) if device.is_some() => {
                start(None).map(|t| (t, true)).map_err(failed)
            }
            Err(e) => Err(failed(e)),
        }
    }

    /// 輸出流被外部停掉之後（裝置拔除、串流錯誤、系統中斷；tap-flow §1.2）：用系統預設的裝置重開，
    /// 暫停在原位（Qt 版 transport.py 的 `_external_stop`）。設定裡選的裝置不改，插回來時照用。
    pub fn reopen(&self) -> Result<Transport, String> {
        let (pos, _) = self.position();
        let (t, _) = Self::open(&self.ready, self.duration_ms, None).map_err(|(_, e)| e)?;
        t.seek(pos);
        Ok(t)
    }

    /// 測試用：當作輸出流被外部停掉（裝置拔除）。
    pub fn simulate_external_stop(&self) {
        self.player
            .events()
            .simulate_stop(karastella_audio::events::StopReason::DeviceRemoved);
    }

    /// 目前的位置（毫秒）與在不在播。
    #[must_use]
    pub fn position(&self) -> (f64, bool) {
        let (pos, playing) = match self.player.position() {
            Some(p) if self.rate > 0 => (p.frame * 1000.0 / f64::from(self.rate), p.playing),
            Some(p) => (0.0, p.playing),
            None => (0.0, false),
        };
        if let Some(t) = self.target.get() {
            let speed = (playing && !t.stopping).then(|| self.speed());
            if !arrived(t.to, pos, t.at.elapsed(), speed) {
                return (t.to, playing);
            }
            self.target.set(None);
        }
        (pos, playing)
    }

    /// 目前的播放速率（1.0＝正常；慢速播放時預覽照它掃光）。
    #[must_use]
    pub fn speed(&self) -> f64 {
        self.player.position().map_or(1.0, |p| p.rate)
    }

    pub fn play(&self) {
        // 在曲尾時從頭播
        let (pos, playing) = self.position();
        let at_end = pos + 1.0 >= self.duration_ms as f64;
        if at_end {
            self.seek(0.0);
        }
        if !playing {
            self.start_ms.set(if at_end { 0.0 } else { pos });
        }
        self.starting();
        self.player.send(Command::Play);
    }

    /// 要開始播了：剛才的「停止」不算數，時鐘接著就會往前走。
    fn starting(&self) {
        self.target.set(self.target.get().map(|t| Target {
            stopping: false,
            ..t
        }));
    }

    /// 跳到 `ms` 再開始播：這次播放的起點是 `ms`（剛送出的跳轉，位置要過一會才跟上，不能從位置讀）。
    pub fn play_from(&self, ms: f64) {
        self.seek(ms);
        if !self.position().1 {
            // 直接叫播放器開始：`play` 照現在的位置判斷是不是停在曲尾，剛送出的跳轉還沒生效時會誤判成要從頭播
            self.player.send(Command::Play);
        }
        self.start_ms.set(ms.clamp(0.0, self.duration_ms as f64));
    }

    pub fn pause(&self) {
        self.player.send(Command::Pause);
    }

    /// 播放／暫停。
    pub fn toggle(&self) {
        if self.position().1 {
            self.pause();
        } else {
            self.play();
        }
    }

    /// 停止＝暫停並回到這次播放的起點（studio-ui §2.2；Qt 版 `transport.stop`）。回傳回到哪裡（毫秒）。
    pub fn stop(&self) -> f64 {
        let to = self.start_ms.get();
        self.pause();
        self.seek(to);
        self.target.set(self.target.get().map(|t| Target {
            stopping: true,
            ..t
        }));
        to
    }

    /// 一下打點聽到的是歌曲的哪一刻（tap-flow §2.2、§2.4；平板的打點畫面同一套）：播放中或寬限期限 `live_until_ns`
    /// 之內照「現在＋校正量」那一刻聽到的位置、算打點中；否則是現在的播放頭。回傳（毫秒, 算不算打點中）；播放器還沒開始時 None。
    #[must_use]
    pub fn heard_ms(&self, calibration_ns: i64, live_until_ns: Option<u64>) -> Option<(f64, bool)> {
        self.heard_at(None, calibration_ns, live_until_ns)
    }

    /// 同 [`Self::heard_ms`]，`at`：別的執行緒記下的按下時刻（遊戲手把）；None＝現在。
    #[must_use]
    pub fn heard_at(
        &self,
        at: Option<std::time::Instant>,
        calibration_ns: i64,
        live_until_ns: Option<u64>,
    ) -> Option<(f64, bool)> {
        let now = match at {
            None => self.player.now_ns(),
            Some(at) => self.player.ns_at(at),
        };
        let clock = self.player.clock();
        let h = clock.tap_heard(now, calibration_ns, live_until_ns, false);
        h.frame.map(|f| (clock.frame_to_ms(f), h.live))
    }

    /// 播放器時鐘的現在（奈秒；寬限期限用）。
    #[must_use]
    pub fn now_ns(&self) -> u64 {
        self.player.now_ns()
    }

    /// 播放器的事件（開始、暫停、曲尾、跳轉、繞回）；取一次就清掉。
    #[must_use]
    pub fn take_events(&self) -> Vec<karastella_audio::events::Event> {
        self.player.events().take()
    }

    /// 輸出流被外部停止的原因（裝置拔除、串流錯誤、系統中斷）；取一次就清掉。
    #[must_use]
    pub fn take_stopped(&self) -> Option<karastella_audio::events::StopReason> {
        self.player.events().take_stopped()
    }

    /// 循環（毫秒的 A、B；None 取消）：播到 B 繞回 A。
    pub fn set_loop(&self, span: Option<(i64, i64)>) {
        let fr = |ms: i64| (ms.max(0) as f64 * f64::from(self.rate) / 1000.0).round() as u64;
        self.player
            .send(Command::Loop(span.map(|(a, b)| (fr(a), fr(b)))));
    }

    /// 停著時試聽 `ms` 起的一小段（[`AUDITION_MS`]）：播放頭不動；播放中不做。
    pub fn audition(&self, ms: f64) {
        if self.position().1 {
            return;
        }
        let fr = |ms: f64| (ms.max(0.0) * f64::from(self.rate) / 1000.0).round() as u64;
        self.player.send(Command::Audition {
            at: fr(ms),
            frames: fr(AUDITION_MS),
        });
    }

    /// 混入點擊音（「播放 ▸ 混入點擊音」；Qt 版 `set_clicks`）：在這些位置（毫秒）各響一下；None 取消。
    pub fn set_clicks(&self, at_ms: Option<&[i64]>) {
        let at = at_ms.map(|v| {
            let mut frames: Vec<u64> = v
                .iter()
                .filter(|x| **x >= 0)
                .map(|x| (*x as f64 * f64::from(self.rate) / 1000.0).round() as u64)
                .collect();
            frames.sort_unstable();
            frames.dedup();
            std::sync::Arc::from(frames)
        });
        self.player.send(Command::Clicks(at));
    }

    /// `t_ms` 前後 `window_ms` 內最近的波形零交越（毫秒）；找不到時 None（時間軸的「吸附 ▸ 波形零交越」；Qt 版
    /// `AudioData.zero_crossing` 找的是原始取樣率的那一份，這裡是轉成裝置取樣率的那一份——不另外留一份原始的，PV-446）。
    #[must_use]
    pub fn zero_crossing(&self, t_ms: f64, window_ms: f64) -> Option<f64> {
        karastella_audio::nearest_zero_crossing(&self.ready, t_ms, window_ms)
    }

    /// 播放速率（0.25～2.0；1.0 是原速）。
    pub fn set_rate(&self, rate: f64) {
        self.player.send(Command::Rate(rate));
    }

    /// 音量（0～1 的增益）。
    pub fn set_gain(&self, gain: f32) {
        self.player.set_gain(gain);
    }

    /// 跳到某個時間（毫秒；夾在曲長之內）。停著的時候跳，之後的播放就從那裡開始。
    pub fn seek(&self, ms: f64) {
        let ms = ms.clamp(0.0, self.duration_ms as f64);
        if !self.position().1 {
            self.start_ms.set(ms);
        }
        let frame = (ms * f64::from(self.rate) / 1000.0).round() as u64;
        self.player.send(Command::Seek(frame));
        self.target.set(Some(Target {
            to: ms,
            at: std::time::Instant::now(),
            stopping: false,
        }));
    }
}

/// 音量（0～100）換成增益（Qt 版 `_gain`：平方，聽起來比較線性）；靜音是 0。
#[must_use]
pub fn gain_of(volume: u8, muted: bool) -> f32 {
    if muted {
        0.0
    } else {
        let v = f32::from(volume.min(100)) / 100.0;
        v * v
    }
}

/// 倒退／前進（，．）一次走多少（毫秒）：（設定 `[editor]` 的鍵, 預設）——不加修飾鍵、Shift、Ctrl、Alt 各一個（PV-142）。
const SEEK_STEPS: [(&str, i64); 4] = [
    ("seek_step_ms", 3_000),
    ("seek_step_shift_ms", 1_000),
    ("seek_step_ctrl_ms", 10_000),
    ("seek_step_alt_ms", 500),
];

/// 倒退／前進的步距：照按下時的修飾鍵（同時按好幾個時 Alt、Ctrl、Shift 取第一個；從選單、按鈕按的是不加修飾鍵的那一個）
/// 與選項「編輯」頁的設定；設定不合理時照預設。
#[must_use]
pub fn seek_step(
    layer: Option<&karastella_core::settings::Layer>,
    shift: bool,
    ctrl: bool,
    alt: bool,
) -> f64 {
    let (key, default) = SEEK_STEPS[match (alt, ctrl, shift) {
        (true, _, _) => 3,
        (_, true, _) => 2,
        (_, _, true) => 1,
        _ => 0,
    }];
    match layer.and_then(|l| l.get(&["editor", key])) {
        Some(karastella_core::settings::Value::Int(v)) if (100..=60_000).contains(v) => *v as f64,
        _ => default as f64,
    }
}

/// 「播放 ▸ 速度」的選項：（指令 ID, 速率）。
pub const SPEEDS: [(&str, f64); 5] = [
    ("play.speed.050", 0.5),
    ("play.speed.075", 0.75),
    ("play.speed.100", 1.0),
    ("play.speed.125", 1.25),
    ("play.speed.150", 1.5),
];
/// 調大、調小音量一次多少（Qt 版 `VOLUME_STEP`）。
pub const VOLUME_STEP: u8 = 10;

/// 點擊音要響的位置（毫秒，由小到大、不重複；Qt 版 `click_times`，PV-67）：主軌與同時歌詞軌每個有自己時間的單位的開始
/// （借行頭、借配對主歌詞行的不算；翻譯、羅馬字不算；時間軸收起的軌照樣算——和 Qt 版一樣用時間軸的軌道清單）。
#[must_use]
pub fn click_times(
    s: &karastella_core::edit::session::Session,
    duration_ms: Option<i64>,
) -> Vec<i64> {
    let ctx = match duration_ms {
        Some(d) => karastella_core::time::TimeContext::with_audio(d),
        None => karastella_core::time::TimeContext::without_audio(s.document()),
    };
    let mut at: Vec<i64> = s
        .timeline_spans(0, i64::from(i32::MAX), true, false, ctx)
        .into_iter()
        .filter(|x| x.own_start)
        .map(|x| x.start)
        .collect();
    at.sort_unstable();
    at.dedup();
    at
}

#[cfg(test)]
mod tests {
    /// 剛送出跳轉、時鐘還在舊位置時，不當成已經跳到。
    #[test]
    fn a_jump_counts_only_when_the_clock_gets_there() {
        use super::arrived;
        use std::time::Duration;
        let ms = Duration::from_millis;
        // 停著：剛好在目標上才算；往回跳一點點，舊的位置不算
        assert!(!arrived(2_000.0, 0.0, ms(10), None));
        assert!(!arrived(500.0, 1_234.0, ms(10), None));
        assert!(arrived(500.0, 500.4, ms(200), None));
        // 播放中：到了之後會往前走
        assert!(!arrived(9_000.0, 1_000.0, ms(30), Some(1.0)));
        assert!(arrived(9_000.0, 9_400.0, ms(500), Some(1.0)));
        // 播放中往回跳一秒：舊的位置還在前面，不算（播放選取範圍時會因此馬上停下來）
        assert!(!arrived(4_000.0, 5_030.0, ms(30), Some(1.0)));
        assert!(arrived(4_000.0, 4_150.0, ms(200), Some(1.0)));
        // 一直沒到（循環裡被繞回去）：過一秒就信時鐘
        assert!(arrived(9_000.0, 1_000.0, ms(1_001), None));
    }

    #[test]
    fn clicks_on_every_unit_with_its_own_start() {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::edit::session::Session;
        use karastella_core::plugins::host::{Host, NoCalls};
        use karastella_core::settings::Settings;
        // 中性的假名：每個單位的開始響一下，行尾不響
        let text =
            "[00:01.00]<00:01.00>あ<00:02.00>い<00:03.00>\n[00:05.00]<00:05.00>う<00:06.00>\n";
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .expect("讀得進來");
        let s = Session::from_opened(opened, text.as_bytes().to_vec());
        let at = super::click_times(&s, Some(30_000));
        assert_eq!(at, [1000, 2000, 5000]);
    }

    #[test]
    fn gain_like_qt() {
        assert_eq!(super::gain_of(100, false), 1.0);
        assert_eq!(super::gain_of(50, false), 0.25);
        assert_eq!(super::gain_of(100, true), 0.0);
        assert_eq!(super::gain_of(200, false), 1.0);
    }

    use super::*;

    #[test]
    fn a_missing_file_reports_an_io_code() {
        let job = Job::default();
        let e = load(Path::new("沒有這個音檔.flac"), None, None, &job)
            .err()
            .expect("要失敗");
        assert!(e.0.starts_with("io."), "{e:?}");
    }

    #[test]
    fn cancel_before_reading_stops() {
        let job = Job::default();
        job.cancel();
        // 讀不到檔時先報讀檔的錯；讀得到時第一個檢查點就停。這裡用不存在的檔只確認不會當掉
        let _ = load(Path::new("沒有這個音檔.flac"), None, None, &job);
        assert!(!job.go());
    }
}
