//! `Karastella Lyrics.exe`（發行時由 `cargo xtask release` 改名）。
// 不開主控台視窗（GUI 子系統）
#![windows_subsystem = "windows"]

fn main() {
    std::process::exit(karastella_launcher::run(karastella_launcher::App::Lyrics));
}
