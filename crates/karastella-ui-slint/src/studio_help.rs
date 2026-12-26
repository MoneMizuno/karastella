//! Studio Rust 版的「說明」選單（studio-ui §2.2「說明」；design/dialogs §10；Qt 版 `apps/karastella_studio/helpmenu.py`、
//! `licenses.py`）。
//!
//! - 使用說明（help.contents，F1）：用瀏覽器打開附在程式裡的使用手冊（照介面語言）；沒有手冊、開不了、以及 Android，改開內建的
//!   「快速上手」（三語、離線），每節寫出相關指令目前的快捷鍵（照你的設定）。
//! - 鍵盤快捷鍵一覽（help.shortcuts）：依範圍分組的唯讀清單——全域、指令面從目前的指派算，歌詞表、打點模式、文字面板直接處理的鍵
//!   照 studio-ui §4.3～§4.5；可以複製。
//! - 桌面歌詞支援的平台（help.platforms）：tech-stack §4 的支援矩陣，粗體是現在的平台。
//! - 隱私說明（help.privacy）：每種介面語言一份純文字（和 Qt 版同一份檔，`apps/karastella_qt/privacy/`，編進程式）。
//! - 開發用統計（help.devStats）：Rust 版 Studio 還不記次數；顯示桌面歌詞存下來的計數（`state/ui.json` 的 `dev_usage_lyrics`），可以複製。
//! - 授權與第三方聲明（help.licenses）：讀程式資料夾的 `licenses/licenses.json`（和 Qt 版同一個格式）；左邊清單、右邊全文、可以複製。
//! - 關於 Karastella Studio（help.about）與關於 Slint（help.aboutQt 的位置）：Slint 免版稅授權 2.0 的署名
//!   用 Slint 內建的 `AboutSlint` 元件，兩個視窗都放。
//!
//! 和 Qt 版不同（簡化，暫定 PV-369）：清單的右鍵選單（複製）改成下面的「複製」按鈕（同 PV-366）；開發用統計沒有「歸零」
//! （Rust 版沒有自己的計數）；「關於 Qt」換成「關於 Slint」。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::Value as Json;
use slint::{ModelRc, SharedString, VecModel};

use crate::studio_shortcuts::{self, Group, TapKey};
// 授權與隱私（桌面歌詞也用）在 notices.rs
pub use crate::notices::{
    license_label, license_text, licenses_dir, load_licenses, privacy_shown, privacy_text,
};

fn th(src: &str) -> String {
    crate::tc("Help", "", src)
}

fn tl(src: &str) -> String {
    crate::tc("Licenses", "", src)
}

