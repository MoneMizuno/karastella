//! 播放：把記憶體裡的 PCM（或 [`crate::sound`] 邊播邊算的聲音）經 cpal 送到預設輸出裝置，每一批在 [`Clock`] 記錨點。
//!
//! 指令（播放、暫停、跳轉、循環區段、速率）經通道送進回呼，在下一批的開頭生效；那一批預計播放的時刻
//! 就是聽到變化的時刻，所以跳轉前後的位置都查得到。
//!
//! - 音檔的取樣率和裝置不同時，開啟時整首先轉成裝置的取樣率（[`crate::resample`]）；之後的取樣序號
//!   都以裝置的取樣率計（[`Player::sample_rate`]）。
//! - 原速（1.0×）直接複製取樣，取樣精確；其他速率經變速器（Signalsmith Stretch）。變速器的延遲
//!   照它的定義算進錨點：一批輸出的第一個取樣＝已送進去的輸入結尾 − 輸入延遲 − 輸出延遲 × 速率。
//! - 回呼裡的緩衝區預先配好；變速器對齊（跳轉、改速率）時它自己可能配置一次記憶體。
//! - 事件（開始、暫停、曲尾、跳轉生效、繞回）與輸出流被外部停止，經 [`Events`] 送到主執行緒。
//! - 音量在回呼裡乘上去，一批之內從舊值線性變到新值（不會「啪」一聲）。

use std::cell::{Cell, RefCell};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, ErrorKind, OutputCallbackInfo, SampleFormat, StreamConfig};
use karastella_stretch::Stretch;

use crate::clock::{Anchor, Clock, Position, TimeBase};
use crate::events::{EventKind, Events, StopReason};
use crate::resample::ResampleError;
use crate::sound::{Sound, Track};

/// 記憶體裡的 PCM（交錯排列的 f32）。
#[derive(Clone)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Arc<[f32]>,
}

impl Pcm {
    pub fn frames(&self) -> u64 {
        (self.samples.len() / usize::from(self.channels.max(1))) as u64
    }
}

/// 送進回呼的指令。
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Play,
    Pause,
    /// 跳到歌曲的第幾個取樣（裝置的取樣率）。
    Seek(u64),
    /// A-B 循環：播到 `end` 繞回 `start`；`None` 取消。變速時在下一批的開頭才繞回（最多晚一批）。
    Loop(Option<(u64, u64)>),
    /// 播放速率，0.25～2.0（超出的夾到範圍內）；1.0 是原速。
    Rate(f64),
    /// 混入點擊音（「播放 ▸ 混入點擊音」；tech-stack §2）：在這些歌曲取樣位置（裝置的取樣率，由小到大）各響一下；
    /// `None` 取消。
    Clicks(Option<Arc<[u64]>>),
    /// 試聽一小段（停著時才響；播放頭不動、狀態照舊）：從第幾個取樣起、多長。
    Audition {
        at: u64,
        frames: u64,
    },
}

/// 停著時的試聽：一小段原速的聲音，頭尾淡入淡出（只在回呼的執行緒上動）。
#[derive(Default)]
struct Snippet {
    /// 正在響的：（下一個取樣, 結尾, 已經響了幾個）
    now: Option<(u64, u64, u64)>,
    /// 響到一半換成別段：這一段先淡出，再響下一段（（開頭, 長度））
    next: Option<(u64, u64)>,
    /// 淡入淡出多長（取樣數；5 ms）
    fade: u64,
}

impl Snippet {
    fn new(sample_rate: u32) -> Self {
        Snippet {
            fade: u64::from(sample_rate / 200).max(1),
            ..Snippet::default()
        }
    }

    fn start(&mut self, at: u64, frames: u64) {
        match &mut self.now {
            Some((pos, end, _)) => {
                *end = (*end).min(*pos + self.fade);
                self.next = Some((at, frames));
            }
            None => self.now = (frames > 0).then_some((at, at.saturating_add(frames), 0)),
        }
    }

    fn stop(&mut self) {
        self.now = None;
        self.next = None;
    }

    /// 加進輸出（`out` 先填好靜音）；沒有在響時不動。
    fn mix(&mut self, pcm: &Track, out: &mut [f32], channels: usize) {
        for frame in out.chunks_exact_mut(channels.max(1)) {
            if self
                .now
                .is_none_or(|(pos, end, _)| pos >= end.min(pcm.frames()))
            {
                self.now = self
                    .next
                    .take()
                    .filter(|&(at, n)| n > 0 && at < pcm.frames())
                    .map(|(at, n)| (at, at.saturating_add(n), 0));
            }
            let Some((pos, end, done)) = &mut self.now else {
                return;
            };
            let left = (*end).min(pcm.frames()).saturating_sub(*pos);
            let k = (*done + 1).min(left).min(self.fade) as f32 / self.fade as f32;
            pcm.frame(*pos, |s| spread(s, frame));
            for s in frame.iter_mut() {
                *s *= k;
            }
            *pos += 1;
            *done += 1;
        }
    }
}

