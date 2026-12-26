use std::process::Command;

fn karastella() -> Command {
    Command::new(env!("CARGO_BIN_EXE_karastella"))
}

#[test]
fn version_prints_core_version() {
    let out = karastella()
        .arg("--version")
        .output()
        .expect("執行 karastella");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("UTF-8");
    assert_eq!(
        stdout.trim(),
        format!("karastella {}", karastella_core::VERSION)
    );
}

#[test]
fn unknown_usage_exits_with_2() {
    let out = karastella()
        .arg("no-such-command")
        .output()
        .expect("執行 karastella");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown command `no-such-command`"));
    let out = karastella().output().expect("執行 karastella");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no command given"));
}

/// 要說明不是用錯：印到標準輸出、結束碼 0；寫在指令後面也一樣。
#[test]
fn help_is_printed_to_stdout() {
    for args in [
        &["--help"][..],
        &["-h"],
        &["help"],
        &["convert", "--help"],
        &["batch", "-h"],
    ] {
        let out = karastella().args(args).output().expect("執行 karastella");
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        let text = String::from_utf8(out.stdout).expect("UTF-8");
        for cmd in [
            "detect",
            "convert",
            "batch",
            "validate",
            "roundtrip",
            "plugins",
        ] {
            assert!(text.contains(&format!("\n  {cmd}")), "{args:?}：{cmd}");
        }
        assert!(text.contains("usage:") && out.stderr.is_empty(), "{args:?}");
    }
}

/// 每個測試自己的工作目錄（只寫 target/tmp）。
fn workdir(name: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cli")
        .join(name);
    #[allow(clippy::disallowed_methods)]
    {
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("建工作目錄");
    }
    d
}

#[test]
fn detect_prints_format_and_encoding() {
    let w = workdir("detect");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), "[00:01.00]<00:01.00>今<00:01.50>日\n").expect("寫樣本");
    let out = karastella()
        .args(["detect", "--workdir"])
        .arg(&w)
        .arg(w.join("a.lrc"))
        .output()
        .expect("執行");
    assert!(out.status.success());
    let s = String::from_utf8(out.stdout).expect("UTF-8");
    assert!(s.contains("format: a2 (score 0.90)"), "{s}");
    assert!(
        s.contains("encoding: utf-8 (detected, certain (1)), bom: no"),
        "{s}"
    );
}

#[test]
fn detect_unknown_is_still_exit_0_and_missing_file_is_1() {
    let w = workdir("detect-unknown");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(
        w.join("d.lrc"),
        "[00:01.00]<100>今<200>日\n[00:02.00]<150>明<150>日\n",
    )
    .expect("寫樣本");
    let out = karastella()
        .args(["detect", "--workdir"])
        .arg(&w)
        .arg(w.join("d.lrc"))
        .output()
        .expect("執行");
    assert_eq!(out.status.code(), Some(0));
    let s = String::from_utf8(out.stdout).expect("UTF-8");
    assert!(s.contains("format: unknown"), "{s}");
    assert!(s.contains("format.plugin_required"), "{s}");
    let out = karastella()
        .args(["detect", "--workdir"])
        .arg(&w)
        .arg(w.join("missing.lrc"))
        .output()
        .expect("執行");
    assert_eq!(out.status.code(), Some(1));
}

