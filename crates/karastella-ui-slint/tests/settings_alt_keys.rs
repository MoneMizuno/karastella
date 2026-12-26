//! 桌面歌詞設定的 Alt＋字母（PV-443）：用 Slint 的測試後端打開設定（不開真的視窗），
//! 每一頁對有字母的欄位按 Alt＋那個字母——勾選框切換、其他欄位被點到（mn-hit／mn-seq）；這一頁沒有的字母不攔（交回去）。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]

use karastella_ui_slint::SettingsUi;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};

fn press(ui: &SettingsUi, text: &str) {
    ui.window()
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
}

fn release(ui: &SettingsUi, text: &str) {
    ui.window()
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
}

/// 按 Alt＋字母（照實際的順序：Alt 按下、字母按下放開、Alt 放開）。
fn alt(ui: &SettingsUi, letter: &str) {
    let a: slint::SharedString = Key::Alt.into();
    press(ui, &a);
    press(ui, letter);
    release(ui, letter);
    release(ui, &a);
}

/// 這一頁能改的欄位：（idx, 種類, 字母, 勾選與否）（停用的欄位按不到，Rust 端也跳過）。
fn fields(ui: &SettingsUi) -> Vec<(i32, i32, String, bool)> {
    ui.window()
        .get_rows()
        .iter()
        .flat_map(|r| r.items.iter().collect::<Vec<_>>())
        .filter(|f| f.enabled)
        .map(|f| (f.idx, f.kind, f.mn.to_string(), f.checked))
        .collect()
}

#[test]
fn alt_letter_reaches_the_field_on_every_page() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join("settings-alt-keys");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(&dir).expect("測試用的設定資料夾");
        std::fs::write(dir.join("karastella.toml"), "").expect("寫得出設定檔");
    }
    let ui = SettingsUi::open(dir).expect("開得了設定畫面");
    let mut hits = 0usize;
    let mut toggles = 0usize;
    for page in 0..ui.page_count() {
        ui.show_page(i32::try_from(page).unwrap_or(0));
        let fs = fields(&ui);
        // 這一頁的字母不重複的才測（重複的照「第一個」，另外有單元測試）
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        for f in &fs {
            if !f.2.is_empty() {
                *seen.entry(f.2.clone()).or_default() += 1;
            }
        }
        for (idx, kind, mn, checked) in fs.clone() {
            if mn.is_empty() || seen[&mn] > 1 || kind == 9 || kind == 13 {
                // 按鈕（清除紀錄、匯入樣式包）會打開確認或對話框，這裡不按
                continue;
            }
            let before = ui.window().get_mn_seq();
            alt(&ui, &mn.to_lowercase());
            assert_eq!(
                ui.window().get_mn_seq(),
                before + 1,
                "第 {} 頁 Alt+{mn}：沒有落到欄位",
                page + 1
            );
            assert_eq!(ui.window().get_mn_hit(), idx, "第 {} 頁 Alt+{mn}", page + 1);
            hits += 1;
            if kind == 1 || kind == 12 {
                let now = fields(&ui)
                    .into_iter()
                    .find(|f| f.0 == idx)
                    .map(|f| f.3)
                    .expect("欄位還在");
                assert_eq!(now, !checked, "第 {} 頁 Alt+{mn}：勾選框沒有切換", page + 1);
                // 切回原狀，不影響後面的欄位（草稿不存檔）
                alt(&ui, &mn.to_lowercase());
                toggles += 1;
            }
        }
        // 這一頁沒有的字母：不攔
        let used: std::collections::BTreeSet<String> = fs.iter().map(|f| f.2.clone()).collect();
        if let Some(free) = ('A'..='Z').map(String::from).find(|c| !used.contains(c)) {
            let before = ui.window().get_mn_seq();
            alt(&ui, &free.to_lowercase());
            assert_eq!(
                ui.window().get_mn_seq(),
                before,
                "第 {} 頁 Alt+{free} 不該落到欄位",
                page + 1
            );
        }
    }
    assert!(hits >= 20, "按到的欄位太少（{hits}），測試可能沒走到畫面");
    assert!(toggles >= 3, "勾選框太少（{toggles}）");
}
