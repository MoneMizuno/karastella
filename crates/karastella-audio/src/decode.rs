//! 解碼（tech-stack §1）：整首解成記憶體裡的 PCM，跳轉、拖曳試聽、循環才能精確到取樣。
//!
//! 用 Symphonia，開 gapless：MP3／AAC 編碼器在開頭插的延遲（priming）與結尾的補白由解碼器修掉，
//! 所以 PCM 的第 0 個取樣就是原曲的第 0 個取樣（SP3 驗）。Symphonia 0.6 讀 MP4 時不套用
//! edit list／iTunSMPB，那時由 [`crate::mp4_gapless`] 補修。
//! 檔案由呼叫端讀成位元組（產品的檔案 I/O 一律經過核心的沙箱閘門），這裡不開檔。

use std::fmt;
use std::io::Cursor;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::player::Pcm;

/// 解碼的結果。
pub struct Decoded {
    pub pcm: Pcm,
    /// 音檔本身的取樣率（[`decode_at`] 邊解邊轉時 `pcm` 已經是目標取樣率，這裡仍是原本的）。
    pub source_rate: u32,
    /// 原本的取樣率下一共幾個取樣框（修剪之後）：曲長照它算。
    pub source_frames: u64,
    /// 容器或編碼資訊宣告的開頭延遲與結尾補白（取樣數；沒有宣告是 `None`）。已經修掉了，只是記下來。
    pub delay: Option<u32>,
    pub padding: Option<u32>,
    /// 由 MP4 的 edit list／iTunSMPB 補修的量（解碼器沒有修時）。
    pub mp4_gapless: Option<crate::mp4_gapless::Gapless>,
    /// 壞掉而略過的封包數。
    pub skipped_packets: u32,
}

