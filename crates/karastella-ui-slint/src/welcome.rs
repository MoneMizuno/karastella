//! 第一次啟動的說明（design/lyrics-ui §7；Qt 版 `karastella_lyrics/welcome.py`）。
//!
//! - 四個播放器都列出來，各附怎麼裝；偵測到已安裝的標「已偵測到」（唯讀：只查常見的安裝位置有沒有執行檔，可攜版偵測不到，
//!   所以一律全部列出）。程式不自動安裝外掛（要寫到播放器的資料夾，在工作目錄以外）：只有「開啟外掛檔所在資料夾」與「複製路徑」。
//! - 系統匣圖示在哪裡、透明 KTV 平時滑鼠點得過去；各平台的支援（標出你現在的平台）。
//! - 還沒有工作目錄時：請你選一個（經核心的工作目錄檢查，存進設定檔；設定檔改了桌面歌詞自己會重讀）。
//! - 「已顯示過」記在介面狀態檔（`lyrics_welcome_shown`，和 Qt 版同一個鍵——哪一版顯示過，另一版都不再自動顯示）；
//!   記不住時說明留在畫面上、下次啟動照樣顯示。
//! - 測試（[`crate::NO_SHELL_OPEN`]）時不開檔案總管、不動剪貼簿、不跳選資料夾的對話框，只印出會做什麼。

use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use karastella_core::sandbox::ConfigDir;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

pub use crate::workdir_check::{check_workdir, reason_text};

/// 介面狀態檔裡「已顯示過」的鍵（和 Qt 版 `welcome.STATE_KEY` 同一個）。
pub const STATE_KEY: &str = "lyrics_welcome_shown";

/// 外掛檔（「複製路徑」優先給它的完整路徑；Qt 版 `PLUGIN_FILES`）。
const FB2K_FILE: &str = "foo_karastella.fb2k-component";
/// 每個播放器的外掛在發行版裡各自一個資料夾（tools/release.py 的 ADAPTERS；Qt 版 `PLUGIN_DIRS`）。
const FB2K_DIR: &str = "foobar2000";

fn testing() -> bool {
    crate::NO_SHELL_OPEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// 畫面上的字：照介面語言、拿掉助記符（「(&X)」整個拿掉）、選單路徑的 ▸ 換成 ›（Rust 版畫面的字型常沒有 ▸）。
fn plain(ctx: &str, src: &str) -> SharedString {
    let s = crate::tc(ctx, "", src);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '(' && it.peek() == Some(&'&') {
            // (&X) 整個略過
            let rest: String = it.clone().take(3).collect();
            if rest.chars().nth(2) == Some(')') {
                it.nth(2);
                continue;
            }
        }
        if c != '&' {
            out.push(c);
        }
    }
    out.replace('▸', "›").into()
}

fn t(src: &str) -> SharedString {
    plain("LyricsWelcome", src)
}

/// 哪一版顯示過了。
pub fn shown_before(cd: &ConfigDir) -> bool {
    karastella_core::settings::files::load_ui_state(cd, SystemTime::now())
        .state
        .get(STATE_KEY)
        == Some(&serde_json::Value::Bool(true))
}

/// 記下「已顯示過」；記不住回 false。
pub fn mark_shown(cd: &ConfigDir) -> bool {
    use karastella_core::settings::files;
    let mut st = files::load_ui_state(cd, SystemTime::now()).state;
    st.insert(STATE_KEY.to_string(), serde_json::Value::Bool(true));
    files::save_ui_state(cd, &st).is_ok()
}

/// 設定裡有沒有工作目錄（`[general] workdir` 有值）。
#[must_use]
pub fn has_workdir(layer: Option<&karastella_core::settings::Layer>) -> bool {
    matches!(
        layer.and_then(|l| l.get(&["general", "workdir"])),
        Some(karastella_core::settings::Value::Str(w)) if !w.is_empty()
    )
}

