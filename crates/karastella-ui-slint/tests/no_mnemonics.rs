//! 殘留助記符的自動檢查：Rust 版的按鈕與標籤不能按 Alt＋字母，
//! 譯文裡的「(&X)」「&File」要在畫面上拿掉（`settings_ui::plain`）。漏拿的會顯示成「確定(&O)」這種字。
//!
//! 做法：用 Slint 自己的測試後端（不開真的視窗）打開桌面歌詞設定，中日英三種介面語言、每一頁都走過畫面上所有元件的
//! 無障礙標籤與值（文字、按鈕、勾選框、下拉…），找「(&X)」與「&字母」。「&&」（字面上的 &）不算。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]

use i_slint_backend_testing::ElementQuery;
use karastella_ui_slint::SettingsUi;

/// 這段文字裡殘留的助記符（沒有就 None）。
fn leftover(s: &str) -> Option<String> {
    let cs: Vec<char> = s.chars().collect();
    for i in 0..cs.len() {
        if cs[i] != '&' {
            continue;
        }
        // 「&&」是字面上的 &
        if cs.get(i + 1) == Some(&'&') || (i > 0 && cs[i - 1] == '&') {
            continue;
        }
        if cs.get(i + 1).is_some_and(|c| c.is_alphanumeric()) {
            return Some(s.to_string());
        }
    }
    None
}

#[test]
fn leftover_finds_mnemonics_but_not_literal_ampersands() {
    assert!(leftover("確定(&O)").is_some());
    assert!(leftover("&File").is_some());
    assert!(leftover("R&&B").is_none());
    assert!(leftover("A & B").is_none());
    assert!(leftover("確定").is_none());
}

#[test]
fn lyrics_settings_show_no_mnemonics_in_three_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join("no-mnemonics");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(&dir).expect("測試用的設定資料夾");
    }
    // 翻譯表掛在一個畫面上（出圖程式 shots.rs 同一個做法）；不登記的話日文、英文介面也會照原文顯示
    let warm = karastella_ui_slint::LyricsView::new().expect("建得了歌詞畫面");
    karastella_ui_slint::use_for_tr(&warm);
    let mut problems: Vec<String> = Vec::new();
    let mut seen = 0usize;
    let mut per_lang: Vec<std::collections::BTreeSet<String>> = Vec::new();
    for lang in ["zh-Hant-TW", "ja", "en"] {
        let toml = format!("[general]\nui_language = \"{lang}\"\n");
        #[allow(clippy::disallowed_methods)]
        {
            std::fs::write(dir.join("karastella.toml"), &toml).expect("寫得出設定檔");
        }
        let ui = SettingsUi::open(dir.clone()).expect("開得了設定畫面");
        let layer = karastella_core::settings::parse_global(toml.as_bytes()).layer;
        karastella_ui_slint::select_language(Some(&layer));
        // 換語言之後重開一次，字照新的語言建
        drop(ui);
        let ui = SettingsUi::open(dir.clone()).expect("開得了設定畫面");
        let mut texts = std::collections::BTreeSet::new();
        for page in 0..ui.page_count() {
            ui.show_page(i32::try_from(page).unwrap_or(0));
            ui.expand_fonts();
            let all = ElementQuery::from_root(ui.window())
                .match_descendants()
                .find_all();
            for e in all {
                for text in [e.accessible_label(), e.accessible_value()]
                    .into_iter()
                    .flatten()
                {
                    seen += 1;
                    texts.insert(text.to_string());
                    if let Some(bad) = leftover(&text) {
                        problems.push(format!("{lang} 第 {} 頁：「{bad}」", page + 1));
                    }
                }
            }
        }
        per_lang.push(texts);
    }
    // 三種語言畫出來的字要真的不同（確定翻譯有套上，不是三次都驗原文）
    assert!(
        per_lang[0] != per_lang[1] && per_lang[0] != per_lang[2] && per_lang[1] != per_lang[2],
        "三種語言的字一樣：翻譯沒套上"
    );
    problems.sort();
    problems.dedup();
    assert!(seen > 200, "走訪到的文字太少（{seen}），測試可能沒走到畫面");
    assert!(problems.is_empty(), "殘留助記符：\n{}", problems.join("\n"));
}
