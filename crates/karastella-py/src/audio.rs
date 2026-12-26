//! 音訊：載入音檔（背景執行：讀檔、雜湊、解碼，有進度、可以取消）、播放器、裝置清單。
//!
//! - 讀檔經核心的沙箱閘門（`read_any`：任何位置都唯讀）。
//! - 上限：音檔 2 GiB；解出來的取樣 2 GiB（f32 交錯排列，48 kHz 立體聲約 93 分鐘）。
//!   超過回 `audio.too_large`，不讓記憶體無限長大（robustness §4）。
//! - 原始的 PCM 留著：換到取樣率不同的裝置時從原始的那一份重新轉換，不會轉了再轉。
//! - 播放器的事件經作業系統的事件物件通知主執行緒（Windows：`event_handle` 給 `QWinEventNotifier`），
//!   主執行緒再用 `take_events`／`take_stopped` 取出；不輪詢、不開 Python 的等待執行緒。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use karastella_audio::{
    AudioError, Command, DecodeError, Events, MAX_RESAMPLED, Notify, Pcm, Peaks,
    Player as CorePlayer, decode_with, output_format, resample, resampled_len,
};
use karastella_core::project::audio::sha256_hex;
use karastella_core::sandbox::{ReadFailure, read_any};
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

pyo3::create_exception!(karastella, AudioFailed, PyException);

/// 音檔的大小上限。
pub(crate) const MAX_FILE_BYTES: u64 = 2 << 30;
/// 解出來的取樣數上限（f32 個數；4 位元組一個，＝2 GiB）。
const MAX_PCM_SAMPLES: usize = 1 << 29;
/// 錨點保留多久（打點對時間用；tech-stack §2）。
const KEEP: Duration = Duration::from_secs(10);

/// `AudioFailed(code, args_json, message)`：code 是診斷代碼（`audio.*`、`io.*`），取消時是 `cancelled`。
fn failed(code: &str, args: serde_json::Value, message: String) -> PyErr {
    AudioFailed::new_err((code.to_string(), args.to_string(), message))
}

fn output_failed(e: &AudioError) -> PyErr {
    let reason = match e {
        AudioError::NoOutputDevice => "no_device",
        AudioError::DeviceNotFound(_) => "device_not_found",
        _ => "backend",
    };
    failed(
        "audio.output_failed",
        serde_json::json!({ "reason": reason }),
        e.to_string(),
    )
}

