//! 命令列工具的版本資源（做法見 tools/winres.rs）。

#![allow(clippy::disallowed_methods)]

#[path = "../../tools/winres.rs"]
mod winres;

fn main() {
    winres::embed(&[winres::Bin {
        bin: "karastella",
        official: "Karastella command-line tool",
        unofficial: "Lyrics command-line tool (Unofficial build)",
        file: ("karastella", "karastella"),
        icons: &[],
    }]);
}
