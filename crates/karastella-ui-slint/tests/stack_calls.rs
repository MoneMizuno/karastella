//! 對話框的顯示與關掉都要經過視窗疊（src/window_stack.rs）。手機版只有一個視窗，直接呼叫 Slint 的 `hide` 會放掉
//! 「還有視窗開著」的計數：事件迴圈跟著結束，畫面留在原地、怎麼點都沒反應。

#![allow(clippy::disallowed_methods)] // 讀自己的原始碼

use std::path::Path;

/// 不經過疊的：疊本身、手機版最底下那一層、只在電腦上的視窗（桌面歌詞、它的設定與控制面板）、出圖用的。
/// 字型管理庫在只有桌面歌詞的建置沒有疊，另有一份照一般視窗的。
const OTHER: [&str; 9] = [
    "window_stack.rs",
    "about.rs",
    "demo.rs",
    "fontlibrary_dialog.rs",
    "panel.rs",
    "players.rs",
    "settings_ui.rs",
    "shots.rs",
    "welcome.rs",
];

#[test]
fn dialogs_are_shown_and_closed_through_the_stack() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    for f in std::fs::read_dir(src).expect("src") {
        let p = f.expect("檔").path();
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if !name.ends_with(".rs") || OTHER.contains(&&*name) || name.starts_with("blueprint") {
            continue;
        }
        let text = std::fs::read_to_string(&p).expect("讀得到");
        for (i, line) in text.lines().enumerate() {
            if ["show", "hide"].iter().any(|f| {
                line.contains(&format!("ComponentHandle::{f}("))
                    || line.contains(&format!(".{f}()?"))
                    || (line.contains("let _ =") && line.contains(&format!(".{f}()")))
            }) {
                found.push(format!("{name}:{}", i + 1));
            }
        }
    }
    assert!(found.is_empty(), "改用 crate::window_stack：{found:?}");
}