/// 直接處理的鍵前面的修飾鍵（Qt 版 `mods`）：Windows、Linux 寫「Ctrl+」「Alt+Shift+」；macOS 寫原生符號。
#[must_use]
pub fn mods(names: &[&str]) -> String {
    if cfg!(target_os = "macos") {
        [("Meta", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("Ctrl", "⌘")]
            .iter()
            .filter(|(m, _)| names.contains(m))
            .map(|(_, s)| *s)
            .collect()
    } else {
        names.iter().map(|m| format!("{m}+")).collect()
    }
}

/// 目前的打點鍵：例「F 或 J（實體鍵位）」。
#[must_use]
pub fn tap_keys_text(taps: &[TapKey]) -> String {
    let names: Vec<&str> = taps.iter().map(|t| t.name.as_str()).collect();
    crate::tf("Help", "{0}（實體鍵位）", &[&names.join(&th(" 或 "))])
}

/// 歌詞表、打點模式、文字面板直接處理的鍵（studio-ui §4.3～§4.5；Qt 版 `fixed_keys`）。
#[must_use]
pub fn fixed_keys(taps: &[TapKey]) -> Vec<(String, Vec<(String, String)>)> {
    let row = |a: &str, k: String| (th(a), k);
    let enter = if cfg!(target_os = "macos") {
        "↩"
    } else {
        "Enter"
    };
    vec![
        (
            th("指令面（歌詞表、時間軸）"),
            vec![
                row("上一個單位／下一個單位", "←／→".into()),
                row("上一行／下一行", "↑／↓".into()),
                row(
                    "延伸選取",
                    "{0}←／→、{0}↑／↓".replace("{0}", &mods(&["Shift"])),
                ),
                row(
                    "微調 −10 ms／+10 ms",
                    "{0}←／{0}→".replace("{0}", &mods(&["Alt"])),
                ),
                row(
                    "微調 −1 ms／+1 ms",
                    "{0}←／{0}→".replace("{0}", &mods(&["Alt", "Shift"])),
                ),
                row("右鍵選單", th("Menu 鍵／Shift+F10")),
            ],
        ),
        (
            th("打點模式中"),
            vec![
                row("打點（蓋章）", tap_keys_text(taps)),
                row(
                    "邊打點邊切",
                    crate::tf("Help", "{0}打點鍵", &[&mods(&["Shift"])]),
                ),
                row(
                    "打點對象：行頭／逐字／讀音行／假名／樁",
                    th("1～5（實體鍵位）"),
                ),
                row("離開打點模式", "Esc".into()),
                row(
                    "移動打點游標",
                    crate::tf(
                        "Help",
                        "←／→（上一站／下一站）；↑／↓（上一行／下一行）；加按 {0} 時作用相同",
                        &[mods(&["Ctrl"]).trim_end_matches('+')],
                    ),
                ),
            ],
        ),
        (
            th("文字面板"),
            vec![row(
                "套用文字面板的變更…",
                format!("{}{enter}", mods(&["Ctrl"])),
            )],
        ),
    ]
}

/// [(範圍, [(動作, 按鍵)])]：已登錄指令目前的快捷鍵（全域、指令面），加上直接處理的鍵（Qt 版 `shortcut_groups`）。
#[must_use]
pub fn shortcut_groups(
    assign: &BTreeMap<String, Vec<String>>,
    taps: &[TapKey],
) -> Vec<(String, Vec<(String, String)>)> {
    let (mut glob, mut surface) = (Vec::new(), Vec::new());
    for id in studio_shortcuts::all_ids() {
        let keys: Vec<String> = assign
            .get(id)
            .map(|v| {
                v.iter()
                    .filter(|k| !k.is_empty())
                    .map(|k| studio_shortcuts::key_text(k))
                    .collect()
            })
            .unwrap_or_default();
        if keys.is_empty() {
            continue;
        }
        let row = (studio_shortcuts::name_of(id), keys.join(&th("、")));
        match studio_shortcuts::group_of(id) {
            Group::Surface => surface.push(row),
            Group::Global => glob.push(row),
            // 文字面板、打點模式的指令也放在全域那一組（Qt 版只分「是不是指令面」）
            _ => glob.push(row),
        }
    }
    let mut fixed = fixed_keys(taps).into_iter();
    let mut out = vec![(th("全域"), glob)];
    if let Some((head, rows)) = fixed.next() {
        surface.extend(rows);
        out.push((head, surface));
    }
    out.extend(fixed);
    out
}

/// 現在的平台（tech-stack §4 的列）：windows、x11、macos、wayland-gnome、wayland-other。
#[must_use]
pub fn current_platform() -> &'static str {
    if cfg!(windows) {
        return "windows";
    }
    if cfg!(target_os = "macos") {
        return "macos";
    }
    if cfg!(target_os = "android") {
        return "android";
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland");
    if wayland {
        let desk = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_lowercase();
        return if desk.contains("gnome") {
            "wayland-gnome"
        } else {
            "wayland-other"
        };
    }
    "x11"
}

/// tech-stack §4：[(鍵, 平台, 桌面歌詞, 說明)]（Qt 版 `platform_rows`）。
#[must_use]
pub fn platform_rows() -> Vec<(&'static str, String, String, String)> {
    let r = |k: &'static str, p: &str, d: &str, n: &str| (k, th(p), th(d), th(n));
    // 手機與平板版才列自己那一列（電腦版的表和 Qt 版相同）
    let mobile = cfg!(target_os = "android").then(|| {
        r(
            "android",
            "Android 11 以上",
            "✅ 可用",
            "浮動歌詞顯示在其他 App 上面，須先允許權限",
        )
    });
    let rows = vec![
        r(
            "windows",
            "Windows 11",
            "✅ 完整",
            "無框、置頂、不搶焦點、滑鼠穿透",
        ),
        r("x11", "Linux X11", "✅ 完整", "同上"),
        r(
            "macos",
            "macOS 13 以上",
            "✅ 可用",
            "疊在其他程式的全螢幕上為盡力支援",
        ),
        r(
            "wayland-other",
            "Linux Wayland（KDE、Sway 等）",
            "✅ 原生",
            "layer-shell；只能以螢幕邊與邊距定位",
        ),
        r(
            "wayland-gnome",
            "Linux Wayland（GNOME）",
            "⚠ 相容模式",
            "桌面歌詞經 XWayland 執行",
        ),
        r(
            "flatpak",
            "Flatpak 版",
            "⚠ 部分",
            "沙箱內無法使用 layer-shell 時，採用 X11 相容模式",
        ),
    ];
    mobile.into_iter().chain(rows).collect()
}

/// 遊戲手把的那一句（按鍵與校正的選項只有 Windows 版有；其他平台不寫）。
fn quick_tap_pad() -> String {
    if cfg!(windows) {
        format!(
            "\n{}",
            th(
                "亦可使用 Xbox 相容的遊戲手把打點：按鍵與延遲校正位於「工具 ▸ 選項 ▸ 打點 ▸ 遊戲手把」，請先完成鍵盤的延遲校正，再校正手把。"
            )
        )
    } else {
        String::new()
    }
}

/// 快速上手的各節：[(標題, 內文)]；內文裡的快捷鍵照目前的設定（Qt 版 `quick_start_sections`）。
#[must_use]
pub fn quick_start_sections(
    assign: &BTreeMap<String, Vec<String>>,
    taps: &[TapKey],
) -> Vec<(String, String)> {
    let k = |id: &str| {
        assign
            .get(id)
            .and_then(|v| v.iter().find(|k| !k.is_empty()))
            .map_or_else(|| th("沒有快捷鍵"), |k| studio_shortcuts::key_text(k))
    };
    vec![
        (
            th("開檔與工作目錄"),
            crate::tf(
                "Help",
                "請先設定工作目錄（檔案 ▸ 工作目錄 ▸ 變更…）：存檔、匯出與自動存檔一律只寫入此處，其他位置皆為唯讀。使用「開啟」（{0}）開啟歌詞檔或專案；工作目錄以外的檔案以唯讀方式開啟，儲存時將另存至工作目錄。使用「載入音訊」（{1}）指定音檔。",
                &[&k("file.open"), &k("file.loadAudio")],
            ),
        ),
        (
            th("打點"),
            crate::tf(
                "Help",
                "初次使用時，請先執行「播放 ▸ 延遲校正…」，使時間與您聽到的聲音一致。按「打點模式」（{0}）開始，在聽到的瞬間按打點鍵（{1}）記下時間；按 1 至 5 切換打點對象（行頭、逐字、讀音行、假名、樁），按 Esc 離開。時間記錯時，請使用復原（{2}）。",
                &[&k("tag.tapMode"), &tap_keys_text(taps), &k("edit.undo")],
            ),
        ),
        (
            th("快速打點（全螢幕）"),
            crate::tf(
                "Help",
                "需要專心打點時，請使用「時間標籤 ▸ 快速打點（全螢幕）」（{0}）：畫面僅保留大字的歌詞與打點區，按鈕上標示對應的按鍵；按 Esc 返回編輯器。整行需要重新打點時，請按「這一行重來」：僅清除該行的時間，並可復原。",
                &[&k("tag.quickTap")],
            ) + &quick_tap_pad(),
        ),
        (
            th("切分與改字"),
            crate::tf(
                "Help",
                "在歌詞表中選取一個單位，使用「合併單位」（{0}）或「分割單位」調整一個時間標籤涵蓋的字數；按 F2 或 Enter 可就地修改文字，保留的字時間不變。需要大幅修改整首歌詞時，請使用「文字」面板；按「套用」前會先列出受影響的行與時間。",
                &[&k("lyric.seg.merge")],
            ),
        ),
        (
            th("讀音與翻譯"),
            th(
                "在「讀音」面板輸入整行假名，將自動對應至各個字；也可以選取文字後使用「輸入ルビ…」。在「翻譯」面板逐行輸入翻譯；新增翻譯、羅馬字或同時歌詞軌，請使用「歌詞 ▸ 軌」。",
            ),
        ),
        (
            th("匯出"),
            crate::tf(
                "Help",
                "使用「匯出副本」（{0}）選擇格式與編碼，寫出前會列出將遺失的資訊。在對話框中勾選「設為主要輸出」後，按「匯出」（{1}）即以相同的設定寫入同一個檔案。專案檔（.kstproj）保存完整的工作狀態；供播放器使用的檔案一律匯出為標準歌詞格式。",
                &[&k("file.export"), &k("file.quickExport")],
            ),
        ),
        (
            th("桌面歌詞"),
            th(
                "{lyrics} 是另一個程式：在您慣用的播放器播放歌曲時，將逐字歌詞疊加顯示於桌面（透明 KTV），或顯示於一般視窗中（視窗樣式）。歌詞依下列順序尋找：工作目錄、與音檔同名的歌詞檔、設定的歌詞資料夾、音檔內嵌的歌詞。外觀、熱鍵與歌詞資料夾可在其系統匣圖示 ▸ 設定中變更；在互動模式下可以拖曳、調整寬度，其他時候滑鼠操作會穿透視窗。",
            ),
        ),
        (
            th("樣式包"),
            th(
                "樣式包是一個資料夾（skin.toml，可附帶字型），存放於工作目錄的 skins\\ 中；內容變更後會自動重新讀取。請在桌面歌詞設定的「樣式包」頁匯入、選用或刪除；您在設定中變更的值會覆蓋樣式包，並可一鍵還原。樣式包不得包含程式或指令碼，僅接受文字與字型。",
            ),
        ),
        (
            th("播放器外掛"),
            th(
                "桌面歌詞需要播放器外掛，才能得知正在播放的歌曲與播放位置。可在安裝程式的「播放器外掛」頁直接安裝（播放器位於 Program Files 時，會出現一次系統管理員確認）。若要手動安裝，外掛位於程式資料夾的 adapters\\：foobar2000 請按兩下 .fb2k-component；Winamp 請將 gen_karastella.dll 放入 Plugins\\；VLC 3.0 請將 libkarastella_plugin.dll 放入 plugins\\control\\，以系統管理員身分執行 VLC 資料夾中的 vlc-cache-gen.exe（參數為 VLC 的 plugins 資料夾）以更新外掛清單，再於「工具 ▸ 偏好設定 ▸ 全部 ▸ 介面 ▸ 控制介面」勾選 {app}（尚不支援 VLC 4）；AIMP 請將 aimp_karastella 資料夾放入 Plugins\\。放入前請先關閉播放器。",
            ),
        ),
    ]
}

/// 快速上手整份（各節空一行；最後一句指到快捷鍵一覽）。
#[must_use]
pub fn quick_start_text(assign: &BTreeMap<String, Vec<String>>, taps: &[TapKey]) -> String {
    quick_start_pages(assign, taps)
        .into_iter()
        .map(|(t, b)| if t.is_empty() { b } else { format!("{t}\n{b}") })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 快速上手的各節加上最後一句（沒有標題）。
fn quick_start_pages(
    assign: &BTreeMap<String, Vec<String>>,
    taps: &[TapKey],
) -> Vec<(String, String)> {
    let mut parts = quick_start_sections(assign, taps);
    parts.push((
        String::new(),
        th("完整的快捷鍵在「說明 ▸ 鍵盤快捷鍵一覽」。"),
    ));
    parts
}

fn set_sections(w: &crate::StudioHelpWindow, pages: Vec<(String, String)>) {
    w.set_sections(ModelRc::new(VecModel::from(
        pages
            .into_iter()
            .map(|(title, body)| crate::HelpSection {
                title: title.into(),
                body: body.into(),
            })
            .collect::<Vec<_>>(),
    )));
}

/// 唯讀清單的文字（複製用；群組一行，底下的列前面加 tab）。
#[must_use]
pub fn groups_text(groups: &[(Option<String>, Vec<Vec<String>>)]) -> String {
    let mut lines = Vec::new();
    for (g, rows) in groups {
        if let Some(g) = g {
            lines.push(g.clone());
            for r in rows {
                lines.push(format!("\t{}", r.join("\t")));
            }
        } else {
            for r in rows {
                lines.push(r.join("\t"));
            }
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------- 視窗

/// 主視窗交給說明選單的東西。
pub struct Host {
    /// 目前的快捷鍵指派與打點鍵（「工具 ▸ 鍵盤快捷鍵…」改過的也照實際的）
    #[allow(clippy::type_complexity)]
    pub shortcuts: Rc<dyn Fn() -> (BTreeMap<String, Vec<String>>, Vec<TapKey>)>,
    /// 介面語言（`select_language` 回的：zh-Hant-TW、ja、en、ko）
    pub language: Rc<dyn Fn() -> String>,
    /// 程式資料夾的 `licenses`（開發版 `target/studio/licenses`）
    pub licenses_dir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 程式設定資料夾（讀桌面歌詞的開發用統計；沒有時 None）
    pub config_dir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 用瀏覽器打開使用手冊；沒有手冊、開不了時 false
    pub open_manual: Rc<dyn Fn() -> bool>,
}

/// 說明選單（主視窗開一個；每個視窗按了才建，關了再按重建內容）。
pub struct Help {
    host: Host,
    text_win: crate::StudioHelpWindow,
    lic_win: crate::StudioLicensesWindow,
    about_win: crate::StudioAboutWindow,
    /// 文字視窗目前的內容（複製用）
    copy: std::cell::RefCell<String>,
    licenses: std::cell::RefCell<Option<Json>>,
}

const LICENSES_INTRO: &str = "{app} 以 MIT 或 Apache-2.0 授權。介面用 Slint，依 Slint 的免版稅授權 2.0 使用（署名在「說明 ▸ 關於」）。各套件的授權全文在下面。";
const LICENSES_EMPTY: &str = "授權清單尚未產生（開發版：請在工作區執行 cargo xtask studio）。";

/// 指令 ID。
pub const IDS: [&str; 8] = [
    "help.contents",
    "help.shortcuts",
    "help.platforms",
    "help.privacy",
    "help.devStats",
    "help.licenses",
    "help.about",
    "help.aboutQt",
];

impl Help {
    pub fn new(host: Host) -> Result<Rc<Help>, slint::PlatformError> {
        let h = Rc::new(Help {
            host,
            text_win: crate::StudioHelpWindow::new()?,
            lic_win: crate::StudioLicensesWindow::new()?,
            about_win: crate::StudioAboutWindow::new()?,
            copy: std::cell::RefCell::default(),
            licenses: std::cell::RefCell::default(),
        });
        h.text_win.set_copy_text(th("複製(&C)").into());
        h.text_win.set_close_text(th("關閉").into());
        h.lic_win.set_copy_text(tl("複製(&C)").into());
        h.lic_win.set_close_text(tl("關閉").into());
        h.about_win.set_close_text(th("關閉").into());
        h.about_win
            .set_licenses_text(crate::tc("About", "", "第三方授權(&L)…").into());
        h.about_win
            .set_privacy_text(crate::tc("About", "", "隱私說明(&P)…").into());
        let w = Rc::downgrade(&h);
        h.text_win.on_copy(move || {
            if let Some(h) = w.upgrade() {
                set_clipboard(&h.copy.borrow());
            }
        });
        let w = Rc::downgrade(&h);
        h.text_win.on_close_clicked(move || {
            if let Some(h) = w.upgrade() {
                let _ = crate::window_stack::hide(&h.text_win);
            }
        });
        let w = Rc::downgrade(&h);
        h.text_win.on_extra(move || {
            // 快速上手的「鍵盤快捷鍵一覽…」
            if let Some(h) = w.upgrade() {
                h.run("help.shortcuts");
            }
        });
        let w = Rc::downgrade(&h);
        h.lic_win.on_select(move |i| {
            if let Some(h) = w.upgrade() {
                h.show_license(usize::try_from(i).unwrap_or(0));
            }
        });
        let w = Rc::downgrade(&h);
        h.lic_win.on_copy(move || {
            if let Some(h) = w.upgrade() {
                set_clipboard(&h.lic_win.get_text());
            }
        });
        let w = Rc::downgrade(&h);
        h.lic_win.on_close_clicked(move || {
            if let Some(h) = w.upgrade() {
                let _ = crate::window_stack::hide(&h.lic_win);
            }
        });
        let w = Rc::downgrade(&h);
        h.about_win.on_licenses_clicked(move || {
            if let Some(h) = w.upgrade() {
                h.run("help.licenses");
            }
        });
        let w = Rc::downgrade(&h);
        h.about_win.on_privacy_clicked(move || {
            if let Some(h) = w.upgrade() {
                h.run("help.privacy");
            }
        });
        let w = Rc::downgrade(&h);
        h.about_win.on_close_clicked(move || {
            if let Some(h) = w.upgrade() {
                let _ = crate::window_stack::hide(&h.about_win);
            }
        });
        Ok(h)
    }

    /// 執行一個說明指令（[`IDS`]）；不是說明指令時回 false。
    pub fn run(&self, id: &str) -> bool {
        match id {
            "help.contents" => {
                if !(self.host.open_manual)() {
                    self.contents();
                }
            }
            "help.shortcuts" => self.shortcuts(),
            "help.platforms" => self.platforms(),
            "help.privacy" => {
                let lang = (self.host.language)();
                self.show_text(
                    "help.privacy",
                    &th("隱私說明"),
                    "",
                    privacy_shown(&lang),
                    None,
                );
            }
            "help.devStats" => self.dev_stats(),
            "help.licenses" => self.licenses(),
            "help.about" => self.about(false),
            "help.aboutQt" => self.about(true),
            _ => return false,
        }
        true
    }

    fn show_text(&self, name: &str, title: &str, intro: &str, text: String, extra: Option<String>) {
        let w = &self.text_win;
        w.set_name(name.into());
        w.set_window_title(title.into());
        w.set_intro(intro.into());
        w.set_list_mode(false);
        set_sections(w, Vec::new());
        w.set_text(text.clone().into());
        w.set_extra_text(extra.unwrap_or_default().into());
        *self.copy.borrow_mut() = text;
        let _ = crate::window_stack::show(w);
    }

    fn show_list(
        &self,
        name: &str,
        title: &str,
        intro: &str,
        headers: &[String],
        groups: Vec<(Option<String>, Vec<Vec<String>>)>,
        mark: Option<&str>,
    ) {
        *self.copy.borrow_mut() =
            fill_list(&self.text_win, name, title, intro, headers, &groups, mark);
        let _ = crate::window_stack::show(&self.text_win);
    }

    fn contents(&self) {
        let (assign, taps) = (self.host.shortcuts)();
        self.show_text(
            "help.contents",
            &th("快速上手"),
            "",
            quick_start_text(&assign, &taps),
            // 按鈕的字留著助記符（KButton 畫面拿掉「&」）
            Some(th("鍵盤快捷鍵一覽…(&K)")),
        );
        set_sections(&self.text_win, quick_start_pages(&assign, &taps));
    }

    fn shortcuts(&self) {
        let (assign, taps) = (self.host.shortcuts)();
        let groups = shortcut_groups(&assign, &taps)
            .into_iter()
            .map(|(g, rows)| (Some(g), rows.into_iter().map(|(a, k)| vec![a, k]).collect()))
            .collect();
        self.show_list(
            "help.shortcuts",
            &th("鍵盤快捷鍵一覽"),
            &th("依作用範圍分組。「指令面」的鍵只在歌詞表或時間軸本身有焦點時作用；打點模式中另有自己的鍵。"),
            &[th("動作"), th("按鍵")],
            groups,
            None,
        );
    }

    fn platforms(&self) {
        let here = current_platform();
        let rows = platform_rows();
        let mark = rows.iter().find(|r| r.0 == here).map(|r| r.1.clone());
        let items = rows.into_iter().map(|(_, p, d, n)| vec![p, d, n]).collect();
        self.show_list(
            "help.platforms",
            &th("桌面歌詞支援的平台"),
            &th("粗體為您目前的平台。"),
            &[th("平台"), th("桌面歌詞"), th("說明")],
            vec![(None, items)],
            mark.as_deref(),
        );
    }

    fn dev_stats(&self) {
        let note = th(
            "僅測試版會記錄：指令、對話框、打點、警告與錯誤的次數（不記錄歌詞、檔名、路徑）；僅儲存於此電腦，不會對外傳送。回饋時請按「複製」後貼上。",
        );
        let lyrics = (self.host.config_dir)()
            .and_then(|d| karastella_core::sandbox::ConfigDir::open(&d, false).ok())
            .and_then(|d| {
                karastella_core::settings::files::load_ui_state(&d, std::time::SystemTime::now())
                    .state
                    .get("dev_usage_lyrics")
                    .cloned()
            })
            .filter(Json::is_object)
            .unwrap_or(Json::Null);
        // Rust 版 Studio 還不記自己的次數（studio 是 null）
        let data = serde_json::json!({"studio": Json::Null, "lyrics": lyrics});
        let body = serde_json::to_string_pretty(&data).unwrap_or_default();
        self.show_text(
            "help.devStats",
            &th("開發用統計"),
            "",
            format!("{note}\n\n{body}"),
            None,
        );
    }

    fn licenses(&self) {
        let data = load_licenses((self.host.licenses_dir)().as_deref());
        let w = &self.lic_win;
        w.set_window_title(tl("授權與第三方聲明").into());
        w.set_intro(tl(LICENSES_INTRO).into());
        match &data {
            None => {
                w.set_entries(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
                w.set_current(-1);
                w.set_text(tl(LICENSES_EMPTY).into());
            }
            Some(d) => {
                let labels: Vec<SharedString> = d["entries"]
                    .as_array()
                    .map(|a| a.iter().map(|e| license_label(e).into()).collect())
                    .unwrap_or_default();
                w.set_entries(ModelRc::new(VecModel::from(labels)));
            }
        }
        *self.licenses.borrow_mut() = data;
        if self.licenses.borrow().is_some() {
            self.show_license(0);
        }
        let _ = crate::window_stack::show(w);
    }

    fn show_license(&self, i: usize) {
        if let Some(d) = self.licenses.borrow().as_ref() {
            self.lic_win.set_current(i32::try_from(i).unwrap_or(0));
            self.lic_win.set_text(license_text(d, i).into());
        }
    }

    fn about(&self, slint_only: bool) {
        let w = &self.about_win;
        if slint_only {
            w.set_window_title(th("關於 Slint").into());
            w.set_heading("".into());
            w.set_body("".into());
        } else {
            w.set_window_title(crate::tc("About", "", "關於 {studio}").into());
            let (heading, rest) = crate::about::split(&about_body());
            w.set_heading(heading.into());
            w.set_body(rest.into());
        }
        let _ = crate::window_stack::show(w);
    }

    /// 測試用的指令（studio --command）：`help.dump` 印出文字視窗目前的名稱、標題與內容（每行前面「測試：說明 」），
    /// `help.licenses.row:<i>` 選授權清單的第 i 項、`help.licenses.dump` 印出授權視窗的清單數與全文開頭。
    pub fn test_command(&self, cmd: &str) -> bool {
        match cmd {
            "help.dump" => {
                let w = &self.text_win;
                println!(
                    "測試：說明 視窗 {}｜{}｜{}",
                    w.get_name(),
                    w.get_window_title(),
                    if w.get_list_mode() {
                        "清單"
                    } else {
                        "文字"
                    }
                );
                for line in self.copy.borrow().lines() {
                    println!("測試：說明 ｜{line}");
                }
                true
            }
            "help.licenses.dump" => {
                let w = &self.lic_win;
                let n = self
                    .licenses
                    .borrow()
                    .as_ref()
                    .and_then(|d| d["entries"].as_array().map(Vec::len))
                    .unwrap_or(0);
                let text = w.get_text().to_string();
                println!(
                    "測試：授權 {n} 項｜{}",
                    text.lines().take(3).collect::<Vec<_>>().join("⏎")
                );
                true
            }
            "help.about.dump" => {
                let w = &self.about_win;
                println!(
                    "測試：關於 {}｜{}",
                    w.get_window_title(),
                    [w.get_heading().to_string(), w.get_body().to_string()]
                        .iter()
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                        .replace('\n', "⏎")
                );
                true
            }
            _ => {
                if let Some(i) = cmd
                    .strip_prefix("help.licenses.row:")
                    .and_then(|v| v.parse().ok())
                {
                    self.show_license(i);
                    return true;
                }
                false
            }
        }
    }
}

/// 把唯讀清單填進說明視窗（群組列粗體；`mark` 那一列粗體）；回複製用的文字。
fn fill_list(
    w: &crate::StudioHelpWindow,
    name: &str,
    title: &str,
    intro: &str,
    headers: &[String],
    groups: &[(Option<String>, Vec<Vec<String>>)],
    mark: Option<&str>,
) -> String {
    w.set_name(name.into());
    w.set_window_title(title.into());
    w.set_intro(intro.into());
    w.set_list_mode(true);
    set_sections(w, Vec::new());
    w.set_extra_text("".into());
    // 三欄的清單（平台）：說明那一欄字最多，給寬一點；兩欄的平分
    let weights: &[f32] = if headers.len() == 3 {
        &[3.0, 2.0, 5.0]
    } else {
        &[]
    };
    w.set_weights(ModelRc::new(VecModel::from(weights.to_vec())));
    w.set_headers(ModelRc::new(VecModel::from(
        headers
            .iter()
            .map(|h| SharedString::from(h.as_str()))
            .collect::<Vec<_>>(),
    )));
    let mut rows = Vec::new();
    for (g, items) in groups {
        if let Some(g) = g {
            rows.push(crate::HelpRow {
                cells: ModelRc::new(VecModel::from(vec![SharedString::from(g.as_str())])),
                group: true,
                bold: true,
                mark: 0,
            });
        }
        for r in items {
            // 第 2 格開頭的 ✅、⚠ 改用畫的（字型裡常沒有）；複製的文字照原樣
            let (sign, second) = match r.get(1) {
                Some(c) if c.starts_with('✅') => (1, c.trim_start_matches(['✅', ' '])),
                Some(c) if c.starts_with('⚠') => (2, c.trim_start_matches(['⚠', ' '])),
                Some(c) => (0, c.as_str()),
                None => (0, ""),
            };
            rows.push(crate::HelpRow {
                cells: ModelRc::new(VecModel::from(
                    r.iter()
                        .enumerate()
                        .map(|(i, c)| SharedString::from(if i == 1 { second } else { c.as_str() }))
                        .collect::<Vec<_>>(),
                )),
                group: false,
                mark: sign,
                bold: mark.is_some_and(|m| r.first().is_some_and(|c| c == m)),
            });
        }
    }
    w.set_rows(ModelRc::new(VecModel::from(rows)));
    groups_text(groups)
}

fn set_clipboard(text: &str) {
    let _ = crate::shell::set_clipboard_text(text);
}

/// ui-shots 用：鍵盤快捷鍵一覽（預設指派）。只建這一個視窗（截圖平台抓最後建的視窗）。
pub fn shot_shortcuts() -> Result<crate::StudioHelpWindow, slint::PlatformError> {
    let assign: BTreeMap<String, Vec<String>> = studio_shortcuts::all_ids()
        .into_iter()
        .map(|id| (id.to_string(), studio_shortcuts::default_keys(id)))
        .collect();
    let w = crate::StudioHelpWindow::new()?;
    w.set_copy_text(th("複製(&C)").into());
    w.set_close_text(th("關閉").into());
    let groups: Vec<(Option<String>, Vec<Vec<String>>)> =
        shortcut_groups(&assign, &studio_shortcuts::default_taps())
            .into_iter()
            .map(|(g, rows)| (Some(g), rows.into_iter().map(|(a, k)| vec![a, k]).collect()))
            .collect();
    fill_list(
        &w,
        "help.shortcuts",
        &th("鍵盤快捷鍵一覽"),
        &th(
            "依作用範圍分組。「指令面」的鍵只在歌詞表或時間軸本身有焦點時作用；打點模式中另有自己的鍵。",
        ),
        &[th("動作"), th("按鍵")],
        &groups,
        None,
    );
    Ok(w)
}

/// ui-shots 用：說明視窗的其他頁（`help.contents`、`help.platforms`、`help.privacy`），內容和按選單開的一樣。
pub fn shot_page(id: &str, lang: &str) -> Result<crate::StudioHelpWindow, slint::PlatformError> {
    let w = crate::StudioHelpWindow::new()?;
    w.set_copy_text(th("複製(&C)").into());
    w.set_close_text(th("關閉").into());
    w.set_name(id.into());
    if id == "help.platforms" {
        let rows = platform_rows();
        let mark = rows
            .iter()
            .find(|r| r.0 == current_platform())
            .map(|r| r.1.clone());
        let items = rows.into_iter().map(|(_, p, d, n)| vec![p, d, n]).collect();
        fill_list(
            &w,
            id,
            &th("桌面歌詞支援的平台"),
            &th("粗體為您目前的平台。"),
            &[th("平台"), th("桌面歌詞"), th("說明")],
            &[(None, items)],
            mark.as_deref(),
        );
        return Ok(w);
    }
    w.set_list_mode(false);
    if id == "help.contents" {
        let assign: BTreeMap<String, Vec<String>> = studio_shortcuts::all_ids()
            .into_iter()
            .map(|id| (id.to_string(), studio_shortcuts::default_keys(id)))
            .collect();
        w.set_window_title(th("快速上手").into());
        set_sections(
            &w,
            quick_start_pages(&assign, &studio_shortcuts::default_taps()),
        );
        w.set_extra_text(th("鍵盤快捷鍵一覽…(&K)").into());
    } else {
        w.set_window_title(th("隱私說明").into());
        w.set_text(privacy_shown(lang).into());
    }
    Ok(w)
}

/// ui-shots 用：授權與第三方聲明（假的四項；`empty`＝還沒有授權清單時）。
pub fn shot_licenses(empty: bool) -> Result<crate::StudioLicensesWindow, slint::PlatformError> {
    let w = crate::StudioLicensesWindow::new()?;
    w.set_copy_text(tl("複製(&C)").into());
    w.set_close_text(tl("關閉").into());
    w.set_window_title(tl("授權與第三方聲明").into());
    w.set_intro(tl(LICENSES_INTRO).into());
    if empty {
        w.set_current(-1);
        w.set_text(tl(LICENSES_EMPTY).into());
        return Ok(w);
    }
    let body = "Permission is hereby granted, free of charge, to any person obtaining a copy of this \
        software and associated documentation files, to deal in the software without restriction.\n\n\
        The above copyright notice and this permission notice shall be included in all copies.";
    let entry = |name: &str, version: &str, license: &str| {
        serde_json::json!({"name": name, "version": version, "license": license, "kind": "rust",
            "texts": [{"file": "LICENSE", "text": "t"}]})
    };
    let data = serde_json::json!({
        "v": 1,
        "entries": [entry("example-audio", "1.2.0", "MIT"), entry("example-fonts", "3.0.1", "OFL-1.1"),
            entry("example-text", "0.9.4", "Apache-2.0"), entry("example-zip", "2.1.0", "MIT OR Apache-2.0")],
        "texts": {"t": body},
    });
    let labels: Vec<SharedString> = data["entries"]
        .as_array()
        .map(|a| a.iter().map(|e| license_label(e).into()).collect())
        .unwrap_or_default();
    w.set_entries(ModelRc::new(VecModel::from(labels)));
    w.set_current(0);
    w.set_text(license_text(&data, 0).into());
    Ok(w)
}

/// ui-shots 用：關於 Studio（含 AboutSlint）。只建這一個視窗。
pub fn shot_about() -> Result<crate::StudioAboutWindow, slint::PlatformError> {
    let w = crate::StudioAboutWindow::new()?;
    w.set_close_text(th("關閉").into());
    w.set_licenses_text(crate::tc("About", "", "第三方授權(&L)…").into());
    w.set_privacy_text(crate::tc("About", "", "隱私說明(&P)…").into());
    w.set_window_title(crate::tc("About", "", "關於 {studio}").into());
    let (heading, rest) = crate::about::split(&about_body());
    w.set_heading(heading.into());
    w.set_body(rest.into());
    Ok(w)
}

/// 關於的內文：和桌面歌詞共用 [`crate::about::body`]。
fn about_body() -> String {
    crate::about::body(karastella_core::brand::App::Studio)
}

/// 舊的截圖入口（兩個視窗一起建，截圖平台會兩張都抓到「關於」）：請改用 [`shot_shortcuts`]、[`shot_about`]。
pub fn shot_windows()
-> Result<(crate::StudioHelpWindow, crate::StudioAboutWindow), slint::PlatformError> {
    Ok((shot_shortcuts()?, shot_about()?))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_groups_split_global_and_surface_and_add_fixed_keys() {
        let mut assign = BTreeMap::new();
        assign.insert("file.open".to_string(), vec!["Ctrl+O".to_string()]);
        assign.insert("edit.undo".to_string(), Vec::new());
        let groups = shortcut_groups(&assign, &studio_shortcuts::default_taps());
        assert_eq!(groups.len(), 4);
        assert!(groups[0].1.iter().any(|(_, k)| k == "Ctrl+O"));
        // 沒有鍵的不列
        assert!(
            !groups
                .iter()
                .flat_map(|g| &g.1)
                .any(|(a, _)| *a == studio_shortcuts::name_of("edit.undo"))
        );
        // 打點鍵照目前的
        assert!(groups[2].1[0].1.contains('F') && groups[2].1[0].1.contains('J'));
    }

    #[test]
    fn quick_start_uses_current_keys() {
        let mut assign = BTreeMap::new();
        assign.insert("file.open".to_string(), vec!["Ctrl+O".to_string()]);
        let text = quick_start_text(&assign, &studio_shortcuts::default_taps());
        assert!(text.contains("（Ctrl+O）"));
        // 沒有指派的寫「沒有快捷鍵」
        assert!(text.contains("沒有快捷鍵"));
        // 全螢幕快速打點與手把找得到
        assert!(text.contains("快速打點（全螢幕）") && text.contains("這一行重來"));
        assert_eq!(
            text.contains("遊戲手把"),
            cfg!(any(windows, target_os = "android"))
        );
    }

    #[test]
    fn privacy_has_four_languages_and_platform_rows_cover_the_current_one() {
        for l in ["zh-Hant-TW", "ja", "en", "ko"] {
            assert!(!privacy_text(l).trim().is_empty());
        }
        assert_ne!(privacy_text("ja"), privacy_text("en"));
        assert!(platform_rows().iter().any(|r| r.0 == current_platform()));
    }

    #[test]
    fn privacy_names_come_from_the_brand() {
        for l in ["zh-Hant-TW", "ja", "en", "ko"] {
            // 原文寫佔位、不寫死名稱；顯示時代入（測試不是官方建置：中性名稱）
            assert!(
                privacy_text(l).contains("{studio}") && privacy_text(l).contains("{lyrics}"),
                "{l}"
            );
            let shown = privacy_shown(l);
            for left in ["{app}", "{studio}", "{lyrics}"] {
                assert!(!shown.contains(left), "{l}：{left}");
            }
            assert!(!shown.to_lowercase().contains("kotonoha"), "{l}");
            assert!(
                shown.contains("Lyric Studio") && shown.contains("Desktop Lyrics"),
                "{l}"
            );
        }
    }

    #[test]
    fn license_text_lists_files_and_notes() {
        let data = serde_json::json!({
            "v": 1,
            "entries": [
                {"name": "a", "version": "1.0", "license": "MIT", "kind": "rust", "texts": [{"file": "LICENSE", "text": "t1"}]},
                {"name": "b", "version": "2.0", "license": "", "kind": "rust"},
            ],
            "texts": {"t1": "MIT text"},
        });
        assert_eq!(license_label(&data["entries"][0]), "a 1.0 — MIT");
        let t = license_text(&data, 0);
        assert!(t.contains("──── LICENSE ────") && t.contains("MIT text"));
        assert!(license_text(&data, 1).contains("沒有附授權檔"));
        assert_eq!(license_label(&data["entries"][1]), "b 2.0 — ?");
    }
}
