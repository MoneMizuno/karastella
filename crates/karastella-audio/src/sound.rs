//! 播放器放的聲音：整段在記憶體裡的樣本（[`Pcm`]），或安靜裡在幾個時間各響一聲的短嗶（[`Beeps`]，邊播邊算）。

use std::sync::Arc;

use crate::player::Pcm;
use crate::resample::{ResampleError, resample};

/// 只有歌詞、沒有音檔時聽的聲音：安靜裡在這些時間各響一聲（1 kHz、40 ms、漸弱）。前一聲還沒完、下一聲開始時換成下一聲。
///
/// 不先備好整段：檔案裡的時間寫到多後面都行，二十分鐘的整段樣本卻要好幾百 MB。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beeps {
    /// 每一聲的開始（毫秒；順序不拘）
    pub at_ms: Vec<u32>,
    /// 總長（毫秒）；超過的不響
    pub length_ms: u32,
}

/// 交給播放器的聲音。
#[derive(Clone)]
pub enum Sound {
    Pcm(Pcm),
    Beeps(Beeps),
}

impl From<Pcm> for Sound {
    fn from(p: Pcm) -> Self {
        Sound::Pcm(p)
    }
}

impl From<Beeps> for Sound {
    fn from(b: Beeps) -> Self {
        Sound::Beeps(b)
    }
}

/// 照輸出流的取樣率準備好的聲音（回呼從這裡拿樣本；複製只是多一份參考）。
#[derive(Clone)]
pub(crate) enum Track {
    Pcm(Pcm),
    Beeps {
        sample_rate: u32,
        frames: u64,
        /// 每一聲從第幾個取樣開始（由小到大）
        at: Arc<[u64]>,
        /// 一聲的波形（單聲道）
        wave: Arc<[f32]>,
    },
}

impl Track {
    /// 轉成 `rate` 的取樣率。第二個值：樣本原本的取樣率（轉過的話）。
    pub(crate) fn new(sound: Sound, rate: u32) -> Result<(Track, Option<u32>), ResampleError> {
        match sound {
            Sound::Pcm(p) => {
                let from = (p.sample_rate != rate).then_some(p.sample_rate);
                Ok((Track::Pcm(resample(&p, rate)?), from))
            }
            Sound::Beeps(b) => {
                let frame = |ms: u32| u64::from(ms) * u64::from(rate) / 1000;
                let mut at: Vec<u64> = b.at_ms.iter().map(|ms| frame(*ms)).collect();
                at.sort_unstable();
                at.dedup();
                let n = rate as usize * 40 / 1000;
                let wave = (0..n).map(|i| {
                    let t = i as f32 / rate as f32;
                    let fade = 1.0 - i as f32 / n as f32;
                    (2.0 * std::f32::consts::PI * 1000.0 * t).sin() * 0.15 * fade
                });
                Ok((
                    Track::Beeps {
                        sample_rate: rate,
                        frames: frame(b.length_ms),
                        at: at.into(),
                        wave: wave.collect(),
                    },
                    None,
                ))
            }
        }
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        match self {
            Track::Pcm(p) => p.sample_rate,
            Track::Beeps { sample_rate, .. } => *sample_rate,
        }
    }

    pub(crate) fn channels(&self) -> u16 {
        match self {
            Track::Pcm(p) => p.channels.max(1),
            Track::Beeps { .. } => 1,
        }
    }

    pub(crate) fn frames(&self) -> u64 {
        match self {
            Track::Pcm(p) => p.frames(),
            Track::Beeps { frames, .. } => *frames,
        }
    }

    /// 第 `pos` 個取樣的各聲道交給 `put`（`pos` 要小於 [`Track::frames`]）。
    pub(crate) fn frame(&self, pos: u64, put: impl FnOnce(&[f32])) {
        match self {
            Track::Pcm(p) => {
                let ch = usize::from(p.channels.max(1));
                let at = pos as usize * ch;
                put(&p.samples[at..at + ch]);
            }
            Track::Beeps { at, wave, .. } => {
                let k = at.partition_point(|&a| a <= pos);
                let v = k
                    .checked_sub(1)
                    .and_then(|k| usize::try_from(pos - at[k]).ok())
                    .and_then(|i| wave.get(i));
                put(&[v.copied().unwrap_or(0.0)]);
            }
        }
    }

