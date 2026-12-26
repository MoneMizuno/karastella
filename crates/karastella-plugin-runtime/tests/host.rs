//! 外掛格式的接線（核心的 `plugins::host`）用真的範例外掛走完：掃描 → 偵測 → 讀 → 寫，
//! 以及偏移、外掛選項、原檔位元組捷徑、寫出後的偵測、失敗的對應與斷路器。
//! 範例外掛的資料夾由 `cargo xtask check` 排好（`target/examples/extensions/`）。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use karastella_core::encoding::Options;
use karastella_core::formats::FormatId;
use karastella_core::formats::read::{Limits as ReadLimits, ReadOptions};
use karastella_core::formats::write::{LineEnding, OffsetOutput, TranslationOutput, WriteOptions};
use karastella_core::ir::{Document, Offset, OffsetMs, OffsetOrigin};
use karastella_core::plugins::descriptor::{self, Direction};
use karastella_core::plugins::host::{Found, Host, resolve_options};
use karastella_core::plugins::input::OptValue;
use karastella_core::plugins::{State, scan};
use karastella_plugin_runtime::Limits;
use karastella_plugin_runtime::registry::Registry;

fn extensions() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/examples/extensions");
    assert!(
        p.join("example-rust").is_dir(),
        "找不到 {}；先執行 cargo xtask examples（建置並排好範例外掛；cargo xtask check 也會做）",
        p.display()
    );
    p
}

fn registry(paths: &[PathBuf]) -> Registry {
    let s = scan(paths, &[]);
    let ready = s
        .found
        .into_iter()
        .filter_map(|f| match f.state {
            State::Ready(d) => Some((f.folder, d)),
            _ => None,
        })
        .collect();
    Registry::new(Limits::default(), ready).unwrap()
}

const RUST: &str = "ext:example-rust:example";
const C: &str = "ext:example-c:example";

/// 第一行是 CRLF、有一行不合：重新寫出來會和原檔不同。
const SAMPLE: &[u8] = b"#EXL\r\n00:01.00|alpha\nnot a line\n00:02.50|beta\n";

fn read(host: &Host<'_>, id: &str, bytes: &[u8]) -> Document {
    let f = host.find(id).unwrap();
    let opts = resolve_options(&f.desc, Direction::Read, None, None, &[]).unwrap();
    host.read(f, bytes, &ReadOptions::default(), &opts, Some("song.exl"))
        .unwrap()
        .document
}

fn write_opts() -> WriteOptions {
    WriteOptions::new(FormatId::A2)
}

fn text(out: &karastella_core::formats::write::WriteOutput) -> String {
    String::from_utf8(out.files[0].bytes.clone()).unwrap()
}

#[test]
fn both_examples_are_found_and_detected() {
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let ids: Vec<&str> = host.formats().iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, vec![C, RUST]);

    // 兩個外掛同分（950）：照 FormatId 排，example-c 在前；外掛蓋過內建格式的 0.9 上限
    let d = host.detect(SAMPLE, "exl", Options::default());
    assert_eq!(d.format, Some(Found::Ext(C.into())));
    assert_eq!(d.score, 950);
    assert_eq!(d.candidates[1], (Found::Ext(RUST.into()), 950));
    assert!(d.diagnostics.is_empty());

    // 內建格式照舊
    let lrc = b"[00:01.00]<00:01.00>a<00:01.50>b\n";
    let d = host.detect(lrc, "lrc", Options::default());
    assert_eq!(d.format, Some(Found::Builtin(FormatId::A2)));
    assert_eq!(d.score, 900);
    assert!(host.take_notes().is_empty());
}

