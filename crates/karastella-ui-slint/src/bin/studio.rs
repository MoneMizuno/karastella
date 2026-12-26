//! Studio Rust 版的執行檔：主程式在函式庫的 `studio_app`（design/tablet-adaptation §9 A-1，Android 共用）。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    karastella_ui_slint::studio_app::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Rust 版 Studio 目前只有 Windows 版（正式版是 Qt 版）");
    std::process::exit(1);
}
