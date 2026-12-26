//! 擴充外掛接進 Rust 版（src/ext.rs）：開檔、匯出、桌面歌詞的歌詞探索都認得外掛的格式。
//! 用範例外掛（`cargo xtask check` 建到 target/examples/extensions/；沒有時略過）。外掛是整個行程共用的，所以只有一個測試。
#![cfg(all(kt_studio, not(target_os = "android")))]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::Path;

use karastella_core::settings::Settings;
use karastella_ui_slint::{ext, player, studio_batch, studio_export, studio_table};

const EXL: &str = "#EXL\n00:01.00|one\n00:02.50|two\n";
const FORMAT: &str = "ext:example-rust:example";

#[test]
fn plugin_formats_open_export_and_can_be_disabled() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let examples = root.join("target/examples/extensions");
    if !examples.join("example-rust").is_dir() {
        eprintln!("略過：先跑 cargo xtask check 建範例外掛");
        return;
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ext-plugins");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let song = dir.join("song.exl");
    std::fs::write(&song, EXL).unwrap();

    // 還沒裝：認不出
    assert!(studio_table::open(&song, None, None).is_err());
    assert!(ext::read_extensions().is_empty());

    let settings = Settings::default();
    ext::install(std::slice::from_ref(&examples), &settings).unwrap();
    assert_eq!(ext::read_extensions(), ["exl"]);
    assert_eq!(ext::run_state("example-rust"), Some(("not_loaded", "")));
    let s = studio_table::open(&song, None, None).unwrap();
    assert_eq!(s.row_count(), 2);
    let same =
        studio_export::run(&s, &settings, FORMAT, &studio_export::Choice::default()).unwrap();
    assert_eq!(same.out.files[0].bytes, EXL.as_bytes());
    assert_eq!(ext::run_state("example-rust"), Some(("loaded", "")));
    let lrc = studio_export::run(&s, &settings, "a2", &studio_export::Choice::default()).unwrap();
    assert!(String::from_utf8_lossy(&lrc.out.files[0].bytes).contains("[00:02.50]"));
    // 外掛自己的選項（extension-and-abi §2.2）：匯出對話框的一列，改了就照它寫
    {
        use karastella_core::plugins::descriptor::Direction;
        assert!(
            ext::formats_with_options()
                .iter()
                .any(|(id, _)| id == FORMAT)
        );
        assert!(ext::options_of(FORMAT, Direction::Read, None, None).is_empty());
        let opts = ext::options_of(FORMAT, Direction::Write, None, None);
        assert_eq!(
            (opts[0].key.as_str(), opts[0].value.as_str()),
            ("trailing_newline", "true")
        );
        let mut row = studio_export::plugin_row(&opts[0]);
        assert!(row.checked);
        studio_export::set_extra(&mut row, 0);
        let mut choice = studio_export::Choice::default();
        let (k, v) = studio_export::extra_value(&row).unwrap();
        choice.extra.insert(k, v);
        let off = studio_export::run(&s, &settings, FORMAT, &choice).unwrap();
        assert_eq!(off.out.files[0].bytes, EXL.trim_end().as_bytes());
    }
    // 清單、預設檔名、加入資料夾
    assert!(studio_export::formats().iter().any(|(id, ..)| id == FORMAT));
    assert_eq!(studio_export::ext_of(FORMAT), "exl");
    assert!(studio_batch::exts().contains(&"exl".to_string()));
    // 桌面歌詞：同步程度、別的執行緒也用得到、探索收這個副檔名
    let sync = std::thread::spawn(|| player::sync_of_bytes(EXL.as_bytes(), "exl"))
        .join()
        .unwrap();
    assert_eq!(sync, player::Sync::Line);
    assert_eq!(
        karastella_ui_slint::song::discovery_from(None).plugin_exts,
        ["exl"]
    );

    // 音檔旁同名的外掛格式歌詞：找得到、建得出顯示時間軸
    let audio = dir.join("song.wav");
    std::fs::write(&audio, b"x").unwrap();
    let song_ref = karastella_core::discovery::Song {
        path: Some(audio.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let opts = karastella_ui_slint::song::discovery_from(None);
    let index = karastella_core::discovery::Index::build(&opts.folders, &opts.plugin_exts);
    let found = karastella_core::discovery::find(&song_ref, &opts, &index);
    let hit = found
        .iter()
        .find(|c| c.path.as_deref() == Some(song.as_path()))
        .expect("探索收外掛的副檔名");
    let f = karastella_ui_slint::song::Found {
        bytes: std::fs::read(&song).unwrap(),
        from: song.to_string_lossy().into_owned(),
        ext: "exl".into(),
        candidate: hit.clone(),
    };
    assert!(karastella_ui_slint::songlyrics::build(&f, &song_ref, None, None, None).is_ok());

    // 停用：又認不出
    let mut off = Settings::default();
    off.plugins.disabled = vec!["example-rust".into(), "example-c".into()];
    ext::install(std::slice::from_ref(&examples), &off).unwrap();
    assert!(studio_table::open(&song, None, None).is_err());
    assert_eq!(ext::run_state("example-rust"), None);
}
