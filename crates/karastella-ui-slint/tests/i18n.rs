//! Rust 版畫面的三語翻譯：Qt 版的翻譯有打包進來、照介面語言換，指令 ID 當區分註記。
//! 用軟體繪製的視窗（不開真的視窗），整個檔一個測試（Slint 的平台一個行程只能設一次）。

use std::rc::Rc;
use std::time::Duration;

use karastella_ui_slint::{LyricsView, TR_KEYS, tc, use_for_tr};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::ZERO
    }
}

#[test]
fn translations_follow_the_ui_language() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform { window })).expect("設得了平台");
    let ui = LyricsView::new().expect("建畫面");
    use_for_tr(&ui);
    let quit = || tc("LyricsMenu", "lyrics.quit", "結束桌面歌詞(&X)");
    let src = || tc("Lyrics", "", "來源：{0}（已連線；自動）").replace("{0}", "fb");

    // 繁中是原文
    slint::select_bundled_translation("").expect("原文");
    assert_eq!(quit(), "結束桌面歌詞(&X)");
    assert_eq!(src(), "來源：fb（已連線；自動）");
    // 原文介面下每一句都要查回自己（Rust 的索引和畫面上的字串表對齊；曾整段錯位：「批次輸出」顯示成「狀態」）
    for (ctx, comment, s) in TR_KEYS {
        if s.contains("%n") {
            continue;
        }
        // 「▸」在畫面上換成「›」、產品名稱的佔位代入（glyph_safe；docs/design/branding.md），其餘一字不差
        assert_eq!(
            tc(ctx, comment, s),
            karastella_core::brand::substitute(s).replace('▸', "›"),
            "字串表錯位：{ctx}|{comment}"
        );
    }

    slint::select_bundled_translation("ja").expect("日文");
    assert_eq!(quit(), "デスクトップ歌詞を終了(&X)");
    assert_eq!(src(), "入力元：fb（接続中・自動）");
    // 同一句在同一個情境、不同指令有不同翻譯：照區分註記
    assert_eq!(
        tc("LyricsMenu", "lyrics.fontSize.reset", "重設(&R)"),
        "リセット(&R)"
    );
    assert_eq!(
        tc("LyricsMenu", "lyrics.adjust.reset", "歸零(&0)"),
        "リセット(&0)"
    );

    slint::select_bundled_translation("en").expect("英文");
    let en = quit();
    assert!(
        en.contains("(&X)") || en.contains("&"),
        "英文也留著助記符：{en}"
    );
    assert_ne!(en, "結束桌面歌詞(&X)");

    slint::select_bundled_translation("ko").expect("韓文");
    assert_ne!(quit(), "結束桌面歌詞(&X)");

    // 帶大括號的句子（不是數字參數）：原文、譯文都照原樣顯示大括號（build.rs 的 tr_braces）
    let hint = || tc("LyricsSettings", "", "例：{title}，間奏中");
    slint::select_bundled_translation("").expect("原文");
    assert_eq!(hint(), "例：{title}，間奏中");
    slint::select_bundled_translation("en").expect("英文");
    let en = hint();
    assert!(
        en.contains("{title}") && en != "例：{title}，間奏中",
        "{en}"
    );
    slint::select_bundled_translation("ko").expect("韓文");

    // 複數句（Qt 的 %n）：英文分單數、複數；繁中只有一形
    let tr_n = |n| karastella_ui_slint::tn("Document", "%n 行分到翻譯軌", n);
    slint::select_bundled_translation("en").expect("英文");
    assert_eq!(tr_n(1), "1 line to a translation track");
    assert_eq!(tr_n(3), "3 lines to translation tracks");
    slint::select_bundled_translation("").expect("原文");
    assert_eq!(tr_n(3), "3 行分到翻譯軌");
    assert_eq!(tr_n(1), "1 行分到翻譯軌");
    slint::select_bundled_translation("ko").expect("韓文");

    // 不在表裡的字照原文（例：使用者自訂的提示文字）
    assert_eq!(tc("InterludeHint", "", "自訂的字"), "自訂的字");
    // 選單的字（Menu 情境、註記＝指令 ID）在 Rust 端也翻得到（鍵盤快捷鍵的指令名稱用）
    slint::select_bundled_translation("en").expect("語言");
    let save = tc("Menu", "file.save", "儲存專案(&S)");
    assert!(
        !save.is_empty() && save != "儲存專案(&S)",
        "Menu 情境沒翻：{save}"
    );
    // 表裡每一句在三種語言都有字；英文、韓文一定換成別的字（日文常和繁中同字，例「縮小」）；♪ 這種本來就一樣的除外
    for lang in ["en", "ja", "ko"] {
        slint::select_bundled_translation(lang).expect("語言");
        for (ctx, comment, s) in TR_KEYS {
            let t = tc(ctx, comment, s);
            assert!(!t.is_empty(), "{lang} {ctx} {s}");
            if lang != "ja"
                && !matches!(
                    *s,
                    "♪" | "ルビ(&R)"
                        | "+100 ms(&1)"
                        | "+10 ms(&3)"
                        | "−100 ms(&2)"
                        | "−10 ms(&4)"
                        | "前奏"
                        | "間奏"
                        // Studio 歌詞表的欄名與「名稱 序號」：每種語言都一樣
                        | "#"
                        | "{0} {1}"
                        // 傳輸控制列的時間：每種語言都一樣
                        | "{0} / {1}"
                        // 視窗標題「檔名 — 程式名」：每種語言都一樣
                        | "{0} — {1}"
                        | "--:--.--- / --:--.---"
                        | "{0}×"
                        // 選項的數值單位（Options）：每種語言都一樣
                        | "{0} ms"
                        // 翻譯稽核補登的：批次的「→ 輸出檔」、授權清單的「名稱 版本 — 授權」、整理工具的「 ms」，每種語言都一樣
                        | "→ {0}"
                        | "{0} {1} — {2}"
                        | " ms"
                        // 使用說明的支援範圍：作業系統的名稱
                        | "Windows 11"
                        // 讀音對照的括號：韓文也用同一種
                        | "【{0} ↔ {1}】"
                )
            {
                assert_ne!(t, *s, "{lang} 沒翻：{ctx}|{comment} {s}");
            }
        }
    }
}