    /// `[from, end)` 的樣本接到 `out` 後面（`end` 不超過 [`Track::frames`]）。
    pub(crate) fn extend(&self, from: u64, end: u64, out: &mut Vec<f32>) {
        match self {
            Track::Pcm(p) => {
                let ch = usize::from(p.channels.max(1));
                out.extend_from_slice(&p.samples[from as usize * ch..end as usize * ch]);
            }
            Track::Beeps { .. } => {
                for pos in from..end {
                    self.frame(pos, |s| out.extend_from_slice(s));
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn all(t: &Track) -> Vec<f32> {
        let mut out = Vec::new();
        t.extend(0, t.frames(), &mut out);
        out
    }

    /// 和先備好整段的算法逐個取樣相同：每一聲的位置、總長、疊在一起時換成下一聲、超過結尾的切掉。
    #[test]
    fn beeps_match_a_buffer_made_in_advance() {
        for rate in [44_100u32, 48_000] {
            let b = Beeps {
                at_ms: vec![500, 0, 517, 1_000, 1_990, 5_000],
                length_ms: 2_000,
            };
            let frames = (u64::from(b.length_ms) * u64::from(rate) / 1000) as usize;
            let mut want = vec![0f32; frames];
            let n = rate as usize * 40 / 1000;
            let mut at = b.at_ms.clone();
            at.sort_unstable();
            for ms in at {
                let from = (u64::from(ms) * u64::from(rate) / 1000) as usize;
                for i in 0..n {
                    let Some(s) = want.get_mut(from + i) else {
                        break;
                    };
                    let fade = 1.0 - i as f32 / n as f32;
                    let t = i as f32 / rate as f32;
                    *s = (2.0 * std::f32::consts::PI * 1000.0 * t).sin() * 0.15 * fade;
                }
            }
            let (t, from) = Track::new(b.into(), rate).unwrap();
            assert_eq!((t.frames() as usize, t.channels(), from), (frames, 1, None));
            assert_eq!(all(&t), want);
            assert!(want.iter().any(|v| *v != 0.0));
        }
    }

    /// 二十分鐘、每秒十聲：不到 1 MB（整段樣本要好幾百 MB）。
    #[test]
    fn twenty_minutes_of_beeps_stay_small() {
        let b = Beeps {
            at_ms: (0..12_000).map(|i| i * 100).collect(),
            length_ms: 20 * 60 * 1000,
        };
        let (t, _) = Track::new(b.into(), 48_000).unwrap();
        assert_eq!(t.frames(), 20 * 60 * 48_000);
        let Track::Beeps { at, wave, .. } = &t else {
            panic!("應該是邊播邊算的");
        };
        let bytes = std::mem::size_of_val(&**at) + std::mem::size_of_val(&**wave);
        assert!(bytes < 1 << 20, "{bytes}");
        // 最後面也響得對
        let mut end = Vec::new();
        t.extend(t.frames() - 4_800, t.frames(), &mut end);
        assert!(end[..1_920].iter().any(|v| *v != 0.0) && end[1_920..].iter().all(|v| *v == 0.0));
    }

    /// 整段樣本照舊：取樣率一樣時不複製，不一樣時轉換並記著原本的。
    #[test]
    fn samples_are_kept_as_they_are() {
        let p = Pcm {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.1, 0.2, 0.3, 0.4].into(),
        };
        let (t, from) = Track::new(p.clone().into(), 48_000).unwrap();
        assert_eq!((t.frames(), t.channels(), from), (2, 2, None));
        assert_eq!(all(&t), [0.1, 0.2, 0.3, 0.4]);
        t.frame(1, |s| assert_eq!(s, [0.3, 0.4]));
        let (t, from) = Track::new(p.into(), 44_100).unwrap();
        assert_eq!((t.sample_rate(), from), (44_100, Some(48_000)));
    }
}
