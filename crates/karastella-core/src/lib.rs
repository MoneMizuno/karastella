//! Karastella 的核心函式庫。
//!
//! 規格在 `docs/spec/`：IR 見 `ir-reference.md`，格式文法見 `formats/`，
//! 沙箱見 `sandbox-paths.md`。

pub mod autoread;
pub mod backup;
pub mod brand;
pub mod bridge;
pub mod calibrate;
pub mod chars;
pub mod compare;
pub mod diag;
pub mod discovery;
pub mod display;
pub mod edit;
pub mod encoding;
pub mod facts;
pub mod fontlib;
pub mod fontrows;
pub mod fontrun;
pub mod formats;
pub mod ir;
pub mod lines;
pub mod linux_desktop;
pub mod log;
pub mod pad;
pub mod plugins;
pub mod project;
pub mod recognize;
pub mod sandbox;
pub mod scan;
pub mod segment;
pub mod settings;
pub mod skin;
pub mod time;
pub mod timecheck;
pub mod unicode;
pub mod validate;

/// 核心的版本（和 Cargo 套件版本相同）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_is_semver_like() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(parts.len(), 3, "版本應為 x.y.z：{VERSION}");
        assert!(parts.iter().all(|p| p.parse::<u32>().is_ok()));
    }
}
