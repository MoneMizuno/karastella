//! SP4（編輯效能）量測用（功能 `spike`）：
//! - [`SpikeDoc`]：token 的欄位陣列（開始、結束、行、文字），範圍查詢與「平移」編輯；
//!   Python 端只拿看得到的那一段，數值欄位以位元組交出、用 numpy 直接看（不逐個轉成 Python 物件）。
//! - [`Peaks`]：波形的多層 min/max 峰值金字塔；查詢成本只跟畫面寬度有關，和歌曲長度無關。
//!
//! 合成的資料（不含任何歌詞）；時間是整數毫秒（IR 的慣例）。

use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// 簡單的偽隨機數（可重現）。
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        let mut x = self.0.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub(crate) fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo).max(1)
    }
}

/// 合成文字用的假名（只是字形，不成句）。
const KANA: &[char] = &[
    'あ', 'い', 'う', 'え', 'お', 'か', 'き', 'く', 'け', 'こ', 'さ', 'し', 'す', 'せ', 'そ', 'た',
    'ち', 'つ', 'て', 'と', 'な', 'に', 'ぬ', 'ね', 'の', 'は', 'ひ', 'ふ', 'へ', 'ほ', 'ま', 'み',
    'む', 'め', 'も', 'や', 'ゆ', 'よ', 'ら', 'り', 'る', 'れ', 'ろ', 'わ', 'を', 'ん',
];

/// SP4 用的文件模型：token 依開始時間排序、彼此不重疊。
#[pyclass(module = "karastella")]
pub struct SpikeDoc {
    start: Vec<i64>,
    end: Vec<i64>,
    line: Vec<u32>,
    text: Vec<String>,
}

#[pymethods]
impl SpikeDoc {
    /// 合成 `n` 個 token：每個 120～480 ms，每 8～12 個換行（行間 0.8～3 秒）。給了 `span_ms`
    /// 時整份等比例壓進那麼長（例如 4,000 個壓進 5 分鐘，模擬好幾軌疊在一起的密集情況）。
    #[staticmethod]
    #[pyo3(signature = (n, seed, span_ms=None))]
    pub fn synthetic(n: usize, seed: u64, span_ms: Option<i64>) -> Self {
        let mut r = Rng(seed);
        let mut d = SpikeDoc {
            start: Vec::with_capacity(n),
            end: Vec::with_capacity(n),
            line: Vec::with_capacity(n),
            text: Vec::with_capacity(n),
        };
        let mut t = 2_000i64;
        let mut line = 0u32;
        let mut left = r.range(8, 13);
        for _ in 0..n {
            let dur = r.range(120, 481) as i64;
            d.start.push(t);
            d.end.push(t + dur);
            d.line.push(line);
            let len = r.range(1, 3) as usize;
            d.text.push(
                (0..len)
                    .map(|_| KANA[r.range(0, KANA.len() as u64) as usize])
                    .collect(),
            );
            t += dur + r.range(0, 40) as i64;
            left -= 1;
            if left == 0 {
                line += 1;
                left = r.range(8, 13);
                t += r.range(800, 3_001) as i64;
            }
        }
        if let Some(span) = span_ms.filter(|&s| s > 0)
            && let Some(&last) = d.end.last()
        {
            // 等比例縮放：同一個函式套在開始與結束上，順序與不重疊都保得住
            let f = span as f64 / last as f64;
            let scale = |t: i64| (t as f64 * f).round() as i64;
            for i in 0..d.start.len() {
                d.start[i] = scale(d.start[i]);
                d.end[i] = scale(d.end[i]).max(d.start[i] + 1);
                if i > 0 && d.start[i] < d.end[i - 1] {
                    d.start[i] = d.end[i - 1];
                    d.end[i] = d.end[i].max(d.start[i] + 1);
                }
            }
        }
        d
    }

    fn __len__(&self) -> usize {
        self.start.len()
    }

    /// 最後一個 token 的結束時間（毫秒）。
    pub fn duration_ms(&self) -> i64 {
        self.end.last().copied().unwrap_or(0)
    }

    /// 和 `[t0, t1)` 有交集的 token 序號範圍 `(i0, i1)`。
    pub fn visible(&self, t0: i64, t1: i64) -> (usize, usize) {
        // 不重疊又依開始排序，所以結束時間也是遞增的
        let i0 = self.end.partition_point(|&e| e <= t0);
        let i1 = self.start.partition_point(|&s| s < t1).max(i0);
        (i0, i1)
    }

