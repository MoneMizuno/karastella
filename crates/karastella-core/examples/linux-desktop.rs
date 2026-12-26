//! 打包 Linux 版時用：把 `.desktop`、檔案類型與圖示主題排到一個 `share` 資料夾。
//!
//! ```text
//! cargo run -p karastella-core --example linux-desktop -- <輸出的 share 資料夾> <Studio 執行檔> <桌面歌詞執行檔>
//! ```
//!
//! 兩個執行檔給安裝後的完整路徑（寫進 `Exec=`）。輸出：`applications/`、`mime/packages/`、`icons/hicolor/`；
//! 放進 `~/.local/share` 或 `/usr/share` 之後，由安裝的那一步叫 `update-desktop-database`、`update-mime-database`。

#![allow(clippy::disallowed_methods)] // 打包用的開發工具：寫到指定的輸出資料夾，不經產品的沙箱

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use karastella_core::brand::{self, App};
use karastella_core::linux_desktop;

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<usize> {
    fs::create_dir_all(to)?;
    let mut n = 0;
    for e in fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            n += copy_tree(&e.path(), &dest)?;
        } else {
            fs::copy(e.path(), dest)?;
            n += 1;
        }
    }
    Ok(n)
}

fn run(out: &Path, studio: &str, lyrics: &str) -> Result<usize, String> {
    let io = |e: std::io::Error| e.to_string();
    let applications = out.join("applications");
    let packages = out.join("mime").join("packages");
    fs::create_dir_all(&applications).map_err(io)?;
    fs::create_dir_all(&packages).map_err(io)?;
    for (app, exec) in [(App::Studio, studio), (App::Lyrics, lyrics)] {
        let text = linux_desktop::entry(app, exec).ok_or_else(|| {
            format!(
                "執行檔的路徑不能寫進 .desktop（不能是空的，也不能有 %、= 或控制字元）：{exec:?}"
            )
        })?;
        let name = format!("{}.desktop", brand::desktop_id(app));
        fs::write(applications.join(name), text).map_err(io)?;
    }
    let mime = format!("{}.xml", brand::desktop_id(App::Product));
    fs::write(packages.join(mime), linux_desktop::mime_xml()).map_err(io)?;
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let theme = out.join("icons").join("hicolor");
    let set = brand::icon_set();
    if set.is_empty() {
        return copy_tree(&assets.join("linux/icons/hicolor"), &theme).map_err(io);
    }
    // 非官方建置的圖示只放向量檔（圖示主題的 scalable）
    for (source, category, name) in linux_desktop::ICONS {
        let dir = theme.join("scalable").join(category);
        fs::create_dir_all(&dir).map_err(io)?;
        let from = assets.join("icons").join(set).join(source);
        fs::copy(from, dir.join(format!("{name}.svg"))).map_err(io)?;
    }
    Ok(linux_desktop::ICONS.len())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, studio, lyrics] = args.as_slice() else {
        eprintln!("用法：linux-desktop <輸出的 share 資料夾> <Studio 執行檔> <桌面歌詞執行檔>");
        return ExitCode::from(2);
    };
    match run(Path::new(out), studio, lyrics) {
        Ok(n) => {
            println!("寫出 2 個 .desktop、1 份檔案類型、{n} 個圖示：{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}
