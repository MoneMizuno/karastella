//! 外掛執行環境的防護（異常輸入的健壯性測試）：每個測試模組都是手寫的 WAT。
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use karastella_plugin_runtime::{CallError, Limits, LoadError, Runtime};

/// 測試模組：`sniff`、`read` 的函式本體可以換，其他是合格的最小外掛。
fn module(sniff: &str, read: &str, extra: &str) -> String {
    format!(
        r#"(module
  {extra}
  (memory (export "memory") 1)
  (global $heap (mut i32) (i32.const 1024))
  (global $out_ptr (mut i32) (i32.const 0))
  (global $out_len (mut i32) (i32.const 0))
  (global $calls (mut i32) (i32.const 0))
  (data (i32.const 0) "{{\"ok\":1}}boom")
  (func (export "koto_api_version") (result i32) (i32.const 1))
  (func (export "koto_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (block $done
      (loop $grow
        (br_if $done (i32.le_u (global.get $heap) (i32.mul (memory.size) (i32.const 65536))))
        (drop (memory.grow (i32.const 1)))
        (br $grow)))
    (local.get $p))
  (func $sniff (export "koto_sniff") (param i32 i32 i32 i32 i32 i32) (result i32) {sniff})
  (func (export "koto_read") (param i32 i32 i32 i32 i32 i32) (result i32) {read})
  (func (export "koto_write") (param i32 i32 i32 i32) (result i32) (i32.const 1))
  (func (export "koto_output_ptr") (result i32) (global.get $out_ptr))
  (func (export "koto_output_len") (result i32) (global.get $out_len)))"#
    )
}

/// WAT 轉成二進位（執行環境只收二進位）。
fn wasm(wat: &str) -> Vec<u8> {
    wat::parse_str(wat).unwrap()
}

const OK_READ: &str =
    "(global.set $out_ptr (i32.const 0)) (global.set $out_len (i32.const 8)) (i32.const 0)";

fn rt() -> Runtime {
    Runtime::new(Limits {
        fuel: 50_000_000,
        sniff_fuel: 5_000_000,
        memory_bytes: 4 * 1024 * 1024,
        output_bytes: 1024 * 1024,
        ..Limits::default()
    })
    .unwrap()
}

#[test]
fn a_well_formed_plugin_works() {
    let rt = rt();
    let p = rt
        .load(&wasm(&module("(i32.const 950)", OK_READ, "")))
        .unwrap();
    assert_eq!(rt.sniff(&p, "one", b"abc", "exl"), Ok(950));
    assert_eq!(rt.read(&p, "one", b"abc", "{}").unwrap(), b"{\"ok\":1}");
}

#[test]
fn any_import_is_refused() {
    let rt = rt();
    for import in [
        r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#,
        r#"(import "env" "anything" (func))"#,
        r#"(import "env" "mem" (memory 1))"#,
    ] {
        let wat = module("(i32.const 950)", OK_READ, import);
        // 有匯入時模組的 memory 宣告要在匯入之後；匯入的 memory 會和自己的衝突，只看拒載
        let r = rt.load(&wasm(&wat));
        assert!(
            matches!(r, Err(LoadError::Imports(_)) | Err(LoadError::Invalid(_))),
            "{import}"
        );
    }
    let only_func = module(
        "(i32.const 950)",
        OK_READ,
        r#"(import "env" "anything" (func))"#,
    );
    assert!(matches!(
        rt.load(&wasm(&only_func)),
        Err(LoadError::Imports(v)) if v == ["env::anything"]
    ));
}

#[test]
fn endless_loop_stops_on_fuel() {
    let rt = rt();
    let p = rt
        .load(&wasm(&module(
            "(loop $l (br $l)) (i32.const 0)",
            OK_READ,
            "",
        )))
        .unwrap();
    assert_eq!(rt.sniff(&p, "one", b"", ""), Err(CallError::Timeout));
    // 主程式照常：同一個外掛的別的函式還能用
    assert!(rt.read(&p, "one", b"", "{}").is_ok());
}

#[test]
fn endless_recursion_is_a_crash_not_a_host_crash() {
    let rt = rt();
    let p = rt
        .load(
            &wasm(&module(
                "(call $sniff (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))",
                OK_READ,
                "",
            )),
        )
        .unwrap();
    assert!(matches!(
        rt.sniff(&p, "one", b"", ""),
        Err(CallError::Crashed(_)) | Err(CallError::Timeout)
    ));
}