    /// `[i0, i1)` 的開始、結束（小端序 i64）與行（小端序 u32），給 numpy 的 `frombuffer` 直接看。
    pub fn columns<'py>(
        &self,
        py: Python<'py>,
        i0: usize,
        i1: usize,
    ) -> (
        Bound<'py, PyBytes>,
        Bound<'py, PyBytes>,
        Bound<'py, PyBytes>,
    ) {
        let (i0, i1) = self.clamp(i0, i1);
        let bytes = |v: &[i64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let lines: Vec<u8> = self.line[i0..i1]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        (
            PyBytes::new(py, &bytes(&self.start[i0..i1])),
            PyBytes::new(py, &bytes(&self.end[i0..i1])),
            PyBytes::new(py, &lines),
        )
    }

    /// `[i0, i1)` 的文字。
    pub fn texts(&self, i0: usize, i1: usize) -> Vec<String> {
        let (i0, i1) = self.clamp(i0, i1);
        self.text[i0..i1].to_vec()
    }

    /// 編輯：把 `[i0, i1)` 整段平移 `delta` 毫秒，夾在前後的 token 之間（不重疊、不逆序；
    /// 規則 5：只動被選到的）。回傳變更範圍 `(i0, i1, 時間起點, 時間終點)`，畫面只重畫這一段。
    pub fn shift(&mut self, i0: usize, i1: usize, delta: i64) -> (usize, usize, i64, i64) {
        let (i0, i1) = self.clamp(i0, i1);
        if i0 == i1 {
            return (i0, i1, 0, 0);
        }
        let lo = if i0 == 0 { 0 } else { self.end[i0 - 1] };
        let hi = self.start.get(i1).copied().unwrap_or(i64::MAX);
        let d = delta.clamp(lo - self.start[i0], hi - self.end[i1 - 1]);
        let before = (self.start[i0], self.end[i1 - 1]);
        for i in i0..i1 {
            self.start[i] += d;
            self.end[i] += d;
        }
        (
            i0,
            i1,
            before.0.min(self.start[i0]),
            before.1.max(self.end[i1 - 1]),
        )
    }
}

impl SpikeDoc {
    fn clamp(&self, i0: usize, i1: usize) -> (usize, usize) {
        let n = self.start.len();
        let i1 = i1.min(n);
        (i0.min(i1), i1)
    }
}

/// 波形的峰值金字塔：第 k 層每一格是 `32 × 2^k` 個取樣的最小值與最大值。
#[pyclass(module = "karastella")]
pub struct Peaks {
    sample_rate: u32,
    levels: Vec<(u64, Vec<f32>, Vec<f32>)>,
}

#[pymethods]
impl Peaks {
    /// 合成 `seconds` 秒像音樂的訊號（雜訊乘上慢慢起伏的包絡）並建金字塔。
    #[staticmethod]
    pub fn synthetic(py: Python<'_>, seconds: f64, sample_rate: u32, seed: u64) -> Self {
        py.detach(|| {
            let n = (seconds * f64::from(sample_rate)) as usize;
            let mut r = Rng(seed);
            let samples: Vec<f32> = (0..n)
                .map(|i| {
                    let t = i as f32 / sample_rate as f32;
                    let env = 0.35 + 0.3 * (t * 0.7).sin() + 0.2 * (t * 3.1).sin().abs();
                    let noise = (r.next() % 2001) as f32 / 1000.0 - 1.0;
                    env * noise
                })
                .collect();
            Self::build(&samples, sample_rate)
        })
    }

    /// `[t0_ms, t1_ms)` 畫成 `width` 個像素時，每個像素的最小值與最大值（小端序 f32）。
    pub fn query<'py>(
        &self,
        py: Python<'py>,
        t0_ms: f64,
        t1_ms: f64,
        width: usize,
    ) -> (Bound<'py, PyBytes>, Bound<'py, PyBytes>) {
        let (mins, maxs) = py.detach(|| self.pixels(t0_ms, t1_ms, width));
        let to = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        (PyBytes::new(py, &to(&mins)), PyBytes::new(py, &to(&maxs)))
    }
}

