//! 歌詞探索（plugin-ipc §4）：四層的順序、完全相符優先、模糊比對、索引、連結不跟隨、分軌與網址。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};

use karastella_core::discovery::{self, Candidate, Folder, Index, Layer, Options, Song};

fn setup(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("discovery")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    for d in ["work", "music", "lyrics/sub/deeper"] {
        fs::create_dir_all(root.join(d)).expect("建資料夾");
    }
    root
}

fn touch(p: &Path) {
    fs::write(p, b"[00:01.00]a\n").expect("寫");
}

fn song(root: &Path, stem: &str) -> Song {
    Song {
        path: Some(
            root.join("music")
                .join(format!("{stem}.mp3"))
                .to_string_lossy()
                .into_owned(),
        ),
        ..Song::default()
    }
}

fn opts(root: &Path) -> Options {
    Options {
        workdir: Some(root.join("work")),
        folders: vec![Folder {
            path: root.join("lyrics"),
            recursive: false,
        }],
        ..Options::default()
    }
}

fn names(c: &[Candidate]) -> Vec<(Layer, String, bool)> {
    c.iter()
        .map(|c| {
            (
                c.layer,
                c.path.as_ref().map_or_else(
                    || "<embedded>".into(),
                    |p| {
                        p.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    },
                ),
                c.fuzzy,
            )
        })
        .collect()
}

#[test]
fn layers_in_order_and_workdir_first() {
    let root = setup("order");
    touch(&root.join("music/Song.mp3"));
    touch(&root.join("work/Song.lrc"));
    touch(&root.join("music/Song.lrc"));
    touch(&root.join("lyrics/Song.srt"));
    let o = opts(&root);
    let idx = Index::build(&o.folders, &o.plugin_exts);
    let got = names(&discovery::find(&song(&root, "Song"), &o, &idx));
    assert_eq!(
        got,
        vec![
            (Layer::Workdir, "Song.lrc".into(), false),
            (Layer::Sidecar, "Song.lrc".into(), false),
            (Layer::Folder, "Song.srt".into(), false),
            (Layer::Embedded, "<embedded>".into(), false),
        ]
    );
    // 關掉工作目錄：從音檔旁起
    let o2 = Options {
        order: vec![Layer::Sidecar, Layer::Folder],
        ..o
    };
    assert_eq!(
        names(&discovery::find(&song(&root, "Song"), &o2, &idx))[0].0,
        Layer::Sidecar
    );
}

#[test]
fn word_timed_formats_first_and_exact_before_fuzzy() {
    let root = setup("rank");
    touch(&root.join("music/Song.lrc"));
    touch(&root.join("music/Song.txt"));
    touch(&root.join("music/Song.kra"));
    touch(&root.join("music/Song (TV size).lrc"));
    let o = Options {
        order: vec![Layer::Sidecar],
        ..opts(&root)
    };
    let got = names(&discovery::find(
        &song(&root, "Song"),
        &o,
        &Index::default(),
    ));
    assert_eq!(
        got,
        vec![
            (Layer::Sidecar, "Song.lrc".into(), false),
            (Layer::Sidecar, "Song.kra".into(), false),
            (Layer::Sidecar, "Song.txt".into(), false),
        ]
    );
    // 完全相符的沒有時才模糊比對，結果標出來
    fs::remove_file(root.join("music/Song.lrc")).expect("刪");
    fs::remove_file(root.join("music/Song.txt")).expect("刪");
    fs::remove_file(root.join("music/Song.kra")).expect("刪");
    let got = names(&discovery::find(
        &song(&root, "Song"),
        &o,
        &Index::default(),
    ));
    assert_eq!(
        got,
        vec![(Layer::Sidecar, "Song (TV size).lrc".into(), true)]
    );
    // 模糊比對關掉：找不到
    let strict = Options { fuzzy: false, ..o };
    assert!(discovery::find(&song(&root, "Song"), &strict, &Index::default()).is_empty());
}

