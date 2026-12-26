//! 「沒有字被裁掉」的自動檢查：桌面歌詞設定每一頁、中日英三種介面語言、預設與最小兩種大小，
//! 畫面上每一段文字分到的寬，都要放得下那段字原本的寬（單行的字；會換行的字另算）。
//!
//! 做法：Slint 自己的測試後端（不開真的視窗、用真的系統字型排字）打開設定畫面，走過所有無障礙角色是「文字」的元件；
//! 原本的寬用同一個後端排一個量尺元件（同樣的預設字型）量：字級試預設與 12 px（`KState`）、粗細試 400 與 700，
//! 取最窄的那一個——只有連最窄的量法都放不下時才算被裁掉（寧可漏報、不誤報）。
//! 被刻意截短的（`overflow: elide` 的資料夾路徑這類）會照樣被量到，所以路徑另外排除（含 `\` 或 `/` 的字）。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]

use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use karastella_ui_slint::SettingsUi;
use slint::ComponentHandle;

slint::slint! {
    // Slint 1.19 起 slint! 要寫語言版本（用 1.19 的行為）
    #[edition = "1.19"]
    export component Ruler inherits Window {
        in property <string> t;
        // 最窄的量法：預設字級與 12 px（`KState`）、粗細 400 與 700
        out property <length> w: min(min(a.preferred-width, b.preferred-width), min(c.preferred-width, d.preferred-width));
        // 預設字級時一行的高
        out property <length> line: a.preferred-height;
        a := Text { text: root.t; }
        b := Text { text: root.t; font-weight: 700; }
        c := Text { text: root.t; font-size: 12px; }
        d := Text { text: root.t; font-size: 12px; font-weight: 700; }
    }
}

/// 檢查「跑出視窗」的其他元件。
const EDGE_ROLES: [AccessibleRole; 5] = [
    AccessibleRole::Button,
    AccessibleRole::Checkbox,
    AccessibleRole::Combobox,
    AccessibleRole::TextInput,
    AccessibleRole::Spinbox,
];

/// 畫面上被裁掉的字，回傳量到幾段與問題清單。兩種：
/// ①「文字」角色的元件分到的寬比字原本的寬窄（`overflow: elide`、寫死寬度的）；
/// ②文字、按鈕、勾選框、下拉、文字框、數字框的左右緣跑出視窗（Slint 的單行字不會被排版壓窄，
/// 放不下時整排撐出去、在視窗邊緣被切掉）。`window_w` 是視窗的邏輯寬。
fn clipped<T: ComponentHandle>(
    root: &T,
    ruler: &Ruler,
    window_w: f32,
    tag: &str,
) -> (usize, Vec<String>) {
    let mut measured = 0usize;
    let mut problems = Vec::new();
    let all = ElementQuery::from_root(root).match_descendants().find_all();
    for e in all {
        let Some(role) = e.accessible_role() else {
            continue;
        };
        let is_text = role == AccessibleRole::Text;
        if !is_text && !EDGE_ROLES.contains(&role) {
            continue;
        }
        // 下拉、數字框不一定有無障礙標籤：跑出視窗的檢查照樣做，名稱用值或元件型別代替
        let text = match (e.accessible_label(), is_text) {
            (Some(l), _) if !l.is_empty() => l.to_string(),
            (_, true) => continue,
            _ => e
                .accessible_value()
                .filter(|v| !v.is_empty())
                .or_else(|| e.type_name())
                .map(|v| v.to_string())
                .unwrap_or_default(),
        };
        if is_text && (text.trim().is_empty() || text.contains('\\') || text.contains('/')) {
            continue;
        }
        let s = e.size();
        if s.width <= 0.0 || s.height <= 0.0 || e.computed_opacity() <= 0.0 {
            continue;
        }
        let x = e.absolute_position().x;
        if x < -1.0 || x + s.width > window_w + 1.0 {
            measured += 1;
            problems.push(format!(
                "{tag} {role:?}「{text}」跑出視窗（左緣 {x:.0}、右緣 {:.0}、視窗寬 {window_w:.0}）",
                x + s.width
            ));
            continue;
        }
        if !is_text {
            continue;
        }
        ruler.set_t(text.as_str().into());
        let (w, line) = (ruler.get_w(), ruler.get_line());
        // 會換行的字：高超過一行半就當成已經換行排好
        if s.height > line * 1.5 {
            continue;
        }
        measured += 1;
        if w > s.width + 1.0 {
            problems.push(format!(
                "{tag}「{text}」要 {w:.0} px、只分到 {:.0} px",
                s.width
            ));
        }
    }
    (measured, problems)
}

/// 改視窗大小，並跑一次變更處理：設定畫面在 `changed width` 才切窄版（settings.slint 的 `fit`），
/// 測試後端沒有事件迴圈，不跑的話量到的是寬版的排法。
fn resize(ui: &SettingsUi, w: f32, h: f32) {
    ui.window().window().set_size(slint::LogicalSize::new(w, h));
    for _ in 0..2 {
        let _ = ui.window().get_page();
        slint::platform::update_timers_and_animations();
    }
}