fn run_in(w: &std::path::Path, args: &[&str]) -> (Option<i32>, String) {
    let out = karastella()
        .arg(args[0])
        .arg("--workdir")
        .arg(w)
        .args(&args[1..])
        .current_dir(w)
        .output()
        .expect("執行");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

#[test]
fn convert_writes_inside_the_workdir() {
    let w = workdir("convert");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(
        w.join("a.lrc"),
        "[ti:T]\n[00:01.00]<00:01.00>a<00:01.50>b<00:02.00>\n",
    )
    .expect("寫樣本");
    let (code, s) = run_in(&w, &["convert", "--to", "spec", "-o", "b.kra", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("wrote: b.kra (spec)"), "{s}");
    #[allow(clippy::disallowed_methods)]
    let got = std::fs::read_to_string(w.join("b.kra")).expect("讀輸出");
    assert_eq!(got, "@Title=T\n[00:01:00]a[00:01:50]b[00:02:00]\n");
    // 工作目錄以外不寫
    let (code, s) = run_in(&w, &["convert", "-o", "../outside.lrc", "a.lrc"]);
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("io.sandbox_denied"), "{s}");
}

#[test]
fn convert_reading_bracket() {
    let w = workdir("bracket");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(
        w.join("a.lrc"),
        "@Ruby1=漢,かん
[00:01.00]<00:01.00>漢<00:01.50>字<00:02.00>
",
    )
    .expect("寫樣本");
    let args = [
        "convert",
        "--to",
        "vtt",
        "--reading",
        "ruby",
        "--reading-bracket",
    ];
    let (code, s) = run_in(&w, &[&args[..], &["-o", "b.vtt", "a.lrc"]].concat());
    assert_eq!(code, Some(0), "{s}");
    #[allow(clippy::disallowed_methods)]
    let got = std::fs::read_to_string(w.join("b.vtt")).expect("讀輸出");
    assert!(got.contains("漢（かん）<00:00:01.500>字"), "{got}");
    // 只給 convert、batch
    let (code, s) = run_in(&w, &["validate", "--reading-bracket", "a.lrc"]);
    assert_eq!(code, Some(2), "{s}");
}

#[test]
fn recognize_info_and_prefix() {
    let w = workdir("recognize-info");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(
        w.join("a.lrc"),
        "[00:01.00]作詞：X\n[00:02.00]A：歌\n[00:03.00]終わり\n",
    )
    .expect("寫樣本");
    let (code, s) = run_in(&w, &["validate", "--recognize", "info,prefix", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("line 1 marked as an info line"), "{s}");
    assert!(s.contains("line 3 marked as the end marker"), "{s}");
    assert!(
        s.contains("singer prefix of line 2 removed (1 singers)"),
        "{s}"
    );
    // 前綴辨識會改文字：保留原前綴寫回和原檔相同
    let args = [
        "convert",
        "--to",
        "a2",
        "--recognize",
        "prefix",
        "-o",
        "b.lrc",
        "a.lrc",
    ];
    let (code, s) = run_in(&w, &args);
    assert_eq!(code, Some(0), "{s}");
    #[allow(clippy::disallowed_methods)]
    let got = std::fs::read_to_string(w.join("b.lrc")).expect("讀輸出");
    assert!(got.contains("[00:02.00]A：歌"), "{got}");
}

#[test]
fn validate_and_roundtrip() {
    let w = workdir("validate");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), "[00:02.00]a\n[00:01.00]b<00:01.00>\n").expect("寫樣本");
    let (code, s) = run_in(&w, &["validate", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("time.non_monotonic"), "{s}");
    // 只有 IR 位置的診斷照原檔行號印（diagnostics §3.4）
    assert!(
        s.lines()
            .any(|l| l.contains("time.non_monotonic") && l.ends_with("(line 2)")),
        "{s}"
    );
    let (code, _) = run_in(&w, &["validate", "--fail-on", "warning", "a.lrc"]);
    assert_eq!(code, Some(4));
    let (code, s) = run_in(&w, &["roundtrip", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("same"), "{s}");
    let (code, s) = run_in(&w, &["roundtrip", "--via", "dot", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
}

#[test]
fn recognition_prints_source_lines() {
    // 辨識結果的位置印原檔行號、軌印序號，不印識別碼（diagnostics §3.4）。樣本是自造的文字。
    let w = workdir("recognize-lines");
    #[allow(clippy::disallowed_methods)]
    std::fs::write(
        w.join("a.lrc"),
        "[ti:T]\n[00:01.00]海を見る\n[00:01.00]看見大海\n[00:04.00]山に登る\n[00:04.00]攀登高山\n\
         [00:07.00]空が青い\n[00:07.00]天空很藍\n",
    )
    .expect("寫樣本");
    let (code, s) = run_in(&w, &["validate", "--recognize", "split", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("moved line 3 to track 2 (pair line 2)"), "{s}");
    assert!(s.contains("moved line 7 to track 2 (pair line 6)"), "{s}");
}

#[test]
fn usage_errors_exit_2() {
    let w = workdir("usage");
    for args in [
        vec!["convert", "a.lrc"],
        vec!["convert", "--to", "nope", "-o", "b", "a.lrc"],
        vec!["convert", "--to", "xyz", "-o", "b", "a.lrc"],
        vec!["validate", "--encoding", "no-such-encoding", "a.lrc"],
        vec!["roundtrip", "--fail-on", "error", "a.lrc"],
    ] {
        let (code, s) = run_in(&w, &args);
        assert_eq!(code, Some(2), "{args:?}: {s}");
    }
}

#[test]
fn batch_converts_matching_files() {
    let w = workdir("batch");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(w.join("in")).expect("建資料夾");
        std::fs::write(w.join("in/a.lrc"), "[00:01.00]<00:01.00>a<00:01.50>b\n").expect("寫");
        std::fs::write(w.join("in/b.lrc"), "[00:02.00]c\n").expect("寫");
        std::fs::write(w.join("in/note.txt"), "not lyrics at all").expect("寫");
    }
    let (code, s) = run_in(&w, &["batch", "--to", "dot", "--outdir", "out", "in/*.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("2 files, 2 converted, 0 failed"), "{s}");
    #[allow(clippy::disallowed_methods)]
    let got = std::fs::read_to_string(w.join("out/a.lrc")).expect("讀輸出");
    assert_eq!(got, "[00:01.000]a[00:01.500]b\n");
    // 輸出不蓋輸入；認不出的檔算失敗、其他照樣處理
    let (code, s) = run_in(&w, &["batch", "--outdir", "in", "in"]);
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("would overwrite an input file"), "{s}");
    assert!(s.contains("note.txt"), "{s}");
}

#[test]
fn config_file_is_read_only_when_given() {
    let w = workdir("config");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::write(
            w.join("a.lrc"),
            "[00:01.00]作詞：X\n[00:02.00]歌\n[00:03.00]おしまい\n",
        )
        .expect("寫樣本");
        std::fs::write(
            w.join("cfg.toml"),
            "[conventions]\nend_marker_words = [\"おしまい\"]\nrecognize_split = false\n[timing]\nlast_word_cap_ms = 1000\n[mystery]\nx = 1\n",
        )
        .expect("寫設定");
        std::fs::write(w.join("bad.toml"), "[conventions\n").expect("寫壞設定");
    }
    // 沒給 --config：不辨識（ir-reference §9）
    let (code, s) = run_in(&w, &["validate", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(!s.contains("recognized"), "{s}");
    // 給了：照 [conventions] 辨識，結尾標記照設定的詞；不認得的鍵只提示
    let (code, s) = run_in(&w, &["validate", "--config", "cfg.toml", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("line 1 marked as an info line"), "{s}");
    assert!(s.contains("line 3 marked as the end marker"), "{s}");
    assert!(s.contains("settings.unknown_key"), "{s}");
    // [timing] 的上限用在字幕格式的 cue 結束
    let (code, s) = run_in(
        &w,
        &[
            "convert", "--config", "cfg.toml", "--to", "srt", "-o", "b.srt", "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    #[allow(clippy::disallowed_methods)]
    let got = std::fs::read_to_string(w.join("b.srt")).expect("讀輸出");
    assert!(got.contains("00:00:03,000 --> 00:00:04,000"), "{got}");
    // 壞掉的設定：不轉檔
    let (code, s) = run_in(&w, &["validate", "--config", "bad.toml", "a.lrc"]);
    assert_eq!(code, Some(1), "{s}");
    assert!(s.contains("settings.corrupt"), "{s}");
    // detect 也收 --config（看得到那一份設定的外掛）
    let (code, s) = run_in(&w, &["detect", "--config", "cfg.toml", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    // roundtrip 也收（看得到外掛），但不照 [conventions] 辨識：比的是 reader 讀到的樣子
    let (code, s) = run_in(&w, &["roundtrip", "--config", "cfg.toml", "a.lrc"]);
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("\nsame") && !s.contains("marked"), "{s}");
    let (code, _) = run_in(&w, &["roundtrip", "--config", "bad.toml", "a.lrc"]);
    assert_eq!(code, Some(1));
}

/// 照位置補判（authoring-conventions §6.20）與空白行的假名行（lrc-family §7.4）：三行一組（原文／假名／翻譯）的檔，
/// 製作資訊那一組的翻譯照抄原文。合成的句子，不是歌詞。
#[test]
fn position_fill_and_blank_lines_in_a_three_line_file() {
    let w = workdir("position_fill");
    let src = "[00:01.000]作詞：甲乙\n[00:01.000]さくし：こうおつ\n[00:01.000]作詞：甲乙\n\
        [00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]うみ[00:05.500]を[00:06.000]み[00:06.500]る\n[00:05.000]看見大海\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]やま[00:08.500]に[00:09.000]のぼ[00:09.500]る\n[00:08.000]攀登高山\n\
        [00:12.000]\n\
        [00:15.000]空[00:15.500]が[00:16.000]青[00:16.500]い\n[00:15.000]そら[00:15.500]が[00:16.000]あお[00:16.500]い\n[00:15.000]天空很藍\n\
        [00:19.000]花[00:19.500]が[00:20.000]咲[00:20.500]く\n[00:19.000]はな[00:19.500]が[00:20.000]さ[00:20.500]く\n[00:19.000]花開了\n";
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
        std::fs::write(
            w.join("off.toml"),
            "[conventions]\nrecognize_split = true\nrecognize_position_fill = false\n",
        )
        .expect("寫設定");
    }
    // 預設（開）：照抄的翻譯進翻譯軌、配對到製作資訊那一行；照原本的寫法寫回，和原檔一樣（空白行不多寫一行）
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--recognize",
            "split",
            "--to",
            "dot",
            "-o",
            "b.lrc",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("moved line 3 to track 2 (pair line 1)"), "{s}");
    #[allow(clippy::disallowed_methods)]
    let out = std::fs::read_to_string(w.join("b.lrc")).expect("讀寫出的");
    let norm = |t: &str| t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    assert_eq!(norm(&out), norm(src));
    // 關掉：照抄的翻譯留在主軌（原本的行為）
    let (code, s) = run_in(
        &w,
        &[
            "convert", "--config", "off.toml", "--to", "dot", "-o", "c.lrc", "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(!s.contains("moved line 3 to"), "{s}");
}

/// 照位置補判延伸到假名行的位置（authoring-conventions §6.20）：主行全假名或全英文、假名行照抄主行的組不到 3 組時，
/// 照抄的那一行照位置併成主行的假名行；寫回和原檔一樣。關掉時留在主軌（認不出）。
#[test]
fn position_fill_copied_kana_lines() {
    let w = workdir("position_fill_kana");
    let src = "[00:01.000]（SAMPLE LINE）\n[00:01.000]（SAMPLE LINE）\n[00:01.000]（範例句）\n\
        [00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]うみ[00:05.500]を[00:06.000]み[00:06.500]る\n[00:05.000]看見大海\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]やま[00:08.500]に[00:09.000]のぼ[00:09.500]る\n[00:08.000]攀登高山\n\
        [00:12.000]も[00:12.500]う[00:13.000]い[00:13.500]い\n[00:12.000]も[00:12.500]う[00:13.000]い[00:13.500]い\n[00:12.000]已經夠了\n\
        [00:15.000]空[00:15.500]が[00:16.000]青[00:16.500]い\n[00:15.000]そら[00:15.500]が[00:16.000]あお[00:16.500]い\n[00:15.000]天空很藍\n\
        [00:19.000]花[00:19.500]が[00:20.000]咲[00:20.500]く\n[00:19.000]はな[00:19.500]が[00:20.000]さ[00:20.500]く\n[00:19.000]花開了\n";
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
        std::fs::write(
            w.join("off.toml"),
            "[conventions]\nrecognize_split = true\nrecognize_position_fill = false\n",
        )
        .expect("寫設定");
    }
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--recognize",
            "split",
            "--to",
            "dot",
            "-o",
            "b.lrc",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(
        s.contains("reading line 2 merged into line 1 (Same)"),
        "{s}"
    );
    assert!(
        s.contains("reading line 11 merged into line 10 (Same)"),
        "{s}"
    );
    assert!(!s.contains("recognize.unclassified"), "{s}");
    #[allow(clippy::disallowed_methods)]
    let out = std::fs::read_to_string(w.join("b.lrc")).expect("讀寫出的");
    let norm = |t: &str| t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    assert_eq!(norm(&out), norm(src));
    let (code, s) = run_in(
        &w,
        &[
            "convert", "--config", "off.toml", "--to", "dot", "-o", "c.lrc", "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(!s.contains("reading line 2 merged"), "{s}");
}

/// 照位置補判只補歌曲資訊（authoring-conventions §6.20）：製作資訊的翻譯連標籤也翻了、值裡有假名時
/// （「歌手：…」→「演唱：…」），以及同一個區塊裡「標籤：值」形狀的專輯行（不是製作資訊的標籤），照位置進翻譯軌；
/// 歌詞本體裡和主行同一種語言、同時唱的另一句不碰（留在主軌、只有建議）。
/// PV-437：結尾標記那一組的翻譯（「終わり」之後的「-END-」，光看內容判不出是翻譯）照位置進翻譯軌，
/// 不留在主軌被當成同時歌詞；只開分軌（沒有結尾標記的標記，主行是結尾標記的詞）與連資訊行一起開（「-END-」被標成結尾標記）都一樣。
#[test]
fn position_fill_end_marker_group() {
    let w = workdir("position_fill_end");
    let src = "[00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]看見大海[00:06.500]\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]攀登高山[00:09.500]\n\
        [00:12.000]空[00:12.500]が[00:13.000]青[00:13.500]い\n[00:12.000]天空很藍[00:13.500]\n\
        [00:15.000]花[00:15.500]が[00:16.000]咲[00:16.500]く\n[00:15.000]花開了[00:16.500]\n\
        [00:20.000]終わり\n[00:20.000]-END-\n";
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
    for rec in ["split", "info,split"] {
        let (code, s) = run_in(
            &w,
            &[
                "convert",
                "--recognize",
                rec,
                "--to",
                "dot",
                "-o",
                "b.lrc",
                "a.lrc",
            ],
        );
        assert_eq!(code, Some(0), "{rec}: {s}");
        assert!(
            s.contains("moved line 10 to track 2 (pair line 9)"),
            "{rec}: {s}"
        );
        #[allow(clippy::disallowed_methods)]
        let out = std::fs::read_to_string(w.join("b.lrc")).expect("讀寫出的");
        let norm = |t: &str| t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        assert_eq!(norm(&out), norm(src), "{rec}");
    }
}

#[test]
fn same_copies_kana_and_translation() {
    let w = workdir("same_copies_kana_tr");
    let src = "[00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]うみ[00:05.500]を[00:06.000]み[00:06.500]る\n[00:05.000]看見大海[00:06.500]\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]やま[00:08.500]に[00:09.000]のぼ[00:09.500]る\n[00:08.000]攀登高山[00:09.500]\n\
        [00:10.000]Morning [00:10.500]Light[00:11.000]\n[00:10.000]Morning [00:10.500]Light[00:11.000]\n[00:10.000]Morning Light[00:11.000]\n\
        [00:12.000]空[00:12.500]が[00:13.000]青[00:13.500]い\n[00:12.000]そら[00:12.500]が[00:13.000]あお[00:13.500]い\n[00:12.000]天空很藍[00:13.500]\n\
        [00:15.000]花[00:15.500]が[00:16.000]咲[00:16.500]く\n[00:15.000]はな[00:15.500]が[00:16.000]さ[00:16.500]く\n[00:15.000]花開了[00:16.500]\n";
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--recognize",
            "split",
            "--to",
            "dot",
            "-o",
            "b.lrc",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("moved line 9 to track 2 (pair line 7)"), "{s}");
    assert!(!s.contains("moved line 8 "), "{s}");
    assert!(!s.contains("unclassified"), "{s}");
    #[allow(clippy::disallowed_methods)]
    let out = std::fs::read_to_string(w.join("b.lrc")).expect("讀寫出的");
    let norm = |t: &str| t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    assert_eq!(norm(&out), norm(src));
}

#[test]
fn position_fill_song_info_only() {
    let w = workdir("position_fill_info");
    let src = "[00:01.000]歌手：あおい\n[00:01.000]かしゅ：あおい\n[00:01.000]演唱：あおい\n\
        [00:02.000]アルバム：みどりの本\n[00:02.000]アルバム：みどりのほん\n[00:02.000]專輯：みどりの本\n\
        [00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]うみ[00:05.500]を[00:06.000]み[00:06.500]る\n[00:05.000]看見大海\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]やま[00:08.500]に[00:09.000]のぼ[00:09.500]る\n[00:08.000]攀登高山\n\
        [00:12.000]空[00:12.500]が[00:13.000]青[00:13.500]い\n[00:12.000]そら[00:12.500]が[00:13.000]あお[00:13.500]い\n[00:12.000]天空很藍\n[00:12.000]風[00:12.500]が[00:13.000]吹[00:13.500]く\n\
        [00:15.000]花[00:15.500]が[00:16.000]咲[00:16.500]く\n[00:15.000]はな[00:15.500]が[00:16.000]さ[00:16.500]く\n[00:15.000]花開了\n";
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
    let (code, s) = run_in(
        &w,
        &[
            "convert",
            "--recognize",
            "split",
            "--to",
            "dot",
            "-o",
            "b.lrc",
            "a.lrc",
        ],
    );
    assert_eq!(code, Some(0), "{s}");
    assert!(s.contains("moved line 3 to track 2 (pair line 1)"), "{s}");
    assert!(s.contains("moved line 6 to track 2 (pair line 4)"), "{s}");
    // 同時唱的另一句（第 16 行）留在主軌
    assert!(!s.contains("moved line 16 to"), "{s}");
    assert!(s.contains("(line 16)"), "{s}");
    // 給了 --recognize 又給 --config：照位置補判仍照設定檔
    let with_config = |fill: bool| {
        let name = format!("fill-{fill}.toml");
        #[allow(clippy::disallowed_methods)]
        std::fs::write(
            w.join(&name),
            format!("[conventions]\nrecognize_position_fill = {fill}\n"),
        )
        .expect("寫設定");
        let (code, s) = run_in(
            &w,
            &[
                "validate",
                "--recognize",
                "split",
                "--config",
                &name,
                "a.lrc",
            ],
        );
        assert_eq!(code, Some(0), "{s}");
        s
    };
    assert_ne!(with_config(true), with_config(false));
    #[allow(clippy::disallowed_methods)]
    let out = std::fs::read_to_string(w.join("b.lrc")).expect("讀寫出的");
    let norm = |t: &str| t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    assert_eq!(norm(&out), norm(src));
}

/// 另存的翻譯檔：字幕格式也寫、`batch` 也寫（formats/README §8.2）。
#[test]
fn separate_translation_files_for_subtitles_and_batch() {
    let w = workdir("separate_translation");
    let src = "[00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]看見大海\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]攀登高山\n\
        [00:12.000]空[00:12.500]が[00:13.000]青[00:13.500]い\n[00:12.000]天空很藍\n";
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(w.join("in")).expect("建資料夾");
        std::fs::write(w.join("in/a.lrc"), src).expect("寫樣本");
    }
    let files = |dir: &str| -> Vec<String> {
        #[allow(clippy::disallowed_methods)]
        let mut v: Vec<String> = std::fs::read_dir(w.join(dir))
            .expect("列資料夾")
            .map(|e| e.expect("項目").file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    for (to, ext) in [
        ("srt", "srt"),
        ("vtt", "vtt"),
        ("ass", "ass"),
        ("dot", "lrc"),
    ] {
        let opts = [
            "--recognize",
            "split",
            "--translation",
            "separate",
            "--to",
            to,
        ];
        let out = format!("one-{to}/a.{ext}");
        #[allow(clippy::disallowed_methods)]
        std::fs::create_dir_all(w.join(format!("one-{to}"))).expect("建資料夾");
        let mut args = vec!["convert"];
        args.extend(opts);
        args.extend(["-o", &out, "in/a.lrc"]);
        let (code, s) = run_in(&w, &args);
        assert_eq!(code, Some(0), "{to}: {s}");
        let one = files(&format!("one-{to}"));
        assert_eq!(one.len(), 2, "{to}: {one:?} {s}");
        let dir = format!("many-{to}");
        let mut args = vec!["batch"];
        args.extend(opts);
        args.extend(["--outdir", &dir, "in/*.lrc"]);
        let (code, s) = run_in(&w, &args);
        assert_eq!(code, Some(0), "{to}: {s}");
        assert_eq!(files(&dir), one, "{to}: {s}");
        for name in &one {
            #[allow(clippy::disallowed_methods)]
            let (x, y) = (
                std::fs::read(w.join(format!("one-{to}")).join(name)).expect("讀"),
                std::fs::read(w.join(&dir).join(name)).expect("讀"),
            );
            assert_eq!(x, y, "{to} {name}");
            let text = String::from_utf8(x).expect("UTF-8");
            // 主檔只有原文、另存檔只有翻譯
            assert_ne!(
                text.contains("大海"),
                text.contains('空') && text.contains('青'),
                "{name}"
            );
        }
    }
}

/// 另存的翻譯檔名剛好是輸入檔：什麼都不寫、回錯誤，輸入檔不變。
#[test]
fn a_translation_file_never_overwrites_the_input() {
    let src = "[00:05.000]海[00:05.500]を[00:06.000]見[00:06.500]る\n[00:05.000]看見大海\n\
        [00:08.000]山[00:08.500]に[00:09.000]登[00:09.500]る\n[00:08.000]攀登高山\n\
        [00:12.000]空[00:12.500]が[00:13.000]青[00:13.500]い\n[00:12.000]天空很藍\n";
    for (n, input) in ["in.zh-Hant.lrc", "IN.zh-hant.LRC"].iter().enumerate() {
        // 大小寫不同也是同一個檔，只在檔名不分大小寫的平台
        if n == 1 && !cfg!(any(windows, target_os = "macos")) {
            continue;
        }
        let w = workdir(&format!("translation_over_input_{n}"));
        #[allow(clippy::disallowed_methods)]
        std::fs::write(w.join(input), src).expect("寫樣本");
        let (code, s) = run_in(
            &w,
            &[
                "convert",
                "--recognize",
                "split",
                "--translation",
                "separate",
                "--to",
                "dot",
                "-o",
                "in.lrc",
                input,
            ],
        );
        assert_eq!(code, Some(1), "{s}");
        assert!(s.contains("would overwrite the input file"), "{s}");
        #[allow(clippy::disallowed_methods)]
        let kept = std::fs::read_to_string(w.join(input)).expect("讀");
        assert_eq!(kept, src);
        assert!(!w.join("in.lrc").exists(), "主檔也不寫");
    }
}

/// 標準輸出的接收端先關掉：不 panic、結束碼照常。
#[test]
fn a_closed_stdout_is_not_an_internal_error() {
    let w = workdir("closed_stdout");
    let src: String = (0..3000)
        .map(|i| format!("[{:02}:{:02}.00]x\n", i / 60 % 60, 59 - i % 60))
        .collect();
    #[allow(clippy::disallowed_methods)]
    std::fs::write(w.join("a.lrc"), src).expect("寫樣本");
    let mut child = karastella()
        .args(["validate", "--workdir"])
        .arg(&w)
        .arg(w.join("a.lrc"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("執行");
    drop(child.stdout.take());
    let out = child.wait_with_output().expect("等結束");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(!err.contains("internal error"), "{err}");
}
