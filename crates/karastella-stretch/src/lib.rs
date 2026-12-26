//! 變速不變調（tech-stack §1）：Signalsmith Stretch（MIT，`vendor/`）的直接綁定。
//!
//! 延遲（Signalsmith 的說法）：處理時間比最後送進去的輸入晚 `input_latency()` 個輸入取樣，
//! 輸出又比處理時間晚 `output_latency()` 個輸出取樣。[`Stretch::output_seek`] 之後，
//! 下一個輸出的取樣就是那段輸入的第一個取樣；之後每一批輸出的第一個取樣對應到
//! 「已送進去的輸入的結尾 − input_latency − output_latency × 速率」。
//!
//! unsafe 只在這個檔案呼叫 C 函式的地方；C 那一邊攔下所有 C++ 例外，回傳錯誤碼。

use std::ffi::{c_double, c_float, c_int, c_void};
use std::ptr::NonNull;

#[allow(unsafe_code)]
mod ffi {
    use super::*;

    unsafe extern "C" {
        pub fn kst_new(channels: c_int, sample_rate: c_float) -> *mut c_void;
        pub fn kst_free(p: *mut c_void);
        pub fn kst_input_latency(p: *const c_void) -> c_int;
        pub fn kst_output_latency(p: *const c_void) -> c_int;
        pub fn kst_output_seek_length(p: *const c_void, rate: c_double) -> c_int;
        pub fn kst_output_seek(p: *mut c_void, input: *const c_float, frames: c_int) -> c_int;
        pub fn kst_process(
            p: *mut c_void,
            input: *const c_float,
            in_frames: c_int,
            output: *mut c_float,
            out_frames: c_int,
        ) -> c_int;
    }
}

/// 一個變速器（每個聲道數、取樣率一個）。
pub struct Stretch {
    handle: NonNull<c_void>,
    channels: usize,
}

// SAFETY: C++ 物件只有自己的緩衝區，沒有綁定執行緒的狀態；`&mut self` 保證同一時間只有一個呼叫。
#[allow(unsafe_code)]
unsafe impl Send for Stretch {}

#[allow(unsafe_code)]
impl Stretch {
    /// 用預設的參數（區塊 0.12 秒、間隔 0.03 秒）。
    pub fn new(channels: u16, sample_rate: u32) -> Option<Self> {
        let ch = c_int::from(channels);
        // SAFETY: 參數檢查在 C 那一邊；失敗回傳 null。
        let p = unsafe { ffi::kst_new(ch, sample_rate as c_float) };
        Some(Self {
            handle: NonNull::new(p)?,
            channels: usize::from(channels),
        })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// 處理時間比最後送進去的輸入晚幾個輸入取樣。
    pub fn input_latency(&self) -> usize {
        // SAFETY: handle 有效。
        let n = unsafe { ffi::kst_input_latency(self.handle.as_ptr()) };
        usize::try_from(n).unwrap_or(0)
    }

    /// 輸出比處理時間晚幾個輸出取樣。
    pub fn output_latency(&self) -> usize {
        // SAFETY: handle 有效。
        let n = unsafe { ffi::kst_output_latency(self.handle.as_ptr()) };
        usize::try_from(n).unwrap_or(0)
    }

    /// [`Self::output_seek`] 要給多長的輸入（以速率 `rate` 播放時）。
    pub fn output_seek_length(&self, rate: f64) -> usize {
        // SAFETY: handle 有效。
        let n = unsafe { ffi::kst_output_seek_length(self.handle.as_ptr(), rate) };
        usize::try_from(n).unwrap_or(0)
    }

    /// 重設並對齊：之後輸出的第一個取樣就是 `input` 的第一個取樣（交錯排列）。
    pub fn output_seek(&mut self, input: &[f32]) -> bool {
        let Some(frames) = self.frames(input.len()) else {
            return false;
        };
        // SAFETY: handle 有效；input 至少 frames × channels 個 f32。
        unsafe { ffi::kst_output_seek(self.handle.as_ptr(), input.as_ptr(), frames) == 0 }
    }

    /// 送 `input` 進去、取 `output` 那麼多出來（都是交錯排列）；速率＝輸入長度 ÷ 輸出長度。
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> bool {
        let (Some(i), Some(o)) = (self.frames(input.len()), self.frames(output.len())) else {
            return false;
        };
        // SAFETY: handle 有效；input、output 的長度與聲道數相符。
        unsafe {
            ffi::kst_process(
                self.handle.as_ptr(),
                input.as_ptr(),
                i,
                output.as_mut_ptr(),
                o,
            ) == 0
        }
    }

    /// 交錯排列的長度 → 取樣數；不是聲道數的整數倍或太長時是 `None`。
    fn frames(&self, len: usize) -> Option<c_int> {
        if !len.is_multiple_of(self.channels) {
            return None;
        }
        c_int::try_from(len / self.channels).ok()
    }
}

#[allow(unsafe_code)]
impl Drop for Stretch {
    fn drop(&mut self) {
        // SAFETY: handle 有效，之後不再使用。
        unsafe { ffi::kst_free(self.handle.as_ptr()) };
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (i as f32 * freq * std::f32::consts::TAU / rate as f32).sin() * 0.5)
            .collect()
    }

    /// 上升過零點的次數。
    fn crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn half_speed_keeps_the_pitch() {
        let rate = 48_000;
        let mut s = Stretch::new(1, rate).unwrap();
        assert!(s.input_latency() > 0 && s.output_latency() > 0);
        let input = sine(440.0, rate, rate as usize * 2);
        let seek = s.output_seek_length(0.5);
        assert!(s.output_seek(&input[..seek]));
        // 輸入 0.5 秒 → 輸出 1 秒
        let mut out = vec![0.0; rate as usize];
        assert!(s.process(&input[seek..seek + rate as usize / 2], &mut out));
        // 跳過開頭的過渡，看中間 0.5 秒：仍是 440 Hz（約 220 次過零）
        let mid = &out[rate as usize / 4..rate as usize * 3 / 4];
        let c = crossings(mid);
        assert!((210..=230).contains(&c), "{c}");
    }

    #[test]
    fn rejects_lengths_that_do_not_match_the_channels() {
        let mut s = Stretch::new(2, 44_100).unwrap();
        let mut out = vec![0.0; 4];
        assert!(!s.process(&[0.0; 3], &mut out));
        assert!(Stretch::new(0, 44_100).is_none());
    }
}
