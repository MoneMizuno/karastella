//! 把 Rust 版的畫面畫成圖：`ui-shots [輸出資料夾]`，預設 `target/ui-shots`。

fn main() {
    #[cfg(windows)]
    {
        let out = std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/ui-shots".into());
        let (n, failed) = karastella_ui_slint::shots::run(std::path::Path::new(&out));
        println!("畫了 {n} 張：{out}/index.html");
        for f in &failed {
            println!("✗ {f}");
        }
        if n == 0 || !failed.is_empty() {
            std::process::exit(1);
        }
        println!("檢查全過");
    }
}
