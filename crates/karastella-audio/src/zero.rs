//! 波形零交越（「檢視 ▸ 時間軸 ▸ 吸附 ▸ 波形零交越」；studio-ui 時間軸選單）：拖曳時間時吸到最近的零交越點。
//!
//! 照各聲道的平均（單聲道化）找：相鄰兩個取樣異號（或剛好是 0）的位置。只在 `t_ms` 前後 `window_ms` 內找，
//! 找不到時 None（照原本的時間）。

use crate::player::Pcm;

/// `t_ms` 附近最近的零交越（毫秒，相對於音檔開頭；取樣的精度）。
pub fn nearest_zero_crossing(pcm: &Pcm, t_ms: f64, window_ms: f64) -> Option<f64> {
    let ch = usize::from(pcm.channels.max(1));
    let rate = f64::from(pcm.sample_rate.max(1));
    let frames = pcm.samples.len() / ch;
    if frames < 2 || !t_ms.is_finite() || !window_ms.is_finite() {
        return None;
    }
    let mono =
        |i: usize| -> f32 { pcm.samples[i * ch..i * ch + ch].iter().sum::<f32>() / ch as f32 };
    let center = (t_ms / 1000.0 * rate).round();
    let half = (window_ms.max(0.0) / 1000.0 * rate).ceil();
    let lo = (center - half).max(0.0) as usize;
    let hi = ((center + half) as usize).min(frames - 1);
    if lo >= hi {
        return None;
    }
    let center = center.clamp(0.0, (frames - 1) as f64);
    let mut best: Option<(f64, usize)> = None;
    let mut prev = mono(lo);
    for i in lo + 1..=hi {
        let cur = mono(i);
        if prev == 0.0 || (prev < 0.0) != (cur < 0.0) {
            // 異號：取比較靠近 0 的那一個取樣
            let at = if prev == 0.0 || prev.abs() <= cur.abs() {
                i - 1
            } else {
                i
            };
            let d = (at as f64 - center).abs();
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, at));
            }
        }
        prev = cur;
    }
    best.map(|(_, at)| at as f64 / rate * 1000.0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sine(rate: u32, hz: f64, ms: u32) -> Pcm {
        let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
        let samples: Vec<f32> = (0..n)
            .flat_map(|i| {
                let v = (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(rate)).sin() as f32;
                [v, v]
            })
            .collect();
        Pcm {
            sample_rate: rate,
            channels: 2,
            samples: Arc::from(samples),
        }
    }

    #[test]
    fn finds_the_nearest_crossing_of_a_sine() {
        // 100 Hz：每 5 ms 過一次零
        let pcm = sine(48_000, 100.0, 100);
        let z = nearest_zero_crossing(&pcm, 11.0, 4.0).unwrap();
        assert!((z - 10.0).abs() < 0.05, "{z}");
        let z = nearest_zero_crossing(&pcm, 13.5, 4.0).unwrap();
        assert!((z - 15.0).abs() < 0.05, "{z}");
    }

    #[test]
    fn none_when_no_crossing_in_the_window_or_out_of_range() {
        let pcm = Pcm {
            sample_rate: 48_000,
            channels: 1,
            samples: Arc::from(vec![0.5f32; 4800]),
        };
        assert_eq!(nearest_zero_crossing(&pcm, 50.0, 5.0), None);
        assert_eq!(
            nearest_zero_crossing(&sine(48_000, 100.0, 10), 5_000.0, 5.0),
            None
        );
        assert_eq!(
            nearest_zero_crossing(&sine(48_000, 100.0, 10), f64::NAN, 5.0),
            None
        );
    }
}
