//! Karastella 的畫面邏輯，和介面框架無關。
//!
//! 這一層不依賴 Slint：換成別的介面框架（例：egui）時照用，只換畫畫面的那一層（`karastella-ui-slint`）。
//! 目前：
//! - [`follow`]：播放器的位置 → 畫面怎麼對時（Qt 版 `apps/karastella_lyrics/follow.py` 的 Rust 版，規則相同，PV-76）。
//! - [`fonts`]：字型表（Qt 版 `render/fonts.py` 的 Rust 版，PV-82）。
//! - [`measure`]：量字（字型檔的字寬與上下緣；read-fonts）。
//! - [`place`]：桌面歌詞的視窗放在哪裡、多大（錨點、邊距、最大寬度、高度跟著內容）。
//! - [`present`]：把顯示時間軸交給渲染端、換頁（Qt 版 `presenter.py` 的 Rust 版）。
//! - [`idle`]：沒有歌詞時顯示什麼（找不到歌詞、播放器停止、關掉；lyrics-ui §5）。
//! - [`look`]：設定 `[overlay]` 的外觀（字級、配色、角色樣式）。
//! - [`shown`]：設定裡「顯示哪些東西」→ 核心的顯示選項（讀音、同時歌詞、翻譯、行數、倒數、間奏提示）。
//! - [`skin`]：樣式包的分層（你的設定蓋在樣式包上；Qt 版 `skinpack.layer`）。
//! - [`style`]：角色樣式（Qt 版 `render/style.py`，PV-85、PV-102）。
//! - [`tapview`]：打點頁（快速打點）畫什麼、歌詞帶怎麼排。
//! - [`ruby`]：ルビ的位置（Qt 版 `WipeLine.qml` 的 `layoutRuby()`，PV-83；寬度由介面框架量）。

pub mod follow;
pub mod fonts;
pub mod idle;
pub mod lang;
pub mod look;
pub mod measure;
pub mod place;
pub mod present;
pub mod ruby;
pub mod shown;
pub mod skin;
pub mod style;
pub mod tapview;
