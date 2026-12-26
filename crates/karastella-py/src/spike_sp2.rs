//! SP2（負載下打點）量測用：播放器的 `stamp`、對指定視窗送按鍵、模擬批次工作的負載；
//! 真實歌曲打點用的開音檔、滴答聲與跳轉。
//!
//! 按鍵用 `PostMessage` 直接送進量測視窗（不是全域的鍵盤注入），所以不會跑到使用者正在用的其他程式；
//! 送的是平常沒有作用的 F13。送出的時刻和 `stamp` 用同一個時鐘（播放器的時間基準），
//! 兩者相減就是「按鍵進來到打點」的延遲（不含鍵盤硬體）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use karastella_audio::{Command, Pcm, Player, TimeBase, default_output_format};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

/// 音檔的大小上限（整首讀進記憶體再解碼）。
const MAX_AUDIO_BYTES: u64 = 1 << 30;

fn err(e: impl std::fmt::Display) -> PyErr {
    PyRuntimeError::new_err(e.to_string())
}

/// 量測用的播放器：靜音（只讓時鐘走）、滴答聲，或真實的音檔。
#[pyclass(module = "karastella", unsendable)]
pub struct AudioPlayer {
    inner: Player,
}

#[pymethods]
impl AudioPlayer {
    /// 用預設輸出裝置播 `seconds` 秒的靜音（建立後是暫停）。
    #[staticmethod]
    pub fn silence(seconds: f64) -> PyResult<Self> {
        let (sr, _) = default_output_format().map_err(err)?;
        let n = (seconds.max(1.0) * f64::from(sr)) as usize;
        let pcm = Pcm {
            sample_rate: sr,
            channels: 1,
            samples: Arc::from(vec![0.0f32; n]),
        };
        let inner = Player::open_default(pcm, Duration::from_secs(10)).map_err(err)?;
        Ok(Self { inner })
    }

    /// 開一個音檔（解碼整首、轉成裝置的取樣率；建立後是暫停）。真實歌曲打點用（SP2）。
    #[staticmethod]
    pub fn open(py: Python<'_>, path: &str) -> PyResult<Self> {
        let p = std::path::Path::new(path);
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let pcm = py
            .detach(|| {
                let bytes = karastella_core::sandbox::read_any(p, MAX_AUDIO_BYTES)
                    .map_err(|e| format!("讀不到音檔：{e:?}"))?;
                karastella_audio::decode(bytes, ext.as_deref())
                    .map(|d| d.pcm)
                    .map_err(|e| e.to_string())
            })
            .map_err(err)?;
        let inner = Player::open_default(pcm, Duration::from_secs(10)).map_err(err)?;
        Ok(Self { inner })
    }

    /// 校正用的滴答聲（tap-flow §4）：`count_in` 下預備拍（低音）＋`count` 下（最後一下加重音），
    /// 間隔 `interval_ms`，第一下在 `lead_ms`。回傳播放器與每一下的位置（毫秒，裝置的取樣率換算）。
    #[staticmethod]
    pub fn clicks(
        count_in: u32,
        count: u32,
        interval_ms: u32,
        lead_ms: u32,
    ) -> PyResult<(Self, Vec<f64>)> {
        let (sr, _) = default_output_format().map_err(err)?;
        let total = count_in + count;
        let n = ((u64::from(lead_ms) + u64::from(interval_ms) * u64::from(total) + 2000)
            * u64::from(sr)
            / 1000) as usize;
        let mut samples = vec![0.0f32; n];
        let mut at = Vec::with_capacity(total as usize);
        for i in 0..total {
            let frame =
                (u64::from(lead_ms) + u64::from(interval_ms) * u64::from(i)) * u64::from(sr) / 1000;
            at.push(frame as f64 * 1000.0 / f64::from(sr));
            let (hz, amp) = if i < count_in {
                (1000.0, 0.18)
            } else if i + 1 == total {
                (2000.0, 0.40)
            } else {
                (2000.0, 0.25)
            };
            // 起音在第 0 個取樣、30 ms 指數衰減的正弦
            let len = (f64::from(sr) * 0.030) as usize;
            for k in 0..len {
                let t = k as f64 / f64::from(sr);
                let v = amp * (-t / 0.006).exp() * (2.0 * std::f64::consts::PI * hz * t).sin();
                if let Some(s) = samples.get_mut(frame as usize + k) {
                    *s = v as f32;
                }
            }
        }
        let pcm = Pcm {
            sample_rate: sr,
            channels: 1,
            samples: Arc::from(samples),
        };
        let inner = Player::open_default(pcm, Duration::from_secs(10)).map_err(err)?;
        Ok((Self { inner }, at))
    }

