//! 桌面歌詞（Rust 版）在電腦上的入口（示範主體在 `karastella_ui_slint::demo`；跟著播放器走的在 `karastella_ui_slint::players`）。
//! 用法：`cargo run --release --bin lyrics-demo [-- <歌詞.lrc>] [--audio <音檔>] [--config <karastella.toml>] [--skin <樣式包資料夾>] [--overlay]`（在工作目錄）。播完自己結束。
//! 跟著播放器：`lyrics-demo --players [--pipe <管道名稱>] [--seconds <秒>] [--config <檔> | --config-dir <資料夾> | --dev] [--overlay]`（正式的管道名稱會被你自己的
//! 播放器外掛連上；測試一律給 `--pipe`，搭配假播放器 `target/adapters/fakeplayer.exe --pipe <同一個名稱>`）。
//! 不帶參數（雙擊）＝`--players --overlay`：跟著播放器、透明 KTV，設定寫了模式就照設定（發行資料夾的
//! 「Karastella Lyrics (Rust).exe」，PV-496）。`--brand-info`：印出是不是官方建置與顯示的名稱後結束（發行閘門用）。

// 視窗程式（沒有主控台的黑視窗；關掉黑視窗會連桌面歌詞一起關）。要看輸出：PowerShell 用
// `lyrics-demo.exe ... | Out-Host`（接管道時會等它結束並印出來）；測試照樣接管道讀。啟動失敗與當掉時跳訊息框寫明原因
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            default(info);
            if karastella_shell::alert::has_stderr() {
                return;
            }
            karastella_shell::alert::error_box(
                &karastella_core::brand::title(
                    karastella_core::brand::App::Lyrics,
                    karastella_ui_slint::codes::language(),
                ),
                &karastella_ui_slint::fatal_text(true, &info.to_string()),
            );
        }));
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            #[cfg(windows)]
            if !karastella_shell::alert::has_stderr() {
                karastella_shell::alert::error_box(
                    &karastella_core::brand::title(
                        karastella_core::brand::App::Lyrics,
                        karastella_ui_slint::codes::language(),
                    ),
                    &karastella_ui_slint::fatal_text(false, &e.to_string()),
                );
            }
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut path = None;
    let mut config = None;
    let mut overlay = false;
    let mut audio = None;
    let mut players = false;
    let mut pipe = None;
    // 測試用：單一執行個體的名稱（小寫英文字母）
    let mut instance: Option<String> = None;
    // 型別寫出來：跟著播放器（players::Args）只在 Windows 編，其他平台推不出型別
    let mut seconds: Option<u64> = None;
    let mut skin = None;
    let mut simulate: Vec<(String, u64)> = Vec::new();
    let mut commands: Vec<(String, u64)> = Vec::new();
    let mut tray = true;
    let mut restarted = false;
    let mut config_dir = None;
    let mut dev = false;
    let mut tap = false;
    let mut simulate_tap = Vec::new();
    // 雙擊開的：沒有參數。換模式後自己重新啟動時只多一個 --restarted（players::restart_self 照原本的參數），也算
    //（從 Studio 開設定時多一個 --open-settings）
    let no_args = std::env::args()
        .skip(1)
        .all(|a| a == "--restarted" || a.starts_with("--open-settings"));
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--audio" {
            audio = Some(args.next().ok_or("--audio 後面要接音檔")?);
        } else if a == "--overlay" {
            overlay = true;
        } else if a == "--config" {
            config = Some(args.next().ok_or("--config 後面要接設定檔")?);
        } else if a == "--config-dir" {
            config_dir = Some(args.next().ok_or("--config-dir 後面要接設定資料夾")?);
        } else if a == "--dev" {
            dev = true;
        } else if a == "--skin" {
            skin = Some(args.next().ok_or("--skin 後面要接樣式包的資料夾")?);
        } else if a == "--simulate-hotkey" {
            // 測試用：名稱@毫秒（例：interactive@2000）
            let v = args.next().ok_or("--simulate-hotkey 後面要接 名稱@毫秒")?;
            let (n, ms) = v
                .split_once('@')
                .ok_or("--simulate-hotkey 的寫法是 名稱@毫秒")?;
            simulate.push((n.to_string(), ms.parse().map_err(|_| "毫秒要是數字")?));
        } else if a == "--simulate-command" {
            // 測試用：指令 ID@毫秒（例：lyrics.fontSize.in@2000；和系統匣選單點下去一樣）
            let v = args.next().ok_or("--simulate-command 後面要接 指令@毫秒")?;
            let (n, ms) = v
                .rsplit_once('@')
                .ok_or("--simulate-command 的寫法是 指令@毫秒")?;
            commands.push((n.to_string(), ms.parse().map_err(|_| "毫秒要是數字")?));
        } else if a == "--tap" {
            tap = true;
        } else if a == "--simulate-tap" {
            // 測試用：打點畫面的動作@毫秒（例：press@1500；見 demo::Args::simulate_tap）
            let v = args.next().ok_or("--simulate-tap 後面要接 動作@毫秒")?;
            let (n, ms) = v
                .rsplit_once('@')
                .ok_or("--simulate-tap 的寫法是 動作@毫秒")?;
            simulate_tap.push((n.to_string(), ms.parse().map_err(|_| "毫秒要是數字")?));
        } else if let Some(page) = a.strip_prefix("--open-settings") {
            // Studio 開的：啟動好就打開桌面歌詞設定，`=頁` 指定哪一頁（和已經在執行時收到的訊息同一條路）
            commands.push((
                format!("lyrics.settings{}", page.replacen('=', ":", 1)),
                600,
            ));
        } else if a == "--restarted" {
            // 換模式後自己重新啟動的（players::restart_self）
            restarted = true;
        } else if a == "--no-tray" {
            tray = false;
        } else if a == "--players" {
            players = true;
        } else if a == "--instance" {
            instance = Some(args.next().ok_or("--instance 後面要接名稱")?);
        } else if a == "--pipe" {
            pipe = Some(args.next().ok_or("--pipe 後面要接管道名稱")?);
        } else if a == "--seconds" {
            seconds = Some(
                args.next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("--seconds 後面要接秒數")?,
            );
        } else if a == "--brand-info" {
            // 發行閘門（tools/release.py）核對這個建置帶了官方品牌（docs/design/branding.md §2）
            println!("official={}", karastella_core::brand::official());
            println!(
                "title={}",
                karastella_core::brand::title(karastella_core::brand::App::Lyrics, "en")
            );
            return Ok(());
        } else {
            path = Some(a);
        }
    }
    // 雙擊（沒有任何參數）：跟著播放器、透明 KTV（設定寫了模式就照設定；PV-496）。跟著播放器只有 Windows，
    // 其他平台照舊進示範
    if no_args && cfg!(windows) {
        players = true;
        overlay = true;
    }
    // 桌面歌詞（跟著播放器、或疊在桌面上）：行程調成「高於標準」，編譯、測試在跑時也先輪到它畫
    #[cfg(windows)]
    if players || overlay {
        let ok = karastella_shell::priority::raise_for_display();
        eprintln!(
            "優先等級：{}",
            if ok {
                "高於標準"
            } else {
                "沒調成（照預設）"
            }
        );
    }
    if players {
        #[cfg(windows)]
        return karastella_ui_slint::players::run(karastella_ui_slint::players::Args {
            instance,
            pipe,
            config,
            config_dir,
            dev,
            overlay,
            seconds,
            skin,
            simulate,
            commands,
            tray,
            restarted,
        });
        #[cfg(not(windows))]
        return Err("跟著播放器目前只有 Windows".into());
    }
    let _ = (
        pipe, seconds, simulate, commands, tray, config_dir, dev, restarted, instance,
    );
    karastella_ui_slint::demo::run(karastella_ui_slint::demo::Args {
        lyrics: path,
        audio,
        config,
        overlay,
        skin,
        tap,
        simulate_tap,
    })
    .map(|_| ())
}
