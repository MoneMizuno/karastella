//! 桌面歌詞與 Studio 的預覽照「這一首」的設定顯示：空白行標的「不是間奏」、這首的間奏門檻。
#![cfg(all(kt_studio, not(target_os = "android")))]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::Path;

use karastella_core::display::Display;
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::Session;
use karastella_core::sandbox::ConfigDir;
use karastella_ui_slint::{songlyrics, studio_interlude, studio_preview, studio_table};

// 合成的三行：第 2 行是空白行，到下一句 10 秒（超過預設的門檻 5 秒）
const LRC: &str = "[00:01.00]a\n[00:02.00]\n[00:12.00]b\n";

fn has_hint(d: &Display) -> bool {
    d.scene_at(6_000).rows.iter().any(|r| r.role == "hint")
}

#[test]
fn interlude_marks_and_gap_reach_the_overlay_and_the_preview() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("song-state");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("config")).unwrap();
    let cfg = ConfigDir::open(&dir.join("config"), true).unwrap();
    let lyrics = dir.join("song.lrc");
    std::fs::write(&lyrics, LRC).unwrap();
    std::fs::write(dir.join("song.wav"), b"x").unwrap();
    let song = karastella_core::discovery::Song {
        path: Some(dir.join("song.wav").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let opts = karastella_ui_slint::song::discovery_from(None);
    let index = karastella_core::discovery::Index::build(&opts.folders, &opts.plugin_exts);
    let candidate = karastella_core::discovery::find(&song, &opts, &index)
        .into_iter()
        .find(|c| c.path.as_deref() == Some(lyrics.as_path()))
        .unwrap();
    let found = karastella_ui_slint::song::Found {
        bytes: LRC.as_bytes().to_vec(),
        from: lyrics.to_string_lossy().into_owned(),
        ext: "lrc".into(),
        candidate,
    };
    let overlay = || {
        let l = songlyrics::build(&found, &song, None, None, Some(&cfg)).unwrap();
        assert_eq!((l.problems, l.unmatched), (0, 0));
        l.display
    };
    let preview = |s: &Session| {
        let song = studio_preview::Song::of(s);
        studio_preview::display_with(s.document(), None, None, true, false, &song)
    };

    let mut s = studio_table::open(&lyrics, None, None).unwrap();
    assert!(has_hint(&overlay()) && has_hint(&preview(&s)));

    // 標「不是間奏」
    let blank = s.document().tracks[0].lines[1].id;
    let track = s.document().tracks[0].id;
    s.select(Selection::at(track, blank, Station::Head));
    assert_eq!(s.set_interlude_mark(Some(false)), 1);
    assert!(!has_hint(&preview(&s)));
    assert_eq!(studio_interlude::remember(&cfg, &s), Ok(true));
    assert!(!has_hint(&overlay()));

    // 拿掉標記、這首的門檻設 15 秒：10 秒的空白不算間奏
    s.set_interlude_mark(None);
    assert!(s.set_interlude_gap(Some(15_000)));
    assert!(!has_hint(&preview(&s)));
    assert_eq!(studio_interlude::remember(&cfg, &s), Ok(true));
    assert!(!has_hint(&overlay()));

    // 讀不了的：說得出原因（不是「找不到」）
    let mut bad = found.clone();
    (bad.bytes, bad.ext) = ((0..=255).collect(), "srt".into());
    let why = songlyrics::build(&bad, &song, None, None, None)
        .err()
        .unwrap();
    assert!(!why.not_found());
    assert_eq!(why.text(), "無法辨識歌詞檔的格式", "{why}");

    // 都照設定：又有提示
    s.set_interlude_gap(None);
    assert!(has_hint(&preview(&s)));
    studio_interlude::remember(&cfg, &s).unwrap();
    assert!(has_hint(&overlay()));
}
