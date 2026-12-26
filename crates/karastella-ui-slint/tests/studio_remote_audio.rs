//! 專案檔寫著使用者沒有用過的主機上的音檔：打開時不自動連過去（Windows 會送出登入資訊），狀態列寫明原因；
//! 專案檔已經放進工作目錄也一樣。
#![cfg(all(kt_studio, windows))]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use karastella_core::project::AudioRef;
use karastella_ui_slint::{studio_app, studio_table};

#[test]
fn audio_on_another_host_is_not_opened_on_its_own() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("studio-remote-audio");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let at = r"\\kt-no-such-host\music\a.wav";
    let lyrics = dir.join("a.lrc");
    std::fs::write(&lyrics, "[00:01.00]a\n[00:02.00]b\n").unwrap();
    let mut s = studio_table::open(&lyrics, None, None).unwrap();
    s.set_audio(AudioRef::bound(at.into(), "ab".repeat(32), 1_000));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let project = work.join("p.kstproj");
    std::fs::write(&project, s.project_bytes_for(Some(&project)).unwrap()).unwrap();
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(
        dir.join("config/karastella.toml"),
        format!("[general]\nworkdir = '{}'\n", work.display()),
    )
    .unwrap();
    let argv: Vec<String> = [
        "--config-dir",
        &dir.join("config").to_string_lossy(),
        "--unsaved-answer",
        "discard",
        &project.to_string_lossy(),
    ]
    .map(str::to_owned)
    .to_vec();
    let running = studio_app::start(argv).unwrap();
    let ui = running.window().upgrade().unwrap();
    for _ in 0..40 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
        if ui.get_status().contains(at) {
            break;
        }
    }
    assert!(ui.get_status().contains(at), "{}", ui.get_status());
    drop(ui);
    running.finish();
}