/// （代號, 名稱, 常見的執行檔位置）。只查存在與否（唯讀）。
#[must_use]
pub fn player_rows() -> Vec<(&'static str, &'static str, Vec<PathBuf>)> {
    let mut pf: Vec<PathBuf> = Vec::new();
    for k in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(v) = std::env::var_os(k) {
            let p = PathBuf::from(v);
            if !pf.contains(&p) {
                pf.push(p);
            }
        }
    }
    let at = |rel: &[&str]| -> Vec<PathBuf> {
        pf.iter()
            .map(|p| rel.iter().fold(p.clone(), |a, s| a.join(s)))
            .collect()
    };
    vec![
        ("fb2k", "foobar2000", at(&["foobar2000", "foobar2000.exe"])),
        ("aimp", "AIMP", at(&["AIMP", "AIMP.exe"])),
        ("winamp", "Winamp", at(&["Winamp", "winamp.exe"])),
        ("vlc", "VLC", at(&["VideoLAN", "VLC", "vlc.exe"])),
    ]
}

/// 有沒有偵測到（任何一個位置有執行檔）。
#[must_use]
pub fn detected(paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| p.is_file())
}

/// 怎麼裝（和 Qt 版、Studio「說明 ▸ 播放器外掛」同一套做法）。
fn how(code: &str) -> SharedString {
    match code {
        "fb2k" => t(
            "將 foo_karastella.fb2k-component 拖放至 File ▸ Preferences ▸ Components，按 OK 後重新啟動",
        ),
        "aimp" => t("請先關閉 AIMP，將 aimp_karastella 資料夾放入 AIMP 資料夾的 Plugins\\"),
        "winamp" => t("請先關閉 Winamp，將 gen_karastella.dll 放入 Winamp 資料夾的 Plugins\\"),
        "vlc" => t(
            "VLC 3.0：請先關閉 VLC，將 libkarastella_plugin.dll 放入 plugins\\control\\，以系統管理員身分執行 VLC 資料夾中的 vlc-cache-gen.exe 更新外掛清單，再於「工具 ▸ 偏好設定 ▸ 全部 ▸ 介面 ▸ 控制介面」勾選 {app}",
        ),
        _ => SharedString::new(),
    }
}

/// 外掛檔所在的資料夾：執行檔旁的 adapters，或上一層的 adapters（開發版是工作區的 target/adapters）。
#[must_use]
pub fn adapters_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let d = exe.parent()?;
    let mut tries = vec![d.join("adapters")];
    if let Some(up) = d.parent() {
        tries.push(up.join("adapters"));
    }
    tries.into_iter().find(|p| p.is_dir())
}

/// foobar2000 的外掛套件檔：發行版在 `adapters\\foobar2000\\`，開發版的 `target/adapters/` 直接放最上層；沒有時 `None`。
fn component(folder: &std::path::Path) -> Option<PathBuf> {
    [
        folder.join(FB2K_DIR).join(FB2K_FILE),
        folder.join(FB2K_FILE),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn current_platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_uppercase()
            .contains("GNOME")
        {
            "gnome"
        } else {
            "wayland"
        }
    } else {
        "x11"
    }
}

/// 各平台的支援：（這一行的字, 是不是你現在的平台）；現在的平台後面加「（你現在的平台）」，畫面上前面畫 ▶（向量，Qt 版是 ▶ 字）。
fn platform_rows() -> Vec<(String, bool)> {
    let now = current_platform();
    let names = [
        ("windows", "Windows 10／11：完整支援"),
        ("x11", "Linux X11：完整支援"),
        (
            "macos",
            "macOS 13 以上：可用（疊在其他程式的全螢幕上為盡力支援）",
        ),
        (
            "wayland",
            "Linux Wayland（KDE、Sway 等）：原生支援，只能以螢幕邊的錨點＋邊距定位",
        ),
        ("gnome", "Linux Wayland（GNOME）：相容模式"),
    ];
    names
        .iter()
        .map(|(k, v)| {
            if *k == now {
                (format!("{}{}", t(v), t("（您目前的平台）")), true)
            } else {
                (t(v).to_string(), false)
            }
        })
        .collect()
}

/// 畫面要的事實（測試與 ui-shots 換掉偵測結果）。
pub struct Facts {
    /// （名稱, 偵測到了沒, 怎麼裝）
    pub rows: Vec<(String, bool, SharedString)>,
    pub folder: Option<PathBuf>,
    pub no_workdir: bool,
}