#[test]
fn memory_hog_is_stopped() {
    let rt = rt();
    let hog = "(block $b (loop $l (br_if $b (i32.eq (memory.grow (i32.const 16)) (i32.const -1))) (br $l))) unreachable";
    let p = rt.load(&wasm(&module("(i32.const 0)", hog, ""))).unwrap();
    assert_eq!(rt.read(&p, "one", b"", "{}"), Err(CallError::OutOfMemory));
}

/// 要不到記憶體、自己當作沒事繼續跑完的：一樣算超過上限，不拿它的輸出。
#[test]
fn memory_hog_that_ignores_the_failure_is_stopped() {
    let rt = rt();
    let hog = "(block $b (loop $l (br_if $b (i32.eq (memory.grow (i32.const 16)) (i32.const -1))) (br $l))) (i32.const 0)";
    let p = rt.load(&wasm(&module("(i32.const 0)", hog, ""))).unwrap();
    assert_eq!(rt.read(&p, "one", b"", "{}"), Err(CallError::OutOfMemory));
}

#[test]
fn bad_outputs_are_refused() {
    let rt = rt();
    let oob = "(global.set $out_ptr (i32.const 0x7fff0000)) (global.set $out_len (i32.const 100)) (i32.const 0)";
    let p = rt
        .load(&wasm(&module("(i32.const 2000)", oob, "")))
        .unwrap();
    assert!(matches!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::BadOutput(_))
    ));
    // 超過 1000 的分數不收（呼叫端算 0 分並記 plugin.sniff_failed）
    assert!(matches!(
        rt.sniff(&p, "one", b"", ""),
        Err(CallError::BadOutput(_))
    ));
    // 長度沒超過輸出上限（1 MB）、但比外掛的記憶體（64 KB）大
    let long = "(global.set $out_len (i32.const 1000000)) (i32.const 0)";
    let p = rt.load(&wasm(&module("(i32.const 0)", long, ""))).unwrap();
    assert_eq!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::BadOutput("output out of bounds".into()))
    );
    let neg = "(global.set $out_len (i32.const -5)) (i32.const 0)";
    let p = rt.load(&wasm(&module("(i32.const 0)", neg, ""))).unwrap();
    assert!(matches!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::BadOutput(_))
    ));
}

#[test]
fn plugin_error_message_is_returned() {
    let rt = rt();
    let err =
        "(global.set $out_ptr (i32.const 8)) (global.set $out_len (i32.const 4)) (i32.const 1)";
    let p = rt.load(&wasm(&module("(i32.const 0)", err, ""))).unwrap();
    assert_eq!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::Error("boom".into()))
    );
}

#[test]
fn no_state_between_calls() {
    let rt = rt();
    // 每次 read 把計數加一，輸出計數的那一個位元組
    let count = "(global.set $calls (i32.add (global.get $calls) (i32.const 1))) (i32.store8 (i32.const 512) (i32.add (i32.const 48) (global.get $calls))) (global.set $out_ptr (i32.const 512)) (global.set $out_len (i32.const 1)) (i32.const 0)";
    let p = rt.load(&wasm(&module("(i32.const 0)", count, ""))).unwrap();
    assert_eq!(rt.read(&p, "one", b"", "{}").unwrap(), b"1");
    assert_eq!(rt.read(&p, "one", b"", "{}").unwrap(), b"1");
}