#[test]
fn folder_index_by_artist_title_and_subfolders() {
    let root = setup("folder");
    touch(&root.join("lyrics/Artist - Title.lrc"));
    touch(&root.join("lyrics/sub/deeper/Other.lrc"));
    // 沒有檔名可比對（網址）：用演唱者 - 曲名找歌詞資料夾
    let s = Song {
        path: Some("http://example.com/stream".into()),
        artist: Some("ARTIST".into()),
        title: Some("title".into()),
        ..Song::default()
    };
    let o = opts(&root);
    let idx = Index::build(&o.folders, &o.plugin_exts);
    assert_eq!(
        names(&discovery::find(&s, &o, &idx)),
        vec![(Layer::Folder, "Artist - Title.lrc".into(), false)]
    );
    // 不含子資料夾時看不到深處的；含的話看得到
    let s2 = song(&root, "Other");
    assert!(
        discovery::find(
            &s2,
            &Options {
                order: vec![Layer::Folder],
                ..o.clone()
            },
            &idx
        )
        .is_empty()
    );
    let deep = vec![Folder {
        path: root.join("lyrics"),
        recursive: true,
    }];
    let idx2 = Index::build(&deep, &[]);
    let o3 = Options {
        order: vec![Layer::Folder],
        folders: deep,
        ..o
    };
    assert_eq!(
        names(&discovery::find(&s2, &o3, &idx2)),
        vec![(Layer::Folder, "Other.lrc".into(), false)]
    );
}

#[test]
fn subsongs_skip_the_file_layers() {
    let root = setup("cue");
    touch(&root.join("music/Album.lrc"));
    let s = Song {
        subsong: Some(3),
        ..song(&root, "Album")
    };
    let o = opts(&root);
    let got = discovery::find(&s, &o, &Index::default());
    assert!(
        got.iter()
            .all(|c| c.layer != Layer::Sidecar && c.layer != Layer::Embedded),
        "{got:?}"
    );
}

#[cfg(windows)]
#[test]
fn junctions_are_not_followed() {
    let root = setup("junction");
    let target = root.join("outside");
    fs::create_dir_all(&target).expect("建");
    touch(&target.join("Hidden.lrc"));
    let link = root.join("lyrics").join("link");
    // mklink 是 cmd 的指令：路徑裡有正斜線（輸出資料夾寫成 D:/…時）會被當成參數
    let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(native(&link))
        .arg(native(&target))
        .output()
        .expect("執行 mklink");
    // junction 不需要系統管理員權限：建不起來就是測試環境有問題，不默默略過
    assert!(
        out.status.success(),
        "mklink /J 失敗：{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let deep = vec![Folder {
        path: root.join("lyrics"),
        recursive: true,
    }];
    let idx = Index::build(&deep, &[]);
    let o = Options {
        order: vec![Layer::Folder],
        folders: deep,
        ..Options::default()
    };
    assert!(discovery::find(&song(&root, "Hidden"), &o, &idx).is_empty());
}

mod embedded {
    use std::path::{Path, PathBuf};

    use karastella_core::discovery::embedded::{self, TagReader, TagText};

    struct NoTags;
    impl TagReader for NoTags {
        fn lyrics_tags(&self, _: &Path) -> Vec<TagText> {
            Vec::new()
        }
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/audio")
            .join(name)
    }

    #[test]
    fn id3_uslt_marked_latin1_keeps_the_raw_bytes() {
        // 編碼位元標 Latin-1、內容其實是 Shift_JIS：原始位元組照樣交出
        let e =
            embedded::extract(&fixture("lyrics-uslt-sjis.mp3"), &NoTags, None).expect("有內嵌歌詞");
        assert_eq!(
            e.bytes,
            "[00:01.00]あいう\n[00:02.00]かきく\n".encode_sjis()
        );
        assert_eq!(e.lang.as_deref(), Some("ja"));
        // 交給 reader 的編碼偵測：認得出 Shift_JIS
        let det = karastella_core::encoding::detect(&e.bytes);
        assert_eq!(det.label(), "shift_jis");
    }