impl Facts {
    /// ui-shots 的樣本（偵測結果是假的：foobar2000 偵測到、其他沒有；沒有工作目錄時的樣子）。
    #[must_use]
    pub fn sample() -> Facts {
        Facts {
            rows: player_rows()
                .into_iter()
                .map(|(code, name, _)| (name.to_string(), code == "fb2k", how(code)))
                .collect(),
            folder: Some(PathBuf::from("C:/Karastella/adapters")),
            no_workdir: true,
        }
    }

    /// 照這台電腦。
    #[must_use]
    pub fn here(no_workdir: bool) -> Facts {
        Facts {
            rows: player_rows()
                .into_iter()
                .map(|(code, name, paths)| (name.to_string(), detected(&paths), how(code)))
                .collect(),
            folder: adapters_dir(),
            no_workdir,
        }
    }
}

/// 把字與清單填進畫面（ui-shots 也用）。
pub fn fill(w: &crate::LyricsWelcome, f: &Facts) {
    w.set_window_title(t("歡迎使用桌面歌詞"));
    w.set_intro(t(
        "桌面歌詞需透過播放器外掛取得目前的播放位置。請在您使用的播放器中安裝外掛（本程式不會自動安裝，因為需要寫入播放器的資料夾）：",
    ));
    w.set_head_player(t("播放器"));
    w.set_head_here(t("這台電腦"));
    w.set_head_how(t("安裝方式"));
    let rows: Vec<crate::WelcomePlayer> = f
        .rows
        .iter()
        .map(|(name, found, how)| crate::WelcomePlayer {
            name: name.into(),
            state: if *found {
                t("已偵測到")
            } else {
                t("未偵測到（無法偵測可攜版）")
            },
            how: how.clone(),
        })
        .collect();
    w.set_players(ModelRc::new(VecModel::from(rows)));
    w.set_open_text(t("開啟外掛檔所在資料夾(&O)"));
    w.set_copy_text(t("複製路徑(&C)"));
    w.set_folder_enabled(f.folder.is_some());
    // 有安裝套件格式的播放器：由播放器自己安裝（lyrics-ui §13 第 3 項）
    w.set_install_text(t("用 foobar2000 開啟外掛檔(&F)"));
    w.set_install_note(t("將由 foobar2000 進行安裝，請在其視窗中確認。"));
    w.set_install_enabled(f.folder.as_deref().and_then(component).is_some());
    w.set_rights_note(t(
        "播放器若以系統管理員身分執行，桌面歌詞亦須以相同的身分執行；身分不同時，外掛將拒絕連線。",
    ));
    w.set_tray_note(t(
        "操作時，請在系統匣的圖示上按右鍵（Windows 可能將圖示收在工作列右側的「^」中）。透明 KTV 平時不攔截滑鼠；要拖移位置時，請使用系統匣的「互動模式」。",
    ));
    w.set_platforms_title(t("各平台的支援："));
    let plats: Vec<crate::WelcomePlatform> = platform_rows()
        .into_iter()
        .map(|(text, current)| crate::WelcomePlatform {
            text: text.into(),
            current,
        })
        .collect();
    w.set_platforms(ModelRc::new(VecModel::from(plats)));
    if f.no_workdir {
        w.set_workdir_note(t(
            "尚未設定工作目錄：歌詞探索將略過工作目錄，記錄檔暫停寫入。請選擇一個資料夾（建議在「文件」中建立 {app} 資料夾，可在選擇資料夾的對話框中建立）。",
        ));
        w.set_workdir_text(t("選擇工作目錄…(&W)"));
    }
    w.set_workdir_button(f.no_workdir);
    w.set_ok_text(t("知道了(&K)"));
}

