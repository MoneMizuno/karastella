//! Windows 執行檔的版本資源與圖示（PV-116）：檔案總管「詳細資料」的名稱、版本、發行者，與檔案、工作列、開始功能表的圖示。
//! 建置腳本共用（`#[path = "../../tools/winres.rs"] mod winres;`）：啟動程式、命令列工具、Rust 版桌面歌詞。
//!
//! - 四段數字 `0.1.0.<序號>`（每段 0～65535），顯示用的字串 `0.1.0-alpha.<序號>`；序號由 `cargo xtask release`
//!   用環境變數 `KARASTELLA_RELEASE_SERIAL` 給（開發中沒給＝0）。
//! - 只在 Windows 的 gnu 工具鏈上做（用工作區 MinGW 的 `windres`）；找不到 `windres` 時只發警告、不加資源
//!   （`tools/release.py` 會檢查發行的執行檔真的有）。
//! - 名稱：只有官方建置（`KARASTELLA_OFFICIAL_BRAND=1`）寫正式名稱，其他建置寫中性名稱（docs/design/branding.md §2）。
//! - 只寫 cargo 給的 `OUT_DIR`（建置腳本，不是產品的寫檔，不經沙箱閘門）。

use std::path::PathBuf;
use std::process::Command;

/// 一個執行檔。
pub struct Bin<'a> {
    /// cargo 的名稱
    pub bin: &'a str,
    /// 官方建置的顯示名稱
    pub official: &'a str,
    /// 其他建置的顯示名稱
    pub unofficial: &'a str,
    /// 發行時的檔名（沒有副檔名）：（官方建置, 其他建置）；`tools/release.py` 的 `Names`
    pub file: (&'a str, &'a str),
    /// 圖示（正式的那一套在倉庫裡的相對路徑；其他建置換成同一個資料夾裡選好的那一套）：第 1 個是程式，之後是檔案類型用的
    pub icons: &'a [&'a str],
}

/// 非官方建置可以選的圖示，第一套是預設（核心 `brand::ICON_SETS` 同一份名單；測試核對）。
const ICON_SETS: [&str; 4] = ["ripple", "bird", "shell", "rings"];

/// 這次建置的圖示在圖示資料夾的哪一個子資料夾：官方建置是空字串（正式的圖示放在最上層），其他建置是環境變數
/// `KARASTELLA_ICONS` 指定的一套，沒寫時第一套。
pub fn icon_set() -> &'static str {
    println!("cargo:rerun-if-env-changed=KARASTELLA_OFFICIAL_BRAND");
    println!("cargo:rerun-if-env-changed=KARASTELLA_ICONS");
    if std::env::var("KARASTELLA_OFFICIAL_BRAND").as_deref() == Ok("1") {
        return "";
    }
    match std::env::var("KARASTELLA_ICONS").as_deref() {
        Err(_) | Ok("") => ICON_SETS[0],
        Ok(name) => ICON_SETS
            .into_iter()
            .find(|s| *s == name)
            .unwrap_or_else(|| {
                panic!(
                    "KARASTELLA_ICONS 可以是 {}，不是 {name}",
                    ICON_SETS.join("、")
                )
            }),
    }
}

/// 替這些執行檔加上版本資源與圖示。
pub fn embed(bins: &[Bin<'_>]) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../tools/winres.rs");
    println!("cargo:rerun-if-env-changed=KARASTELLA_RELEASE_SERIAL");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let icons = icon_set();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" {
        return;
    }
    if env != "gnu" {
        println!("cargo:warning=版本資源只在 gnu 工具鏈上加（目前是 {env}）");
        return;
    }
    let serial: u16 = match std::env::var("KARASTELLA_RELEASE_SERIAL") {
        Ok(s) => match s.parse() {
            Ok(n) => n,
            Err(_) => panic!("KARASTELLA_RELEASE_SERIAL 要是 0～65535 的整數：{s}"),
        },
        Err(_) => 0,
    };
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let nums: Vec<u16> = version
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .chain(std::iter::repeat(0))
        .take(3)
        .collect();
    let (v1, v2, v3) = (nums[0], nums[1], nums[2]);
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default())
        .join("..")
        .join("..");
    // 只有官方建置（發行流程帶 KARASTELLA_OFFICIAL_BRAND=1）的版本資源寫正式名稱（docs/design/branding.md §2）；
    // 其他建置寫中性名稱，檔名也是。
    let official = std::env::var("KARASTELLA_OFFICIAL_BRAND").as_deref() == Ok("1");
    let (company, product) = if official {
        ("Karastella Project", "Karastella")
    } else {
        ("Unofficial build", "Lyric Studio (Unofficial build)")
    };
    for b in bins {
        let bin = b.bin;
        let file = if official { b.file.0 } else { b.file.1 };
        let title = if official { b.official } else { b.unofficial };
        let mut icon_lines = String::new();
        for (i, rel) in b.icons.iter().enumerate() {
            let official = root.join(rel);
            let path = match (official.parent(), official.file_name()) {
                (Some(dir), Some(name)) => dir.join(icons).join(name),
                _ => official,
            };
            println!("cargo:rerun-if-changed={}", path.display());
            if !path.is_file() {
                panic!("找不到圖示 {}（先跑 tools/make_icons.py）", path.display());
            }
            let quoted = path.display().to_string().replace('\\', "/");
            icon_lines.push_str(&format!("{} ICON \"{quoted}\"\n", i + 1));
        }
        let rc = out.join(format!("{bin}.rc"));
        let obj = out.join(format!("{bin}.res.o"));
        let text = format!(
            r#"#pragma code_page(65001)
{icon_lines}1 VERSIONINFO
FILEVERSION {v1},{v2},{v3},{serial}
PRODUCTVERSION {v1},{v2},{v3},{serial}
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "{company}"
      VALUE "FileDescription", "{title}"
      VALUE "FileVersion", "{v1}.{v2}.{v3}.{serial}"
      VALUE "InternalName", "{bin}"
      VALUE "LegalCopyright", "MIT OR Apache-2.0"
      VALUE "OriginalFilename", "{file}.exe"
      VALUE "ProductName", "{product}"
      VALUE "ProductVersion", "{v1}.{v2}.{v3}-alpha.{serial}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        );
        if let Err(e) = std::fs::write(&rc, text) {
            panic!("寫不出 {}：{e}", rc.display());
        }
        let status = Command::new(&windres)
            .arg("--input")
            .arg(&rc)
            .arg("--output")
            .arg(&obj)
            .arg("--output-format=coff")
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bin={bin}={}", obj.display());
            }
            Ok(s) => panic!("windres 失敗（{s}）：{}", rc.display()),
            Err(e) => {
                println!("cargo:warning=找不到 windres（{e}），{bin} 沒有版本資源");
            }
        }
    }
}
