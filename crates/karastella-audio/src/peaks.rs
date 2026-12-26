//! 波形的峰值金字塔（SP4 驗過做法）：第 k 層每一格是 `32 × 2^k` 個取樣（各聲道合起來）的
//! 最小值與最大值。查一段時間畫成 w 個像素時，挑「每格不比一個像素大」的最粗那層，成本只跟像素寬度有關、
//! 和歌曲長度無關。
//!
//! 畫面端不逐取樣運算（tech-stack §3：Python 只當膠水）：[`Peaks::render`] 直接畫成一塊影像（每個像素一個
//! 32 位元的 ARGB，Qt 的 `QImage.Format_ARGB32`），畫面只要貼上去。

use crate::player::Pcm;

/// 最細那層每格幾個取樣。
const BASE: usize = 32;
/// 畫的時候最多放大幾倍（很小聲的歌也看得到起伏，但不會把雜訊放到滿格）。
const MAX_BOOST: f32 = 8.0;

pub struct Peaks {
    sample_rate: u32,
    /// (每格幾個取樣, 最小值, 最大值)
    levels: Vec<(usize, Vec<f32>, Vec<f32>)>,
    /// 整首的最大絕對值（畫的時候用來放大）
    peak: f32,
}

impl Peaks {
    /// 從交錯排列的 PCM 建（各聲道合起來取最小與最大）。
    pub fn build(pcm: &Pcm) -> Peaks {
        let ch = usize::from(pcm.channels.max(1));
        let frames = pcm.samples.len() / ch;
        let bins = frames.div_ceil(BASE);
        let mut mins = Vec::with_capacity(bins);
        let mut maxs = Vec::with_capacity(bins);
        let mut peak = 0f32;
        for chunk in pcm.samples[..frames * ch].chunks(BASE * ch) {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for &v in chunk {
                let v = if v.is_finite() { v } else { 0.0 };
                lo = lo.min(v);
                hi = hi.max(v);
            }
            peak = peak.max(lo.abs()).max(hi.abs());
            mins.push(lo);
            maxs.push(hi);
        }
        let mut levels = Vec::new();
        let mut per = BASE;
        loop {
            let next = (mins.len() > 1).then(|| {
                (
                    mins.chunks(2)
                        .map(|c| c.iter().copied().fold(f32::MAX, f32::min))
                        .collect::<Vec<_>>(),
                    maxs.chunks(2)
                        .map(|c| c.iter().copied().fold(f32::MIN, f32::max))
                        .collect::<Vec<_>>(),
                )
            });
            levels.push((per, mins, maxs));
            match next {
                Some((a, b)) if per < 1 << 22 => {
                    mins = a;
                    maxs = b;
                    per *= 2;
                }
                _ => break,
            }
        }
        Peaks {
            sample_rate: pcm.sample_rate.max(1),
            levels,
            peak,
        }
    }

    /// `[t0_ms, t1_ms)` 畫成 `width` 個像素時，每個像素的最小值與最大值（沒有資料的像素是 0）。
    pub fn pixels(&self, t0_ms: f64, t1_ms: f64, width: usize) -> (Vec<f32>, Vec<f32>) {
        let mut mins = vec![0.0f32; width];
        let mut maxs = vec![0.0f32; width];
        if width == 0 || t1_ms <= t0_ms || !t0_ms.is_finite() || !t1_ms.is_finite() {
            return (mins, maxs);
        }
        let Some(first) = self.levels.first() else {
            return (mins, maxs);
        };
        let sr = f64::from(self.sample_rate);
        let spp = (t1_ms - t0_ms) / 1000.0 * sr / width as f64;
        let (per, lmin, lmax) = self
            .levels
            .iter()
            .rev()
            .find(|(per, _, _)| *per as f64 <= spp.max(1.0))
            .unwrap_or(first);
        let per = *per as f64;
        let origin = t0_ms / 1000.0 * sr;
        for px in 0..width {
            let a = ((origin + px as f64 * spp) / per).floor();
            let b = ((origin + (px + 1) as f64 * spp) / per).ceil();
            if b <= 0.0 {
                continue;
            }
            let (a, b) = (a.max(0.0) as usize, (b as usize).min(lmin.len()));
            if a < b {
                mins[px] = lmin[a..b].iter().copied().fold(f32::MAX, f32::min);
                maxs[px] = lmax[a..b].iter().copied().fold(f32::MIN, f32::max);
            }
        }
        (mins, maxs)
    }