/// 選好的資料夾：檢查、存進設定檔。回畫面上要顯示的字。
pub fn set_workdir(cd: &ConfigDir, path: &std::path::Path) -> (bool, SharedString) {
    let code = check_workdir(cd, path);
    if code != "ok" {
        let mut why = reason_text(code).to_string();
        if code == "needs_confirm" {
            why.push_str(&plain(
                "TapTablet",
                "請選擇其他資料夾；若確定要使用此資料夾，請在 Studio 的「檔案 ▸ 工作目錄 ▸ 變更…」確認後使用。",
            ));
        }
        println!("工作目錄：不能用 {}（{code}）", path.display());
        return (false, why.into());
    }
    let ch = karastella_core::settings::edit::Change::set(
        &["general", "workdir"],
        karastella_core::settings::Value::Str(path.to_string_lossy().into_owned()),
    );
    match karastella_core::settings::store::save(cd, &[ch]) {
        Ok(_) => {
            println!("工作目錄：設成 {}", path.display());
            (true, t("工作目錄已設定。"))
        }
        Err(e) => {
            println!("工作目錄：存不進去（{e:?}）");
            (
                false,
                crate::tf(
                    "Workdir",
                    "無法儲存設定：工作目錄未變更。（{0}）",
                    &[&format!("{e:?}")],
                )
                .into(),
            )
        }
    }
}

/// 開著的說明視窗。
pub struct Welcome {
    win: crate::LyricsWelcome,
}

impl Welcome {
    /// 打開（`cd`：設定資料夾；沒有時記不住「已顯示過」）。
    pub fn open(
        cd: Option<Rc<ConfigDir>>,
        no_workdir: bool,
    ) -> Result<Welcome, slint::PlatformError> {
        let win = crate::LyricsWelcome::new()?;
        let facts = Facts::here(no_workdir);
        fill(&win, &facts);
        let folder = facts.folder.clone();
        win.on_open_folder(move || {
            let Some(d) = &folder else { return };
            if testing() {
                println!("說明：（測試，不開）外掛檔的資料夾 {}", d.display());
                return;
            }
            #[cfg(windows)]
            let _ = karastella_shell::winutil::open_folder(d);
        });
        let folder = facts.folder.clone();
        win.on_copy_path(move || {
            let Some(d) = &folder else { return };
            let text = component(d)
                .unwrap_or_else(|| d.clone())
                .display()
                .to_string();
            if testing() {
                println!("說明：（測試，不複製）{text}");
                return;
            }
            #[cfg(windows)]
            if !karastella_shell::winutil::set_clipboard_text(&text) {
                println!("說明：剪貼簿寫不進去");
            }
        });
        let (folder, wk) = (facts.folder.clone(), win.as_weak());
        win.on_install_component(move || {
            let Some(p) = folder.as_deref().and_then(component) else {
                return;
            };
            if testing() {
                println!("說明：（測試，不開）用 foobar2000 開啟 {}", p.display());
                return;
            }
            #[cfg(windows)]
            if !karastella_shell::winutil::open_component(&p)
                && let Some(w) = wk.upgrade()
            {
                w.set_install_note(t(
                    "無法開啟外掛檔：請先安裝 foobar2000，或改用拖放的方式安裝。",
                ));
            }
        });
        let (cd2, wk) = (cd.clone(), win.as_weak());
        win.on_choose_workdir(move || {
            let (Some(cd), Some(w)) = (&cd2, wk.upgrade()) else {
                return;
            };
            if testing() {
                println!("說明：（測試，不跳對話框）選擇工作目錄");
                return;
            }
            let picked = karastella_shell::pick_folder(
                crate::shell::dialog_owner(),
                &karastella_shell::Common {
                    title: Some(plain("Workdir", "選擇工作目錄").to_string()),
                    ok_label: Some(plain("Workdir", "選擇這個資料夾").to_string()),
                    // 和 Qt 版 workdir.PICK_GUID 同一個（作業系統照它記上次的位置）
                    client_guid: Some(0x6B6F746F_6E6F_6861_0002_000000000001),
                    ..Default::default()
                },
            );
            let Ok(Some(p)) = picked else { return };
            let (ok, shown) = set_workdir(cd, &p);
            w.set_message(shown);
            if ok {
                w.set_workdir_note(SharedString::new());
                w.set_workdir_button(false);
            }
        });
        let (cd2, wk) = (cd.clone(), win.as_weak());
        win.on_ok(move || {
            let Some(w) = wk.upgrade() else { return };
            let remembered = cd2.as_deref().is_some_and(mark_shown);
            if remembered {
                println!("說明：知道了（記下已顯示過）");
                let _ = w.hide();
            } else {
                // 記不住：說明留在畫面上（再按一次就關），下次啟動照樣顯示
                println!("說明：記不住「已顯示過」");
                let note =
                    t("無法寫入設定資料夾：無法記住「已顯示過」，下次啟動時仍會顯示此說明。");
                if w.get_message() == note {
                    let _ = w.hide();
                } else {
                    w.set_message(note);
                }
            }
        });
        let _ = win.show();
        crate::raise(win.window());
        Ok(Welcome { win })
    }