fn settings_dir(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join(name);
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(&dir).expect("測試用的設定資料夾");
    }
    dir
}

/// 反例：同一個設定畫面硬縮到 300 px 寬（比最小寬還窄），檢查一定要抓到被裁掉的字——
/// 確認元件的寬真的是排版分到的寬、量尺量得到字的原本寬，這個檢查不是永遠過。
#[test]
fn the_check_catches_text_in_a_squeezed_window() {
    i_slint_backend_testing::init_no_event_loop();
    let ruler = Ruler::new().expect("建得了量尺");
    ruler.set_t("短".into());
    let short = ruler.get_w();
    ruler.set_t("這一段字比較長，放不進窄的地方".into());
    let long = ruler.get_w();
    assert!(
        short > 5.0 && long > short * 5.0,
        "量尺量不到寬：{short} {long}"
    );
    let dir = settings_dir("no-clipped-text-squeezed");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::write(dir.join("karastella.toml"), "").expect("寫得出設定檔");
    }
    let ui = SettingsUi::open(dir).expect("開得了設定畫面");
    resize(&ui, 300.0, 600.0);
    let mut found = 0usize;
    for page in 0..ui.page_count() {
        ui.show_page(i32::try_from(page).unwrap_or(0));
        let (_, p) = clipped(ui.window(), &ruler, 300.0, "縮窄");
        found += p.len();
    }
    assert!(
        found > 0,
        "縮到 300 px 寬也沒抓到被裁掉的字，檢查可能沒在量"
    );
}

#[test]
fn lyrics_settings_text_is_not_clipped_in_three_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = settings_dir("no-clipped-text");
    // 翻譯表掛在一個畫面上（no_mnemonics.rs、shots.rs 同一個做法）
    let warm = karastella_ui_slint::LyricsView::new().expect("建得了歌詞畫面");
    karastella_ui_slint::use_for_tr(&warm);
    let ruler = Ruler::new().expect("建得了量尺");
    let mut problems: Vec<String> = Vec::new();
    let mut measured = 0usize;
    for lang in ["zh-Hant-TW", "ja", "en"] {
        let toml = format!("[general]\nui_language = \"{lang}\"\n");
        #[allow(clippy::disallowed_methods)]
        {
            std::fs::write(dir.join("karastella.toml"), &toml).expect("寫得出設定檔");
        }
        let layer = karastella_core::settings::parse_global(toml.as_bytes()).layer;
        karastella_ui_slint::select_language(Some(&layer));
        let ui = SettingsUi::open(dir.clone()).expect("開得了設定畫面");
        // 預設大小與最小大小（settings.slint：preferred 860×600、min 720×480）
        for (w, h) in [(860.0, 600.0), (720.0, 480.0)] {
            resize(&ui, w, h);
            for page in 0..ui.page_count() {
                ui.show_page(i32::try_from(page).unwrap_or(0));
                ui.expand_fonts();
                let tag = format!("{lang} {w:.0}×{h:.0} 第 {} 頁", page + 1);
                let (n, mut p) = clipped(ui.window(), &ruler, w, &tag);
                measured += n;
                problems.append(&mut p);
            }
        }
    }
    problems.sort();
    problems.dedup();
    assert!(
        measured > 100,
        "量到的文字太少（{measured}），測試可能沒走到畫面"
    );
    assert!(problems.is_empty(), "有字被裁掉：\n{}", problems.join("\n"));
}

/// 設定檔的位置很長、要折成好幾行時，每一行都看得到：頁面要捲動時，那一列不能被壓回一列高。
#[test]
fn a_long_location_shows_every_line() {
    i_slint_backend_testing::init_no_event_loop();
    let ruler = Ruler::new().expect("建得了量尺");
    let dir = settings_dir(
        "no-clipped-text-long/a-folder-with-a-rather-long-name/another-folder-with-a-long-name",
    );
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::write(dir.join("karastella.toml"), "").expect("寫得出設定檔");
    }
    let ui = SettingsUi::open(dir).expect("開得了設定畫面");
    resize(&ui, 720.0, 480.0);
    let mut seen = 0;
    for page in 0..ui.page_count() {
        ui.show_page(i32::try_from(page).unwrap_or(0));
        for e in ElementQuery::from_root(ui.window())
            .match_descendants()
            .find_all()
        {
            let Some(text) = e.accessible_label().filter(|t| {
                e.accessible_role() == Some(AccessibleRole::Text) && t.contains("karastella.toml")
            }) else {
                continue;
            };
            ruler.set_t(text.clone());
            let (s, line) = (e.size(), ruler.get_line());
            // 至少要這麼多行（在資料夾之間斷行，實際只會更多）
            let lines = (ruler.get_w() / s.width).ceil();
            assert!(lines >= 3.0, "路徑不夠長，沒有量到要量的：{lines} 行");
            assert!(
                s.height + 1.0 >= lines * line,
                "{lines} 行要 {:.0} px，只分到 {:.0} px：{text}",
                lines * line,
                s.height
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "找不到設定檔的位置那一列");
}