/// 載入一個音檔。`run` 會阻塞（放開 GIL），在背景執行緒呼叫；`progress`、`cancel` 可以從主執行緒呼叫。
#[pyclass(module = "karastella", frozen)]
pub struct AudioLoad {
    path: PathBuf,
    /// 專案檔裡嵌入的內容（這時 `path` 只是名稱，不讀檔）
    embedded: Option<Arc<Vec<u8>>>,
    device: Option<String>,
    /// f64 的位元；負的＝不知道
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

impl AudioLoad {
    pub(crate) fn with(
        path: PathBuf,
        embedded: Option<Arc<Vec<u8>>>,
        device: Option<String>,
    ) -> Self {
        Self {
            path,
            embedded,
            device,
            progress: Arc::new(AtomicU64::new(0f64.to_bits())),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[pymethods]
impl AudioLoad {
    /// `device`：要播放的裝置（None＝系統預設）；載入時順便轉成它的取樣率。
    #[new]
    #[pyo3(signature = (path, device=None))]
    pub fn new(path: PathBuf, device: Option<String>) -> Self {
        Self::with(path, None, device)
    }

    /// 完成的比例（0～1）；解碼時音檔沒寫總長則是 None。
    pub fn progress(&self) -> Option<f64> {
        let v = f64::from_bits(self.progress.load(Ordering::Relaxed));
        (v >= 0.0).then_some(v)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn run(&self, py: Python<'_>) -> PyResult<AudioData> {
        let path = self.path.clone();
        let shown = || serde_json::json!({ "path": path.to_string_lossy() });
        let set = |v: f64| self.progress.store(v.to_bits(), Ordering::Relaxed);
        let go = || !self.cancel.load(Ordering::Relaxed);
        let cancelled = || failed("cancelled", serde_json::json!({}), "cancelled".into());
        let result: Result<AudioData, PyErr> = py.detach(|| {
            let bytes = match &self.embedded {
                Some(b) => b.as_ref().clone(),
                None => read_any(&path, MAX_FILE_BYTES).map_err(|e| match e {
                    ReadFailure::TooLarge { limit, .. } => failed(
                        "audio.too_large",
                        serde_json::json!({ "path": path.to_string_lossy(), "what": "file", "limit": limit }),
                        format!("the audio file is larger than {limit} bytes"),
                    ),
                    ReadFailure::Io(e) => failed(e.code, shown(), e.to_string()),
                })?,
            };
            if !go() {
                return Err(cancelled());
            }
            // 進度：雜湊佔一成、解碼九成
            let sha = sha256_hex(&bytes, &mut |p| {
                set(p * 0.1);
                go()
            })
            .ok_or_else(cancelled)?;
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let decoded = decode_with(bytes, ext.as_deref(), MAX_PCM_SAMPLES, &mut |p| {
                set(p.map_or(-1.0, |v| 0.1 + v * 0.9));
                go()
            })
            .map_err(|e| match e {
                DecodeError::Cancelled => cancelled(),
                DecodeError::TooLarge { limit_samples } => failed(
                    "audio.too_large",
                    serde_json::json!({ "path": path.to_string_lossy(), "what": "pcm", "limit": limit_samples as u64 * 4 }),
                    e.to_string(),
                ),
                other => failed("audio.decode_failed", shown(), other.to_string()),
            })?;
            let original = decoded.pcm;
            if !go() {
                return Err(cancelled());
            }
            // 波形的峰值金字塔（時間軸用）
            let peaks = Arc::new(Peaks::build(&original));
            let ready = prepare(&path, &original, self.device.as_deref())?;
            set(1.0);
            Ok(AudioData {
                path: path.clone(),
                sha256: sha,
                duration_ms: duration_ms(&original),
                skipped_packets: decoded.skipped_packets,
                original,
                ready,
                peaks,
            })
        });
        result
    }
}

fn duration_ms(pcm: &Pcm) -> u64 {
    if pcm.sample_rate == 0 {
        return 0;
    }
    (pcm.frames() as f64 * 1000.0 / f64::from(pcm.sample_rate)).round() as u64
}

/// 轉成裝置的取樣率（從原始的那一份轉）。找不到裝置時照原樣（開播放器時再報錯）。
fn prepare(path: &std::path::Path, original: &Pcm, device: Option<&str>) -> PyResult<Pcm> {
    let path = path.to_string_lossy();
    match output_format(device) {
        // 轉成較高的取樣率會變大：放不下就說明，不照它配記憶體
        Ok((rate, _)) if resampled_len(original, rate) > MAX_RESAMPLED => {
            let limit = MAX_RESAMPLED as u64 * 4;
            Err(failed(
                "audio.too_large",
                serde_json::json!({ "path": path, "what": "pcm", "limit": limit }),
                format!("the decoded audio is larger than {limit} bytes"),
            ))
        }
        Ok((rate, _)) => resample(original, rate).map_err(|e| {
            failed(
                "audio.decode_failed",
                serde_json::json!({ "path": path }),
                e.to_string(),
            )
        }),
        Err(_) => Ok(original.clone()),
    }
}

/// 解好的音檔。
#[pyclass(module = "karastella", frozen)]
pub struct AudioData {
    path: PathBuf,
    sha256: String,
    duration_ms: u64,
    skipped_packets: u32,
    original: Pcm,
    /// 轉成播放裝置取樣率的那一份
    ready: Pcm,
    peaks: Arc<Peaks>,
}

#[pymethods]
impl AudioData {
    #[getter]
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    #[getter]
    pub fn sha256(&self) -> String {
        self.sha256.clone()
    }

    /// 曲長（毫秒；原始的取樣率換算）。
    #[getter]
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    #[getter]
    pub fn sample_rate(&self) -> u32 {
        self.original.sample_rate
    }

    #[getter]
    pub fn channels(&self) -> u16 {
        self.original.channels
    }

    /// 壞掉而略過的封包數（有的話畫面寫明）。
    #[getter]
    pub fn skipped_packets(&self) -> u32 {
        self.skipped_packets
    }

    /// 波形的一塊：`[t0_ms, t1_ms)` 畫成 `(寬, 高)` 的影像（`QImage.Format_ARGB32` 的位元組）。
    /// `colors` 是（前景, 背景），0xAARRGGBB（畫面照 QPalette 給）；`gain`：波形再放大幾倍（只影響畫面）。
    #[pyo3(signature = (t0_ms, t1_ms, size, colors, gain=1.0))]
    pub fn waveform<'py>(
        &self,
        py: Python<'py>,
        t0_ms: f64,
        t1_ms: f64,
        size: (usize, usize),
        colors: (u32, u32),
        gain: f32,
    ) -> Bound<'py, pyo3::types::PyBytes> {
        let img = py.detach(|| {
            self.peaks
                .render(t0_ms, t1_ms, size.0, size.1, colors, gain)
        });
        pyo3::types::PyBytes::new(py, &img)
    }

    /// `t_ms` 前後 `window_ms` 內最近的波形零交越（毫秒）；找不到時 None（時間軸的「吸附 ▸ 波形零交越」）。
    #[pyo3(signature = (t_ms, window_ms=5.0))]
    pub fn zero_crossing(&self, py: Python<'_>, t_ms: f64, window_ms: f64) -> Option<f64> {
        py.detach(|| karastella_audio::nearest_zero_crossing(&self.original, t_ms, window_ms))
    }

    /// 延遲校正的滴答聲（tap-flow §4）：`count_in` 下預備拍＋`count` 下，間隔 `interval_ms`，第一下在 `lead_ms`；
    /// 用 `device` 的取樣率產生（不用轉換）。回傳（音檔, 每一下的位置（毫秒））。
    #[staticmethod]
    #[pyo3(signature = (count_in, count, interval_ms, lead_ms, tail_ms, device=None))]
    pub fn click_track(
        count_in: u32,
        count: u32,
        interval_ms: u32,
        lead_ms: u32,
        tail_ms: u32,
        device: Option<String>,
    ) -> PyResult<(AudioData, Vec<f64>)> {
        let rate = output_format(device.as_deref())
            .map_err(|e| output_failed(&e))?
            .0;
        let (pcm, at) =
            karastella_audio::click_track(rate, count_in, count, interval_ms, lead_ms, tail_ms);
        Ok((
            AudioData {
                path: PathBuf::new(),
                sha256: String::new(),
                duration_ms: duration_ms(&pcm),
                skipped_packets: 0,
                peaks: Arc::new(Peaks::build(&pcm)),
                original: pcm.clone(),
                ready: pcm,
            },
            at,
        ))
    }

    /// 換裝置用：轉成 `device` 的取樣率的同一首（從原始的轉；會阻塞，放開 GIL，在背景執行緒呼叫）。
    #[pyo3(signature = (device=None))]
    pub fn for_device(&self, py: Python<'_>, device: Option<String>) -> PyResult<AudioData> {
        let ready = py.detach(|| prepare(&self.path, &self.original, device.as_deref()))?;
        Ok(AudioData {
            path: self.path.clone(),
            sha256: self.sha256.clone(),
            duration_ms: self.duration_ms,
            skipped_packets: self.skipped_packets,
            original: self.original.clone(),
            ready,
            peaks: Arc::clone(&self.peaks),
        })
    }
}

#[cfg(windows)]
struct Wake(karastella_shell::event::OsEvent);

#[cfg(windows)]
impl Notify for Wake {
    fn notify(&self) {
        self.0.set();
    }
}

/// 播放器（輸出流與它的時鐘）。只在主執行緒用。
#[pyclass(module = "karastella", unsendable)]
pub struct Player {
    pub(crate) inner: CorePlayer,
    #[cfg(windows)]
    wake: Option<Arc<Wake>>,
    duration_ms: u64,
}

impl Player {
    pub(crate) fn to_ms(&self, frame: f64) -> f64 {
        frame * 1000.0 / f64::from(self.inner.sample_rate().max(1))
    }

    fn to_frame(&self, ms: f64) -> u64 {
        (ms.max(0.0) * f64::from(self.inner.sample_rate()) / 1000.0).round() as u64
    }
}

#[pymethods]
impl Player {
    /// 用 `device`（`audio_devices` 的 id；None＝系統預設）播放。建立後是暫停，播放頭在 0。
    #[new]
    #[pyo3(signature = (data, device=None))]
    pub fn new(data: &AudioData, device: Option<String>) -> PyResult<Self> {
        #[cfg(windows)]
        let wake = karastella_shell::event::OsEvent::new()
            .ok()
            .map(|e| Arc::new(Wake(e)));
        #[cfg(windows)]
        let notify: Option<Arc<dyn Notify>> = wake.clone().map(|w| w as Arc<dyn Notify>);
        #[cfg(not(windows))]
        let notify: Option<Arc<dyn Notify>> = None;
        let events = Arc::new(Events::new(notify));
        let inner = CorePlayer::open(data.ready.clone(), device.as_deref(), KEEP, events)
            .map_err(|e| output_failed(&e))?;
        Ok(Self {
            inner,
            #[cfg(windows)]
            wake,
            duration_ms: data.duration_ms,
        })
    }

    pub fn play(&self) {
        self.inner.send(Command::Play);
    }

    pub fn pause(&self) {
        self.inner.send(Command::Pause);
    }

    /// 跳到 `ms`（夾到 0～曲長）。
    pub fn seek(&self, ms: f64) {
        let ms = ms.clamp(0.0, self.duration_ms as f64);
        self.inner.send(Command::Seek(self.to_frame(ms)));
    }

    /// 速率（0.5～1.5 由畫面限制；這裡夾到 0.25～2.0）。
    pub fn set_rate(&self, rate: f64) {
        self.inner.send(Command::Rate(rate));
    }

    /// A-B 循環（毫秒）；None 取消。
    #[pyo3(signature = (span=None))]
    pub fn set_loop(&self, span: Option<(f64, f64)>) {
        let span = span.map(|(a, b)| (self.to_frame(a), self.to_frame(b)));
        self.inner.send(Command::Loop(span));
    }

    /// 停著時試聽 `at_ms` 起的一小段（`length_ms`）：播放頭不動；播放中不做。
    #[pyo3(signature = (at_ms, length_ms=160.0))]
    pub fn audition(&self, at_ms: f64, length_ms: f64) {
        if at_ms.is_finite() && length_ms.is_finite() && length_ms > 0.0 {
            self.inner.send(Command::Audition {
                at: self.to_frame(at_ms.max(0.0)),
                frames: self.to_frame(length_ms),
            });
        }
    }

    /// 混入點擊音（「播放 ▸ 混入點擊音」；tech-stack §2）：在這些位置（毫秒，歌曲的時間）各響一下；None 取消。
    #[pyo3(signature = (at_ms=None))]
    pub fn set_clicks(&self, at_ms: Option<Vec<f64>>) {
        let at = at_ms.map(|v| {
            let mut frames: Vec<u64> = v
                .into_iter()
                .filter(|x| x.is_finite() && *x >= 0.0)
                .map(|x| self.to_frame(x))
                .collect();
            frames.sort_unstable();
            frames.dedup();
            std::sync::Arc::from(frames)
        });
        self.inner.send(Command::Clicks(at));
    }

    /// 音量（0～1；靜音＝0）。
    pub fn set_gain(&self, gain: f32) {
        self.inner.set_gain(gain);
    }

    /// 現在聽到的位置（毫秒）與是否在播；輸出流還沒開始時 (0, False)。
    pub fn position(&self) -> (f64, bool) {
        match self.inner.position() {
            Some(p) => (self.to_ms(p.frame).max(0.0), p.playing),
            None => (0.0, false),
        }
    }

    /// 已經停住：不在播，而且輸出路徑上排著的聲音也都是停住的（剛按播放又暫停時，`position` 先說不在播、
    /// 排著的幾批播出來後位置才又往前；要等位置不再變時用這個）。
    pub fn settled(&self) -> bool {
        self.inner.settled()
    }

    #[getter]
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// 現在的時鐘奈秒（寬限時間的期限用同一個時鐘算）。
    pub fn now_ns(&self) -> u64 {
        self.inner.now_ns()
    }

    /// 按鍵的那一刻聽到的位置（毫秒；`calibration_ms` 是校正量，延遲校正時給 0）。**第一個動作就讀時鐘**。
    /// 沒在播放時是播放頭、不扣校正。`at`：手把按下的時刻（`Gamepad.take` 給的）；沒給＝現在。
    #[pyo3(signature = (calibration_ms=0.0, at=None))]
    pub fn heard_ms(&self, calibration_ms: f64, at: Option<u64>) -> Option<f64> {
        let now = match at {
            None => self.inner.now_ns(),
            Some(t) => self.inner.ns_at(crate::gamepad::instant_of(t)),
        };
        let clock = self.inner.clock();
        let p = clock.stamp(now, (calibration_ms * 1e6).round() as i64)?;
        Some(self.to_ms(p.frame))
    }

    /// 最近一次跳轉（含繞回）開始聽到的時刻（時鐘奈秒）；還沒有時 None。
    #[getter]
    pub fn last_jump_ns(&self) -> Option<u64> {
        self.inner.clock().last_jump_ns()
    }

    #[getter]
    pub fn device_id(&self) -> Option<String> {
        self.inner.device_id().map(str::to_string)
    }

    #[getter]
    pub fn device_name(&self) -> String {
        self.inner.device_name().to_string()
    }

    #[getter]
    pub fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    /// 給 `QWinEventNotifier` 的事件物件（數值）；這個平台沒有時 None（畫面端改用計時器）。
    #[getter]
    pub fn event_handle(&self) -> Option<isize> {
        #[cfg(windows)]
        {
            self.wake.as_ref().map(|w| w.0.handle())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// 取出目前所有的事件：[(種類, 毫秒)]；種類是 started、paused、ended、seeked、wrapped。
    pub fn take_events(&self) -> Vec<(&'static str, f64)> {
        self.inner
            .events()
            .take()
            .into_iter()
            .map(|e| (e.kind.name(), self.to_ms(e.frame as f64)))
            .collect()
    }

    /// 輸出流被外部停止的原因（`device_removed`、`stream_error`、`system`；取一次就清掉）。
    pub fn take_stopped(&self) -> Option<&'static str> {
        self.inner.events().take_stopped().map(|r| r.name())
    }
}

/// 延遲校正的結果（tap-flow §4.3；karastella_core::calibrate）：`clicks` 是每一下的位置、前 `count_in` 下是預備拍，
/// `taps` 是每一下按鍵聽到的位置（不扣校正）。回傳 {verdict, offset_ms, jitter_ms, valid, missed, extra, range_signs}；
/// verdict 是 ok、jittery、too_few、out_of_range。
#[pyfunction]
pub fn calibrate<'py>(
    py: Python<'py>,
    clicks: Vec<f64>,
    count_in: usize,
    taps: Vec<f64>,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    use karastella_core::calibrate::{Plan, Verdict, analyze};
    let o = analyze(&clicks, count_in, &taps, &Plan::default());
    let d = pyo3::types::PyDict::new(py);
    d.set_item(
        "verdict",
        match o.verdict {
            Verdict::Ok => "ok",
            Verdict::Jittery => "jittery",
            Verdict::TooFew => "too_few",
            Verdict::OutOfRange => "out_of_range",
        },
    )?;
    d.set_item("offset_ms", o.offset_ms)?;
    d.set_item("jitter_ms", o.jitter_ms)?;
    d.set_item("valid", o.valid)?;
    d.set_item("missed", o.missed)?;
    d.set_item("extra", o.extra)?;
    d.set_item("range_signs", o.range_signs)?;
    Ok(d)
}

/// 輸出裝置：[(id, 名稱, 是不是系統預設)]。
#[pyfunction]
pub fn audio_devices() -> PyResult<Vec<(String, String, bool)>> {
    karastella_audio::devices()
        .map(|v| {
            v.into_iter()
                .map(|d| (d.id, d.name, d.is_default))
                .collect()
        })
        .map_err(|e| output_failed(&e))
}
