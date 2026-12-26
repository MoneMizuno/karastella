//! 藍圖試玩版（可以實際操作的藍圖）：把 Studio 主視窗的藍圖開成一個可以操作的視窗——
//! 右欄的分頁可以點、右下角的試玩列切預覽位置（右側／上方的完整預覽／精簡條／收起）、工作區、深淺色，
//! 另外打開對話框的藍圖（選項外觀頁、辨識結果、指定角色）。
//! 藍圖是確認畫面用的樣稿：資料是假的、沒有接任何功能，僅讀取字型（明體包），不寫任何檔、不碰歌詞與設定。
//! 用法：`blueprint_play`。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
use slint::ComponentHandle;

/// 這一版要確認的項目（顯示在試玩列上）。
#[cfg(windows)]
const NOTE: &str = "右欄的分頁（點上面的分頁看）、三張對話框（下面「對話框」那一列打開）。";

#[cfg(windows)]
fn main() {
    let Some(w) = karastella_ui_slint::blueprint::studio_main_play(NOTE) else {
        eprintln!("藍圖開不起來");
        std::process::exit(1);
    };
    // 和正式版一樣的預設字型（明體包；選好後端之後、畫第一格之前）
    let _ = karastella_ui_slint::register_font_folders(None);
    w.window().set_size(slint::LogicalSize::new(1440.0, 900.0));
    // 試玩列「對話框」：選項外觀頁、辨識結果、指定角色（另開視窗；樣本和出圖同一份，按鈕只關掉視窗、不寫任何檔）
    let keep: std::rc::Rc<std::cell::RefCell<Vec<Box<dyn std::any::Any>>>> = std::rc::Rc::default();
    w.on_play_dialog(move |i| {
        let mut k = keep.borrow_mut();
        match i {
            0 => {
                if let Some(d) = karastella_ui_slint::studio_options::sample("appearance") {
                    d.blueprint_appearance();
                    let _ = d.dlg.show();
                    k.push(Box::new(d));
                }
            }
            1 => {
                if let Some(d) = karastella_ui_slint::blueprint::recog_results_sample() {
                    let _ = d.show();
                    k.push(Box::new(d));
                }
            }
            _ => {
                if let Some(d) = karastella_ui_slint::blueprint::roles_sample() {
                    let _ = d.show();
                    k.push(Box::new(d));
                }
            }
        }
    });
    if let Err(e) = w.run() {
        eprintln!("藍圖試玩版結束時出錯：{e}");
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("藍圖試玩版只有 Windows 版");
    std::process::exit(1);
}