    #[test]
    fn txxx_lyrics_are_found_too() {
        let e = embedded::extract(&fixture("lyrics-txxx.mp3"), &NoTags, None).expect("TXXX:USLT");
        assert_eq!(e.bytes, b"[00:01.00]synthetic line");
        let e = embedded::extract(&fixture("lyrics-txxx-lang.mp3"), &NoTags, None)
            .expect("TXXX:lyrics-jpn");
        assert_eq!(e.lang.as_deref(), Some("ja"));
        // ID3 以外的交給 TagReader（這裡沒有）
        assert_eq!(
            embedded::extract(&fixture("lyrics-tag.flac"), &NoTags, None),
            None
        );
    }

    trait Sjis {
        fn encode_sjis(&self) -> Vec<u8>;
    }
    impl Sjis for str {
        fn encode_sjis(&self) -> Vec<u8> {
            encoding_rs::SHIFT_JIS.encode(self).0.into_owned()
        }
    }
}

/// 歌詞資料夾沒有數量與深度的上限。
#[test]
fn lyric_folders_have_no_file_count_or_depth_limit() {
    let root = setup("no-limits");
    let lib = root.join("library");
    // 12 層深的歌詞
    let mut deep = lib.clone();
    for i in 0..12 {
        deep = deep.join(format!("d{i}"));
    }
    fs::create_dir_all(&deep).expect("建資料夾");
    touch(&deep.join("Deep Artist - Deep Title.lrc"));
    // 超過原本 2 萬的上限：前面塞 20,050 個檔，最後那一首照樣要找得到
    let bulk = lib.join("a-bulk");
    fs::create_dir_all(&bulk).expect("建資料夾");
    for i in 0..20_050 {
        fs::write(bulk.join(format!("filler {i:05}.lrc")), b"").expect("寫");
    }
    let late = lib.join("z-late");
    fs::create_dir_all(&late).expect("建資料夾");
    touch(&late.join("Late Artist - Late Title.lrc"));
    let folders = vec![Folder {
        path: lib.clone(),
        recursive: true,
    }];
    let idx = Index::build(&folders, &[]);
    assert!(idx.len() >= 20_052, "全部收進索引：{}", idx.len());
    let o = Options {
        order: vec![Layer::Folder],
        folders,
        ..opts(&root)
    };
    for (artist, title, want) in [
        ("Deep Artist", "Deep Title", "Deep Artist - Deep Title.lrc"),
        ("Late Artist", "Late Title", "Late Artist - Late Title.lrc"),
    ] {
        let s = Song {
            path: None,
            artist: Some(artist.into()),
            title: Some(title.into()),
            ..song(&root, "x")
        };
        assert_eq!(
            names(&discovery::find(&s, &o, &idx)),
            vec![(Layer::Folder, want.into(), false)]
        );
    }
}

#[test]
fn system_and_hidden_folders_are_skipped() {
    let root = setup("skip-system");
    let lib = root.join("library");
    for d in ["$RECYCLE.BIN", "System Volume Information", ".git", "ok"] {
        fs::create_dir_all(lib.join(d)).expect("建資料夾");
        touch(
            &lib.join(d)
                .join(format!("{} - Song.lrc", d.trim_start_matches(['$', '.']))),
        );
    }
    let folders = vec![Folder {
        path: lib,
        recursive: true,
    }];
    let idx = Index::build(&folders, &[]);
    assert_eq!(idx.len(), 1, "只有 ok/ 裡的那一份");
    assert!(
        discovery::skipped_dir("$Recycle.Bin")
            && discovery::skipped_dir(".cache")
            && !discovery::skipped_dir("Music")
    );
}