    /// 畫成 `width × height` 的影像（`QImage.Format_ARGB32` 的位元組，一列接一列）。`colors`＝（前景, 背景），0xAARRGGBB。
    /// 寬或高超過 8,192 像素時夾到 8,192（畫面上一塊磚不會那麼大）。`gain`：再放大幾倍（1＝整首最大聲的地方剛好貼近
    /// 上下緣；小聲的段落要看清楚時調大，超出的切平）。只影響畫面。
    pub fn render(
        &self,
        t0_ms: f64,
        t1_ms: f64,
        width: usize,
        height: usize,
        (fg, bg): (u32, u32),
        gain: f32,
    ) -> Vec<u8> {
        let (w, h) = (width.min(8_192), height.min(8_192));
        let mut px = vec![bg; w * h];
        if w == 0 || h == 0 {
            return Vec::new();
        }
        let (mins, maxs) = self.pixels(t0_ms, t1_ms, w);
        let boost = if self.peak > 0.0 {
            (0.95 / self.peak).clamp(1.0, MAX_BOOST)
        } else {
            1.0
        } * if gain.is_finite() { gain.max(0.0) } else { 1.0 };
        let mid = (h as f32 - 1.0) / 2.0;
        let half = h as f32 / 2.0;
        for x in 0..w {
            let (lo, hi) = (mins[x] * boost, maxs[x] * boost);
            // y 往下長：最大值在上
            let top = (mid - hi.clamp(-1.0, 1.0) * half).round();
            let bottom = (mid - lo.clamp(-1.0, 1.0) * half).round();
            let (y0, y1) = (
                top.min(bottom).max(0.0) as usize,
                top.max(bottom).max(0.0) as usize,
            );
            // 安靜的地方至少畫中線一個像素
            for y in y0.min(h - 1)..=y1.min(h - 1) {
                px[y * w + x] = fg;
            }
        }
        px.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// 金字塔佔的記憶體（位元組）。
    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .map(|(_, a, b)| (a.len() + b.len()) * 4)
            .sum()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn pcm(samples: Vec<f32>, channels: u16) -> Pcm {
        Pcm {
            sample_rate: 48_000,
            channels,
            samples: Arc::from(samples),
        }
    }

    #[test]
    fn a_pulse_lands_on_its_pixel() {
        let s: Vec<f32> = (0..48_000)
            .map(|i| if i == 24_000 { 1.0 } else { 0.0 })
            .collect();
        let p = Peaks::build(&pcm(s, 1));
        let (_, maxs) = p.pixels(0.0, 1000.0, 100);
        let hot: Vec<usize> = (0..100).filter(|&i| maxs[i] > 0.5).collect();
        assert!(
            !hot.is_empty() && hot.iter().all(|&i| (49..=50).contains(&i)),
            "{hot:?}"
        );
        // 放大看：同一個脈衝在 1 毫秒寬的像素裡
        let (_, maxs) = p.pixels(499.0, 501.0, 2);
        assert!(maxs.iter().any(|v| *v > 0.5));
    }

    #[test]
    fn channels_are_merged_and_out_of_range_is_empty() {
        // 左聲道正、右聲道負
        let s: Vec<f32> = (0..9_600).flat_map(|_| [0.5f32, -0.25]).collect();
        let p = Peaks::build(&pcm(s, 2));
        let (mins, maxs) = p.pixels(0.0, 200.0, 10);
        assert!(
            mins.iter().all(|v| (*v + 0.25).abs() < 1e-6)
                && maxs.iter().all(|v| (*v - 0.5).abs() < 1e-6)
        );
        let (mins, maxs) = p.pixels(-500.0, -100.0, 4);
        assert!(mins.iter().chain(&maxs).all(|v| *v == 0.0));
        let (_, maxs) = p.pixels(10_000.0, 20_000.0, 4);
        assert!(maxs.iter().all(|v| *v == 0.0));
        assert!(p.pixels(f64::NAN, 1.0, 3).0.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn render_draws_columns_with_the_given_colors() {
        let s: Vec<f32> = (0..48_000)
            .map(|i| match i {
                ..24_000 => 0.0,
                _ if i % 2 == 0 => 0.9,
                _ => -0.9,
            })
            .collect();
        let p = Peaks::build(&pcm(s, 1));
        let (w, h) = (10, 21);
        let img = p.render(0.0, 1000.0, w, h, (0xFF00_00FF, 0xFFFF_FFFF), 1.0);
        assert_eq!(img.len(), w * h * 4);
        let at = |x: usize, y: usize| {
            u32::from_le_bytes(img[(y * w + x) * 4..][..4].try_into().unwrap())
        };
        // 前半是靜音：只有中線
        assert_eq!(at(1, 10), 0xFF00_00FF);
        assert_eq!(at(1, 0), 0xFFFF_FFFF);
        // 後半到頂（0.9 放大到 0.95）
        assert_eq!(at(8, 1), 0xFF00_00FF);
        assert!(p.render(0.0, 1.0, 0, 5, (0, 0), 1.0).is_empty());
    }

    /// 放大波形的高度：小聲的地方變高、最大聲的不超出上下緣；時間（橫的）不變。
    #[test]
    fn gain_only_makes_the_wave_taller() {
        let s: Vec<f32> = (0..48_000)
            .map(|i| {
                let v = if i < 24_000 { 0.05 } else { 0.9 };
                if i % 2 == 0 { v } else { -v }
            })
            .collect();
        let p = Peaks::build(&pcm(s, 1));
        let (w, h) = (10usize, 101usize);
        // 每一欄塗了幾個像素
        let tall = |gain: f32| -> Vec<usize> {
            let img = p.render(0.0, 1_000.0, w, h, (0xFF00_00FF, 0), gain);
            (0..w)
                .map(|x| (0..h).filter(|y| img[(y * w + x) * 4 + 3] == 0xFF).count())
                .collect()
        };
        let (one, four) = (tall(1.0), tall(4.0));
        assert!(one[2] < 10 && four[2] > one[2] * 3, "{one:?} {four:?}");
        assert!(four[8] >= one[8] && four[8] <= h, "{one:?} {four:?}");
        assert_eq!(tall(f32::NAN), one);
    }

    #[test]
    fn a_long_song_stays_small() {
        // 5 分鐘 48 kHz 立體聲：金字塔約為最細那層的兩倍
        let p = Peaks::build(&pcm(vec![0.1; 48_000 * 300 * 2], 2));
        let base = 48_000 * 300 / BASE * 8;
        assert!(p.bytes() <= base * 2 + 64, "{}", p.bytes());
    }
}
