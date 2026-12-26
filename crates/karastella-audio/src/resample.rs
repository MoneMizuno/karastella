//! 取樣率轉換（tech-stack §1）：音檔與裝置的取樣率不同時，整首預先轉成裝置的取樣率。
//!
//! 用 rubato 的 FFT 同步轉換器；`process_all` 會修掉轉換器自己的啟動延遲，所以轉換後的第 n 個取樣
//! 仍對應原曲的 n × 新取樣率 ÷ 舊取樣率（SP3 驗）。三個平台行為一樣，不交給作業系統轉。
//!
//! 長的歌分段、多個核心一起轉（Android 切歌慢：Android 平板上 5 分鐘的歌整首轉要約 0.6 秒）。
//! 每段的起點取在「兩種取樣率的整數倍對齊點」（44.1 k→48 k 是每 147 個取樣＝輸出 160 個），前後各多轉一段重疊
//! 再切掉，所以接縫和整首一次轉的結果一樣（濾波器的暫態落在重疊裡；測試比對誤差 < 1e-4）。

use std::fmt;
use std::sync::Arc;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::player::Pcm;

#[derive(Debug)]
pub struct ResampleError(String);

impl fmt::Display for ResampleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "取樣率轉換失敗：{}", self.0)
    }
}

impl std::error::Error for ResampleError {}

/// 每段至少這麼多秒才分段（短的歌一次轉，開執行緒不划算）
const MIN_SEGMENT_SECS: usize = 8;
/// 每段前後多轉的重疊（輸入取樣數，至少這麼多；會取到對齊點的整數倍）：蓋過 FFT 轉換器濾波器的暫態
const OVERLAP_FRAMES: usize = 16_384;

/// 轉成 `target` Hz；本來就一樣時原樣回傳（不複製）。長的歌分段、照核心數一起轉。
pub fn resample(pcm: &Pcm, target: u32) -> Result<Pcm, ResampleError> {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    resample_in(pcm, target, cores)
}

/// [`resample`]，最多分 `segments` 段（測試用來指定段數）。
fn resample_in(pcm: &Pcm, target: u32, segments: usize) -> Result<Pcm, ResampleError> {
    if pcm.sample_rate == target {
        return Ok(pcm.clone());
    }
    let ch = usize::from(pcm.channels.max(1));
    let frames = pcm.samples.len() / ch;
    let (from, to) = (pcm.sample_rate as usize, target as usize);
    let g = gcd(from, to);
    // 對齊點：輸入每 `unit_in` 個取樣＝輸出剛好 `unit_out` 個
    let (unit_in, unit_out) = (from / g, to / g);
    let min_len = (MIN_SEGMENT_SECS * from).max(unit_in);
    let n = segments.clamp(1, (frames / min_len).max(1));
    if n == 1 {
        let out = convert(&pcm.samples[..frames * ch], ch, from, to)?;
        return Ok(Pcm {
            sample_rate: target,
            channels: pcm.channels,
            samples: Arc::from(out),
        });
    }
    let overlap = OVERLAP_FRAMES.div_ceil(unit_in) * unit_in;
    let step = (frames / n).div_ceil(unit_in) * unit_in;
    // 每段：（起點, 終點）；起點都在對齊點上，最後一段到曲尾
    let bounds: Vec<(usize, usize)> = (0..n)
        .map(|k| (k * step, if k + 1 == n { frames } else { (k + 1) * step }))
        .filter(|(a, b)| a < b)
        .collect();
    let samples = &pcm.samples[..frames * ch];
    let parts: Vec<Result<Vec<f32>, ResampleError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = bounds
            .iter()
            .map(|&(a, b)| {
                scope.spawn(move || {
                    let lead = overlap.min(a);
                    let tail = if b == frames {
                        0
                    } else {
                        overlap.min(frames - b)
                    };
                    let mut out =
                        convert(&samples[(a - lead) * ch..(b + tail) * ch], ch, from, to)?;
                    // 前面的重疊切掉（對齊點：剛好 lead ÷ unit_in × unit_out 個輸出取樣）
                    let skip = lead / unit_in * unit_out * ch;
                    let keep = if b == frames {
                        out.len().saturating_sub(skip)
                    } else {
                        (b - a) / unit_in * unit_out * ch
                    };
                    let end = (skip + keep).min(out.len());
                    out.truncate(end);
                    out.drain(..skip.min(end));
                    Ok(out)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(ResampleError("轉換的執行緒中斷".into())))
            })
            .collect()
    });
    let parts = parts.into_iter().collect::<Result<Vec<_>, _>>()?;
    let total: usize = parts.iter().map(Vec::len).sum();
    let mut joined: Vec<f32> = Vec::with_capacity(total);
    for part in parts {
        joined.extend_from_slice(&part);
    }
    Ok(Pcm {
        sample_rate: target,
        channels: pcm.channels,
        samples: Arc::from(joined),
    })
}

