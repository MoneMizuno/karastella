//! 關閉編輯器之後，主視窗與它抓著的東西都要放掉：手機版在同一個行程裡開關很多次，留著的會越積越多，最後被系統收掉。
#![cfg(all(kt_studio, not(target_os = "android")))]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use karastella_ui_slint::{studio_app, window_stack};

#[test]
fn closing_the_editor_lets_go_of_its_window() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("studio-release");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let song = dir.join("song.lrc");
    std::fs::write(&song, "[00:01.00]<00:01.00>a<00:01.50>b\n[00:03.00]c\n").unwrap();
    // 有 --unsaved-answer＝自動化測試：不搶單一執行個體、不跳詢問
    let argv: Vec<String> = [
        "--config-dir",
        &dir.join("config").to_string_lossy(),
        "--unsaved-answer",
        "discard",
        &song.to_string_lossy(),
    ]
    .map(str::to_owned)
    .to_vec();
    for round in 1..=3 {
        let running = studio_app::start(argv.clone()).unwrap();
        // 開檔、面板與計時器都跑過一輪
        for _ in 0..40 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
        }
        let window = running.window();
        {
            let ui = window.upgrade().unwrap();
            assert!(ui.get_window_title().contains("song.lrc"), "檔案開好了");
            window_stack::hide(&ui).unwrap();
        }
        running.finish();
        for _ in 0..20 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
        }
        assert!(
            window.upgrade().is_none(),
            "第 {round} 次關閉之後主視窗還在"
        );
    }
}
