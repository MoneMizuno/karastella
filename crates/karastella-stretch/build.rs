// 編譯 Signalsmith Stretch 的 C 介面（vendor/ 的標頭檔＋src/wrapper.cpp）。
fn main() {
    println!("cargo::rerun-if-changed=src/wrapper.cpp");
    println!("cargo::rerun-if-changed=vendor");
    let windows_gnu = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    cc::Build::new()
        .cpp(true)
        .std("c++14")
        .file("src/wrapper.cpp")
        .include("vendor")
        .warnings(false)
        // Windows 的 gnu 工具鏈：C++ 執行期靜態連結，執行檔不必帶 MinGW 的 DLL
        .cpp_link_stdlib_static(windows_gnu)
        .compile("karastella_stretch");
}