    /// 跳到歌曲的第幾毫秒。
    pub fn seek_ms(&self, ms: f64) {
        let frame = (ms.max(0.0) * f64::from(self.inner.sample_rate()) / 1000.0) as u64;
        self.inner.send(Command::Seek(frame));
    }

    /// 播放頭（毫秒；不扣校正）。還沒有聲音輸出時是 `None`。
    pub fn position_ms(&self) -> Option<f64> {
        let clock = self.inner.clock();
        clock
            .stamp(self.inner.now_ns(), 0)
            .map(|p| clock.frame_to_ms(p.frame))
    }

    pub fn play(&self) {
        self.inner.send(Command::Play);
    }

    pub fn pause(&self) {
        self.inner.send(Command::Pause);
    }

    /// 現在的時鐘奈秒。
    pub fn now_ns(&self) -> u64 {
        self.inner.now_ns()
    }

    /// 打點：回傳（呼叫當下的時鐘奈秒、聽到的位置毫秒、是否在播）；還沒有聲音輸出時是 `None`。
    pub fn stamp(&self, calibration_ns: i64) -> Option<(u64, f64, bool)> {
        let now = self.inner.now_ns();
        let clock = self.inner.clock();
        clock
            .stamp(now, calibration_ns)
            .map(|p| (now, clock.frame_to_ms(p.frame), p.playing))
    }
}

impl AudioPlayer {
    fn time_base(&self) -> TimeBase {
        self.inner.time_base()
    }
}

/// 另開一條執行緒對視窗送 F13（不需要 GIL），記下每次送出的時刻。
#[pyclass(module = "karastella")]
pub struct KeyInjector {
    handle: Option<JoinHandle<Vec<u64>>>,
}