#[test]
fn read_then_write_back() {
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let f = host.find(RUST).unwrap();
    let opts = resolve_options(&f.desc, Direction::Read, None, None, &[]).unwrap();
    let r = host
        .read(f, SAMPLE, &ReadOptions::default(), &opts, Some("song.exl"))
        .unwrap();
    let src = r.document.source.as_ref().unwrap();
    assert_eq!(src.format, RUST, "識別類欄位由本程式覆寫");
    assert_eq!(src.encoding.as_deref(), Some("utf-8"));
    assert_eq!(src.file_name.as_deref(), Some("song.exl"));
    let codes: Vec<&str> = r.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, vec!["ext.bad_line"]);

    let w = resolve_options(&f.desc, Direction::Write, None, None, &[]).unwrap();
    assert_eq!(w.get("trailing_newline"), Some(&OptValue::Bool(true)));
    let limits = ReadLimits::default();
    let out = host
        .write(f, &r.document, &write_opts(), &w, &limits, None)
        .unwrap();
    assert_eq!(text(&out), "#EXL\n00:01.00|alpha\n00:02.50|beta\n");
    assert_eq!(out.files[0].ext, "exl");
    // 重開時會被認成 example-c 的格式，但讀出來相同：不提示
    assert!(out.notices.is_empty(), "{:?}", out.notices);

    // 換行由本程式做；外掛的寫選項照 --plugin-option
    let crlf = WriteOptions {
        newline: LineEnding::Crlf,
        ..write_opts()
    };
    let no_last = resolve_options(
        &f.desc,
        Direction::Write,
        None,
        None,
        &[("trailing_newline".into(), "false".into())],
    )
    .unwrap();
    let out = host
        .write(f, &r.document, &crlf, &no_last, &limits, None)
        .unwrap();
    assert_eq!(text(&out), "#EXL\r\n00:01.00|alpha\r\n00:02.50|beta");
}

#[test]
fn unedited_document_writes_the_original_bytes() {
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let f = host.find(RUST).unwrap();
    let doc = read(&host, RUST, SAMPLE);
    let defaults = resolve_options(&f.desc, Direction::Write, None, None, &[]).unwrap();
    let limits = ReadLimits::default();
    let base = WriteOptions::from_source(&doc, FormatId::A2);
    let out = host
        .write(f, &doc, &base, &defaults, &limits, Some(SAMPLE))
        .unwrap();
    assert_eq!(out.files[0].bytes, SAMPLE, "原檔位元組捷徑");
    // 寫選項和預設不同：不走捷徑
    let changed = resolve_options(
        &f.desc,
        Direction::Write,
        None,
        None,
        &[("trailing_newline".into(), "false".into())],
    )
    .unwrap();
    let out = host
        .write(f, &doc, &base, &changed, &limits, Some(SAMPLE))
        .unwrap();
    assert_ne!(out.files[0].bytes, SAMPLE);
}

#[test]
fn offset_is_applied_before_the_plugin_and_negative_times_stop_it() {
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let f = host.find(RUST).unwrap();
    let w = resolve_options(&f.desc, Direction::Write, None, None, &[]).unwrap();
    let limits = ReadLimits::default();
    let mut doc = read(&host, RUST, SAMPLE);
    let offset = |ms| Offset {
        ms: OffsetMs::new(ms).unwrap(),
        origin: OffsetOrigin::Lrc,
        raw: None,
    };
    // 這個格式沒有偏移標籤（offset_tag = false）：照「換算進時間」寫
    doc.meta.offset = Some(offset(500));
    let opts = WriteOptions {
        offset: OffsetOutput::KeepTag,
        ..write_opts()
    };
    let out = host.write(f, &doc, &opts, &w, &limits, None).unwrap();
    assert_eq!(text(&out), "#EXL\n00:01.50|alpha\n00:03.00|beta\n");

    doc.meta.offset = Some(offset(-1500));
    let e = host.write(f, &doc, &opts, &w, &limits, None).unwrap_err();
    assert_eq!(e.code, "write.negative_time");
    assert_eq!(e.positions.len(), 1, "只有 1 秒的那一行變成負的");
}

