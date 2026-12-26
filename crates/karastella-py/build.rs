//! macOS：Python 擴充模組（cdylib）裡的 Python 符號由載入它的 python 在執行時提供，連結時不能先解析
//! （`-undefined dynamic_lookup`）。只加在 cdylib、只在 macOS；其他的執行檔照舊嚴格檢查未解析的符號。
//! 不加的話，macOS（Intel、macOS 13）連結時會報 `Undefined symbols … _PyBaseObject_Type`。
//! Windows 用 raw-dylib 連 Python、Linux 的共享程式庫預設允許未解析的符號，都不需要。

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
}