#[test]
fn missing_exports_and_wrong_version() {
    let rt = rt();
    assert!(matches!(
        rt.load(&wasm("(module (memory (export \"memory\") 1))")),
        Err(LoadError::Exports(_))
    ));
    let v2 = module("(i32.const 0)", OK_READ, "").replace(
        "(func (export \"koto_api_version\") (result i32) (i32.const 1))",
        "(func (export \"koto_api_version\") (result i32) (i32.const 2))",
    );
    assert!(matches!(rt.load(&wasm(&v2)), Err(LoadError::ApiVersion(2))));
    assert!(matches!(rt.load(b"not wasm"), Err(LoadError::Invalid(_))));
    // 合格外掛的文字格式（WAT）也不收：只收二進位
    assert!(matches!(
        rt.load(module("(i32.const 0)", OK_READ, "").as_bytes()),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn wall_clock_safety_net_stops_a_call_the_fuel_would_allow() {
    // 計算量給到幾乎用不完，只靠牆鐘保險停下（epoch；extension-and-abi §2.6）
    let rt = Runtime::new(Limits {
        fuel: u64::MAX / 2,
        wall_clock: Duration::from_millis(300),
        memory_bytes: 4 * 1024 * 1024,
        ..Limits::default()
    })
    .unwrap();
    let p = rt
        .load(&wasm(&module(
            "(i32.const 0)",
            "(loop $l (br $l)) (i32.const 0)",
            "",
        )))
        .unwrap();
    let start = Instant::now();
    assert_eq!(rt.read(&p, "one", b"", "{}"), Err(CallError::Timeout));
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(250), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
}

#[test]
fn circuit_breaker_suspends_after_three_crashes_in_a_row() {
    let rt = rt();
    let p = rt
        .load(&wasm(&module("(i32.const 10)", "unreachable", "")))
        .unwrap();
    // 中間有一次正常的呼叫就重新計數
    for _ in 0..2 {
        assert!(matches!(
            rt.read(&p, "one", b"", "{}"),
            Err(CallError::Crashed(_))
        ));
    }
    assert_eq!(rt.sniff(&p, "one", b"", ""), Ok(10));
    for _ in 0..2 {
        assert!(matches!(
            rt.read(&p, "one", b"", "{}"),
            Err(CallError::Crashed(_))
        ));
    }
    assert!(!p.is_suspended());
    assert!(matches!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::Crashed(_))
    ));
    assert!(p.is_suspended());
    assert!(p.take_suspended_notice());
    assert!(!p.take_suspended_notice());
    // 暫停中不呼叫外掛
    assert_eq!(rt.sniff(&p, "one", b"", ""), Err(CallError::Suspended));
    assert_eq!(rt.read(&p, "one", b"", "{}"), Err(CallError::Suspended));
    // 「重試」
    p.resume();
    assert_eq!(rt.sniff(&p, "one", b"", ""), Ok(10));
}

#[test]
fn timeouts_count_toward_the_breaker_and_other_failures_do_not() {
    let rt = rt();
    let p = rt
        .load(&wasm(&module(
            "(loop $l (br $l)) (i32.const 0)",
            "unreachable",
            "",
        )))
        .unwrap();
    assert_eq!(rt.sniff(&p, "one", b"", ""), Err(CallError::Timeout));
    assert_eq!(rt.sniff(&p, "one", b"", ""), Err(CallError::Timeout));
    assert!(matches!(
        rt.read(&p, "one", b"", "{}"),
        Err(CallError::Crashed(_))
    ));
    assert!(p.is_suspended());

    let err =
        "(global.set $out_ptr (i32.const 8)) (global.set $out_len (i32.const 4)) (i32.const 1)";
    let p = rt.load(&wasm(&module("(i32.const 0)", err, ""))).unwrap();
    for _ in 0..5 {
        assert_eq!(
            rt.read(&p, "one", b"", "{}"),
            Err(CallError::Error("boom".into()))
        );
    }
    assert!(!p.is_suspended());
}

#[test]
fn sniff_failure_is_noted_once_per_plugin() {
    let rt = rt();
    let p = rt
        .load(&wasm(&module("(i32.const -1)", OK_READ, "")))
        .unwrap();
    assert!(matches!(
        rt.sniff(&p, "one", b"", ""),
        Err(CallError::BadOutput(_))
    ));
    assert!(p.first_sniff_failure());
    assert!(matches!(
        rt.sniff(&p, "one", b"", ""),
        Err(CallError::BadOutput(_))
    ));
    assert!(!p.first_sniff_failure());
}

#[test]
fn sniff_has_its_own_smaller_budget() {
    // 讀的計算量夠、sniff 的不夠：同樣的迴圈，sniff 逾時、read 做完
    let spin = "(local $i i32) (local.set $i (i32.const 2000000)) (loop $l (local.set $i (i32.sub (local.get $i) (i32.const 1))) (br_if $l (local.get $i)))";
    let p_src = module(
        &format!("{spin} (i32.const 1)"),
        &format!("{spin} {OK_READ}"),
        "",
    );
    let rt = rt();
    let p = rt.load(&wasm(&p_src)).unwrap();
    assert_eq!(rt.sniff(&p, "one", b"", ""), Err(CallError::Timeout));
    assert_eq!(rt.read(&p, "one", b"", "{}").unwrap(), b"{\"ok\":1}");
}