#[test]
fn readback_uses_the_line_sources_the_plugin_gives() {
    // 範例外掛給了每一行的來源、行內寫不出的翻譯列進 losses：讀回照順序對，沒有要核對的行，
    // 所以不提示「沒有核對」
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let f = host.find(RUST).unwrap();
    let w = resolve_options(&f.desc, Direction::Write, None, None, &[]).unwrap();
    let doc: Document = serde_json::from_str(
        r#"{"ir_version":1,"meta":{},"tracks":[
            {"id":1,"role":"main","lines":[{"id":2,"start":1000,"words":[{"id":3,"text":"a"}]}]},
            {"id":4,"role":"translation","lines":[{"id":5,"start":1000,"pair":2,"words":[{"id":6,"text":"b"}]}]}
        ],"next_id":7}"#,
    )
    .unwrap();
    let limits = ReadLimits::default();
    let out = host
        .write(f, &doc, &write_opts(), &w, &limits, None)
        .unwrap();
    assert!(out.notices.is_empty(), "{:?}", out.notices);
    let lost: Vec<(&str, usize)> = out
        .losses
        .iter()
        .map(|l| (l.code.as_str(), l.count))
        .collect();
    assert_eq!(lost, vec![("loss.unpaired_line", 1)]);
    let none = WriteOptions {
        translation: TranslationOutput::None,
        ..write_opts()
    };
    let out = host.write(f, &doc, &none, &w, &limits, None).unwrap();
    assert!(out.notices.is_empty());
}

#[test]
fn options_are_checked_against_the_descriptor() {
    let d = descriptor::parse(
        br#"
descriptor_version = 1
id = "opts"
name = "O"
version = "1"
api_version = 1
module = "o.wasm"

[[formats]]
id = "f"
name = "F"
extensions = ["ff"]
read = true
write = true
roundtrip = "lossy"

[[formats.options]]
key = "unit"
for = "read"
type = "enum"
values = ["ms", "cs"]
default = "ms"

[[formats.options]]
key = "unit"
for = "write"
type = "enum"
values = ["ms", "cs"]
default = "ms"

[[formats.options]]
key = "depth"
for = "write"
type = "int"
min = 1
max = 9
default = 3
"#,
        "opts",
    )
    .unwrap();
    let f = &d.formats[0];
    let given = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
    // 不認得的鍵、型別不合、範圍外
    assert!(resolve_options(f, Direction::Read, None, None, &given("depth", "2")).is_err());
    assert!(resolve_options(f, Direction::Write, None, None, &given("depth", "x")).is_err());
    assert!(resolve_options(f, Direction::Write, None, None, &given("depth", "10")).is_err());
    assert!(resolve_options(f, Direction::Read, None, None, &given("unit", "s")).is_err());
    // 寫：讀入時記下的同名讀選項 ＞ 設定 ＞ 描述檔
    let recorded =
        karastella_core::ir::Attrs::from([("plugin.unit".to_string(), "cs".to_string())]);
    let configured = std::collections::BTreeMap::from([
        (
            "write.unit".to_string(),
            karastella_core::settings::Value::Str("ms".into()),
        ),
        (
            "write.depth".to_string(),
            karastella_core::settings::Value::Int(5),
        ),
    ]);
    let w = resolve_options(f, Direction::Write, Some(&configured), Some(&recorded), &[]).unwrap();
    assert_eq!(w.get("unit"), Some(&OptValue::Str("cs".into())));
    assert_eq!(w.get("depth"), Some(&OptValue::Int(5)));
    // 這次給的最優先
    let w = resolve_options(
        f,
        Direction::Write,
        Some(&configured),
        Some(&recorded),
        &given("unit", "ms"),
    )
    .unwrap();
    assert_eq!(w.get("unit"), Some(&OptValue::Str("ms".into())));
}

