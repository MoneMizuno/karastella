//! 延遲校正的滴答聲（tap-flow §4）：預備拍是低音，計數的每一下是高音，最後一下加重音。
//! 起音就在那一下的第 0 個取樣（30 ms 指數衰減的正弦），所以「這一下的位置」就是它開始的取樣。

use std::sync::Arc;

use crate::player::Pcm;

/// 產生滴答聲：`count_in` 下預備拍＋`count` 下，間隔 `interval_ms`，第一下在 `lead_ms`，最後一下之後留 `tail_ms`。
/// 回傳 PCM（單聲道，`sample_rate`）與每一下的位置（毫秒，照取樣換算）。
pub fn click_track(
    sample_rate: u32,
    count_in: u32,
    count: u32,
    interval_ms: u32,
    lead_ms: u32,
    tail_ms: u32,
) -> (Pcm, Vec<f64>) {
    let sr = sample_rate.max(8_000);
    let total = count_in + count;
    let span = u64::from(lead_ms)
        + u64::from(interval_ms) * u64::from(total.saturating_sub(1))
        + u64::from(tail_ms);
    let n = (span * u64::from(sr) / 1000) as usize;
    let mut samples = vec![0.0f32; n];
    let mut at = Vec::with_capacity(total as usize);
    let len = (f64::from(sr) * 0.030) as usize;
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
        for k in 0..len {
            let t = k as f64 / f64::from(sr);
            let v = amp * (-t / 0.006).exp() * (2.0 * std::f64::consts::PI * hz * t).sin();
            if let Some(s) = samples.get_mut(frame as usize + k) {
                *s = v as f32;
            }
        }
    }
    (
        Pcm {
            sample_rate: sr,
            channels: 1,
            samples: Arc::from(samples),
        },
        at,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_start_at_their_positions() {
        let (pcm, at) = click_track(48_000, 4, 16, 800, 1000, 1500);
        assert_eq!(at.len(), 20);
        assert_eq!(at[0], 1000.0);
        assert_eq!(at[19], 1000.0 + 19.0 * 800.0);
        // 那一下之前是靜音、之後馬上有聲音
        let f = (at[5] * 48.0) as usize;
        assert_eq!(pcm.samples[f - 1], 0.0);
        assert!(pcm.samples[f + 2].abs() > 0.01);
        // 曲長＝最後一下＋收尾
        assert_eq!(pcm.frames(), ((1000 + 19 * 800 + 1500) * 48) as u64);
    }
}