impl Peaks {
    pub fn build(samples: &[f32], sample_rate: u32) -> Self {
        let mut levels = Vec::new();
        let base = 32u64;
        let (mut mins, mut maxs): (Vec<f32>, Vec<f32>) = samples
            .chunks(base as usize)
            .map(|c| {
                c.iter()
                    .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)))
            })
            .unzip();
        let mut per = base;
        loop {
            levels.push((per, mins.clone(), maxs.clone()));
            if mins.len() <= 1 || per >= 1 << 20 {
                break;
            }
            mins = mins
                .chunks(2)
                .map(|c| c.iter().copied().fold(f32::MAX, f32::min))
                .collect();
            maxs = maxs
                .chunks(2)
                .map(|c| c.iter().copied().fold(f32::MIN, f32::max))
                .collect();
            per *= 2;
        }
        Self {
            sample_rate,
            levels,
        }
    }

    fn pixels(&self, t0_ms: f64, t1_ms: f64, width: usize) -> (Vec<f32>, Vec<f32>) {
        let mut mins = vec![0.0f32; width];
        let mut maxs = vec![0.0f32; width];
        if width == 0 || t1_ms <= t0_ms || self.levels.is_empty() {
            return (mins, maxs);
        }
        let sr = f64::from(self.sample_rate);
        let spp = (t1_ms - t0_ms) / 1000.0 * sr / width as f64;
        // 每格不比一個像素大的最粗那層
        let (per, lmin, lmax) = self
            .levels
            .iter()
            .rev()
            .find(|(per, _, _)| *per as f64 <= spp.max(1.0))
            .unwrap_or(&self.levels[0]);
        let per = *per as f64;
        for px in 0..width {
            let a = ((t0_ms / 1000.0 * sr + px as f64 * spp) / per).floor();
            let b = ((t0_ms / 1000.0 * sr + (px + 1) as f64 * spp) / per).ceil();
            let (a, b) = (a.max(0.0) as usize, (b.max(0.0) as usize).min(lmin.len()));
            if a < b {
                mins[px] = lmin[a..b].iter().copied().fold(f32::MAX, f32::min);
                maxs[px] = lmax[a..b].iter().copied().fold(f32::MIN, f32::max);
            }
        }
        (mins, maxs)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_tokens_are_sorted_and_do_not_overlap() {
        let d = SpikeDoc::synthetic(4_000, 7, None);
        assert_eq!(d.start.len(), 4_000);
        for i in 1..d.start.len() {
            assert!(d.end[i - 1] <= d.start[i]);
            assert!(d.start[i] < d.end[i]);
        }
    }

    #[test]
    fn squeezing_into_a_span_keeps_order() {
        let d = SpikeDoc::synthetic(4_000, 7, Some(300_000));
        assert!((d.duration_ms() - 300_000).abs() <= 2);
        for i in 1..d.start.len() {
            assert!(d.end[i - 1] <= d.start[i] && d.start[i] < d.end[i]);
        }
    }

    #[test]
    fn visible_finds_the_overlapping_range() {
        let d = SpikeDoc::synthetic(100, 1, None);
        let (i0, i1) = d.visible(d.start[10] + 1, d.start[20]);
        assert_eq!((i0, i1), (10, 20));
        assert_eq!(d.visible(-10, 0), (0, 0));
    }

    #[test]
    fn shift_is_clamped_between_neighbours() {
        let mut d = SpikeDoc::synthetic(30, 3, None);
        let gap_after = d.start[11] - d.end[10];
        let (_, _, t0, t1) = d.shift(5, 11, 1_000_000);
        assert_eq!(d.end[10], d.start[11]);
        assert!(t0 <= d.start[5] && t1 >= d.end[10]);
        assert!(gap_after >= 0);
        for i in 1..d.start.len() {
            assert!(d.end[i - 1] <= d.start[i]);
        }
    }

    #[test]
    fn peaks_cover_the_requested_pixels() {
        let samples: Vec<f32> = (0..48_000)
            .map(|i| if i == 24_000 { 1.0 } else { 0.0 })
            .collect();
        let p = Peaks::build(&samples, 48_000);
        let (_, maxs) = p.pixels(0.0, 1000.0, 100);
        // 一格可能跨兩個像素，所以脈衝最多出現在相鄰的兩個像素
        let hot: Vec<usize> = (0..100).filter(|&i| maxs[i] > 0.5).collect();
        assert!(
            !hot.is_empty() && hot.iter().all(|&i| (49..=50).contains(&i)),
            "{hot:?}"
        );
    }
}