/// 工作目錄與音檔旁都有同名的檔：是同一首（只差時間、加了翻譯、改過幾行）時工作目錄的優先；是別首歌時用音檔旁的；
/// 有一份讀不了、行數太少時照原本的順序。
#[test]
fn another_song_with_the_same_name_in_the_workdir_does_not_win() {
    let root = setup("same-name");
    touch(&root.join("music/01.mp3"));
    let (work, side) = (root.join("work/01.lrc"), root.join("music/01.lrc"));
    let lrc = |from: u32, lines: &[&str]| -> String {
        let at = |i: usize| from + u32::try_from(i).unwrap_or(0) * 4;
        let row = |(i, l): (usize, &&str)| format!("[00:{:02}.00]{l}\n", at(i));
        lines.iter().enumerate().map(row).collect()
    };
    let song_a = [
        "あおい空を見ていた",
        "しろい雲が流れて",
        "とおい町の灯り",
        "ちいさな声で歌う",
        "窓をひらいたら",
        "朝の風がとおる",
    ];
    let song_b = [
        "夜の駅でひとり",
        "最後の電車を待つ",
        "つめたい雨のなか",
        "傘をひらいたまま",
        "手紙を読みかえす",
        "売店のあかりだけ",
    ];
    let first = || {
        let o = opts(&root);
        names(&discovery::find(&song(&root, "01"), &o, &Index::default()))[0].0
    };
    let put = |p: &Path, s: String| fs::write(p, s).expect("寫");
    put(&side, lrc(1, &song_a));

    // 只差時間、行裡的空白
    let spaced: Vec<String> = song_a.iter().map(|l| l.replace('を', "を ")).collect();
    let spaced: Vec<&str> = spaced.iter().map(String::as_str).collect();
    put(&work, lrc(9, &spaced));
    assert_eq!(first(), Layer::Workdir, "只差時間");

    // 每一行下面加了翻譯（同一個時間），又改了兩行的字
    let mut both = String::new();
    for (i, l) in song_a.iter().enumerate() {
        let l = if i < 2 { "改過的這一行" } else { l };
        both += &format!(
            "[00:{:02}.00]{l}\n[00:{:02}.00]第{i}句的翻譯\n",
            i * 4 + 1,
            i * 4 + 1
        );
    }
    put(&work, both);
    assert_eq!(first(), Layer::Workdir, "加了翻譯、改過字");

    // 完全不同的歌
    put(&work, lrc(1, &song_b));
    assert_eq!(first(), Layer::Sidecar, "別首歌");
    let o = opts(&root);
    let all = names(&discovery::find(&song(&root, "01"), &o, &Index::default()));
    let layers: Vec<Layer> = all.iter().map(|c| c.0).collect();
    assert_eq!(
        layers,
        [Layer::Sidecar, Layer::Workdir, Layer::Embedded],
        "工作目錄的那一份留在候選裡，改選歌詞看得到"
    );

    // 行數太少：不判斷
    put(&work, lrc(1, &song_b[..3]));
    assert_eq!(first(), Layer::Workdir, "行數太少");

    // 有一份讀不了（空的檔）：不判斷
    put(&work, lrc(1, &song_b));
    put(&side, String::new());
    assert_eq!(first(), Layer::Workdir, "讀不了");

    // 工作目錄排在最前面的是空檔、下一份（字幕檔）是別首歌：顯示的會是那一份，所以也要比
    put(&side, lrc(1, &song_a));
    put(&work, String::new());
    let srt = |lines: &[&str]| -> String {
        let row = |(i, l): (usize, &&str)| {
            format!("{0}\n00:00:0{0},000 --> 00:00:0{0},900\n{l}\n\n", i + 1)
        };
        lines.iter().enumerate().map(row).collect()
    };
    let sub = root.join("work/01.srt");
    put(&sub, srt(&song_b));
    assert_eq!(first(), Layer::Sidecar, "第二份是別首歌");
    put(&sub, srt(&song_a));
    assert_eq!(first(), Layer::Workdir, "第二份是同一首");
    // 第一份剛開始編、只有兩行：顯示的就是它，旁邊有別首歌的字幕檔也不換
    put(&work, lrc(1, &song_a[..2]));
    put(&sub, srt(&song_b));
    assert_eq!(first(), Layer::Workdir, "剛開始編的");
    fs::remove_file(&sub).expect("刪");
    put(&work, lrc(1, &song_b));

    // 順序把音檔旁排在前面時本來就用它
    put(&side, lrc(1, &song_a));
    let o = Options {
        order: vec![Layer::Sidecar, Layer::Workdir],
        ..opts(&root)
    };
    let got = names(&discovery::find(&song(&root, "01"), &o, &Index::default()));
    assert_eq!(got[0].0, Layer::Sidecar);
}
