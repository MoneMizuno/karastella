//! 兩個啟動程式與播放器外掛安裝輔助程式的版本資源與圖示（做法見 tools/winres.rs）。
//!
//! - 圖示（E 星空掃光，gui-style §8；`tools/make_icons.py` 產生）：Studio 的第 1 個圖示是程式、第 2 個是專案檔（`.kstproj`）
//!   的檔案類型（安裝程式的登錄寫 `"Karastella Studio.exe",1`）；Lyrics 只有程式圖示。

#![allow(clippy::disallowed_methods)]

#[path = "../../tools/winres.rs"]
mod winres;

fn main() {
    // 外掛的雜湊（src/adapters.rs 的 option_env!）：換了就重編
    println!("cargo:rerun-if-env-changed=KARASTELLA_ADAPTER_SHA256");
    winres::embed(&[
        winres::Bin {
            bin: "karastella-studio",
            official: "Karastella Studio",
            unofficial: "Lyric Studio (Unofficial build)",
            file: ("Karastella Studio", "Lyric Studio"),
            icons: &[
                "apps/karastella_qt/icons/studio.ico",
                "assets/icons/project.ico",
            ],
        },
        winres::Bin {
            bin: "karastella-lyrics",
            official: "Karastella Lyrics",
            unofficial: "Desktop Lyrics (Unofficial build)",
            file: ("Karastella Lyrics", "Desktop Lyrics"),
            icons: &["apps/karastella_qt/icons/lyrics.ico"],
        },
        // 檔名各建置相同（tools/release.py 的 launchers）
        winres::Bin {
            bin: "karastella-adapters",
            official: "Karastella player plug-in installer",
            unofficial: "Player plug-in installer (Unofficial build)",
            file: ("karastella-adapters", "karastella-adapters"),
            icons: &[],
        },
    ]);
}
