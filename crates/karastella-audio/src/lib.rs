//! Karastella 的音訊（tech-stack §1、§2）：時鐘由 Rust 擁有，GUI 只呼叫 `stamp()`。
//!
//! - [`clock`]：錨點紀錄與推算（純邏輯，有單元測試）。
//! - [`player`]：cpal 的輸出流，每一批記錨點。
//! - [`decode`]：Symphonia 整首解碼成記憶體 PCM（gapless 修剪）。
//! - [`events`]：播放器的事件，從音訊回呼送到主執行緒（無鎖、不配置記憶體）。
//! - [`resample`]：音檔與裝置取樣率不同時整首預先轉換（rubato）。
//! - [`sound`]：播放器放的聲音——整首的 PCM，或只有歌詞時邊播邊算的短嗶。
//!
//! 驗收的門檻與結果見 tech-stack §6 的 SP1、SP3。

pub mod clicks;
pub mod clock;
pub mod decode;
pub mod events;
pub mod mp4_gapless;
pub mod peaks;
pub mod player;
pub mod resample;
pub mod sound;
pub mod tags;
pub mod zero;

pub use clicks::click_track;
pub use clock::{Anchor, Clock, Position, TimeBase};
pub use decode::{DecodeError, Decoded, decode, decode_with};
pub use events::{Event, EventKind, Events, Notify, StopReason};
pub use peaks::Peaks;
pub use player::{
    AudioError, Command, DeviceInfo, Pcm, Player, default_output_format, devices, output_format,
};
pub use resample::{MAX_RESAMPLED, ResampleError, resample, resampled_len};
pub use zero::nearest_zero_crossing;