/// 測試用的外掛資料夾：模組用 WAT 寫，轉成二進位再放進去（執行環境只收二進位）。
fn wat_plugin(root: &Path, id: &str, api: i64, wat: &str) {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("karastella-plugin.toml"),
        format!(
            "descriptor_version = 1\nid = \"{id}\"\nname = \"T\"\nversion = \"1\"\napi_version = {api}\nmodule = \"m.wasm\"\n\n[[formats]]\nid = \"t\"\nname = \"T\"\nextensions = [\"tt\"]\nread = true\nwrite = true\nroundtrip = \"lossy\"\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("m.wasm"), wat::parse_str(wat).unwrap()).unwrap();
}

const CRASHER: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "koto_api_version") (result i32) (i32.const 1))
  (func (export "koto_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "koto_sniff") (param i32 i32 i32 i32 i32 i32) (result i32) unreachable)
  (func (export "koto_read") (param i32 i32 i32 i32 i32 i32) (result i32) unreachable)
  (func (export "koto_write") (param i32 i32 i32 i32) (result i32) unreachable)
  (func (export "koto_output_ptr") (result i32) (i32.const 0))
  (func (export "koto_output_len") (result i32) (i32.const 0)))"#;

/// 建一個指向資料夾的連結（Windows 用不需要權限的 junction）。
fn link_dir(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(native(link))
            .arg(native(target))
            .output();
        assert!(made.is_ok_and(|o| o.status.success()), "建 junction");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// 掃描之後、第一次用到之前才被換成連結：不跟，載入失敗（extension-and-abi §2.1）。
#[test]
fn links_swapped_in_after_the_scan_are_not_followed() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("host-links");
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("ext"), base.join("outside"));
    for id in ["folder", "module", "plain"] {
        wat_plugin(&root, id, 1, CRASHER);
        wat_plugin(&outside, id, 1, CRASHER);
    }
    let reg = registry(std::slice::from_ref(&root));
    assert_eq!(reg.descriptors().count(), 3);
    // 外掛資料夾換成連結（指到的外掛本身是合格的）
    std::fs::remove_dir_all(root.join("folder")).unwrap();
    link_dir(&root.join("folder"), &outside.join("folder"));
    assert!(!reg.ensure_loaded("folder"));
    // 模組換成連結
    #[cfg(unix)]
    {
        let module = root.join("module").join("m.wasm");
        std::fs::remove_file(&module).unwrap();
        std::os::unix::fs::symlink(outside.join("module").join("m.wasm"), &module).unwrap();
        assert!(!reg.ensure_loaded("module"));
    }
    // 沒被換掉的照樣載入
    assert!(reg.ensure_loaded("plain"));
    let why: Vec<String> = reg
        .take_diagnostics()
        .into_iter()
        .map(|d| d.message)
        .collect();
    assert_eq!(why.len(), if cfg!(unix) { 2 } else { 1 }, "{why:?}");
    assert!(why.iter().all(|m| m.contains("link")), "{why:?}");
}