/// 一段交錯樣本整段轉（`process_all`：修掉轉換器的啟動延遲、補完結尾）。
fn convert(samples: &[f32], ch: usize, from: usize, to: usize) -> Result<Vec<f32>, ResampleError> {
    let err = |e: &dyn fmt::Display| ResampleError(e.to_string());
    let frames = samples.len() / ch;
    let input = InterleavedSlice::new(samples, ch, frames).map_err(|e| err(&e))?;
    let mut r = Fft::<f32>::new(from, to, 1024, ch, FixedSync::Input).map_err(|e| err(&e))?;
    let out = r.process_all(&input, frames, None).map_err(|e| err(&e))?;
    Ok(out.take_data())
}

/// 管線每段多長（秒；起點取到對齊點）。解碼約每 10 ms 解出這麼多，轉一段約 20～30 ms（Android 平板），同時在轉的約兩三段。
const PIPELINE_SEGMENT_SECS: usize = 10;

/// 邊解碼邊轉：換歌時不必等整首解完才開始轉（Android 平板上 5 分鐘的歌解碼約 0.3 秒、轉約 0.25 秒）。
/// 解碼端每解出一批就 [`Pipeline::feed`] 目前解出的全部取樣；某一段連同後面的重疊都到齊了，就複製出來交給
/// 另一個執行緒轉。解完 [`Pipeline::finish`]：剩下的段轉完、依序接起來。分段的算法和 [`resample`] 一樣
/// （起點在對齊點、前後多轉重疊再切掉），結果和整首一次轉的一樣。
pub struct Pipeline {
    from: usize,
    to: usize,
    ch: usize,
    unit_in: usize,
    unit_out: usize,
    overlap: usize,
    step: usize,
    /// 下一段的編號（第 k 段是 [k × step, (k+1) × step)）
    next: usize,
    jobs: Vec<std::thread::JoinHandle<Result<Vec<f32>, ResampleError>>>,
}

impl Pipeline {
    /// `from` 轉成 `to`，`channels` 聲道。兩邊一樣時 None（不用轉）。
    #[must_use]
    pub fn new(from: u32, to: u32, channels: u16) -> Option<Pipeline> {
        if from == to || from == 0 || to == 0 {
            return None;
        }
        let (from, to) = (from as usize, to as usize);
        let g = gcd(from, to);
        let (unit_in, unit_out) = (from / g, to / g);
        Some(Pipeline {
            from,
            to,
            ch: usize::from(channels.max(1)),
            unit_in,
            unit_out,
            overlap: OVERLAP_FRAMES.div_ceil(unit_in) * unit_in,
            step: (PIPELINE_SEGMENT_SECS * from).div_ceil(unit_in) * unit_in,
            next: 0,
            jobs: Vec::new(),
        })
    }