/// 點擊音：在同一個輸出流裡、指定的歌曲位置混入一聲短的滴答（只在回呼的執行緒上動）。
struct ClickMixer {
    /// 一聲的波形（單聲道）
    tick: Vec<f32>,
    at: Option<Arc<[u64]>>,
    /// 下一個還沒響的位置在 `at` 裡的索引
    next: usize,
    /// 正在響的那一聲播到第幾個取樣
    playing: Option<usize>,
}

impl ClickMixer {
    fn new(sample_rate: u32) -> Self {
        // 2 kHz、12 ms、指數衰減：短而清楚，不蓋過歌聲
        let rate = f64::from(sample_rate.max(1));
        let n = (rate * 0.012) as usize;
        let tick = (0..n)
            .map(|i| {
                let t = i as f64 / rate;
                ((2.0 * std::f64::consts::PI * 2000.0 * t).sin() * (-t / 0.003).exp() * 0.5) as f32
            })
            .collect();
        Self {
            tick,
            at: None,
            next: 0,
            playing: None,
        }
    }

    fn set(&mut self, at: Option<Arc<[u64]>>, pos: u64) {
        self.at = at;
        self.playing = None;
        self.seek(pos);
    }

    /// 跳轉、繞回之後：下一個是不早於 `pos` 的那一個。
    fn seek(&mut self, pos: u64) {
        self.next = self
            .at
            .as_ref()
            .map_or(0, |a| a.partition_point(|&x| x < pos));
    }

    /// 歌曲走到 `pos`（這一個輸出取樣）：該響就開始響；回傳要混進去的值。
    fn sample(&mut self, pos: u64) -> f32 {
        if let Some(a) = &self.at {
            while self.next < a.len() && a[self.next] <= pos {
                // 跳過太舊的（例：變速時一批跨過好幾個）；剛好到的開始響
                if pos - a[self.next] < self.tick.len() as u64 {
                    self.playing = Some(0);
                }
                self.next += 1;
            }
        }
        match self.playing {
            Some(k) if k < self.tick.len() => {
                self.playing = Some(k + 1);
                self.tick[k]
            }
            _ => {
                self.playing = None;
                0.0
            }
        }
    }

    fn active(&self) -> bool {
        self.at.is_some() || self.playing.is_some()
    }
}

#[derive(Debug)]
pub enum AudioError {
    NoOutputDevice,
    /// 指定的裝置找不到（拔掉了，或 id 是別台電腦的）
    DeviceNotFound(String),
    Resample(ResampleError),
    /// 變速器建不起來（聲道數或取樣率不合理）。
    Stretch,
    Backend(cpal::Error),
    /// 重開時新的輸出裝置不能用原本的取樣率開（[`Player::reopen_default`]）。
    RateUnsupported(u32),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOutputDevice => write!(f, "找不到預設的輸出裝置"),
            Self::DeviceNotFound(id) => write!(f, "找不到輸出裝置：{id}"),
            Self::Resample(e) => write!(f, "{e}"),
            Self::Stretch => write!(f, "變速器無法建立"),
            Self::Backend(e) => write!(f, "音訊後端：{e}"),
            Self::RateUnsupported(r) => write!(f, "輸出裝置不能用 {r} Hz 播放"),
        }
    }
}

impl std::error::Error for AudioError {}

impl From<cpal::Error> for AudioError {
    fn from(e: cpal::Error) -> Self {
        Self::Backend(e)
    }
}

/// 預設輸出裝置的格式（取樣率、聲道數）。
pub fn default_output_format() -> Result<(u32, u16), AudioError> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    let config = device.default_output_config()?;
    Ok((config.sample_rate(), config.channels()))
}

/// 一個輸出裝置。`id` 可以存起來下次用（cpal 的 `DeviceId`，`主機:裝置` 的寫法）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

fn device_name(d: &cpal::Device) -> String {
    d.description()
        .map(|desc| desc.name().to_string())
        .unwrap_or_default()
}

fn find_device(device: Option<&str>) -> Result<cpal::Device, AudioError> {
    let host = cpal::default_host();
    match device {
        None => host
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice),
        Some(id) => DeviceId::from_str(id)
            .ok()
            .and_then(|parsed| host.device_by_id(&parsed))
            .ok_or_else(|| AudioError::DeviceNotFound(id.to_string())),
    }
}

/// 裝置的格式（取樣率、聲道數）；None＝系統預設。
pub fn output_format(device: Option<&str>) -> Result<(u32, u16), AudioError> {
    let config = find_device(device)?.default_output_config()?;
    Ok((config.sample_rate(), config.channels()))
}

/// 這台電腦的輸出裝置（照系統列出的順序）。
pub fn devices() -> Result<Vec<DeviceInfo>, AudioError> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let mut out = Vec::new();
    for d in host.output_devices()? {
        let Ok(id) = d.id() else { continue };
        out.push(DeviceInfo {
            name: device_name(&d),
            is_default: default.as_ref() == Some(&id),
            id: id.to_string(),
        });
    }
    Ok(out)
}