#[derive(Debug)]
pub enum DecodeError {
    /// 認不出格式或沒有音軌。
    Unrecognized(String),
    /// 解碼器不支援這個編碼。
    Unsupported(String),
    /// 解到一半失敗。
    Failed(String),
    /// 解出來（或轉成目標的取樣率之後）的取樣超過上限（交錯排列的 f32 個數）。
    TooLarge { limit_samples: usize },
    /// 呼叫端取消了。
    Cancelled,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unrecognized(m) => write!(f, "認不出音訊格式：{m}"),
            Self::Unsupported(m) => write!(f, "不支援的音訊編碼：{m}"),
            Self::Failed(m) => write!(f, "音訊解碼失敗：{m}"),
            Self::TooLarge { limit_samples } => {
                write!(f, "音檔太長：解出來超過 {limit_samples} 個取樣")
            }
            Self::Cancelled => write!(f, "已取消"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// 把整個音訊檔解成交錯排列的 f32。`extension` 是副檔名（不含點），幫忙猜格式。
pub fn decode(bytes: Vec<u8>, extension: Option<&str>) -> Result<Decoded, DecodeError> {
    decode_with(bytes, extension, usize::MAX, &mut |_| true)
}

/// 同 [`decode`]，另有取樣數的上限（交錯排列的 f32 個數；超過就停，回 [`DecodeError::TooLarge`]）與進度：
/// `progress(已完成的比例)` 每解完一段呼叫一次（音檔沒寫總長時是 None），回 false 就停（[`DecodeError::Cancelled`]）。
pub fn decode_with(
    bytes: Vec<u8>,
    extension: Option<&str>,
    max_samples: usize,
    progress: &mut dyn FnMut(Option<f64>) -> bool,
) -> Result<Decoded, DecodeError> {
    decode_impl(bytes, extension, max_samples, None, progress)
}

/// 原檔最多解幾個取樣：呼叫端給的上限，和轉成 `target` 之後放得下的（`most`；轉成較高的取樣率會變大），取小的。
fn source_limit(max_samples: usize, rate: u32, target: Option<u32>, most: usize) -> usize {
    let Some(t) = target.filter(|t| *t > rate) else {
        return max_samples;
    };
    let n = most as u128 * u128::from(rate) / u128::from(t);
    max_samples.min(usize::try_from(n).unwrap_or(usize::MAX))
}

/// 同 [`decode_with`]，解出來直接是 `target` Hz：一邊解碼、一邊把解好的段交給其他核心
/// 轉取樣率（[`crate::resample::Pipeline`]），解完只剩最後一段要轉；結果和解完再整首轉一樣。
/// 原本取樣率的那一份不必整首留著，長的歌少用一半以上的記憶體。
pub fn decode_at(
    bytes: Vec<u8>,
    extension: Option<&str>,
    max_samples: usize,
    target: u32,
    progress: &mut dyn FnMut(Option<f64>) -> bool,
) -> Result<Decoded, DecodeError> {
    let mut d = decode_impl(bytes, extension, max_samples, Some(target), progress)?;
    if d.pcm.sample_rate != target {
        d.pcm = crate::resample::resample(&d.pcm, target)
            .map_err(|e| DecodeError::Failed(e.to_string()))?;
    }
    Ok(d)
}

/// 檔頭寫的取樣率與聲道數在這個範圍才收：壞檔可能寫 0（除以零）或大得離譜（轉換器照它配記憶體）。
const RATES: std::ops::RangeInclusive<u32> = 1_000..=1_536_000;
const CHANNELS: std::ops::RangeInclusive<usize> = 1..=64;
/// 解出來的取樣一塊一塊收，一塊這麼多個（4 MB）。
const BLOCK: usize = 1 << 20;

/// 解出來的取樣往哪裡去。
enum Sink {
    Pipe(crate::resample::Pipeline),
    /// 收成一塊一塊的：整首多長不一定先知道，用一個越長越大的 `Vec`，加大時新舊兩份會同時在記憶體裡
    Blocks(Vec<Vec<f32>>),
}

impl Sink {
    fn push(&mut self, s: &[f32]) {
        match self {
            Sink::Pipe(p) => p.feed(s),
            Sink::Blocks(all) => match all.last_mut() {
                Some(b) if b.capacity() - b.len() >= s.len() => b.extend_from_slice(s),
                _ => {
                    let mut b = Vec::with_capacity(BLOCK.max(s.len()));
                    b.extend_from_slice(s);
                    all.push(b);
                }
            },
        }
    }
}

/// 開頭丟掉幾個取樣、之後總共留幾個（交錯排列的個數）；一批一批過。
struct Trim {
    skip: usize,
    keep: usize,
}

impl Trim {
    fn pass<'a>(&mut self, s: &'a [f32]) -> &'a [f32] {
        let from = self.skip.min(s.len());
        self.skip -= from;
        let n = self.keep.min(s.len() - from);
        self.keep -= n;
        &s[from..from + n]
    }
}