    /// 第 `k` 段：從 `all`（交錯排列）複製出要的範圍（前後重疊在內），交給一個執行緒轉。`end`＝這一段的終點（取樣框）。
    fn spawn(&mut self, all: &[f32], k: usize, end: usize, last: bool) {
        let frames = all.len() / self.ch;
        let a = k * self.step;
        let lead = self.overlap.min(a);
        let tail = if last {
            0
        } else {
            self.overlap.min(frames - end)
        };
        let part = all[(a - lead) * self.ch..(end + tail) * self.ch].to_vec();
        let (ch, from, to) = (self.ch, self.from, self.to);
        let skip = lead / self.unit_in * self.unit_out * ch;
        let keep = (!last).then(|| (end - a) / self.unit_in * self.unit_out * ch);
        self.jobs.push(std::thread::spawn(move || {
            let mut out = convert(&part, ch, from, to)?;
            let keep = keep.unwrap_or_else(|| out.len().saturating_sub(skip));
            let end = (skip + keep).min(out.len());
            out.truncate(end);
            out.drain(..skip.min(end));
            Ok(out)
        }));
    }

    /// 解碼端目前解出的全部取樣（交錯排列）：到齊的段交出去轉。
    pub fn feed(&mut self, all: &[f32]) {
        let frames = all.len() / self.ch;
        while frames >= (self.next + 1) * self.step + self.overlap {
            let (k, end) = (self.next, (self.next + 1) * self.step);
            self.spawn(all, k, end, false);
            self.next += 1;
        }
    }