/// 一條輸出流與它的時鐘。輸出流被外部停掉之後可以就地重開（[`Player::reopen_default`]）。
pub struct Player {
    stream: RefCell<cpal::Stream>,
    commands: RefCell<Sender<Command>>,
    clock: Arc<Clock>,
    time: TimeBase,
    channels: Cell<u16>,
    sample_rate: u32,
    resampled_from: Cell<Option<u32>>,
    events: Arc<Events>,
    gain: Arc<AtomicU32>,
    device_id: Option<String>,
    device_name: String,
    /// 已經轉成播放取樣率的樣本（重開時用；樣本是 `Arc`，不另佔記憶體）。[`Player::load`] 換歌時換掉
    pcm: RefCell<Track>,
    /// 換歌（[`Player::load`]）的通道：和指令分開，回呼每一批先收它
    loads: RefCell<Sender<Loaded>>,
    /// 最後一次送的速率、A-B 循環、點擊音（重開時照樣送給新的輸出流）
    replay: RefCell<Replay>,
    /// 現在開著的裝置名稱（重開之後可能和 `device_name` 不同）
    current_name: RefCell<String>,
}

/// 重開時要照樣重設的播放狀態。
#[derive(Default)]
struct Replay {
    rate: Option<f64>,
    looping: Option<(u64, u64)>,
    clicks: Option<Arc<[u64]>>,
}

/// 換一首歌（[`Player::load`]）：已經轉成播放取樣率的樣本，和照它的聲道數建好的變速器
/// （在呼叫端的執行緒建好，回呼裡不配置）。
struct Loaded {
    pcm: Track,
    stretch: Stretch,
}

/// 回呼的時刻換成播放器時鐘要加多少；還沒算好（重開的新輸出流剛建起來）時是這個值，回呼先輸出靜音。
const SHIFT_UNSET: i64 = i64::MIN;

/// 開一條輸出流（暫停、播放頭在 0），開始跑回呼。
fn start_stream(
    device: &cpal::Device,
    pcm: Track,
    config: StreamConfig,
    clock: &Arc<Clock>,
    events: &Arc<Events>,
    gain: &Arc<AtomicU32>,
    shift: Arc<AtomicI64>,
) -> Result<(cpal::Stream, Sender<Command>, Sender<Loaded>), AudioError> {
    let stretch = Stretch::new(pcm.channels(), config.sample_rate).ok_or(AudioError::Stretch)?;
    let (tx, rx) = channel();
    let (load_tx, load_rx) = channel();
    let mut render = Render::new(
        pcm,
        config.channels,
        Arc::clone(clock),
        rx,
        stretch,
        Arc::clone(events),
        Arc::clone(gain),
    );
    render.shift = shift;
    render.loads = Some(load_rx);
    let ev = Arc::clone(events);
    let err_fn = move |e: cpal::Error| match e.kind() {
        // 欠載（underrun）不會讓輸出流停下
        ErrorKind::Xrun => {}
        ErrorKind::DeviceNotAvailable => ev.stop(StopReason::DeviceRemoved),
        ErrorKind::StreamInvalidated | ErrorKind::DeviceChanged => ev.stop(StopReason::System),
        _ => ev.stop(StopReason::StreamError),
    };
    // 共用模式下 WASAPI 會替我們轉換格式；一律用 f32 寫。
    let stream = device.build_output_stream_raw(
        config,
        SampleFormat::F32,
        move |data, info| {
            if let Some(out) = data.as_slice_mut::<f32>() {
                render.fill(out, info);
            }
        },
        err_fn,
        None,
    )?;
    stream.play()?;
    Ok((stream, tx, load_tx))
}

/// 這個裝置用 `rate` 播放時的聲道數：預設格式就是這個取樣率時照它，不然找支援這個取樣率的格式。
fn channels_at(device: &cpal::Device, rate: u32) -> Result<u16, AudioError> {
    let def = device.default_output_config()?;
    if def.sample_rate() == rate {
        return Ok(def.channels());
    }
    device
        .supported_output_configs()?
        .find(|c| c.min_sample_rate() <= rate && rate <= c.max_sample_rate())
        .map(|c| c.channels())
        .ok_or(AudioError::RateUnsupported(rate))
}

impl Player {
    /// 用預設輸出裝置播放 `pcm`（建立後是暫停狀態，播放頭在 0）。`keep`：錨點保留多久。
    pub fn open_default(pcm: impl Into<Sound>, keep: Duration) -> Result<Self, AudioError> {
        Self::open(pcm, None, keep, Arc::new(Events::new(None)))
    }