fn decode_impl(
    bytes: Vec<u8>,
    extension: Option<&str>,
    max_samples: usize,
    target: Option<u32>,
    progress: &mut dyn FnMut(Option<f64>) -> bool,
) -> Result<Decoded, DecodeError> {
    // MP4 的 gapless 資訊先讀起來（位元組等一下要交給解碼器）
    let mp4_raw = if bytes.get(4..8) == Some(b"ftyp".as_slice()) {
        crate::mp4_gapless::scan(&bytes)
    } else {
        None
    };
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::Unrecognized(e.to_string()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| DecodeError::Unrecognized("沒有音軌".into()))?;
    let track_id = track.id;
    let total_frames = track.num_frames.filter(|n| *n > 0);
    let (delay, padding) = (track.delay, track.padding);
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| DecodeError::Unsupported("沒有音訊參數".into()))?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default().gapless(true))
        .map_err(|e| DecodeError::Unsupported(e.to_string()))?;

    let mut scratch: Vec<f32> = Vec::new();
    // 解出來的取樣數（修剪之前、之後）
    let (mut count, mut kept) = (0usize, 0usize);
    let mut spec: Option<(u32, usize)> = None;
    let mut skipped = 0u32;
    let mut packets = 0u32;
    let mut sink = Sink::Blocks(Vec::new());
    let mut limit = max_samples;
    // 解碼器沒有修 MP4 的 priming 時自己修（知道取樣率之後才算得出要丟幾個）
    let mut trim = Trim {
        skip: 0,
        keep: usize::MAX,
    };
    let mut mp4_gapless = None;
    loop {
        packets = packets.wrapping_add(1);
        if packets.is_multiple_of(64) {
            let done = match (total_frames, spec) {
                (Some(n), Some((_, ch))) if ch > 0 => {
                    Some(((count / ch) as f64 / n as f64).min(1.0))
                }
                _ => None,
            };
            if !progress(done) {
                return Err(DecodeError::Cancelled);
            }
        }
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::DecodeError(_)) => {
                skipped += 1;
                continue;
            }
            Err(e) => return Err(DecodeError::Failed(e.to_string())),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let s = buf.spec();
                let this = (s.rate(), s.channels().count());
                match spec {
                    None => {
                        if !RATES.contains(&this.0) || !CHANNELS.contains(&this.1) {
                            return Err(DecodeError::Unsupported(format!(
                                "取樣率 {} Hz、{} 個聲道",
                                this.0, this.1
                            )));
                        }
                        spec = Some(this);
                        limit = source_limit(
                            max_samples,
                            this.0,
                            target,
                            crate::resample::MAX_RESAMPLED,
                        );
                        if delay.is_none()
                            && let Some(raw) = mp4_raw
                        {
                            let g = raw.at_rate(this.0);
                            let n = |f: u64| {
                                usize::try_from(f)
                                    .unwrap_or(usize::MAX)
                                    .saturating_mul(this.1)
                            };
                            trim = Trim {
                                skip: n(g.skip),
                                keep: g.keep.map_or(usize::MAX, n),
                            };
                            mp4_gapless = Some(g);
                        }
                        if let Some(p) = target.and_then(|t| {
                            let ch = u16::try_from(this.1).unwrap_or(u16::MAX);
                            crate::resample::Pipeline::new(this.0, t, ch)
                        }) {
                            sink = Sink::Pipe(p);
                        }
                    }
                    Some(prev) if prev != this => {
                        return Err(DecodeError::Unsupported("中途改變取樣率或聲道數".into()));
                    }
                    Some(_) => {}
                }
                scratch.resize(buf.samples_interleaved(), 0.0);
                buf.copy_to_slice_interleaved(&mut scratch);
                count = count.saturating_add(scratch.len());
                if count > limit {
                    return Err(DecodeError::TooLarge {
                        limit_samples: limit,
                    });
                }
                let part = trim.pass(&scratch);
                kept += part.len();
                sink.push(part);
            }
            Err(SymError::DecodeError(_)) => skipped += 1,
            Err(e) => return Err(DecodeError::Failed(e.to_string())),
        }
    }
    let (rate, channels) = spec.ok_or_else(|| DecodeError::Failed("沒有任何取樣".into()))?;
    let pcm = match sink {
        Sink::Pipe(p) => p.finish().map_err(|e| DecodeError::Failed(e.to_string()))?,
        Sink::Blocks(all) => Pcm {
            sample_rate: rate,
            channels: u16::try_from(channels).unwrap_or(u16::MAX),
            samples: crate::resample::join(all),
        },
    };
    Ok(Decoded {
        pcm,
        source_rate: rate,
        source_frames: (kept / channels) as u64,
        delay,
        padding,
        mp4_gapless,
        skipped_packets: skipped,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 16 位元 PCM 的 WAV。
    fn wav(rate: u32, ch: u16, s: &[i16]) -> Vec<u8> {
        let data = (s.len() * 2) as u32;
        let mut o = Vec::new();
        o.extend_from_slice(b"RIFF");
        o.extend_from_slice(&(36 + data).to_le_bytes());
        o.extend_from_slice(b"WAVEfmt ");
        o.extend_from_slice(&16u32.to_le_bytes());
        o.extend_from_slice(&1u16.to_le_bytes());
        o.extend_from_slice(&ch.to_le_bytes());
        o.extend_from_slice(&rate.to_le_bytes());
        o.extend_from_slice(&rate.wrapping_mul(u32::from(ch) * 2).to_le_bytes());
        o.extend_from_slice(&(ch * 2).to_le_bytes());
        o.extend_from_slice(&16u16.to_le_bytes());
        o.extend_from_slice(b"data");
        o.extend_from_slice(&data.to_le_bytes());
        for v in s {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o
    }

    #[test]
    fn wav_decodes_sample_exact_from_the_first_sample() {
        // 第 0 個取樣就有值：開頭若被多插或吃掉任何取樣，這裡會對不上
        let src: Vec<i16> = (0..9_001)
            .map(|i| ((i * 37) % 2001 - 1000) as i16)
            .collect();
        let d = decode(wav(44_100, 1, &src), Some("wav")).unwrap();
        assert_eq!((d.pcm.sample_rate, d.pcm.channels), (44_100, 1));
        assert_eq!(d.pcm.samples.len(), src.len());
        for (a, b) in d.pcm.samples.iter().zip(&src) {
            assert!((a - f32::from(*b) / 32768.0).abs() < 1e-6);
        }
    }

    #[test]
    fn decode_at_equals_decode_then_resample() {
        // 25 秒、兩聲道（比管線的一段長，會分好幾段邊解邊轉）：和解完再整首轉一樣
        let n = 44_100 * 25;
        let src: Vec<i16> = (0..n * 2)
            .map(|i| {
                let t = (i / 2) as f32 / 44_100.0;
                let v = (t * 440.0 * std::f32::consts::TAU).sin() * 0.4
                    + (t * 2_750.0 * std::f32::consts::TAU).sin() * 0.2;
                (v * if i % 2 == 0 { 30_000.0 } else { -15_000.0 }) as i16
            })
            .collect();
        let bytes = wav(44_100, 2, &src);
        let whole = decode(bytes.clone(), Some("wav")).unwrap();
        let want = crate::resample::resample(&whole.pcm, 48_000).unwrap();
        let got = decode_at(bytes, Some("wav"), usize::MAX, 48_000, &mut |_| true).unwrap();
        assert_eq!((got.pcm.sample_rate, got.source_rate), (48_000, 44_100));
        assert_eq!(got.source_frames, whole.pcm.frames());
        assert_eq!(got.pcm.samples.len(), want.samples.len());
        let worst = want
            .samples
            .iter()
            .zip(got.pcm.samples.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-4, "最大差 {worst}");
        // 本來就是目標取樣率：原樣
        let same = decode_at(
            wav(48_000, 1, &[1, 2, 3]),
            None,
            usize::MAX,
            48_000,
            &mut |_| true,
        )
        .unwrap();
        assert_eq!((same.pcm.sample_rate, same.pcm.frames()), (48_000, 3));
    }

    #[test]
    fn trimming_batch_by_batch_equals_trimming_the_whole() {
        let all: Vec<f32> = (0..1000u16).map(f32::from).collect();
        for (skip, keep) in [
            (0, usize::MAX),
            (0, 0),
            (7, 100),
            (130, 700),
            (999, 5),
            (2000, 5),
            (300, 5000),
        ] {
            let mut want = all.clone();
            want.drain(..skip.min(want.len()));
            want.truncate(keep);
            for size in [1, 64, 130, 1000] {
                let mut t = Trim { skip, keep };
                let got: Vec<f32> = all.chunks(size).flat_map(|c| t.pass(c).to_vec()).collect();
                assert_eq!(got, want, "丟 {skip}、留 {keep}、一批 {size}");
            }
        }
    }

    #[test]
    fn blocks_keep_every_sample_in_order() {
        // 比一塊長、批次大小不整齊，還有一批就比一塊大的
        let mut sink = Sink::Blocks(Vec::new());
        let (mut n, mut want) = (0u32, Vec::new());
        for size in [3usize, BLOCK - 1, 5, 4096, BLOCK + 7, 0, 11] {
            let part: Vec<f32> = (0..size)
                .map(|_| {
                    n += 1;
                    (n % 65_521) as f32
                })
                .collect();
            sink.push(&part);
            want.extend(part);
        }
        let Sink::Blocks(all) = sink else {
            unreachable!()
        };
        assert!(all.len() > 1);
        assert!(crate::resample::join(all)[..] == want[..]);
        assert!(crate::resample::join(Vec::new()).is_empty());
    }

    #[test]
    fn absurd_headers_are_refused() {
        // 檔頭寫的取樣率是 0 或大得離譜：說明原因，不除以零、不照它配記憶體
        for rate in [0, 1, 999, 4_000_000_000, u32::MAX] {
            let got = decode_at(
                wav(rate, 1, &[1; 500]),
                Some("wav"),
                usize::MAX,
                48_000,
                &mut |_| true,
            );
            assert!(got.is_err(), "{rate}");
        }
        assert!(decode(wav(44_100, 0, &[1; 500]), Some("wav")).is_err());
    }

    #[test]
    fn stereo_stays_interleaved() {
        let src: Vec<i16> = vec![100, -100, 200, -200, 300, -300];
        let d = decode(wav(48_000, 2, &src), None).unwrap();
        assert_eq!(d.pcm.channels, 2);
        assert_eq!(d.pcm.frames(), 3);
        assert!(d.pcm.samples[1] < 0.0 && d.pcm.samples[2] > 0.0);
    }

    #[test]
    fn limit_and_cancel_stop_decoding() {
        let src = vec![1000i16; 200_000];
        assert!(matches!(
            decode_with(wav(8_000, 1, &src), Some("wav"), 50_000, &mut |_| true),
            Err(DecodeError::TooLarge {
                limit_samples: 50_000
            })
        ));
        // 邊解邊轉時，呼叫端的上限一樣是看原檔，不看轉完的大小
        let at = |max| decode_at(wav(8_000, 1, &src), Some("wav"), max, 48_000, &mut |_| true);
        assert!(matches!(
            at(199_999),
            Err(DecodeError::TooLarge {
                limit_samples: 199_999
            })
        ));
        assert_eq!(at(200_000).unwrap().source_frames, 200_000);
        // 轉完的另有上限：電腦上，一般長度的歌換成 192 kHz 的裝置也照開；檔頭寫 8 kHz 的長錄音照比例提早停
        let pc = |rate, to| source_limit(1 << 29, rate, Some(to), 1 << 31);
        assert_eq!(pc(44_100, 48_000), 1 << 29);
        assert!(pc(44_100, 192_000) >= 44_100 * 2 * 60 * 90);
        assert_eq!(pc(96_000, 44_100), 1 << 29);
        assert_eq!(pc(8_000, 192_000), (1 << 31) / 24);
        assert_eq!(source_limit(1 << 29, 8_000, None, 1 << 31), 1 << 29);
        let mut seen = Vec::new();
        let r = decode_with(wav(8_000, 1, &src), Some("wav"), usize::MAX, &mut |p| {
            seen.push(p);
            seen.len() < 2
        });
        assert!(matches!(r, Err(DecodeError::Cancelled)));
        // WAV 有寫總長：進度是比例
        assert!(
            seen.iter()
                .all(|p| p.is_some_and(|v| (0.0..=1.0).contains(&v)))
        );
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(matches!(
            decode(vec![0x42; 4096], Some("mp3")),
            Err(DecodeError::Unrecognized(_)) | Err(DecodeError::Failed(_))
        ));
        assert!(decode(Vec::new(), None).is_err());
    }
}