    /// 解完了：剩下的（最後一段到曲尾）也轉，全部依序接起來。
    pub fn finish(mut self, all: &[f32]) -> Result<Pcm, ResampleError> {
        let frames = all.len() / self.ch;
        if frames == 0 && self.jobs.is_empty() {
            return Ok(Pcm {
                sample_rate: self.to as u32,
                channels: u16::try_from(self.ch).unwrap_or(u16::MAX),
                samples: Arc::from(Vec::new()),
            });
        }
        // 還沒交出去的整段（後面的重疊不夠，只能拿到曲尾為止）與最後一段
        while (self.next + 1) * self.step < frames {
            let (k, end) = (self.next, (self.next + 1) * self.step);
            self.spawn(all, k, end, false);
            self.next += 1;
        }
        if self.next * self.step < frames || self.jobs.is_empty() {
            let k = self.next;
            self.spawn(all, k, frames, true);
        }
        let mut joined: Vec<f32> = Vec::new();
        for j in self.jobs.drain(..) {
            let part = j
                .join()
                .unwrap_or_else(|_| Err(ResampleError("轉換的執行緒中斷".into())))?;
            joined.extend_from_slice(&part);
        }
        Ok(Pcm {
            sample_rate: self.to as u32,
            channels: u16::try_from(self.ch).unwrap_or(u16::MAX),
            samples: Arc::from(joined),
        })
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn impulse_at(rate: u32, frames: usize, at: usize) -> Pcm {
        let mut s = vec![0.0f32; frames];
        s[at] = 1.0;
        Pcm {
            sample_rate: rate,
            channels: 1,
            samples: Arc::from(s),
        }
    }

    fn argmax(x: &[f32]) -> usize {
        x.iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, _)| i)
            .unwrap()
    }

    #[test]
    fn keeps_time_alignment_both_ways() {
        // 44.1 kHz 第 30 000 個取樣（約 680.27 ms）→ 48 kHz 應在第 32 653 個附近
        let out = resample(&impulse_at(44_100, 44_100, 30_000), 48_000).unwrap();
        assert_eq!(out.sample_rate, 48_000);
        assert!(
            (out.frames() as i64 - 48_000).abs() <= 1,
            "{}",
            out.frames()
        );
        let expect = 30_000.0 * 48_000.0 / 44_100.0;
        assert!((argmax(&out.samples) as f64 - expect).abs() <= 1.0);

        let back = resample(&impulse_at(48_000, 48_000, 30_000), 44_100).unwrap();
        let expect = 30_000.0 * 44_100.0 / 48_000.0;
        assert!((argmax(&back.samples) as f64 - expect).abs() <= 1.0);
    }

    /// 有起伏的合成訊號（幾個正弦＋簡單的偽隨機雜訊），兩聲道
    fn music_like(rate: u32, secs: usize) -> Pcm {
        let n = rate as usize * secs;
        let mut seed = 12_345u32;
        let mut s = Vec::with_capacity(n * 2);
        for i in 0..n {
            let t = i as f32 / rate as f32;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5;
            let v = 0.3 * (t * 440.0 * std::f32::consts::TAU).sin()
                + 0.2 * (t * 3_150.0 * std::f32::consts::TAU).sin()
                + 0.1 * noise;
            s.push(v);
            s.push(-v * 0.5);
        }
        Pcm {
            sample_rate: rate,
            channels: 2,
            samples: Arc::from(s),
        }
    }

    #[test]
    fn segments_join_like_one_pass() {
        // 分段一起轉的結果和整首一次轉一樣（長度、每個取樣；兩個方向、幾種段數）
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (44_100, 96_000)] {
            let pcm = music_like(from, 40);
            let one = resample_in(&pcm, to, 1).unwrap();
            for segs in [2, 3, 5] {
                let many = resample_in(&pcm, to, segs).unwrap();
                assert_eq!(
                    many.samples.len(),
                    one.samples.len(),
                    "{from}→{to}、{segs} 段"
                );
                let worst = one
                    .samples
                    .iter()
                    .zip(many.samples.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(worst < 1e-4, "{from}→{to}、{segs} 段：最大差 {worst}");
            }
        }
    }

    #[test]
    fn short_songs_stay_in_one_piece() {
        // 比一段的下限短：一次轉（段數給再多也一樣）
        let pcm = music_like(44_100, 3);
        let a = resample_in(&pcm, 48_000, 1).unwrap();
        let b = resample_in(&pcm, 48_000, 8).unwrap();
        assert_eq!(a.samples, b.samples);
    }

    /// 管線：一批一批餵（大小不一，像解碼器的封包），結果和整首一次轉一樣。
    fn piped(pcm: &Pcm, to: u32, batch: usize) -> Pcm {
        let mut p = super::Pipeline::new(pcm.sample_rate, to, pcm.channels).unwrap();
        let all = &pcm.samples[..];
        let mut n = 0;
        let mut k = 0usize;
        while n < all.len() {
            // 批次大小在 batch 的 0.5～1.5 倍之間變（取樣框的整數倍）
            let size = (batch / 2 + (k * 7919) % batch.max(1)) * 2;
            n = (n + size.max(2)).min(all.len());
            p.feed(&all[..n]);
            k += 1;
        }
        p.finish(all).unwrap()
    }

    #[test]
    fn pipeline_matches_one_pass() {
        // 長（多段、最後一段不滿）、剛好幾段、比一段短；兩個方向
        for (from, to, secs) in [
            (44_100, 48_000, 37),
            (48_000, 44_100, 30),
            (44_100, 48_000, 3),
        ] {
            let pcm = music_like(from, secs);
            let one = resample_in(&pcm, to, 1).unwrap();
            for batch in [1_152, 4_096, 100_000] {
                let got = piped(&pcm, to, batch);
                assert_eq!(
                    got.samples.len(),
                    one.samples.len(),
                    "{from}→{to}、{secs} 秒、批次 {batch}"
                );
                let worst = one
                    .samples
                    .iter()
                    .zip(got.samples.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    worst < 1e-4,
                    "{from}→{to}、{secs} 秒、批次 {batch}：最大差 {worst}"
                );
            }
        }
    }

    #[test]
    fn pipeline_handles_nothing_and_same_rate() {
        assert!(super::Pipeline::new(48_000, 48_000, 2).is_none());
        let p = super::Pipeline::new(44_100, 48_000, 2).unwrap();
        assert!(p.finish(&[]).unwrap().samples.is_empty());
    }

    #[test]
    fn same_rate_is_untouched() {
        let p = impulse_at(48_000, 100, 5);
        let q = resample(&p, 48_000).unwrap();
        assert!(Arc::ptr_eq(&p.samples, &q.samples));
    }
}
