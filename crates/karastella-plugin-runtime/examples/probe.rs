//! spike 用：量載入 Wasmtime 後執行檔多大，以及編譯一個外掛要多久。
#![allow(clippy::disallowed_methods)]
fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let wasm = std::fs::read(&path).unwrap_or_default();
    let Ok(rt) =
        karastella_plugin_runtime::Runtime::new(karastella_plugin_runtime::Limits::default())
    else {
        return;
    };
    let t = std::time::Instant::now();
    let loaded = rt.load(&wasm);
    let compile = t.elapsed();
    match loaded {
        Ok(p) => {
            let t = std::time::Instant::now();
            let r = rt.sniff(&p, "example", b"#EXL\n", "exl");
            println!("load {compile:?}; sniff {:?} in {:?}", r, t.elapsed());
        }
        Err(e) => println!("{e:?}"),
    }
}
