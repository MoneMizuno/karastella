//! 命令列接外掛（extension-and-abi §2；settings Y-1）：用真的範例外掛
//! （`cargo xtask check` 排好的 `target/examples/extensions/`）走偵測、讀、寫與選項。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn workdir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cli-plugins")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 範例外掛的搜尋路徑（不含 `..`：設定檔的搜尋路徑正規化後不得含 `..`）。
fn extensions() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap();
    let p = root.join("target").join("examples").join("extensions");
    assert!(
        p.join("example-rust").is_dir(),
        "找不到 {}；先執行 cargo xtask examples（建置並排好範例外掛；cargo xtask check 也會做）",
        p.display()
    );
    p
}

/// 設定檔：外掛的搜尋路徑是範例外掛那裡。
fn config(w: &Path, search: &Path) {
    let path = search.to_string_lossy().replace('\\', "/");
    std::fs::write(
        w.join("cfg.toml"),
        format!("[plugins]\nsearch_paths = [\"{path}\"]\n"),
    )
    .unwrap();
}

fn run_in(w: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_karastella"))
        .arg(args[0])
        .arg("--workdir")
        .arg(w)
        .args(&args[1..])
        .current_dir(w)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

/// 第一行是 CRLF、有一行不合：照原檔位元組寫回時看得出來。
const EXL: &[u8] = b"#EXL\r\n00:01.00|alpha\nnot a line\n00:02.50|beta\n";

#[test]
fn plugins_lists_what_the_command_line_sees() {
    let w = workdir("list");
    config(&w, &extensions());
    let (code, s) = run_in(&w, &["plugins", "--config", "cfg.toml"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("plugins seen by the command line"), "{s}");
    assert!(s.contains("example-c 0.1.0 loaded"), "{s}");
    assert!(s.contains("example-rust 0.1.0 loaded"), "{s}");
    assert!(
        s.contains("ext:example-rust:example Example lyrics (.exl; read, write)"),
        "{s}"
    );
    // 沒給 --config：只看程式資料夾旁的 extensions（測試的程式旁沒有）
    let (code, s) = run_in(&w, &["plugins"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("(missing)") && s.contains("no plugins"), "{s}");
    let (code, s) = run_in(&w, &["plugins", "--no-plugins"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("plugins are off"), "{s}");
    let (code, _) = run_in(&w, &["plugins", "x.exl"]);
    assert_eq!(code, Some(2), "plugins 不收檔案");
}

#[test]
fn detect_and_convert_through_plugins() {
    let w = workdir("convert");
    config(&w, &extensions());
    std::fs::write(w.join("song.exl"), EXL).unwrap();
    std::fs::write(w.join("a.lrc"), "[00:01.00]a\n[00:02.00]b\n").unwrap();

    // 偵測：外掛格式和內建格式一起比；兩個範例同分，照 FormatId
    let (code, s) = run_in(&w, &["detect", "--config", "cfg.toml", "song.exl"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(
        s.contains("format: ext:example-c:example (score 0.95)"),
        "{s}"
    );

    // 外掛格式 → 內建格式
    let (code, s) = run_in(
        &w,
        &[
            "convert", "--config", "cfg.toml", "--to", "simple", "-o", "song.lrc", "song.exl",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("ext.bad_line"), "外掛的診斷照印：{s}");
    let got = std::fs::read_to_string(w.join("song.lrc")).unwrap();
    assert_eq!(got, "[00:01.00]alpha\n[00:02.50]beta\n");

    // 內建格式 → 外掛格式；外掛自己的寫選項
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--config",
            "cfg.toml",
            "--to",
            "ext:example-rust:example",
            "-o",
            "a.exl",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("(ext:example-rust:example)"), "{s}");
    assert_eq!(
        std::fs::read_to_string(w.join("a.exl")).unwrap(),
        "#EXL\n00:01.00|a\n00:02.00|b\n"
    );
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--config",
            "cfg.toml",
            "--to",
            "ext:example-rust:example",
            "--plugin-option",
            "write.trailing_newline=false",
            "--newline",
            "crlf",
            "-o",
            "b.exl",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert_eq!(
        std::fs::read_to_string(w.join("b.exl")).unwrap(),
        "#EXL\r\n00:01.00|a\r\n00:02.00|b"
    );

    // 同一個外掛格式、沒改過：原檔位元組捷徑（第一行的 CRLF 與不合的行都留著）
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--config",
            "cfg.toml",
            "--from",
            "ext:example-rust:example",
            "-o",
            "same.exl",
            "song.exl",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert_eq!(std::fs::read(w.join("same.exl")).unwrap(), EXL);
}

#[test]
fn batch_reads_plugin_formats() {
    let w = workdir("batch");
    config(&w, &extensions());
    std::fs::create_dir_all(w.join("in")).unwrap();
    std::fs::write(w.join("in/one.exl"), EXL).unwrap();
    std::fs::write(w.join("in/two.exl"), "#EXL\n00:03.00|gamma\n").unwrap();
    let (code, s) = run_in(
        &w,
        &[
            "batch", "--config", "cfg.toml", "--to", "simple", "--outdir", "out", "in",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("2 files, 2 converted, 0 failed"), "{s}");
    assert_eq!(
        std::fs::read_to_string(w.join("out/two.lrc")).unwrap(),
        "[00:03.00]gamma\n"
    );
}

#[test]
fn misuse_is_reported() {
    let w = workdir("misuse");
    config(&w, &extensions());
    std::fs::write(w.join("a.lrc"), "[00:01.00]a\n").unwrap();
    let to_ext = |extra: &[&str]| {
        let mut args = vec!["convert", "--config", "cfg.toml"];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--to", "ext:example-rust:example", "-o", "x.exl", "a.lrc"]);
        run_in(&w, &args)
    };
    // 不認得的外掛選項、值不合：用法錯誤
    let (code, s) = to_ext(&["--plugin-option", "write.nope=1"]);
    assert_eq!(code, Some(2), "{s}");
    assert!(s.contains("is not an option"), "{s}");
    let (code, s) = to_ext(&["--plugin-option", "write.trailing_newline=maybe"]);
    assert_eq!(code, Some(2), "{s}");
    let (code, s) = to_ext(&["--plugin-option", "trailing_newline=false"]);
    assert_eq!(code, Some(2), "{s}");
    // 讀內建格式卻給了讀選項
    let (code, s) = to_ext(&["--plugin-option", "read.x=1"]);
    assert_eq!(code, Some(2), "{s}");
    // --no-plugins：外掛格式不能用
    let (code, s) = to_ext(&["--no-plugins"]);
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("plugins are off"), "{s}");
    // 沒有這個外掛
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--config",
            "cfg.toml",
            "--to",
            "ext:nope:x",
            "-o",
            "x.exl",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("no installed plugin provides it"), "{s}");
    // 沒有 --config 就看不到範例外掛：roundtrip 讀不了外掛格式
    std::fs::write(w.join("s.exl"), EXL).unwrap();
    let (code, s) = run_in(
        &w,
        &["roundtrip", "--from", "ext:example-rust:example", "s.exl"],
    );
    assert_eq!(code, Some(1), "{s}");
}

#[test]
fn roundtrip_goes_through_plugin_formats() {
    let w = workdir("roundtrip");
    config(&w, &extensions());
    std::fs::write(w.join("s.exl"), EXL).unwrap();
    // 偏移：範例格式沒有偏移標籤，寫出時換算進時間（+120 → 早 0.12 秒），比的是有效時間
    std::fs::write(
        w.join("o.lrc"),
        "[offset:+120]\n[00:01.00]alpha\n[00:02.50]beta\n",
    )
    .unwrap();
    // 逐字時間：範例格式只有行的時間
    std::fs::write(w.join("w.lrc"), "[00:01.00]<00:01.00>al<00:01.40>pha\n").unwrap();
    for (args, want) in [
        // 外掛格式自己往返、兩個範例外掛互換、外掛格式 ↔ 內建格式
        (
            &["s.exl"][..],
            "ext:example-c:example -> ext:example-c:example",
        ),
        (
            &["--via", "ext:example-rust:example", "s.exl"][..],
            "ext:example-c:example -> ext:example-rust:example",
        ),
        (&["--via", "a2", "s.exl"][..], "ext:example-c:example -> a2"),
        (
            &["--via", "srt", "s.exl"][..],
            "ext:example-c:example -> srt",
        ),
        (
            &["--via", "ext:example-rust:example", "o.lrc"][..],
            "simple -> ext:example-rust:example",
        ),
        (
            &["--via", "ext:example-c:example", "o.lrc"][..],
            "simple -> ext:example-c:example",
        ),
    ] {
        let mut a = vec!["roundtrip", "--config", "cfg.toml"];
        a.extend_from_slice(args);
        let (code, s) = run_in(&w, &a);
        assert_eq!(code, Some(0), "{args:?}: {s}");
        assert!(s.contains(want) && s.contains("\nsame"), "{args:?}: {s}");
        // 往返不跑讀完之後的辨識（設定檔的 [conventions] 不用）
        assert!(!s.contains("recognized:"), "{args:?}: {s}");
    }
    let o = std::fs::read(w.join("o.lrc")).unwrap();
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--config",
            "cfg.toml",
            "--to",
            "ext:example-rust:example",
            "-o",
            "o.exl",
            "o.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert_eq!(std::fs::read(w.join("o.lrc")).unwrap(), o);
    assert_eq!(
        std::fs::read_to_string(w.join("o.exl")).unwrap(),
        "#EXL\n00:00.88|alpha\n00:02.38|beta\n"
    );
    // 範例格式寫不出逐字時間與單位的切分：兩個範例外掛都列進 losses，往返不把列出的當成不同
    for via in ["ext:example-rust:example", "ext:example-c:example"] {
        let (code, s) = run_in(
            &w,
            &["roundtrip", "--config", "cfg.toml", "--via", via, "w.lrc"],
        );
        assert_eq!(code, Some(0), "{via}: {s}");
        assert!(
            s.contains("loss loss.word_time: 1")
                && s.contains("loss loss.unit_boundary: 1")
                && s.contains("\nsame"),
            "{via}: {s}"
        );
    }
    // 寫選項給了卻寫內建格式：用法錯誤
    let (code, s) = run_in(
        &w,
        &[
            "roundtrip",
            "--config",
            "cfg.toml",
            "--plugin-option",
            "write.x=1",
            "--via",
            "a2",
            "s.exl",
        ],
    );
    assert_eq!(code, Some(2), "{s}");
}

#[test]
fn example_plugins_list_what_they_cannot_write() {
    let w = workdir("losses");
    config(&w, &extensions());
    // 檔頭標籤、行尾、沒有時間的行：範例格式都寫不出
    std::fs::write(
        w.join("l.lrc"),
        "[ti:t]\n[00:01.00]<00:01.00>al<00:01.40>pha<00:02.00>\nnot a line\n[00:03.00]beta\n",
    )
    .unwrap();
    // 分只有兩位：100 分以後寫不了，整份不寫（write.out_of_range）
    std::fs::write(w.join("late.lrc"), "[00:01.00]a\n[100:00.00]b\n").unwrap();
    for (n, to) in ["ext:example-rust:example", "ext:example-c:example"]
        .into_iter()
        .enumerate()
    {
        let out = format!("l{n}.exl");
        let (code, s) = run_in(
            &w,
            &[
                "convert", "--config", "cfg.toml", "--to", to, "-o", &out, "l.lrc",
            ],
        );
        assert_eq!(code, Some(0), "{to}: {s}");
        for want in [
            "loss loss.meta: 1",
            "loss loss.untimed: 1",
            "loss loss.line_end: 1",
            "loss loss.word_time: 1",
            "loss loss.unit_boundary: 1",
        ] {
            assert!(s.contains(want), "{to}: {want}: {s}");
        }
        assert_eq!(
            std::fs::read_to_string(w.join(&out)).unwrap(),
            "#EXL\n00:01.00|alpha\n00:03.00|beta\n"
        );
        let late = format!("late{n}.exl");
        let (code, s) = run_in(
            &w,
            &[
                "convert", "--config", "cfg.toml", "--to", to, "-o", &late, "late.lrc",
            ],
        );
        assert_ne!(code, Some(0), "{to}: {s}");
        assert!(s.contains("write.out_of_range"), "{to}: {s}");
        assert!(!w.join(&late).exists(), "{to}");
    }
}

#[test]
fn workdir_must_not_overlap_a_plugin_search_path() {
    // 工作目錄在外掛搜尋路徑裡：可寫的位置會變成載入外掛的地方（sandbox-paths §3.5）
    let w = workdir("overlap");
    std::fs::create_dir_all(w.join("plugins")).unwrap();
    config(&w, &w);
    std::fs::write(w.join("a.lrc"), "[00:01.00]a\n").unwrap();
    let (code, s) = run_in(&w, &["validate", "--config", "cfg.toml", "a.lrc"]);
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("io.sandbox_denied"), "{s}");
    assert!(s.contains("plugin search path"), "{s}");
}