#[test]
fn failures_load_errors_and_the_breaker() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("host-failures");
    let _ = std::fs::remove_dir_all(&root);
    wat_plugin(&root, "crasher", 1, CRASHER);
    wat_plugin(
        &root,
        "asks",
        1,
        &CRASHER.replace(
            "(memory (export \"memory\") 1)",
            "(import \"wasi_snapshot_preview1\" \"fd_write\" (func (param i32 i32 i32 i32) (result i32)))\n  (memory (export \"memory\") 1)",
        ),
    );
    wat_plugin(&root, "future", 2, CRASHER);
    let reg = registry(std::slice::from_ref(&root));
    let host = Host::new(reg.descriptors(), &reg);

    // 偵測：外掛 sniff 當掉算 0 分、每個外掛只記一次；載不進來的不記 sniff_failed
    let d = host.detect(b"x", "tt", Options::default());
    assert_eq!(d.format, None);
    let notes: Vec<String> = host.take_notes().into_iter().map(|n| n.code).collect();
    assert_eq!(notes, vec!["plugin.sniff_failed"]);
    let mut load: Vec<(String, String)> = reg
        .take_diagnostics()
        .into_iter()
        .map(|d| {
            let why = d
                .args
                .get("reason")
                .or_else(|| d.args.get("source"))
                .map(|v| format!("{v:?}"))
                .unwrap_or_default();
            (d.code, why)
        })
        .collect();
    load.sort();
    assert_eq!(
        load,
        vec![
            ("plugin.api_mismatch".into(), "Str(\"descriptor\")".into()),
            ("plugin.load_failed".into(), "Str(\"imports\")".into()),
        ]
    );
    host.detect(b"x", "tt", Options::default());
    assert!(host.take_notes().is_empty(), "sniff_failed 只記一次");

    // 讀：當掉 → plugin.read_failed（reason crashed）；連續 3 次（含上面兩次 sniff）→ 暫停
    let f = host.find("ext:crasher:t").unwrap();
    let e = host
        .read(f, b"x", &ReadOptions::default(), &Default::default(), None)
        .unwrap_err();
    assert_eq!(e.code, "plugin.read_failed");
    assert_eq!(
        e.args.get("reason"),
        Some(&karastella_core::diag::ArgValue::Str("crashed".into()))
    );
    let notes: Vec<String> = host.take_notes().into_iter().map(|n| n.code).collect();
    assert_eq!(notes, vec!["plugin.suspended"]);
    let e = host
        .read(f, b"x", &ReadOptions::default(), &Default::default(), None)
        .unwrap_err();
    assert_eq!(
        e.args.get("reason"),
        Some(&karastella_core::diag::ArgValue::Str("suspended".into()))
    );
    // 這次執行的狀態（擴充外掛對話框）；「重試」解除暫停，之後照常呼叫（又當掉一次，還沒到暫停的次數）
    use karastella_plugin_runtime::registry::RunState;
    assert_eq!(reg.run_state("crasher"), Some(RunState::Suspended));
    assert_eq!(reg.run_state("asks"), Some(RunState::Failed("imports")));
    assert_eq!(
        reg.run_state("future"),
        Some(RunState::Failed("api_mismatch"))
    );
    assert_eq!(reg.run_state("nobody"), None);
    assert!(reg.resume("crasher"));
    assert!(!reg.resume("crasher"));
    assert_eq!(reg.run_state("crasher"), Some(RunState::Loaded));
    let e = host
        .read(f, b"x", &ReadOptions::default(), &Default::default(), None)
        .unwrap_err();
    assert_eq!(
        e.args.get("reason"),
        Some(&karastella_core::diag::ArgValue::Str("crashed".into()))
    );

    // 載不進來的外掛：讀 → plugin.load_failed
    let f = host.find("ext:asks:t").unwrap();
    let e = host
        .read(f, b"x", &ReadOptions::default(), &Default::default(), None)
        .unwrap_err();
    assert_eq!(e.code, "plugin.load_failed");
}

#[test]
fn reading_the_same_bytes_twice_gives_the_same_document() {
    // 可重現（extension-and-abi §2.4）：每次呼叫都是新的實例，同一份位元組、同樣的 read_input，
    // IR 連同識別碼都相同；兩個範例外掛各自如此，另一個 Registry（重新編譯模組）也一樣
    let reg = registry(&[extensions()]);
    let host = Host::new(reg.descriptors(), &reg);
    let again = registry(&[extensions()]);
    let host2 = Host::new(again.descriptors(), &again);
    for id in [RUST, C] {
        let a = read(&host, id, SAMPLE);
        let b = read(&host, id, SAMPLE);
        let c = read(&host2, id, SAMPLE);
        assert_eq!(a, b, "{id}");
        assert_eq!(a, c, "{id}");
        assert!(!a.tracks[0].lines.is_empty(), "{id}");
    }
}

/// 在背景依序編好；這時別的執行緒要用到，就等它（或自己先編），不會編兩次、也不會說沒有這個外掛。
#[test]
fn warm_up_compiles_everything_in_the_background() {
    use karastella_plugin_runtime::registry::RunState;
    let reg = std::sync::Arc::new(registry(&[extensions()]));
    let ids: Vec<String> = reg.descriptors().map(|d| d.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    assert!(!reg.is_warm());
    let t = std::time::Instant::now();
    reg.warm_up();
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "叫的那一條執行緒不等"
    );
    // 還在編時再叫幾次：只有第一次開的那一條執行緒在編，之後照樣全部編好
    for _ in 0..50 {
        reg.warm_up();
    }
    // 還在編的時候就用：照樣認得出來
    let host = Host::new(reg.descriptors(), reg.as_ref());
    let d = host.detect(SAMPLE, "exl", Options::default());
    assert_eq!(d.format, Some(Found::Ext(C.into())));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !reg.is_warm() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(reg.is_warm());
    assert!(
        ids.iter()
            .all(|id| reg.run_state(id) == Some(RunState::Loaded))
    );
    // 已經好了：再叫不做事
    reg.warm_up();
}