#[pymethods]
impl KeyInjector {
    /// 播到歌曲的每個位置（毫秒，遞增）時對視窗 `hwnd` 送一次 F13：照播放器自己的時鐘等，
    /// 不靠 Qt 的計時器（打點量測工具的自我檢查用；量的是配對與統計，時鐘本身由 SP1 驗過）。
    #[staticmethod]
    pub fn at_positions(player: &AudioPlayer, hwnd: usize, positions_ms: Vec<f64>) -> Self {
        let tb = player.time_base();
        let clock = player.inner.clock().clone();
        let handle = std::thread::spawn(move || {
            let mut sent = Vec::with_capacity(positions_ms.len());
            let deadline = std::time::Instant::now() + Duration::from_secs(600);
            for target in positions_ms {
                loop {
                    if std::time::Instant::now() > deadline {
                        return sent;
                    }
                    let t = tb.now_ns();
                    let reached = clock
                        .stamp(t, 0)
                        .is_some_and(|p| p.playing && clock.frame_to_ms(p.frame) >= target);
                    if reached {
                        if win::press(hwnd) {
                            sent.push(t);
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
            sent
        });
        Self {
            handle: Some(handle),
        }
    }

    /// 對視窗 `hwnd` 送 `count` 次，每次間隔 `lo_ms`～`hi_ms` 毫秒（按下後 3 毫秒放開）。
    #[staticmethod]
    pub fn start(
        player: &AudioPlayer,
        hwnd: usize,
        count: usize,
        lo_ms: u64,
        hi_ms: u64,
        seed: u64,
    ) -> Self {
        let tb = player.time_base();
        let handle = std::thread::spawn(move || {
            let mut r = crate::spike_sp4::Rng(seed);
            let mut sent = Vec::with_capacity(count);
            for _ in 0..count {
                std::thread::sleep(Duration::from_millis(r.range(lo_ms, hi_ms + 1)));
                let t = tb.now_ns();
                if win::press(hwnd) {
                    sent.push(t);
                }
            }
            sent
        });
        Self {
            handle: Some(handle),
        }
    }

    /// 送完了沒有。
    pub fn done(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// 等送完，回傳每次送出的時刻（等的時候放開 GIL，讓畫面繼續處理按鍵）。
    pub fn join(&mut self, py: Python<'_>) -> Vec<u64> {
        let Some(h) = self.handle.take() else {
            return Vec::new();
        };
        py.detach(|| h.join().unwrap_or_default())
    }
}

/// 模擬批次工作：`threads` 條執行緒一直做計算（不需要 GIL），可以暫停。
#[pyclass(module = "karastella")]
pub struct BatchLoad {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    work: Arc<AtomicU64>,
    threads: Vec<JoinHandle<()>>,
}

#[pymethods]
impl BatchLoad {
    #[staticmethod]
    pub fn start(threads: usize) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let work = Arc::new(AtomicU64::new(0));
        let threads = (0..threads)
            .map(|k| {
                let (stop, paused, work) = (stop.clone(), paused.clone(), work.clone());
                std::thread::spawn(move || {
                    // 像轉檔一樣碰記憶體：256 KB 的緩衝反覆攪拌
                    let mut buf = vec![k as u64; 32 * 1024];
                    while !stop.load(Ordering::Relaxed) {
                        if paused.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(1));
                            continue;
                        }
                        let mut h = 0xcbf2_9ce4_8422_2325u64;
                        for v in buf.iter_mut() {
                            h = (h ^ *v).wrapping_mul(0x0100_0000_01b3);
                            *v = h;
                        }
                        work.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        Self {
            stop,
            paused,
            work,
            threads,
        }
    }

    /// 這台電腦的邏輯處理器數。
    #[staticmethod]
    pub fn cores() -> usize {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }

    pub fn pause(&self, on: bool) {
        self.paused.store(on, Ordering::Relaxed);
    }

    /// 停下所有執行緒，回傳做了多少單位的工作。
    pub fn stop(&mut self, py: Python<'_>) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        let threads = std::mem::take(&mut self.threads);
        py.detach(|| {
            for t in threads {
                let _ = t.join();
            }
        });
        self.work.load(Ordering::Relaxed)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MAPVK_VK_TO_VSC, MapVirtualKeyW, VK_F13,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};

    /// 對 `hwnd` 送一次 F13 按下與放開；送不出去（視窗已經關了）時回傳 false。
    pub fn press(hwnd: usize) -> bool {
        // SAFETY: 只查表，沒有前置條件。
        let scan = unsafe { MapVirtualKeyW(u32::from(VK_F13), MAPVK_VK_TO_VSC) } as isize;
        let down = 1 | (scan << 16);
        let up = down | (1 << 30) | (1 << 31);
        let h = hwnd as *mut core::ffi::c_void;
        // SAFETY: PostMessageW 只把訊息放進那個視窗的佇列；視窗不存在時回傳 0，不會出錯。
        let ok = unsafe { PostMessageW(h, WM_KEYDOWN, usize::from(VK_F13), down) } != 0;
        std::thread::sleep(std::time::Duration::from_millis(3));
        // SAFETY: 同上。
        unsafe { PostMessageW(h, WM_KEYUP, usize::from(VK_F13), up) };
        ok
    }
}

#[cfg(not(windows))]
mod win {
    /// 其他平台的注入方式到時再做（SP2 先在 Windows 量）。
    pub fn press(_hwnd: usize) -> bool {
        false
    }
}
