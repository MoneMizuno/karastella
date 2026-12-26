//! `karastella-adapters.exe`：播放器外掛的安裝輔助程式（用法與結束碼見 `karastella_launcher::adapters`）。
// 安裝程式在背景叫它：不開主控台視窗
#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 發行建置編進來的這一版外掛的雜湊（開發版沒有＝不檢查）
    let known = option_env!("KARASTELLA_ADAPTER_SHA256");
    std::process::exit(karastella_launcher::adapters::main_with(&args, known));
}