    /// 已經開著：拉到最前。
    pub fn show(&self) {
        let _ = self.win.show();
        crate::raise(self.win.window());
    }

    /// 測試用：按「知道了」。
    pub fn simulate_ok(&self) {
        self.win.invoke_ok();
    }

    /// 測試用：畫面上的播放器列（名稱｜這台電腦｜怎麼裝）。
    #[must_use]
    pub fn rows_text(&self) -> Vec<String> {
        use slint::Model;
        let m = self.win.get_players();
        (0..m.row_count())
            .filter_map(|i| m.row_data(i))
            .map(|p| format!("{}｜{}｜{}", p.name, p.state, p.how))
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    fn fresh(name: &str) -> PathBuf {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("lyrics-welcome")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn the_component_is_found_where_a_release_puts_it() {
        let d = fresh("component");
        assert_eq!(component(&d), None);
        // 開發版：直接在最上層
        let top = d.join(FB2K_FILE);
        std::fs::write(&top, b"x").unwrap();
        assert_eq!(component(&d), Some(top));
        // 發行版：播放器自己的資料夾；兩個都有時用它
        let own = d.join(FB2K_DIR).join(FB2K_FILE);
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"x").unwrap();
        assert_eq!(component(&d), Some(own));
    }

    #[test]
    fn shown_flag_is_shared_with_the_qt_version_and_kept_with_other_state() {
        let d = fresh("state");
        let cd = ConfigDir::open(&d, false).unwrap();
        assert!(!shown_before(&cd));
        // 介面狀態檔裡原本的別的鍵留著
        let mut st = serde_json::Map::new();
        st.insert("other".into(), serde_json::json!(1));
        karastella_core::settings::files::save_ui_state(&cd, &st).unwrap();
        assert!(mark_shown(&cd));
        assert!(shown_before(&cd));
        let back = karastella_core::settings::files::load_ui_state(&cd, SystemTime::now()).state;
        assert_eq!(back.get("other"), Some(&serde_json::json!(1)));
        assert_eq!(back.get(STATE_KEY), Some(&serde_json::json!(true)));
    }

    #[test]
    fn four_players_each_with_how_to_install_and_mnemonics_are_dropped() {
        let rows = player_rows();
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            ["fb2k", "aimp", "winamp", "vlc"]
        );
        for (code, _, _) in &rows {
            assert!(!how(code).is_empty(), "{code}");
            assert!(!how(code).contains('▸'), "{code}");
        }
        assert_eq!(plain("LyricsWelcome", "知道了(&K)"), "知道了");
        assert_eq!(plain("LyricsWelcome", "複製路徑(&C)"), "複製路徑");
        assert_eq!(platform_rows().len(), 5);
        assert_eq!(platform_rows().iter().filter(|r| r.1).count(), 1);
    }

    #[test]
    fn workdir_is_checked_and_saved() {
        let d = fresh("wd-config");
        let cd = ConfigDir::open(&d, false).unwrap();
        // 不存在的資料夾：不存、給原因
        let (ok, _) = set_workdir(&cd, std::path::Path::new("Z:/no/such/kotonoha"));
        assert!(!ok);
        // 設定資料夾本身：不行
        assert_eq!(check_workdir(&cd, &d), "settings_folder");
        // 一般的資料夾：存進設定檔
        let wd = fresh("wd-ok");
        let (ok, _) = set_workdir(&cd, &wd);
        assert!(ok);
        let text = std::fs::read_to_string(d.join("karastella.toml")).unwrap();
        assert!(text.contains("workdir"), "{text}");
        let l = karastella_core::settings::store::load(&cd).layer;
        assert!(has_workdir(Some(&l)));
    }
}