    /// 用 `device`（[`DeviceInfo::id`]；None＝系統預設）播放 `pcm`。建立後是暫停狀態，播放頭在 0。
    pub fn open(
        pcm: impl Into<Sound>,
        device: Option<&str>,
        keep: Duration,
        events: Arc<Events>,
    ) -> Result<Self, AudioError> {
        let device = find_device(device)?;
        let device_id = device.id().ok().map(|i| i.to_string());
        let name = device_name(&device);
        let supported = device.default_output_config()?;
        let rate = supported.sample_rate();
        let (pcm, resampled_from) = Track::new(pcm.into(), rate).map_err(AudioError::Resample)?;
        let config = StreamConfig {
            channels: supported.channels(),
            sample_rate: rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let clock = Arc::new(Clock::new(rate, keep));
        let gain = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let (stream, tx, loads) = start_stream(
            &device,
            pcm.clone(),
            config,
            &clock,
            &events,
            &gain,
            Arc::new(AtomicI64::new(0)),
        )?;
        let time = TimeBase::calibrate(|| stream_ns(&stream));
        Ok(Self {
            stream: RefCell::new(stream),
            commands: RefCell::new(tx),
            clock,
            time,
            channels: Cell::new(config.channels),
            sample_rate: rate,
            resampled_from: Cell::new(resampled_from),
            events,
            gain,
            device_id,
            current_name: RefCell::new(name.clone()),
            device_name: name,
            pcm: RefCell::new(pcm),
            loads: RefCell::new(loads),
            replay: RefCell::new(Replay::default()),
        })
    }

    /// 換一首歌，輸出流不關（切歌時不必重開輸出流、不必等它空轉；Android 切歌慢）。
    /// 換好後是暫停狀態、播放頭在 0；A-B 循環與點擊音取消，速率照舊。時鐘、時間基準、事件都沿用同一個，
    /// 呼叫端手上的複本照樣有效：舊錨點清掉、記一筆「暫停在 0」，換好後馬上讀得到新歌的位置。
    /// 樣本轉成播放取樣率、建變速器都在呼叫端的執行緒做（回呼裡不配置）。
    pub fn load(&self, pcm: impl Into<Sound>) -> Result<(), AudioError> {
        let (pcm, resampled_from) =
            Track::new(pcm.into(), self.sample_rate).map_err(AudioError::Resample)?;
        let stretch = Stretch::new(pcm.channels(), self.sample_rate).ok_or(AudioError::Stretch)?;
        *self.pcm.borrow_mut() = pcm.clone();
        self.resampled_from.set(resampled_from);
        {
            let mut r = self.replay.borrow_mut();
            r.looping = None;
            r.clicks = None;
        }
        let rate = self
            .replay
            .borrow()
            .rate
            .map_or(1.0, |r| r.clamp(0.25, 2.0));
        self.clock.clear();
        self.clock.push(Anchor {
            at_ns: self.time.now_ns(),
            frame: 0.0,
            rate,
            playing: false,
        });
        // 輸出流已經停了（裝置拔掉）時送不出去：之後 reopen_default 用上面換好的樣本開
        let _ = self.loads.borrow().send(Loaded { pcm, stretch });
        Ok(())
    }

    /// 輸出流被外部停掉（裝置拔掉、系統換了預設裝置；[`Events::take_stopped`]）之後，改用系統預設的輸出裝置重開，
    /// 停在聲音停下的地方（最新一批錨點的位置）。重開後一律暫停。
    ///
    /// 時鐘（[`Self::clock`]）、時間基準（[`Self::time_base`]）、取樣率與 [`Self::events`] 都沿用同一個，呼叫端手上的
    /// 複本照樣有效：新輸出流的時刻先換成原本的時鐘再記錨點。所以新裝置要能用原本的取樣率開，不能時回
    /// [`AudioError::RateUnsupported`]，原本的狀態不動。速率、A-B 循環、點擊音照最後一次送的重設。
    /// [`Self::device_id`]、[`Self::device_name`] 仍是第一次開的裝置；現在的裝置看 [`Self::current_device_name`]。
    pub fn reopen_default(&self) -> Result<(), AudioError> {
        let device = find_device(None)?;
        let channels = channels_at(&device, self.sample_rate)?;
        let config = StreamConfig {
            channels,
            sample_rate: self.sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let pos = self
            .clock
            .newest()
            .map_or(0, |a| a.frame.max(0.0).round() as u64)
            .min(self.pcm.borrow().frames());
        let shift = Arc::new(AtomicI64::new(SHIFT_UNSET));
        let pcm = self.pcm.borrow().clone();
        let (stream, tx, loads) = start_stream(
            &device,
            pcm,
            config,
            &self.clock,
            &self.events,
            &self.gain,
            Arc::clone(&shift),
        )?;
        let tb = TimeBase::calibrate(|| stream_ns(&stream));
        // 舊的輸出流丟掉（之後不再有它的錨點與錯誤）
        drop(self.stream.replace(stream));
        *self.commands.borrow_mut() = tx;
        *self.loads.borrow_mut() = loads;
        self.channels.set(channels);
        let _ = self.events.take_stopped();
        // 舊錨點清掉、記一筆「停在 pos」：重開後馬上讀得到位置（新輸出流的第一批之前）
        self.clock.clear();
        let rate = self
            .replay
            .borrow()
            .rate
            .map_or(1.0, |r| r.clamp(0.25, 2.0));
        self.clock.push(Anchor {
            at_ns: self.time.now_ns(),
            frame: pos as f64,
            rate,
            playing: false,
        });
        shift.store(self.time.offset_from(&tb), Ordering::Release);
        self.send(Command::Seek(pos));
        let r = std::mem::take(&mut *self.replay.borrow_mut());
        if let Some(x) = r.rate {
            self.send(Command::Rate(x));
        }
        self.send(Command::Loop(r.looping));
        if r.clicks.is_some() {
            self.send(Command::Clicks(r.clicks));
        }
        *self.current_name.borrow_mut() = device_name(&device);
        Ok(())
    }

    /// 現在開著的裝置名稱（[`Self::reopen_default`] 之後可能和 [`Self::device_name`] 不同）。
    pub fn current_device_name(&self) -> String {
        self.current_name.borrow().clone()
    }

    pub fn events(&self) -> &Arc<Events> {
        &self.events
    }

    /// 音量（0～1；超出的夾到範圍內）。靜音＝0。
    pub fn set_gain(&self, gain: f32) {
        let g = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.gain.store(g.to_bits(), Ordering::Relaxed);
    }

    /// 開著的裝置（存進設定用的 id；取不到時 None）與名稱。
    pub fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// 現在聽到的位置（取樣序號，播放器的取樣率）與是否在播。
    pub fn position(&self) -> Option<Position> {
        self.clock.position_at(self.time.now_ns())
    }

    /// 已經停住：現在不在播，輸出路徑上排著的也都停在同一格（[`Clock::settled_at`]）。
    pub fn settled(&self) -> bool {
        self.clock.settled_at(self.time.now_ns())
    }

    pub fn send(&self, cmd: Command) {
        {
            let mut r = self.replay.borrow_mut();
            match &cmd {
                Command::Rate(x) => r.rate = Some(*x),
                Command::Loop(l) => r.looping = *l,
                Command::Clicks(c) => r.clicks.clone_from(c),
                _ => {}
            }
        }
        // 回呼那一端只在輸出流關閉時消失，那時送不送都沒有差別。
        let _ = self.commands.borrow().send(cmd);
    }

    pub fn clock(&self) -> &Arc<Clock> {
        &self.clock
    }

    pub fn time_base(&self) -> TimeBase {
        self.time
    }

    /// 現在的時鐘奈秒。
    pub fn now_ns(&self) -> u64 {
        self.time.now_ns()
    }

    /// 某個時刻的時鐘奈秒：別的執行緒記下的按鍵時刻（遊戲手把）換成同一個時鐘。
    pub fn ns_at(&self, at: std::time::Instant) -> u64 {
        self.time.at(at)
    }

    /// 輸出流自己的時鐘（cpal `Stream::now`）；只用來核對 [`TimeBase`]。
    pub fn stream_now_ns(&self) -> u64 {
        stream_ns(&self.stream.borrow())
    }

    /// 打點：現在按下的鍵，套用校正量後聽到的位置。
    pub fn stamp(&self, calibration_ns: i64) -> Option<Position> {
        self.clock.stamp(self.time.now_ns(), calibration_ns)
    }

    pub fn device_channels(&self) -> u16 {
        self.channels.get()
    }

    /// 播放用的取樣率（＝裝置的取樣率；取樣序號都以它計）。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 音檔原本的取樣率（有轉換時）。
    /// 這首歌有幾個取樣（播放取樣率；[`Self::load`] 換歌後是新的那首）。
    pub fn frames(&self) -> u64 {
        self.pcm.borrow().frames()
    }

    pub fn resampled_from(&self) -> Option<u32> {
        self.resampled_from.get()
    }
}

fn stream_ns(stream: &cpal::Stream) -> u64 {
    u64::try_from(stream.now().as_nanos()).unwrap_or(u64::MAX)
}

/// 一批最多預先配幾個取樣的緩衝（超過才在回呼裡加大）。
const PREALLOC_FRAMES: usize = 16_384;

/// 回呼的狀態：只在回呼的執行緒上動。
struct Render {
    pcm: Track,
    out_channels: usize,
    clock: Arc<Clock>,
    commands: Receiver<Command>,
    playing: bool,
    looping: Option<(u64, u64)>,
    rate: f64,
    /// 原速時：下一批第一個要輸出的取樣；變速時：上一次對齊的位置。
    pos: u64,
    stretch: Stretch,
    /// 變速時已經送進變速器的輸入結尾；`None` 表示還沒對齊。
    fed: Option<u64>,
    /// 變速時累積的小數輸入取樣。
    frac: f64,
    in_buf: Vec<f32>,
    out_buf: Vec<f32>,
    events: Arc<Events>,
    gain: Arc<AtomicU32>,
    /// 上一批結尾的音量（這一批從它變到新值）
    last_gain: f32,
    clicks: ClickMixer,
    /// 停著時的試聽（[`Command::Audition`]）
    snippet: Snippet,
    /// 回呼的時刻換成播放器時鐘要加多少（重開的輸出流才不是 0；[`SHIFT_UNSET`]＝還沒算好）
    shift: Arc<AtomicI64>,
    /// 換歌（[`Player::load`]）
    loads: Option<Receiver<Loaded>>,
}

impl Render {
    fn new(
        pcm: Track,
        out_channels: u16,
        clock: Arc<Clock>,
        commands: Receiver<Command>,
        stretch: Stretch,
        events: Arc<Events>,
        gain: Arc<AtomicU32>,
    ) -> Self {
        let ch = usize::from(pcm.channels());
        let rate = pcm.sample_rate();
        Self {
            pcm,
            out_channels: usize::from(out_channels.max(1)),
            clock,
            commands,
            playing: false,
            looping: None,
            rate: 1.0,
            pos: 0,
            stretch,
            fed: None,
            frac: 0.0,
            in_buf: Vec::with_capacity(PREALLOC_FRAMES * 2 * ch),
            out_buf: Vec::with_capacity(PREALLOC_FRAMES * ch),
            events,
            gain,
            last_gain: 1.0,
            clicks: ClickMixer::new(rate),
            snippet: Snippet::new(rate),
            shift: Arc::new(AtomicI64::new(0)),
            loads: None,
        }
    }

    fn frame_now(&self) -> u64 {
        self.head().max(0.0).round() as u64
    }

    fn stretching(&self) -> bool {
        self.rate != 1.0
    }

    /// 現在聽到（下一批開頭）的歌曲位置。
    fn head(&self) -> f64 {
        match self.fed {
            Some(fed) if self.stretching() => {
                fed as f64
                    - self.stretch.input_latency() as f64
                    - self.stretch.output_latency() as f64 * self.rate
            }
            _ => self.pos as f64,
        }
    }

    /// 換成另一首：暫停、播放頭在 0、A-B 循環與點擊音取消（速率照舊）。
    fn load(&mut self, l: Loaded, at_ns: u64) {
        self.pcm = l.pcm;
        self.stretch = l.stretch;
        self.pos = 0;
        self.fed = None;
        self.frac = 0.0;
        self.looping = None;
        self.clicks.set(None, 0);
        self.snippet.stop();
        if self.playing {
            self.playing = false;
            self.events.push(EventKind::Paused, 0);
        }
        self.clock.mark_jump(at_ns);
        self.events.push(EventKind::Seeked, 0);
    }

    /// 從「現在聽到的位置」重新開始（之後變速器要重新對齊）。
    fn settle(&mut self) {
        self.pos = self.head().max(0.0).round() as u64;
        self.fed = None;
    }

    fn fill(&mut self, out: &mut [f32], info: &OutputCallbackInfo) {
        let raw_ns = u64::try_from(info.timestamp().playback.as_nanos()).unwrap_or(u64::MAX);
        let shift = self.shift.load(Ordering::Acquire);
        if shift == SHIFT_UNSET {
            // 重開的輸出流還沒對好時鐘：先輸出靜音，指令留在佇列裡
            out.fill(0.0);
            return;
        }
        let at_ns = raw_ns.saturating_add_signed(shift);
        // 換歌先收（同一批裡跟著的「播放」才作用在新歌上）
        while let Some(l) = self.loads.as_ref().and_then(|r| r.try_recv().ok()) {
            self.load(l, at_ns);
        }
        while let Ok(cmd) = self.commands.try_recv() {
            match cmd {
                Command::Play => {
                    if !self.playing {
                        if self.pos >= self.pcm.frames() && self.fed.is_none() {
                            // 停在曲尾時按播放：從頭播
                            self.pos = 0;
                        }
                        self.playing = true;
                        self.snippet.stop();
                        self.events.push(EventKind::Started, self.frame_now());
                    }
                }
                Command::Pause => {
                    self.settle();
                    if self.playing {
                        self.playing = false;
                        self.events.push(EventKind::Paused, self.pos);
                    }
                }
                Command::Seek(f) => {
                    self.pos = f.min(self.pcm.frames());
                    self.fed = None;
                    self.clicks.seek(self.pos);
                    self.clock.mark_jump(at_ns);
                    self.events.push(EventKind::Seeked, self.pos);
                }
                Command::Loop(l) => self.looping = l.filter(|(a, b)| a < b),
                Command::Audition { at, frames } => {
                    if !self.playing && at < self.pcm.frames() {
                        self.snippet.start(at, frames);
                    }
                }
                Command::Clicks(at) => {
                    let pos = self.frame_now();
                    self.clicks.set(at, pos);
                }
                Command::Rate(r) => {
                    let r = if r.is_finite() {
                        r.clamp(0.25, 2.0)
                    } else {
                        1.0
                    };
                    if r != self.rate {
                        self.settle();
                        self.rate = r;
                    }
                }
            }
        }
        let frames = out.len() / self.out_channels;
        if !self.playing {
            self.anchor(at_ns, self.head());
            out.fill(0.0);
            if self.snippet.now.is_some() {
                self.snippet.mix(&self.pcm, out, self.out_channels);
                self.apply_gain(out);
            }
            return;
        }
        let start = self.head();
        if self.stretching() {
            self.fill_stretched(out, frames, at_ns);
        } else {
            self.fill_direct(out, frames, at_ns);
        }
        if self.clicks.active() {
            mix_clicks(&mut self.clicks, out, self.out_channels, start, self.rate);
        }
        self.apply_gain(out);
    }

    fn apply_gain(&mut self, out: &mut [f32]) {
        let g = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let from = self.last_gain;
        self.last_gain = g;
        if g == 1.0 && from == 1.0 {
            return;
        }
        let n = (out.len() / self.out_channels).max(1) as f32;
        for (i, frame) in out.chunks_exact_mut(self.out_channels).enumerate() {
            let k = from + (g - from) * ((i + 1) as f32 / n);
            for s in frame {
                *s *= k;
            }
        }
    }

    fn fill_direct(&mut self, out: &mut [f32], frames: usize, at_ns: u64) {
        let rate = f64::from(self.pcm.sample_rate());
        self.anchor(at_ns, self.pos as f64);
        let total = self.pcm.frames();
        for i in 0..frames {
            let t = at_ns + (i as f64 * 1e9 / rate) as u64;
            if let Some((a, b)) = self.looping
                && self.pos >= b
            {
                self.pos = a;
                self.anchor(t, a as f64);
                self.clock.mark_jump(t);
                self.events.push(EventKind::Wrapped, a);
                self.clicks.seek(a);
            }
            if self.pos >= total {
                // 播完了：停在結尾，之後的錨點都是暫停
                self.playing = false;
                self.anchor(t, total as f64);
                self.events.push(EventKind::Ended, total);
                out[i * self.out_channels..].fill(0.0);
                return;
            }
            let dst = &mut out[i * self.out_channels..(i + 1) * self.out_channels];
            self.pcm.frame(self.pos, |s| spread(s, dst));
            self.pos += 1;
        }
    }

    fn fill_stretched(&mut self, out: &mut [f32], frames: usize, at_ns: u64) {
        let total = self.pcm.frames();
        if let Some((a, b)) = self.looping
            && self.head() >= b as f64
        {
            self.pos = a;
            self.fed = None;
            self.clock.mark_jump(at_ns);
            self.events.push(EventKind::Wrapped, a);
        }
        let ch = usize::from(self.pcm.channels());
        let fed = match self.fed {
            Some(f) => f,
            None => {
                // 對齊：之後輸出的第一個取樣就是 pos
                let len = self.stretch.output_seek_length(self.rate) as u64;
                self.gather(self.pos, len);
                if !self.stretch.output_seek(&self.in_buf) {
                    out.fill(0.0);
                    return;
                }
                self.frac = 0.0;
                self.pos + len
            }
        };
        self.fed = Some(fed);
        let head = self.head();
        if head >= total as f64 {
            self.playing = false;
            self.pos = total;
            self.fed = None;
            self.anchor(at_ns, total as f64);
            self.events.push(EventKind::Ended, total);
            out.fill(0.0);
            return;
        }
        self.clock.push(Anchor {
            at_ns,
            frame: head,
            rate: self.rate,
            playing: true,
        });
        self.frac += frames as f64 * self.rate;
        let need = self.frac.floor() as u64;
        self.frac -= need as f64;
        self.gather(fed, need);
        self.out_buf.clear();
        self.out_buf.resize(frames * ch, 0.0);
        if !self.stretch.process(&self.in_buf, &mut self.out_buf) {
            out.fill(0.0);
            return;
        }
        self.fed = Some(fed + need);
        for (i, dst) in out.chunks_exact_mut(self.out_channels).enumerate() {
            spread(&self.out_buf[i * ch..(i + 1) * ch], dst);
        }
    }

    /// 把歌曲 `[from, from + len)` 放進 `in_buf`（超過結尾補靜音）。
    fn gather(&mut self, from: u64, len: u64) {
        let ch = usize::from(self.pcm.channels());
        let total = self.pcm.frames();
        self.in_buf.clear();
        let end = (from + len).min(total);
        if from < end {
            self.pcm.extend(from, end, &mut self.in_buf);
        }
        self.in_buf.resize(len as usize * ch, 0.0);
    }

    fn anchor(&self, at_ns: u64, frame: f64) {
        self.clock.push(Anchor {
            at_ns,
            frame,
            rate: self.rate,
            playing: self.playing,
        });
    }
}

/// 一個取樣的各聲道放到輸出：單聲道送到每個聲道；多出來的輸出聲道補靜音。
/// 點擊音：這一批第 i 個輸出取樣對到歌曲的 `start + i × 速率`（變速時照比例；位置往回跳（繞回）時重新找下一個）。
fn mix_clicks(clicks: &mut ClickMixer, out: &mut [f32], channels: usize, start: f64, rate: f64) {
    let mut prev: Option<u64> = None;
    for (i, frame) in out.chunks_exact_mut(channels.max(1)).enumerate() {
        let pos = (start + i as f64 * rate).max(0.0) as u64;
        if prev.is_some_and(|p| pos < p) {
            clicks.seek(pos);
        }
        prev = Some(pos);
        let v = clicks.sample(pos);
        if v != 0.0 {
            for s in frame.iter_mut() {
                *s = (*s + v).clamp(-1.0, 1.0);
            }
        }
    }
}

fn spread(src: &[f32], dst: &mut [f32]) {
    for (c, s) in dst.iter_mut().enumerate() {
        *s = if src.len() == 1 {
            src[0]
        } else {
            src.get(c).copied().unwrap_or(0.0)
        };
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod click_tests {
    use super::*;

    #[test]
    fn clicks_start_at_their_positions_and_follow_seeks() {
        let mut m = ClickMixer::new(48_000);
        let at: Arc<[u64]> = Arc::from(vec![100u64, 1_000, 5_000]);
        m.set(Some(at), 0);
        let mut out = vec![0.0f32; 2 * 2_000];
        mix_clicks(&mut m, &mut out, 2, 0.0, 1.0);
        // 第 100 個取樣前安靜，之後有聲音（兩個聲道一樣）
        assert!(out[..200].iter().all(|v| *v == 0.0));
        assert!(out[200..2 * 700].iter().any(|v| *v != 0.0));
        assert_eq!(out[2 * 101], out[2 * 101 + 1]);
        // 1000 也響了
        assert!(out[2 * 1_001..2 * 1_200].iter().any(|v| *v != 0.0));
        // 跳到 4900：下一個是 5000
        m.seek(4_900);
        let mut out = vec![0.0f32; 2 * 200];
        mix_clicks(&mut m, &mut out, 2, 4_900.0, 1.0);
        assert!(out[..2 * 100].iter().all(|v| *v == 0.0));
        assert!(out[2 * 100..].iter().any(|v| *v != 0.0));
        // 取消
        m.set(None, 0);
        let mut out = vec![0.0f32; 2 * 2_000];
        mix_clicks(&mut m, &mut out, 2, 0.0, 1.0);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    /// 試聽一小段：只響那一段、頭尾淡入淡出；響到一半換成別段先淡出再響下一段；超過曲尾就停。
    #[test]
    fn a_snippet_plays_only_its_own_part() {
        let pcm = Pcm {
            samples: vec![1.0f32; 48_000].into(),
            channels: 1,
            sample_rate: 48_000,
        };
        let pcm = Track::Pcm(pcm);
        let mut s = Snippet::new(48_000);
        let mut out = vec![0.0f32; 2 * 4_000];
        s.mix(&pcm, &mut out, 2);
        assert!(out.iter().all(|v| *v == 0.0), "沒叫就沒有聲音");
        s.start(1_000, 2_000);
        s.mix(&pcm, &mut out, 2);
        assert!(out[0] > 0.0 && out[0] < 0.01, "淡入 {}", out[0]);
        assert_eq!(out[2 * 1_000], 1.0);
        assert!(out[2 * 1_999] < 0.01, "淡出");
        assert!(out[2 * 2_000..].iter().all(|v| *v == 0.0));
        assert!(s.now.is_none());
        // 響到一半換一段
        s.start(0, 48_000);
        let mut out = vec![0.0f32; 1_000];
        s.mix(&pcm, &mut out, 1);
        s.start(10_000, 500);
        let mut out = vec![0.0f32; 2_000];
        s.mix(&pcm, &mut out, 1);
        assert!(out[239] < 0.01 && out[240] < 0.01, "先淡出、再從頭淡入");
        assert_eq!(out[240 + 250], 1.0);
        assert!(out[240 + 500..].iter().all(|v| *v == 0.0));
        // 靠近曲尾：到曲尾為止
        s.start(47_900, 4_800);
        let mut out = vec![0.0f32; 400];
        s.mix(&pcm, &mut out, 1);
        assert!(out[100..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn clicks_behind_the_position_do_not_ring_late() {
        let mut m = ClickMixer::new(48_000);
        m.set(Some(Arc::from(vec![10u64])), 0);
        // 一批跨過去很遠（例：變速 2 倍時從 50,000 開始）：太舊的不補響
        let mut out = vec![0.0f32; 400];
        mix_clicks(&mut m, &mut out, 1, 50_000.0, 2.0);
        assert!(out.iter().all(|v| *v == 0.0));
    }
}
