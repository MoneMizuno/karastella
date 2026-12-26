//! Studio Rust 版：主視窗、選單列（只放做好的指令），把各個 `studio_*` 模組接到主視窗。設定照 Qt 版開發用的設定資料夾。
//! 用法：`cargo run --release -p karastella-ui-slint --bin studio [-- <檔案>] [--config-dir <資料夾> | --dev] [--seconds <秒>]`
//! （`--dev`＝工作區的 `target/studio/config/`，和 Qt 版開發用的同一個；`--seconds`、`--save <專案檔>` 給測試：時間到自己結束、
//! 開檔後存成那個專案檔）。
//! 視窗程式；要看輸出時 PowerShell 用 `| Out-Host`。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::studio_audio;
use crate::studio_autosave;
use crate::studio_export::{self, Choice, Outcome, Quick};
use crate::studio_menus::Commands;
use crate::studio_tap::{self, LoopLine, Tap};
use crate::{
    StudioBlock, StudioCalibrationDialog, StudioContext, StudioExportDialog, StudioTable,
    StudioTick, StudioTimeline, StudioTransport, StudioWindow, studio_table, studio_timeline,
};
use slint::ComponentHandle;

/// 程式名稱（核心 `brand`；官方建置才是正式名稱，docs/design/branding.md）。
fn title() -> String {
    karastella_core::brand::title(
        karastella_core::brand::App::Studio,
        crate::codes::language(),
    )
}
/// 「做完再接著做」的接續（design/tablet-adaptation §9 A-3）。
type Then<T> = Box<dyn FnOnce(T)>;
/// 介面狀態裡主視窗版面（兩條分隔線）的鍵；不動 Qt 版的鍵。
const MAIN_KEY: &str = "studio_slint_main";
// 作業系統分開記「開啟」對話框的位置（和 Qt 版同一個 id：apps/karastella_studio/document.py 的 OPEN_GUID）
const OPEN_GUID: u128 = 0x6B6F746F_6E6F_6861_0003_000000000001;
// 「匯出歌詞」的瀏覽（Qt 版 EXPORT_GUID）
const EXPORT_GUID: u128 = 0x6B6F746F_6E6F_6861_0006_000000000001;
// 「另存專案」對話框（Qt 版 SAVE_GUID）
const SAVE_GUID: u128 = 0x6B6F746F_6E6F_6861_0004_000000000001;
// 慣例 Profile 的匯出、匯入（Qt 版 profiles.py 的 EXPORT_GUID）
const PROFILE_GUID: u128 = 0x6B6F746F_6E6F_6861_0008_000000000001;
/// 我的讀音表的匯入、匯出對話框（Qt 版 reading_table.py 的 EXPORT_GUID）
const READINGS_GUID: u128 = 0x6B6F746F_6E6F_6861_0008_000000000002;
/// 歌詞檔的篩選：內建的，後面接外掛格式的副檔名。
fn lyric_patterns() -> Vec<String> {
    LYRIC_PATTERNS
        .iter()
        .map(|p| (*p).to_string())
        .chain(
            crate::ext::read_extensions()
                .into_iter()
                .map(|e| format!("*.{e}")),
        )
        .collect()
}
const LYRIC_PATTERNS: [&str; 7] = [
    "*.lrc", "*.kra", "*.txt", "*.srt", "*.vtt", "*.ass", "*.ssa",
];
/// 專案檔的副檔名（核心 project::EXTENSION；改名前的 .ktnproj 照樣能開，docs/design/branding.md §3）。
const PROJECT_PATTERNS: [&str; 2] = ["*.kstproj", "*.ktnproj"];

/// Studio 的主程式（桌面的 `studio.exe` 只呼叫這裡；design/tablet-adaptation §9 A-1：之後 Android 也從這裡開）。
pub fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            default(info);
            if !crate::shell::has_stderr() {
                crate::shell::error_box(&title(), &crate::fatal_text(true, &info.to_string()));
            }
        }));
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            #[cfg(windows)]
            if !crate::shell::has_stderr() {
                crate::shell::error_box(&title(), &crate::fatal_text(false, &e.to_string()));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

struct Doc {
    session: Option<karastella_core::edit::session::Session>,
    /// 目前的檔（開的或存的）
    path: Option<PathBuf>,
    /// 不在工作目錄裡：標題寫「（唯讀）」，存檔時改存進工作目錄（studio-ui §1.7）
    outside: bool,
    /// 換一份文件就加一。照修訂號決定要不要重填的地方連它一起比：剛開的文件修訂號都是 0，只比修訂號會留著上一份的內容
    serial: u64,
}

thread_local! {
    /// 執行中換過的工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：換過之後 [`workdir_of`] 一律回它，不再看啟動時的設定快照
    /// （存檔、另存、自動存檔、匯出、開檔都經 `workdir_of`）。
    static WORKDIR_NOW: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// 工作目錄（`[general] workdir`；Qt 版和 Studio 共用的設定）。執行中換過的話是換過的那一個。
fn workdir_of(layer: Option<&karastella_core::settings::Layer>) -> Option<PathBuf> {
    if let Some(w) = WORKDIR_NOW.with(|c| c.borrow().clone()) {
        return Some(w);
    }
    match layer.and_then(|l| l.get(&["general", "workdir"])) {
        Some(karastella_core::settings::Value::Str(w)) if !w.is_empty() => Some(PathBuf::from(w)),
        _ => app_folder(),
    }
}

/// Android：沒有設定工作目錄時用 App 資料夾的 `saved/`（PV-316；和播放器存檔同一個），第一次用到時建。
/// 桌面沒有預設，第一次啟動時問。
pub(crate) fn app_folder() -> Option<PathBuf> {
    use karastella_core::sandbox::{APP_SAVED, Policy, Sandbox};
    static SAVED: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    if !cfg!(target_os = "android") {
        return None;
    }
    SAVED
        .get_or_init(|| {
            let app = std::env::current_dir().ok()?;
            let saved = app.join(APP_SAVED);
            let made =
                Sandbox::open(&app, &Policy::default()).and_then(|sb| sb.create_dir_all(&saved));
            if let Err(e) = made {
                eprintln!("App 資料夾的 {APP_SAVED}/ 建不出來：{}", e.code);
            }
            Some(saved)
        })
        .clone()
}

fn tdoc(s: &str) -> String {
    crate::tc("Document", "", s)
}

/// 第一次啟動：為什麼要有工作目錄、要不要現在選。Android 的 App 有自己的資料夾，不問。
#[cfg(not(target_os = "android"))]
fn ask_first_workdir(choose: Rc<dyn Fn()>) {
    let tw =
        |s: &str| karastella_core::brand::substitute(&crate::tc("Workdir", "", s)).into_owned();
    let text = format!(
        "{}\n\n{}",
        tw(
            "{app} 只會將您的檔案（歌詞、專案、匯出、自動存檔、記錄檔）寫入工作目錄，其他位置一律唯讀。"
        ),
        tw(
            "建議在文件資料夾中建立「{app}」資料夾。若選擇「稍後」，存檔與匯出等需要寫入檔案的功能將暫時停用；日後可從「檔案 ▸ 工作目錄 ▸ 變更…」設定。"
        ),
    );
    crate::shell::on_screen(
        crate::shell::Kind::Info,
        &tw("選擇工作目錄"),
        &text,
        &[tw("稍後(&L)"), tw("選擇…(&C)")],
        1,
        1,
        false,
        move |i| {
            if i == 1 {
                choose();
            }
        },
    );
}
#[cfg(target_os = "android")]
fn ask_first_workdir(_choose: Rc<dyn Fn()>) {}

/// 原始碼模式中（studio_source.rs）。
fn in_source(ui: &slint::Weak<StudioWindow>) -> bool {
    ui.upgrade().is_some_and(|ui| ui.get_source_mode())
}

/// 原始碼模式中不能用的指令：狀態列說明。
fn source_locked_text() -> String {
    crate::tc(
        "TapTablet",
        "",
        "原始碼模式中無法使用這個指令；請先切回歌詞表（Ctrl+/）。",
    )
}

/// 主軌每一行的識別碼（文字面板的預覽跳至位置用）。
fn main_lines(s: &karastella_core::edit::session::Session) -> Vec<karastella_core::ir::Id> {
    s.document()
        .main_track()
        .map(|t| t.lines.iter().map(|l| l.id).collect())
        .unwrap_or_default()
}

/// 選資料夾：（一開始顯示的資料夾, 選完再接著做）。
type PickFolder = Rc<dyn Fn(Option<PathBuf>, Box<dyn FnOnce(Option<PathBuf>)>)>;

/// 「檔案 ▸ 工作目錄 ▸ 變更…」選資料夾那一段（Qt 版 `karastella_qt/workdir.py` 的 `choose`）：選 → 檢查 → 磁碟根目錄、家目錄、
/// 系統資料夾再確認一次 → 不能用的說原因、從那裡再選一次 → 記進設定檔（`[general] workdir`）。取消就停。
/// `testing`：訊息只印出來、不跳框（要再確認的當作不用）。
fn choose_workdir(
    cd: Rc<karastella_core::sandbox::ConfigDir>,
    folder: Option<PathBuf>,
    pick: PickFolder,
    testing: bool,
    done: Rc<dyn Fn(PathBuf)>,
) {
    let p2 = pick.clone();
    pick(
        folder,
        Box::new(move |picked| {
            let Some(path) = picked else {
                println!("工作目錄：沒有變更");
                return;
            };
            let tw = |s: &str| crate::tc("Workdir", "", s);
            let again = {
                let (cd, pick, done) = (cd.clone(), p2.clone(), done.clone());
                move |p: PathBuf| choose_workdir(cd, Some(p), pick, testing, done)
            };
            let finish = {
                let (cd, done, again) = (cd.clone(), done.clone(), again.clone());
                move |code: &str, path: PathBuf| {
                    if code != "ok" {
                        println!("工作目錄：不能用 {}（{code}）", path.display());
                        if !testing {
                            crate::shell::warning_box(
                                &tw("無法使用這個資料夾"),
                                &crate::workdir_check::reason_text(code),
                            );
                        }
                        // Android 的選資料夾是系統的另一個畫面，會蓋住說明：只說原因，不自動再開一次
                        if !cfg!(target_os = "android") {
                            again(path);
                        }
                        return;
                    }
                    let old = workdir_of(Some(&karastella_core::settings::store::load(&cd).layer));
                    let (cd, done, new) = (cd.clone(), done.clone(), path.clone());
                    let save = move || {
                        let ch = karastella_core::settings::edit::Change::set(
                            &["general", "workdir"],
                            karastella_core::settings::Value::Str(
                                path.to_string_lossy().into_owned(),
                            ),
                        );
                        if let Err(e) = karastella_core::settings::store::save(&cd, &[ch]) {
                            let text = tw("無法儲存設定：工作目錄未變更。（{0}）")
                                .replace("{0}", &e.diagnostic().code);
                            println!("工作目錄：{text}");
                            if !testing {
                                crate::shell::warning_box(&tw("無法使用這個資料夾"), &text);
                            }
                            return;
                        }
                        WORKDIR_NOW.with(|c| *c.borrow_mut() = Some(path.clone()));
                        println!("工作目錄：變更為 {}", path.display());
                        done(path);
                    };
                    // 換到別的位置：先列出目前與新的、連帶影響（dialogs §3；第一次選時不問）
                    match old.filter(|o| *o != new && !testing) {
                        Some(old) => crate::shell::must_confirm_then(
                            &tw("變更工作目錄"),
                            &crate::workdir_check::change_text(&old, &new),
                            &tw("變更(&C)"),
                            move |yes| {
                                if yes {
                                    save();
                                } else {
                                    println!("工作目錄：沒有變更");
                                }
                            },
                        ),
                        None => save(),
                    }
                }
            };
            let code = crate::workdir_check::check_workdir_with(&cd, &path, false);
            if code != "needs_confirm" {
                finish(code, path);
                return;
            }
            if testing {
                println!("工作目錄：{} 要再確認（測試當作不用）", path.display());
                again(path);
                return;
            }
            let text = tw(
                "「{0}」是磁碟根目錄、家目錄或系統資料夾。歌詞、專案與匯出的檔案都將寫入此處，範圍過大。確定要使用嗎？",
            )
            .replace("{0}", &path.to_string_lossy());
            let cd = cd.clone();
            let act = tw("使用這個資料夾(&U)");
            crate::shell::confirm_then(&tw("確認工作目錄"), &text, &act, move |yes| {
                if yes {
                    let code = crate::workdir_check::check_workdir_with(&cd, &path, true);
                    finish(code, path);
                } else {
                    again(path);
                }
            });
        }),
    );
}

/// 測試用（`statusbar`）：印出狀態列右邊的固定欄位。
/// 選項「編輯」頁的歌詞表字型、基準字級、密度（`[editor] table_font`、`table_font_size`、`table_density`；
/// studio-ergonomics §3、Qt 版 lyrics_table.set_base_font／set_density）套到歌詞表。開 Studio 時與選項改了時各一次。
fn apply_table_look(ui: &StudioWindow, layer: Option<&karastella_core::settings::Layer>) {
    use karastella_core::settings::Value;
    let get = |k: &str| layer.and_then(|l| l.get(&["editor", k]));
    let font = match get("table_font") {
        Some(Value::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let point = match get("table_font_size") {
        Some(Value::Int(n)) => Some(*n as f32),
        _ => None,
    };
    let density = match get("table_density") {
        Some(Value::Str(s)) => studio_table::Density::parse(s),
        _ => studio_table::Density::Standard,
    };
    studio_table::set_table_look(point, density);
    let (row, pad, gap) = density.deltas();
    let g = ui.global::<StudioTable>();
    g.set_font_family(font.into());
    g.set_row_delta(row);
    g.set_pad_delta(pad);
    g.set_gap_delta(gap);
    g.set_text_scale(studio_table::effective_scale());
}

/// 測試用：印出提示列的字與按鈕。
fn print_prompt(ui: &StudioWindow) {
    use slint::Model;
    println!(
        "測試：提示列「{}」按鈕 {:?} ID {:?}",
        ui.get_prompt(),
        ui.get_prompt_labels().iter().collect::<Vec<_>>(),
        ui.get_prompt_ids().iter().collect::<Vec<_>>()
    );
}

/// 測試用：印出狀態列右邊的固定欄位。
fn print_statusbar(ui: &StudioWindow) {
    println!(
        "測試：狀態列 檔名「{}」｜工作目錄「{}」｜輸出「{}」｜裝置「{}」｜診斷「{}」｜顯示 {:?}",
        ui.get_status_project(),
        ui.get_status_workdir(),
        ui.get_output_text(),
        ui.get_status_device(),
        ui.get_validation_count(),
        {
            use slint::Model;
            ui.get_status_show().iter().collect::<Vec<bool>>()
        }
    );
}

/// 這個輸出裝置的校正量（毫秒）：這次在「延遲校正」套用的優先，再查設定（`[audio] calibration`）；沒有時 None。
fn calibration_ms(
    layer: Option<&karastella_core::settings::Layer>,
    fresh: Option<&(String, f64)>,
    device: &str,
) -> Option<f64> {
    fresh
        .filter(|(d, _)| d == device)
        .map(|x| x.1)
        .or_else(|| studio_audio::stored_calibration(layer, device))
}

/// 狀態列「取消」載入辭典的識別（不是指令）。
const DICTIONARY_CANCEL: &str = "dictionary.cancel";

/// 狀態列的訊息 `text` 旁邊附一個可以按的字（`id`＝按下去要做的指令）；訊息換掉就不見。
fn set_status_link(ui: &StudioWindow, text: &str, label: &str, id: &str) {
    ui.set_status_link_for(text.into());
    ui.set_status_link(label.into());
    ui.set_status_link_id(id.into());
}

/// 尚未校正輸出裝置的提示寫在 `text` 裡時，旁邊附「延遲校正…」（tap-flow §2.6）。
fn link_calibration(ui: &StudioWindow, text: &str) {
    let hint = crate::tc(
        "Tapping",
        "",
        "尚未校正此輸出裝置，打點可能有固定偏差（播放 ▸ 延遲校正…）。",
    );
    if text.ends_with(&hint) {
        let label = crate::plain(&crate::tc("Menu", "play.calibrate", "延遲校正…(&K)"));
        set_status_link(ui, text, &label, "play.calibrate");
    }
}

/// 視窗標題（Qt 版 `Document._show`）：沒開檔時是程式名；有未存變更時檔名後面加「●」；只能檢視的加「（唯讀）」。
fn title_of(doc: &Doc) -> String {
    let (Some(s), Some(p)) = (doc.session.as_ref(), doc.path.as_ref()) else {
        return title();
    };
    let mut name = karastella_view::idle::file_label(p);
    if s.dirty() {
        name.push_str(" ●");
    }
    if doc.outside || s.read_only().is_some() {
        name = crate::tf("Document", "{0}（唯讀）", &[&name]);
    }
    crate::tf("Document", "{0} — {1}", &[&name, &title()])
}

/// 用手指選範圍時，歌詞表下面那一列寫什麼（`StudioTable.pick` 的 1～3）；`None`＝不用選了（沒有選取、或選取變回一個單位）。
fn pick_text(s: &karastella_core::edit::session::Session, pick: i32) -> Option<String> {
    use karastella_core::edit::selection::Station;
    let at = s.selection();
    let (t, l) = at.line?;
    match pick {
        1 => {
            let track = s.document().tracks.iter().find(|x| x.id == t)?;
            let n = track.lines.iter().position(|x| x.id == l)?;
            let line = (n + 1).to_string();
            let word = match at.station {
                Station::Unit(k) => track.lines[n].words.get(k).map(|w| w.text.clone()),
                _ => None,
            };
            Some(match word {
                Some(w) => crate::tf(
                    "Table",
                    "起點：第 {0} 行「{1}」。請點選終點。",
                    &[&line, &w],
                ),
                None => crate::tf("Table", "起點：第 {0} 行。請點選終點。", &[&line]),
            })
        }
        3 => Some(crate::tf("Table", "請點下一段的起點。", &[])),
        _ => {
            let spans = match s.segment_spans() {
                Some((_, v)) => v,
                None => vec![s.range_lines()?.1],
            };
            let units: usize = spans
                .iter()
                .flatten()
                .filter_map(|(_, u)| u.map(|(a, b)| b - a + 1))
                .sum();
            let units = units.to_string();
            Some(if spans.len() > 1 {
                let n = spans.len().to_string();
                crate::tf("Table", "已選 {0} 段，共 {1} 個單位", &[&n, &units])
            } else {
                crate::tf("Table", "已選 {0} 個單位", &[&units])
            })
        }
    }
}

/// 換了工作目錄：目前的檔不在新位置就是唯讀（存檔時改存進新位置），標題跟著改（Qt 版 `Document.workdir_changed`）。
fn workdir_changed(ui: &StudioWindow, doc: &RefCell<Doc>, workdir: Option<&Path>) {
    {
        let mut d = doc.borrow_mut();
        d.outside = d
            .path
            .as_deref()
            .is_some_and(|p| workdir.is_none_or(|w| !inside(p, w)));
    }
    ui.set_window_title(title_of(&doc.borrow()).into());
}

/// 寫好一個檔之後（記進最近開啟；回要在狀態列說的事）。
type Wrote = Box<dyn Fn(&Path) -> Option<String>>;

/// 存成專案檔（Qt 版 `_save_to`）：只能檢視的不存、會丟的欄位先問、沒有工作目錄不存；經工作目錄的沙箱寫（先寫暫存檔再改名取代）。
/// 檢查與取內容在畫面執行緒（很快）；讀要嵌入的音檔、組檔、寫檔都在背景：打點中不擋打點鍵（tap-flow §1.2），
/// 音檔很大時也不卡畫面（gui-style §5.1）。
struct Saver {
    ui: slint::Weak<StudioWindow>,
    doc: Rc<RefCell<Doc>>,
    workdir: Box<dyn Fn() -> Option<PathBuf>>,
    config_dir: Option<PathBuf>,
    /// 這份文件的工作階段 id：寫的時候換了文件就不同
    session_id: Box<dyn Fn() -> String>,
    /// 存好了：這個工作階段的自動存檔不需要了
    saved: Box<dyn Fn()>,
    /// 寫好了哪個檔（進「最近開啟」）；存不進清單時回要寫在狀態列的話
    wrote: Wrote,
    busy: Cell<bool>,
    /// 寫的時候又按了存檔：寫完接著再存一次（只留最後一次）
    again: RefCell<Option<(PathBuf, Then<bool>)>>,
    /// 等存完才做的事（[`Saver::when_idle`]）
    waiting: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Saver {
    /// 存到 `path`。`then`：有沒有存成；寫的時候又改了文件時算沒有——接著要做的事（關閉、開別的檔）不能丟掉那些改動。
    fn save(self: &Rc<Self>, path: &Path, then: Then<bool>) {
        if self.busy.get() {
            let old = self.again.borrow_mut().replace((path.to_path_buf(), then));
            if let Some((_, old)) = old {
                old(false);
            }
            return;
        }
        let Some(workdir) = self.allowed() else {
            then(false);
            return;
        };
        self.busy.set(true);
        // 要嵌入、還沒讀進來的音檔
        let need = {
            let d = self.doc.borrow();
            d.session.as_ref().and_then(|s| {
                let a = s
                    .audio()
                    .filter(|_| s.embed_wanted() && s.embedded_audio().is_none())?;
                Some((
                    s.embed_pending(d.path.as_deref()),
                    a.sha256.clone(),
                    a.file_name().unwrap_or_default(),
                ))
            })
        };
        let (me, path) = (self.clone(), path.to_path_buf());
        let id = (self.session_id)();
        let Some((places, want, name)) = need else {
            me.write(path, workdir, then);
            return;
        };
        crate::later::run_then(
            move || {
                karastella_core::project::audio::read_to_embed(
                    &places,
                    want.as_deref(),
                    studio_audio::MAX_FILE_BYTES,
                )
            },
            self.saying("正在讀取音檔…"),
            move |got| {
                // 讀的時候換成別的文件了：這一次不存
                if (me.session_id)() != id {
                    me.done(false, then);
                    return;
                }
                let ok = got.is_some_and(|(file, bytes, sha)| {
                    let mut d = me.doc.borrow_mut();
                    d.session
                        .as_mut()
                        .is_some_and(|s| s.embed_known(file, bytes, &sha))
                });
                if !ok {
                    let text = crate::tf(
                        "Document",
                        "無法讀取音檔「{0}」，因此無法嵌入專案。要改存成不含音訊的專案嗎？",
                        &[&name],
                    );
                    if !crate::shell::confirm(&tdoc("儲存專案"), &text, &tdoc("不含音訊儲存(&S)"))
                    {
                        me.done(false, then);
                        return;
                    }
                    if let Some(s) = me.doc.borrow_mut().session.as_mut() {
                        s.set_embed_wanted(false);
                    }
                }
                me.write(path, workdir, then);
            },
        );
    }

    /// 正在存的話等存完才做 `f`：剛按了儲存就關閉、開別的檔時，不該再問要不要儲存。沒有在存就當場做。
    fn when_idle(&self, f: impl FnOnce() + 'static) {
        if self.busy.get() {
            self.waiting.borrow_mut().push(Box::new(f));
        } else {
            f();
        }
    }

    /// 能不能存；可以時回工作目錄。
    fn allowed(&self) -> Option<PathBuf> {
        use crate::shell::{confirm, info_box};
        let (why, lost) = {
            let d = self.doc.borrow();
            let s = d.session.as_ref()?;
            let lost: usize = s.would_drop().iter().map(|(_, f)| f.len()).sum();
            (s.read_only(), lost)
        };
        if let Some(why) = why {
            let text = match why {
                karastella_core::project::ReadOnly::Newer => {
                    tdoc("此專案由較新版本的 {app} 儲存，目前版本僅供檢視，無法儲存。")
                }
                karastella_core::project::ReadOnly::Structure => tdoc(
                    "此專案的內容有結構上的問題（詳細資料請參閱記錄檔），目前僅供檢視，無法儲存。",
                ),
            };
            info_box(&tdoc("只能檢視"), &text);
            return None;
        }
        if lost > 0 {
            let text = tdoc("這個專案包含較新版本寫入的資料，其中 %n 個欄位位於您修改過的部分，儲存時將會捨棄。要繼續嗎？")
                .replace("%n", &lost.to_string());
            if !confirm(&tdoc("儲存專案"), &text, &tdoc("儲存(&S)")) {
                return None;
            }
        }
        let workdir = (self.workdir)();
        if workdir.is_none() {
            ask_workdir(&self.ui);
        }
        workdir
    }

    /// 還沒好時寫在狀態列的字。
    fn saying(&self, text: &str) -> impl FnOnce() + 'static {
        let (w, t) = (self.ui.clone(), tdoc(text));
        move || {
            if let Some(ui) = w.upgrade() {
                ui.set_status(t.into());
            }
        }
    }

    fn write(self: &Rc<Self>, path: PathBuf, workdir: PathBuf, then: Then<bool>) {
        let taken = {
            let d = self.doc.borrow();
            d.session
                .as_ref()
                .map(|s| (s.project_snapshot(None), s.revision()))
        };
        let Some((project, revision)) = taken else {
            self.done(false, then);
            return;
        };
        let id = (self.session_id)();
        let (dest, config_dir) = (path.clone(), self.config_dir.clone());
        let me = self.clone();
        crate::later::run_then(
            move || -> Result<bool, String> {
                let limits = karastella_core::project::Limits::current();
                let bytes = project.write_to(&limits, Some(&dest))?;
                let policy = karastella_core::sandbox::Policy {
                    config_dir,
                    broad_confirmed: true,
                    ..karastella_core::sandbox::Policy::default()
                };
                karastella_core::sandbox::Sandbox::open(&workdir, &policy)
                    .and_then(|sb| sb.write_atomic(&dest, &bytes))
                    .map(|n| n.replaced_link)
                    .map_err(|e| format!("{}：{e}", e.code))
            },
            self.saying("正在儲存專案…"),
            move |r| me.written(r, &path, revision, &id, then),
        );
    }

    fn written(
        self: &Rc<Self>,
        r: Result<bool, String>,
        path: &Path,
        revision: u64,
        id: &str,
        then: Then<bool>,
    ) {
        let was_link = match r {
            Ok(x) => x,
            Err(e) => {
                println!("存檔失敗：{}：{e}", path.display());
                crate::shell::warning_box(&tdoc("無法儲存"), &format!("{e}\n{}", path.display()));
                self.done(false, then);
                return;
            }
        };
        println!("儲存：{}", path.display());
        // 還是同一份文件、寫的時候沒有再改：沒有未存變更了
        let same = (self.session_id)() == id;
        let clean = same && {
            let mut d = self.doc.borrow_mut();
            d.path = Some(path.to_path_buf());
            // 專案一定存在工作目錄裡
            d.outside = false;
            d.session.as_mut().is_some_and(|s| {
                let clean = s.revision() == revision;
                if clean {
                    s.mark_saved();
                }
                clean
            })
        };
        if clean {
            (self.saved)();
        }
        if let Some(ui) = self.ui.upgrade() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            ui.set_window_title(title_of(&self.doc.borrow()).into());
            let note = (self.wrote)(path);
            let mut text = note.unwrap_or_else(|| crate::tf("Document", "已儲存：{0}", &[&name]));
            if was_link {
                // 連結指到的檔不動，這裡變成一般檔案（sandbox-paths §3.2）
                text += &tdoc("（原本是連結，儲存後改為一般檔案）");
            }
            ui.set_status(text.into());
        }
        self.done(clean, then);
    }

    fn done(self: &Rc<Self>, ok: bool, then: Then<bool>) {
        self.busy.set(false);
        then(ok);
        let again = self.again.borrow_mut().take();
        if let Some((path, then)) = again {
            self.save(&path, then);
        }
        // 上面又開始存的話，等那一次存完
        while !self.busy.get() {
            let next = {
                let mut w = self.waiting.borrow_mut();
                (!w.is_empty()).then(|| w.remove(0))
            };
            let Some(f) = next else { break };
            f();
        }
    }
}

/// 匯出對話框的「格式細節」展開著（介面狀態的鍵）。
const EXPORT_DETAILS: &str = "studio.export_details";

/// 介面狀態裡的一個開關（沒有設定資料夾、沒記過＝false）。
fn ui_flag(cfg: Option<&karastella_core::sandbox::ConfigDir>, key: &str) -> bool {
    cfg.is_some_and(|d| {
        karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
            .state
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    })
}

/// 記住一個開關；存不進去只印出來（下次照預設）。
fn set_ui_flag(cfg: Option<&karastella_core::sandbox::ConfigDir>, key: &str, on: bool) {
    let Some(d) = cfg else { return };
    let mut st =
        karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now()).state;
    st.insert(key.into(), serde_json::Value::Bool(on));
    if let Err(e) = karastella_core::settings::files::save_ui_state(d, &st) {
        eprintln!("介面狀態存不進去：{}", e.diagnostic().code);
    }
}

/// 跟隨播放頭的三種（指令、Qt 版 Timeline 情境的名字）。
const FOLLOW: [(&str, &str); 3] = [
    ("view.timeline.follow.page", "翻頁"),
    ("view.timeline.follow.center", "置中"),
    ("view.timeline.follow.off", "不跟隨"),
];

/// 右欄的分頁（屬性、讀音、翻譯、驗證；名字照「檢視 ▸ 面板」的選單文字）。
const SIDE_TABS: [&str; 4] = [
    "view.panel.properties",
    "view.panel.reading",
    "view.panel.translation",
    "view.panel.validation",
];

/// 拿掉助記符「(&X)」（中日韓的寫法）與「&」。
fn plain_label(s: &str) -> String {
    let mut out = String::new();
    let mut it = crate::drop_lead(s).chars().peekable();
    while let Some(c) = it.next() {
        if c == '(' && it.peek() == Some(&'&') {
            let rest: String = it.clone().take(3).collect();
            if rest.len() == 3 && rest.ends_with(')') {
                it.nth(2);
                continue;
            }
        }
        if c == '&' {
            continue;
        }
        out.push(c);
    }
    out
}

/// 打點對象的指令（順序同 `tapping::TARGETS`：行頭、逐字、讀音行、假名）。
const TARGET_IDS: [&str; 4] = [
    "tag.target.line",
    "tag.target.word",
    "tag.target.reading",
    "tag.target.kana",
];

fn ttr(s: &str) -> String {
    crate::tc("Transport", "", s)
}

/// 載入的結果（背景執行緒放進來、主執行緒的計時器拿走）。
type LoadSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<studio_audio::Loaded, studio_audio::LoadError>>>>;
/// 正在載入：（工作, 結果的箱子, 是不是開專案時自動找的〔記的雜湊〕, 檔名, 路徑）
type Loading = (
    std::sync::Arc<studio_audio::Job>,
    LoadSlot,
    Option<Option<String>>,
    String,
    PathBuf,
);

/// 在背景開的是什麼。
enum ToOpen {
    File(PathBuf),
    /// 從自動存檔復原（dialogs §3.2）
    Recover(Box<crate::studio_recovery::Entry>),
}

/// 載不進來的音檔：時間軸寫原因，「重試」照原本的方式再載一次。
struct Broken {
    path: PathBuf,
    expect: Option<Option<String>>,
    why: String,
}

/// 播放時歌詞表跟著的位置與目前標出的那一列。
#[derive(Default)]
struct Follow {
    /// 主歌詞每一列的（列號, 行頭, 從表頂端算起的位置, 高）
    points: Vec<(usize, i64, f32, f32)>,
    current: Option<usize>,
    /// 每一列在哪裡（選取用）與選到的那一列
    places: Vec<studio_table::RowPlace>,
    selected: Option<usize>,
    /// 狀態列寫過哪一列的記號與問題（方向鍵在同一列裡移動時不重說）
    told: Option<usize>,
}

/// 音檔的狀態（Qt 版 transport.py 的 state）。
#[derive(Default)]
struct Audio {
    transport: Option<studio_audio::Transport>,
    /// 時間軸的波形
    peaks: Option<std::sync::Arc<karastella_audio::peaks::Peaks>>,
    loading: Option<Loading>,
    /// 遺失、無法播放（開不了輸出裝置）時的檔名
    missing: Option<String>,
    failed: Option<String>,
    /// 載不進來（解不開、太大…）
    broken: Option<Broken>,
    was_playing: bool,
    /// 播放選取範圍：播到這裡就停（毫秒；Qt 版 transport.py 的 _stop_at；跳轉、暫停就清掉）
    stop_at: Option<f64>,
    /// 「播放 ▸ 混入點擊音」勾著（Qt 版 transport.py 的 clicks）
    click_on: bool,
    /// 換過音檔或文件就加一（點擊音照它與文件的版本重算）
    epoch: u64,
    /// 已經交給播放器的點擊音照的（文件版本, epoch）；None＝沒有點擊音
    clicks_at: Option<(u64, u64)>,
    /// 設定裡選的輸出裝置（`[audio] output_device`；None＝系統預設）
    device: Option<String>,
    /// 目前這一首（載進來時轉好的取樣, 長度）：換裝置一律從這一份轉，裝置開不了之後換一個也用得到
    sound: Option<(karastella_audio::Pcm, u64)>,
}

/// 還不能播放的原因（載入中、遺失、載不進來、開不了輸出、還沒載入；Qt 版 `_need`）。
fn why_silent(a: &Audio) -> String {
    if a.loading.is_some() {
        ttr("音訊還在載入中。")
    } else if a.missing.is_some() {
        ttr("音檔遺失：請使用「檔案 ▸ 重新定位音訊…」重新指定。")
    } else if let Some(b) = &a.broken {
        b.why.clone()
    } else if a.failed.is_some() {
        ttr("無法開啟輸出裝置，因此無法播放。")
    } else {
        ttr("尚未載入音訊：用「檔案 ▸ 載入音訊…」（Ctrl+Shift+O）。")
    }
}

/// 時間軸的狀態：看得到的範圍、跟隨播放頭、上次畫的鍵（範圍、寬、文件版本、選取的行、有沒有波形）。
#[derive(Default)]
struct Timeline {
    view: studio_timeline::View,
    follow: bool,
    /// 跟隨的方式是「置中」（否則翻頁）
    center: bool,
    /// 播放中自己捲過（滾輪、捲動指令、中鍵拖曳）：跟隨先停一下（[`studio_timeline::FOLLOW_IDLE`]）
    scrolled: Option<std::time::Instant>,
    /// 縮放碰到的上下限（狀態列只說一次；`Some(true)`＝已經放到最大）
    limit: Option<bool>,
    /// 波形的高度放大幾倍（Alt＋滾輪；0＝還沒調過，照 1 倍；只改顯示、不記住）
    wave_gain: f64,
    /// 畫出來的方塊點下去選到的（和 StudioTimeline.blocks 同一個順序）
    hits: Vec<(
        karastella_core::ir::Id,
        karastella_core::ir::Id,
        Option<usize>,
    )>,
    /// 畫出來的方塊的（開始, 結束）毫秒（拖曳從這裡起算）
    spans: Vec<(i64, i64)>,
    /// 右緣是這個單位自己的結束（行中的停頓）：拖它改單位的結束，不是行尾
    unit_ends: Vec<bool>,
    /// 讀音列的方塊：照全假名打點的第幾站（其他方塊 None）
    kana: Vec<Option<usize>>,
    /// 「檢視 ▸ 時間軸 ▸ 軌道 ▸」同時歌詞、翻譯、讀音（一開始照 `[editor] track_lanes`；切換不寫回設定，同 Qt 版）
    show: studio_timeline::Lanes,
    /// 「檢視 ▸ 時間軸 ▸ 吸附 ▸ 波形零交越」（一開始照 `[editor] snap_zero_crossing`；切換不寫回設定，同 Qt 版）
    snap_zero: bool,
    /// 列名欄每一列的（軌角色, 軌）（讀音列 None；右鍵 S24 用）
    lanes: Vec<Option<(karastella_core::ir::TrackRole, karastella_core::ir::Id)>>,
    /// 拖曳中：（軌, 行, 站, 起算的毫秒, 現在拖到的毫秒）；拖曳中不翻頁、不重建方塊
    drag: Option<(
        karastella_core::ir::Id,
        karastella_core::ir::Id,
        karastella_core::edit::selection::Station,
        f64,
        f64,
    )>,
    /// 拖的是單位自己的結束（`drag` 的站是那個單位）
    drag_unit_end: bool,
    #[allow(clippy::type_complexity)]
    drawn: Option<(
        (u64, u64),
        u64,
        u64,
        u64,
        Option<(karastella_core::ir::Id, karastella_core::ir::Id)>,
        String,
        bool,
        u64,
    )>,
}

fn texp(s: &str) -> String {
    crate::tc("Export", "", s)
}

/// 把一份新的清單放進畫面的清單：同一格有變才換，畫面上的元件留著（一直在動的畫面不必整份重建；中鍵拖曳方塊時也不會斷掉）。
fn put_rows<T: Clone + PartialEq + 'static>(
    now: &slint::ModelRc<T>,
    new: Vec<T>,
    set: impl FnOnce(slint::ModelRc<T>),
) {
    use slint::Model;
    let Some(m) = now.as_any().downcast_ref::<slint::VecModel<T>>() else {
        set(slint::ModelRc::new(slint::VecModel::from(new)));
        return;
    };
    let old = m.row_count();
    for i in (new.len()..old).rev() {
        m.remove(i);
    }
    for (i, v) in new.into_iter().enumerate() {
        if i >= old {
            m.push(v);
        } else if m.row_data(i).as_ref() != Some(&v) {
            m.set_row_data(i, v);
        }
    }
}

/// 縮放之後：碰到上下限時狀態列說一次（`hit` 見 `View::set_mpp`）；`toast_x` 有值時在那裡浮出目前的顯示範圍，
/// 停 0.8 秒後淡出（studio-ergonomics §1；Qt 版 `ZoomToast`）。
fn after_zoom(
    ui: &StudioWindow,
    t: &mut Timeline,
    hit: Option<bool>,
    toast_x: Option<f32>,
    hide: &slint::Timer,
) {
    if let Some(closer) = hit.filter(|_| t.limit != hit) {
        ui.set_status(zoom_limit_text(closer).into());
    }
    t.limit = hit;
    let Some(x) = toast_x else { return };
    let width = f64::from(ui.get_timeline_width()).max(1.0);
    let text = studio_timeline::range_text(&t.view, width);
    show_toast(ui, &crate::tf("Timeline", "顯示 {0}", &[&text]), x, hide);
}

/// 時間軸上在游標旁浮出一句，0.8 秒後淡出。
fn show_toast(ui: &StudioWindow, text: &str, x: f32, hide: &slint::Timer) {
    let g = ui.global::<StudioTimeline>();
    g.set_toast(text.into());
    g.set_toast_x(x);
    g.set_toast_on(true);
    let w = ui.as_weak();
    hide.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(800),
        move || {
            if let Some(ui) = w.upgrade() {
                ui.global::<StudioTimeline>().set_toast_on(false);
            }
        },
    );
}

/// 時間軸放大、縮小到底時狀態列的字（Qt 版 `_hint_limit`）。
fn zoom_limit_text(closer: bool) -> String {
    crate::tc(
        "Timeline",
        "",
        if closer {
            "時間軸已經放到最大（1 秒佔滿整個寬）。"
        } else {
            "時間軸已經縮到整首。"
        },
    )
}

/// 一個設定鍵的值：這份專案的覆寫優先，沒有時照全域（Qt 版 `projsettings.effective`）。
fn effective_value(
    layer: Option<&karastella_core::settings::Layer>,
    s: &karastella_core::edit::session::Session,
    path: &[&str],
) -> Option<karastella_core::settings::Value> {
    s.project_layer()
        .get(path)
        .cloned()
        .or_else(|| layer.and_then(|l| l.get(path).cloned()))
}

/// 打點時自動補停留字元（space-pullback §7.1 P-2；`[timing] stall_autofill_*`，Qt 版 `tapping._stall`）：
/// `stall_autofill_write` 是 `tap` 時每蓋一下就補剛經過的那一段；`off`、`exit` 時不補（`exit` 在離開打點模式時列出來，`toggle_tap`）。
fn tap_autofill(
    layer: Option<&karastella_core::settings::Layer>,
    s: &karastella_core::edit::session::Session,
) -> Option<karastella_core::edit::session::StallOptions> {
    use karastella_core::settings::Value;
    let get = |k: &str| effective_value(layer, s, &["timing", k]);
    if !matches!(get("stall_autofill_write"), Some(Value::Str(m)) if m == "tap") {
        return None;
    }
    let d = karastella_core::edit::session::StallOptions::default();
    let b = |k: &str, dv: bool| match get(k) {
        Some(Value::Bool(x)) => x,
        _ => dv,
    };
    Some(karastella_core::edit::session::StallOptions {
        offset_ms: match get("stall_autofill_offset_ms") {
            Some(Value::Int(x)) => x,
            _ => d.offset_ms,
        },
        space: b("stall_autofill_include_space", d.space),
        symbol: b("stall_autofill_include_symbol", d.symbol),
        sokuon: b("stall_include_sokuon", d.sokuon),
    })
}

/// 全域設定疊上這份專案的覆寫（Qt 版 `settings_with`）。
/// 鍵盤快捷鍵的指派 → 選單：全域範圍的指令照第一組換上（指令面、打點鍵由各自的地方照設定讀；Qt 版 shortcuts.py 的 apply）。
fn apply_shortcuts(
    cmds: &crate::studio_menus::Commands,
    assign: &std::collections::BTreeMap<String, Vec<String>>,
) {
    use crate::studio_menus::{qt_keys, shortcuts_of};
    for (id, keys) in assign {
        if matches!(
            shortcuts_of(id),
            Some((crate::studio_menus::Scope::Global, _))
        ) {
            cmds.set_shortcut(id, keys.first().and_then(|k| qt_keys(k)));
        }
    }
}

/// 請桌面歌詞做的事（沒在執行就先啟動它）。
#[derive(Clone, Copy, Debug)]
enum LyricsDo<'a> {
    /// 叫出控制面板（「工具 ▸ 啟動桌面歌詞」）
    Panel,
    /// 開桌面歌詞設定到那一頁（None＝不指定頁）
    Settings(Option<&'a str>),
}

type DeliverLyrics = Rc<dyn Fn(LyricsDo<'_>)>;

/// 選項裡開桌面歌詞設定的按鈕：（按鈕的指令, 開到哪一頁）（Qt 版 options.py 的 `_open_lyrics`）。
const LYRICS_SETTINGS: [(&str, Option<&str>); 3] = [
    ("lyrics.settings", None),
    ("lyrics.settings.general", Some("general")),
    ("lyrics.settings.discovery", Some("discovery")),
];

/// 傳輸列按鈕的字與工具提示：名稱＋目前的快捷鍵（Qt 版 transport.py 的 `refresh_tips`：「停止（Shift+Space）」），倒退／前進寫
/// 目前的步距。改了快捷鍵、改了選項之後也叫一次。
fn transport_tips(
    ui: &StudioWindow,
    keys_now: &crate::studio_shortcuts::SurfaceKeys,
    layer: Option<&karastella_core::settings::Layer>,
) {
    use slint::Model;
    let assign = &keys_now.assign;
    let labels = ui.global::<StudioTransport>().get_labels();
    let step = format!(
        "{}",
        studio_audio::seek_step(layer, false, false, false) / 1000.0
    );
    for (i, src) in [(1, "−{0} 秒"), (4, "+{0} 秒")] {
        labels.set_row_data(i, crate::tf("Transport", src, &[&step]).into());
    }
    labels.set_row_data(
        5,
        crate::tf(
            "Transport",
            "速度（{0} 降一級、{1} 升一級）",
            &[
                &keys_now.first_key("play.speed.slower"),
                &keys_now.first_key("play.speed.faster"),
            ],
        )
        .into(),
    );
    // 順序同 StudioTransport.labels；速度的字本來就寫著快捷鍵、循環另外寫 A 與 B
    const IDS: [&str; 10] = [
        "play.home",
        "play.back",
        "play.toggle",
        "play.stop",
        "play.forward",
        "",
        "",
        "tag.tapMode",
        "",
        "play.volume.mute",
    ];
    let g = ui.global::<StudioTransport>();
    let tips: Vec<slint::SharedString> = g
        .get_labels()
        .iter()
        .zip(IDS)
        .map(|(label, id)| {
            let mut keys: Vec<String> = assign
                .get(id)
                .into_iter()
                .flatten()
                .map(|k| crate::studio_shortcuts::key_text(k))
                .collect();
            // 播放／暫停在歌詞表與時間軸上也可以按空白鍵
            if id == "play.toggle" {
                keys.push("Space".into());
            }
            if keys.is_empty() {
                label
            } else {
                crate::tf("Transport", "{0}（{1}）", &[&label, &keys.join(&ttr("、"))]).into()
            }
        })
        .collect();
    g.set_tips(slint::ModelRc::new(slint::VecModel::from(tips)));
    let quick = crate::studio_shortcuts::name_of(crate::studio_quick::ID);
    g.set_quick_tip(match keys_now.first_key(crate::studio_quick::ID) {
        k if k == "—" => quick.as_str().into(),
        k => crate::tf("Transport", "{0}（{1}）", &[&quick, &k]).into(),
    });
    g.set_quick_label(quick.into());
    // 打點區、打點鈕上寫的鍵（觸控裝置不寫；只設了一個鍵時兩塊都寫它）
    if !crate::window_stack::single() {
        let names = &keys_now.tap_names;
        let hint = |i: usize| {
            names
                .get(i)
                .or(names.first())
                .map(|k| crate::tf("Tapping", "鍵盤 {0}", &[k]).into())
                .unwrap_or_default()
        };
        g.set_pad_hints(slint::ModelRc::new(slint::VecModel::from(vec![
            names.join("／").into(),
            hint(0),
            hint(1),
        ])));
    }
}

fn settings_for(
    layer: Option<&karastella_core::settings::Layer>,
    s: &karastella_core::edit::session::Session,
) -> karastella_core::settings::Settings {
    let global = layer.cloned().unwrap_or_default();
    karastella_core::settings::Settings::resolve(&[&global, &s.project_layer()])
}

/// 縮放到每像素幾毫秒（縮放列的滑桿與顯示範圍；接著寫數字，不是選單的指令）
const ZOOM_TO: &str = "view.timeline.zoomTo:";
/// 提示列「從紀錄中移除」的 ID（不是選單的指令；studio-ui §1.7）
const PROMPT_FORGET: &str = "prompt.forgetRecord";
/// 提示列的「自動推測讀音…」「這首不用」（design/auto-reading §2.4；不是選單的指令）
const PROMPT_AUTO_RUN: &str = "prompt.autoReading";
const PROMPT_AUTO_SKIP: &str = "prompt.autoReadingSkip";
/// 開檔失敗時的「重試」「指定編碼…」「指定格式…」（歌詞表中央與提示列；dialogs §3「開檔失敗」）
const OPEN_RETRY: &str = "open.retry";
const OPEN_ENCODING: &str = "open.encoding";
const OPEN_FORMAT: &str = "open.format";

/// 「設定時間…」下面的提示（dialogs §7；Qt 版 `SetTimeDialog._check`）。
fn set_time_hint(n: karastella_core::edit::session::SetTimeNote) -> String {
    use karastella_core::edit::{selection::Station, session::Order};
    let te = |x: &str| crate::tc("Editing", "", x);
    let mut lines = Vec::new();
    match n.coupled {
        Some(Station::Head) => lines.push(te("套用時，行頭將一併改為此時間。")),
        Some(_) => lines.push(te("套用時，第一個單位將一併改為此時間。")),
        None => {}
    }
    if n.order != Order::Ok {
        lines.push(crate::tc("Tapping", "", "⚠ 比前一個時間早（或同值）。"));
    }
    lines.join("\n")
}

/// 打點游標所在的軌名（主軌時 None）。
fn tap_track(session: Option<&karastella_core::edit::session::Session>) -> Option<String> {
    let s = session?;
    let (t, l) = s.selection().line?;
    Some(studio_table::track_name(
        &s.row_view(s.row_of(t, l)?)?.label?,
    ))
}

/// 狀態列的打點狀態（tap-flow §7；Qt 版 tapping.py 的 `_show`）：不在主軌時寫是哪一條軌；最後是「這一行第幾站」
/// （照行頭打點時一行一站，不寫；PV-164）。
fn tap_state_text(
    state: studio_tap::State,
    session: Option<&karastella_core::edit::session::Session>,
) -> String {
    use karastella_core::edit::session::TapTarget;
    let tt = |x: &str| crate::tc("Tapping", "", x);
    let track = tap_track(session);
    let named = |plain: &str, with: &str| match &track {
        Some(n) => tt(with).replace("{0}", n),
        None => tt(plain),
    };
    let mut text = match state {
        studio_tap::State::Off => return String::new(),
        studio_tap::State::Suspended => {
            return crate::tc("TapTablet", "", "打點已擱置：按一下歌詞表即可繼續");
        }
        studio_tap::State::Live => named("打點中／輸入法已關閉", "打點中（〈{0}〉）／輸入法已關閉"),
        studio_tap::State::Standby => named(
            "打點模式：待命（未播放）／按 Space 開始（將預捲）；Shift＋打點鍵＝邊蓋邊切；5 或 Ctrl+Shift+T＝先打樁再蓋",
            "打點模式：待命（〈{0}〉；未播放）／按 Space 開始（將預捲）；Shift＋打點鍵＝邊蓋邊切；5 或 Ctrl+Shift+T＝先打樁再蓋",
        ),
    };
    if let Some(s) = session
        && s.tap().is_some_and(|t| t.target != TapTarget::Line)
        && let Some((at, all)) = s.tap_line_position()
    {
        text.push_str(
            &tt("／這一行第 {0}／{1} 站")
                .replace("{0}", &(at + 1).to_string())
                .replace("{1}", &all.to_string()),
        );
    }
    text
}

/// 換打點對象之後狀態列的字：換成「假名」時，先說有幾行假名對不上原文、只會蓋整行假名（PV-163；Qt 版 `warn_misaligned`）。
fn target_hint(s: &karastella_core::edit::session::Session) -> String {
    use karastella_core::edit::session::TapTarget;
    let n = match s.tap() {
        Some(t) if t.target == TapTarget::Kana => s.kana_misaligned().len(),
        _ => 0,
    };
    if n == 0 {
        return crate::tapping::hint_of(s);
    }
    crate::tf(
        "Tapping",
        "有 {0} 行假名與原文不一致：這些行只蓋整行假名（行號旁有警示圖示）",
        &[&n.to_string()],
    )
}

/// 「依假名編輯」的說明後面加的一句（Qt 版 kana_edit.py 的 `_misaligned_note`）。
fn with_misaligned(text: String, n: usize) -> String {
    if n == 0 {
        return text;
    }
    let note = crate::tf(
        "KanaEdit",
        "有 {0} 行假名與原文不一致（行號旁有警示圖示）。",
        &[&n.to_string()],
    );
    crate::tf("KanaEdit", "{0} {1}", &[&text, &note])
}

/// 時間軸縮放列的「跟隨：翻頁」：照目前勾的那一個。
fn follow_text(cmds: Option<&Rc<Commands>>) -> String {
    let name = cmds.and_then(|c| {
        FOLLOW
            .iter()
            .find(|(id, _)| c.is_checked(id))
            .map(|(_, n)| *n)
    });
    crate::tc("Timeline", "", "跟隨：{0}")
        .replace("{0}", &crate::tc("Timeline", "", name.unwrap_or("翻頁")))
}

/// 從自動存檔復原之後的提示（dialogs §3.2；Qt 版 document.py 的 `recover`）。
fn recovered_text(e: &crate::studio_recovery::Entry) -> String {
    use karastella_core::project::autosave::Origin;
    let when = crate::studio_recovery::saved_at_text(e);
    match &e.origin {
        Origin::Project(_) => crate::tf(
            "Document",
            "已從自動存檔復原（{0}）。專案檔尚未變更，儲存後才會更新。",
            &[&when],
        ),
        Origin::Lyrics(p) => crate::tf(
            "Document",
            "已從自動存檔復原（{0}）。原始歌詞檔：{1}；儲存時將另存為專案。",
            &[&when, &p.display().to_string()],
        ),
        Origin::None => crate::tf(
            "Document",
            "已從自動存檔復原（{0}）。此文件從未儲存，儲存時將另存為專案。",
            &[&when],
        ),
    }
}

/// 開檔後提示列裡編碼的那一段（encoding-detection §7.2；Qt 版 document.py 的 `encoding_prompt`）：照記住的編碼讀的、
/// 或把握只有「推測」時才寫；沒有要說的是 `None`。
fn encoding_prompt(
    s: &karastella_core::edit::session::Session,
    remembered: bool,
) -> Option<String> {
    let src = s.document().source.as_ref()?;
    let name = crate::studio_reopen::encoding_name(src.encoding.as_deref()?);
    if remembered {
        return Some(crate::tf(
            "Document",
            "依先前為此檔案記住的編碼：{0}。",
            &[&name],
        ));
    }
    src.encoding_confidence.is_some_and(|c| c <= 0.2).then(|| {
        crate::tf(
            "Document",
            "編碼可能不正確：已依{0}讀取（推測）。",
            &[&name],
        )
    })
}

/// 選項「提醒」頁的讀音自動推測設成「不再顯示」（`[reminders] auto_reading = "never"`）。
fn auto_reading_never(
    layer: Option<&karastella_core::settings::Layer>,
    s: &karastella_core::edit::session::Session,
) -> bool {
    matches!(
        effective_value(layer, s, &["reminders", "auto_reading"]),
        Some(karastella_core::settings::Value::Str(v)) if v == "never"
    )
}

/// 提示列換成這一則：文字與它的按鈕（字, 按下去的識別）。
fn show_prompt(ui: &StudioWindow, text: &str, buttons: Vec<(String, &str)>) {
    let (labels, ids): (Vec<_>, Vec<_>) = buttons
        .into_iter()
        .map(|(l, i)| (slint::SharedString::from(l), slint::SharedString::from(i)))
        .unzip();
    ui.set_prompt(text.into());
    ui.set_prompt_labels(slint::ModelRc::new(slint::VecModel::from(labels)));
    ui.set_prompt_ids(slint::ModelRc::new(slint::VecModel::from(ids)));
}

/// 提示列換成讀音自動推測那一則（文字＋兩顆按鈕）。
fn show_auto_prompt(ui: &StudioWindow, text: &str) {
    let [run, skip] = crate::studio_autoread::prompt_labels();
    show_prompt(
        ui,
        text,
        vec![(run, PROMPT_AUTO_RUN), (skip, PROMPT_AUTO_SKIP)],
    );
}

/// 測試用（只走 --command-at：要在事件迴圈跑起來、開檔後換文件清掉的選取過去之後）：`valfocus:<第幾列>`＝選驗證分頁的
/// 那一列（同滑鼠點一下）並讓分頁拿焦點（先 view.panel.validation）；`valkeyctx`＝送 Shift+F10 再 Esc（真的送按鍵事件，同 tlkey:ctx；打開的原生選單 0.5 秒後由 WM_CANCELMODE 關掉）。
fn test_validation_key(ui: &StudioWindow, id: &str) -> bool {
    use slint::platform::{Key, WindowEvent};
    let g = ui.global::<crate::StudioValidationTab>();
    if let Some(row) = id.strip_prefix("valfocus:") {
        g.invoke_row_clicked(row.parse().unwrap_or(0));
        g.set_focus_seq(g.get_focus_seq().wrapping_add(1));
        println!("測試：驗證分頁 目前列 {}", g.get_current_row());
        return true;
    }
    if id != "valkeyctx" {
        return false;
    }
    let w = ui.window();
    // 原生選單開著時這條執行緒停在選單的迴圈裡（--seconds 的計時器也不跑）：先排好 0.5 秒後關掉它
    #[cfg(windows)]
    crate::cancel_menus_later(w, 500);
    for (k, down) in [
        (Key::Shift, true),
        (Key::F10, true),
        (Key::F10, false),
        (Key::Shift, false),
        (Key::Escape, true),
        (Key::Escape, false),
    ] {
        let text: slint::SharedString = k.into();
        w.dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    }
    true
}

/// 測試用：時間軸取得焦點後按一個鍵（`tlkey:<left|right|esc|ctx>`；ctx＝Shift+F10 再 Esc，打開的原生選單 0.5 秒後關掉），
/// 真的送進視窗；再印出選取與時間軸有沒有焦點。
fn test_tl_key(ui: &StudioWindow, doc: &RefCell<Doc>, spec: &str) {
    use slint::platform::{Key, WindowEvent};
    let keys: Vec<(Key, bool)> = match spec {
        "left" => vec![(Key::LeftArrow, true), (Key::LeftArrow, false)],
        "right" => vec![(Key::RightArrow, true), (Key::RightArrow, false)],
        "ctx" => vec![
            (Key::Shift, true),
            (Key::F10, true),
            (Key::F10, false),
            (Key::Shift, false),
            (Key::Escape, true),
            (Key::Escape, false),
        ],
        _ => vec![(Key::Escape, true), (Key::Escape, false)],
    };
    ui.invoke_focus_timeline();
    let before = ui.get_tl_focused();
    let w = ui.window();
    // 同 test_validation_key：原生選單開著時 --seconds 的計時器不跑，不關掉就結束不了
    #[cfg(windows)]
    if spec == "ctx" {
        crate::cancel_menus_later(w, 500);
    }
    for (k, down) in keys {
        let text: slint::SharedString = k.into();
        w.dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    }
    let sel = doc.borrow().session.as_ref().map(|s| s.selection());
    println!(
        "測試：時間軸按鍵 {spec} 後的選取 {sel:?}（焦點 {before}→{}）",
        ui.get_tl_focused()
    );
}

/// 測試用：屬性分頁（`props.time:<字>`、`props.mark:<0|1|2>`、`props.part:<n>`、`props.singer:<n>`、`props.show`）、
/// 時間軸（`tl.wheel:<滾動量>,<x>`＝Ctrl＋滾輪、`tl.slide:<0～1>`、`tl.range:<字>`、`tl.pan:<移了多少>`、`tl.show`）、
/// 歌詞表的 Ctrl＋滾輪與狀態列的縮放欄（`zoom.wheel:<滾動量>`、`zoom.click`）。做完印出畫面上的值。
fn test_surfaces(ui: &StudioWindow, id: &str) -> bool {
    let num = |s: &str| s.trim().parse::<f32>().unwrap_or(0.0);
    let (area, rest) = id.split_once('.').unwrap_or((id, ""));
    let (what, arg) = rest.split_once(':').unwrap_or((rest, ""));
    match area {
        // 主視窗與對話框（window_stack）：照實際操作的路按選單、點、打字、按 ✕
        "win" => {
            use slint::platform::{PointerEventButton, WindowEvent};
            let w = ui.window();
            match what {
                "menu" => {
                    Commands::press_menu(ui, arg);
                }
                "point" => {
                    let (x, y) = arg.split_once(':').unwrap_or((arg, "0"));
                    let position = slint::LogicalPosition::new(num(x), num(y));
                    let button = PointerEventButton::Left;
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                    w.dispatch_event(WindowEvent::PointerPressed { position, button });
                    w.dispatch_event(WindowEvent::PointerReleased { position, button });
                }
                "key" => {
                    let text: slint::SharedString = match arg {
                        "delete" => slint::platform::Key::Delete.into(),
                        "down" => slint::platform::Key::DownArrow.into(),
                        _ => arg.into(),
                    };
                    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                    w.dispatch_event(WindowEvent::KeyReleased { text });
                }
                "close" => w.dispatch_event(WindowEvent::CloseRequested),
                "dump" => {}
                _ => return false,
            }
            println!(
                "測試：視窗 {}",
                crate::window_stack::describe()
                    .iter()
                    .map(|(on, f, owned)| format!(
                        "{}@{},{},{}x{}{}",
                        if *on { "可操作" } else { "擋著" },
                        f.0,
                        f.1,
                        f.2,
                        f.3,
                        if *owned { "＋掛著" } else { "" }
                    ))
                    .collect::<Vec<_>>()
                    .join("｜")
            );
        }
        "props" => {
            let g = ui.global::<crate::StudioProps>();
            let n: i32 = arg.parse().unwrap_or(0);
            match what {
                "time" => g.invoke_time_accepted(arg.into()),
                "mark" => g.invoke_mark(n),
                "part" => {
                    g.set_part_index(n);
                    g.invoke_part(n);
                }
                "singer" => g.invoke_singer(n),
                "show" => {}
                _ => return false,
            }
            println!(
                "測試：屬性 {}｜時間 {}｜結束 {}｜讀音 {}｜聲部 {}{}｜強調 {}、結尾 {}、資訊 {}｜配對 {}｜{}",
                g.get_place(),
                g.get_time(),
                g.get_end(),
                g.get_reading(),
                g.get_part_index(),
                g.get_part_note(),
                g.get_emphasis(),
                g.get_end_mark(),
                g.get_info_mark(),
                g.get_pair(),
                g.get_project().replace('\n', "／"),
            );
        }
        "tl" => {
            let g = ui.global::<StudioTimeline>();
            match what {
                "wheel" => {
                    let (dy, x) = arg.split_once(',').unwrap_or((arg, "0"));
                    g.invoke_wheel(num(dy), num(x), true);
                }
                // 波形高度：捲幾像素（往上＝正）
                "wave" => g.invoke_wave_wheel(num(arg), 100.0),
                "slide" => g.invoke_zoom_slid(num(arg)),
                "range" => g.invoke_range_typed(arg.into()),
                "pan" => {
                    g.invoke_pan_start();
                    g.invoke_pan(num(arg));
                }
                // 波形圖上有畫的點數（波形高度改了之後有沒有重畫）
                "show" => println!(
                    "測試：波形 {} 點",
                    g.get_wave().to_rgba8().map_or(0, |b| b
                        .as_slice()
                        .iter()
                        .filter(|c| c.a != 0)
                        .count()),
                ),
                _ => return false,
            }
            println!(
                "測試：時間軸 顯示 {}、滑桿 {:.2}、浮出「{}」{}、第一格 {}",
                g.get_range_text(),
                g.get_zoom_pos(),
                g.get_toast(),
                if g.get_toast_on() {
                    "（看得到）"
                } else {
                    ""
                },
                slint::Model::row_data(&g.get_ticks(), 0)
                    .map_or_else(String::new, |t| t.label.into()),
            );
        }
        // 預覽（只走 --command-at）：`pv.tab`＝一直按 Tab 到停在預覽上、`pv.key:<字|right>`＝按一個鍵、`pv.menu`＝Shift+F10
        // （選單 0.5 秒後關掉）、`pv.wheel:<滾動量>`＝在預覽上 Ctrl＋滾輪；做完印出狀態
        "pv" => {
            use slint::platform::{Key, WindowEvent};
            let w = ui.window();
            let press = |text: slint::SharedString| {
                w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                w.dispatch_event(WindowEvent::KeyReleased { text });
            };
            let mut tabs = 0;
            match what {
                "tab" => {
                    while !ui.get_pv_focused() && tabs < 80 {
                        press(Key::Tab.into());
                        slint::platform::update_timers_and_animations();
                        tabs += 1;
                    }
                }
                "key" => press(match arg {
                    "right" => Key::RightArrow.into(),
                    x => x.into(),
                }),
                "menu" => {
                    #[cfg(windows)]
                    crate::cancel_menus_later(w, 500);
                    let shift: slint::SharedString = Key::Shift.into();
                    w.dispatch_event(WindowEvent::KeyPressed {
                        text: shift.clone(),
                    });
                    press(Key::F10.into());
                    w.dispatch_event(WindowEvent::KeyReleased { text: shift });
                }
                "wheel" => {
                    let ctrl: slint::SharedString = Key::Control.into();
                    let s = w.size().to_logical(w.scale_factor());
                    // 右欄的預覽：右上角往左下一點
                    let position = slint::LogicalPosition::new(s.width - 120.0, 160.0);
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                    w.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
                    w.dispatch_event(WindowEvent::PointerScrolled {
                        position,
                        delta_x: 0.0,
                        delta_y: num(arg),
                    });
                    w.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
                }
                _ => {}
            }
            println!(
                "測試：預覽 焦點 {}（按了 {tabs} 次）、大小「{}」、播放 {}、選到列 {}",
                ui.get_pv_focused(),
                ui.get_pv_size_text(),
                ui.global::<StudioTransport>().get_playing(),
                ui.global::<StudioTable>().get_selected_row(),
            );
        }
        // 文字面板（只走 --command-at：要等排好版）：`tp.spaces`＝標了幾個空白、`tp.right`＝在文字框裡真的按一次右鍵（選單 0.5 秒後關掉）、
        // `tp.menu:<k>`＝選右鍵選單前六項的第幾項（0 復原～5 全選）
        "tp" => {
            use slint::Model;
            use slint::platform::{PointerEventButton, WindowEvent};
            let g = ui.global::<crate::StudioTextTab>();
            let ops = ui.global::<crate::TextOps>();
            match what {
                "right" => {
                    let w = ui.window();
                    #[cfg(windows)]
                    crate::cancel_menus_later(w, 500);
                    let position =
                        slint::LogicalPosition::new(g.get_edit_x() + 40.0, g.get_edit_y() + 20.0);
                    let button = PointerEventButton::Right;
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                    w.dispatch_event(WindowEvent::PointerPressed { position, button });
                    w.dispatch_event(WindowEvent::PointerReleased { position, button });
                }
                "menu" => {
                    ops.set_target("S15".into());
                    ops.invoke_run(arg.parse().unwrap_or(5));
                }
                _ => {}
            }
            println!(
                "測試：文字面板 空白記號 {} 個（捲到 {:.0}、高 {:.0}）、樣子 {}、右鍵 {}（有選取 {}、有字 {}）、文字 {:?}",
                g.get_spaces().row_count(),
                g.get_view_y(),
                g.get_view_h(),
                g.get_ws_style(),
                ops.get_target(),
                ops.get_selected(),
                ops.get_filled(),
                g.get_text().to_string(),
            );
        }
        "zoom" => {
            match what {
                "wheel" => ui.global::<StudioTable>().invoke_zoom_wheel(num(arg)),
                "text" => ui
                    .global::<crate::StudioTextTab>()
                    .invoke_zoom_wheel(num(arg)),
                "click" => ui.invoke_status_zoom_clicked(),
                _ => return false,
            }
            println!(
                "測試：文字大小 歌詞表 {:.2}、文字面板 {:.2}、翻譯 {:.2}",
                ui.global::<StudioTable>().get_text_scale(),
                ui.global::<crate::StudioTextTab>().get_scale(),
                ui.global::<crate::StudioPairTab>().get_scale(),
            );
        }
        _ => return false,
    }
    true
}

/// 測試掛鉤（--command 與 --command-at 共用）：`press:<列>:<單位>:<0～1>`＝滑鼠左鍵按那個單位（按在單位裡的哪裡）；
/// `dbl:<列>:<單位>`＝連按兩下（照 Slint 的順序：按、按、連按兩下）；`pos`＝印播放頭與選取；`lineedit.state`＝印改字框。
fn test_click(ui: &StudioWindow, doc: &RefCell<Doc>, id: &str) -> bool {
    if id.starts_with("press:") || id.starts_with("dbl:") {
        let dbl = id.starts_with("dbl:");
        let mut it = id.split_once(':').map_or("", |x| x.1).split(':');
        let r = it.next().and_then(|x| x.parse::<i32>().ok()).unwrap_or(-1);
        let k = it.next().and_then(|x| x.parse::<i32>().ok()).unwrap_or(-1);
        let f = it.next().and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.5);
        let g = ui.global::<StudioTable>();
        for _ in 0..if dbl { 2 } else { 1 } {
            g.invoke_unit_clicked(r, k, false);
            g.invoke_unit_pressed(r, k, f);
        }
        if dbl {
            g.invoke_unit_double_clicked(r, k);
        }
    } else if id == "pos" {
        let sel = doc.borrow().session.as_ref().map(|s| s.selection().station);
        println!(
            "測試：播放頭 {:.0} ms、選取 {sel:?}",
            ui.global::<StudioTransport>().get_position_ms()
        );
    } else if id == "focus:table" {
        ui.invoke_focus_table();
    } else if id == "focus:timeline" {
        ui.invoke_focus_timeline();
    } else if id == "look" {
        println!(
            "測試：外觀 {}、配色 {}",
            crate::look::name(),
            if crate::look::is_dark(ui.window()) {
                "深色"
            } else {
                "淺色"
            }
        );
    } else if id == "viewprefs" {
        use slint::Model;
        let g = ui.global::<StudioTable>();
        let trail: usize = g
            .get_rows()
            .iter()
            .map(|r| r.units.iter().filter(|u| u.trail).count())
            .sum();
        println!(
            "測試：檢視 時間「{}」｜欄 行頭 {} 演唱者 {}｜空白 {}｜字尾空白 {trail}",
            ui.global::<StudioTransport>().get_time_text(),
            g.get_col_head(),
            g.get_col_singer(),
            g.get_ws_style()
        );
    } else if id == "lanes" {
        use slint::Model;
        let names: Vec<String> = ui
            .global::<StudioTimeline>()
            .get_lane_names()
            .iter()
            .map(|s| s.to_string())
            .collect();
        println!("測試：時間軸的列 {names:?}");
    } else if id == "lineedit.state" {
        println!(
            "測試：改字框 開著 {}、游標在第 {} 個位元組、文字「{}」",
            ui.get_line_editing(),
            ui.get_line_edit_caret(),
            ui.get_line_edit_text()
        );
    } else if let Some(rest) = id.strip_prefix("unit:") {
        let mut it = rest.split(':').filter_map(|x| x.parse::<i32>().ok());
        if let (Some(r), Some(k)) = (it.next(), it.next()) {
            ui.global::<StudioTable>().invoke_unit_clicked(r, k, false);
        }
    } else if let Some(rest) = id.strip_prefix("unitshift:") {
        // Shift＋點單位（延伸範圍）
        let mut it = rest.split(':').filter_map(|x| x.parse::<i32>().ok());
        if let (Some(r), Some(k)) = (it.next(), it.next()) {
            ui.global::<StudioTable>().invoke_unit_clicked(r, k, true);
        }
    } else if let Some(rest) = id.strip_prefix("unitctrl:") {
        // Ctrl＋點單位（多段選取加一段或取消一段）
        let mut it = rest.split(':').filter_map(|x| x.parse::<i32>().ok());
        if let (Some(r), Some(k)) = (it.next(), it.next()) {
            ui.global::<StudioTable>().invoke_unit_ctrl_clicked(r, k);
        }
    } else if let Some(n) = id.strip_prefix("rowctrl:") {
        // Ctrl＋點行號（多段選取加一整行）
        if let Ok(n) = n.parse::<i32>() {
            ui.global::<StudioTable>().invoke_row_ctrl_clicked(n);
        }
    } else if id == "segments" {
        // 多段選取：段數、每一段（列, 單位起訖）、狀態列、停用的指令舉例
        let d = doc.borrow();
        if let Some(s) = d.session.as_ref() {
            let segs = s.segment_spans().map(|(_, segs)| {
                segs.iter()
                    .map(|ls| {
                        ls.iter()
                            .filter_map(|(l, u)| Some((s.row_of_line(*l)?, *u)))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            });
            println!(
                "測試：多段 {} 段 {segs:?}｜狀態列「{}」｜波形上 {} 段",
                s.segment_count(),
                ui.get_status(),
                {
                    use slint::Model;
                    ui.global::<StudioTimeline>().get_seg_spans().row_count()
                }
            );
        }
    } else {
        return false;
    }
    true
}

/// 測試指令寫的一組鍵（`<字>[:c][:s][:a]`；字可寫 Slint 的鍵名：Space、Esc、Return、Backspace、Delete、Tab、Left、Right、Up、
/// Down、Home、End、PgUp、PgDown、F1～F12；c＝Ctrl、s＝Shift、a＝Alt）→（Slint 的字, Ctrl, Shift, Alt）。
fn test_key(spec: &str) -> (slint::SharedString, bool, bool, bool) {
    use slint::platform::Key;
    let mut parts = spec.split(':');
    let name = parts.next().unwrap_or("");
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    for m in parts {
        match m {
            "c" => ctrl = true,
            "s" => shift = true,
            "a" => alt = true,
            _ => {}
        }
    }
    let named = |k: Key| -> String { char::from(k).to_string() };
    let text = match name {
        "Space" => " ".to_string(),
        "Esc" | "Escape" => named(Key::Escape),
        "Return" | "Enter" => named(Key::Return),
        "Backspace" => named(Key::Backspace),
        "Delete" | "Del" => named(Key::Delete),
        "Tab" => named(Key::Tab),
        "Left" => named(Key::LeftArrow),
        "Right" => named(Key::RightArrow),
        "Up" => named(Key::UpArrow),
        "Down" => named(Key::DownArrow),
        "Home" => named(Key::Home),
        "End" => named(Key::End),
        "PgUp" => named(Key::PageUp),
        "PgDown" => named(Key::PageDown),
        f if f.len() >= 2 && f.starts_with('F') && f[1..].parse::<u8>().is_ok() => {
            let n = f[1..].parse::<usize>().unwrap_or(1);
            [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
            ]
            .get(n.saturating_sub(1))
            .map_or_else(String::new, |k| named(*k))
        }
        other => other.to_string(),
    };
    (text.into(), ctrl, shift, alt)
}

/// 測試用：把一組鍵送進主視窗（`winkey:`，寫法同 [`test_key`]）——選單列的快捷鍵、目前的焦點都經過，和真的按鍵同一條路。
fn test_window_key(ui: &StudioWindow, spec: &str) {
    use slint::platform::{Key, WindowEvent};
    let (text, ctrl, shift, alt) = test_key(spec);
    let mods: Vec<slint::SharedString> =
        [(ctrl, Key::Control), (shift, Key::Shift), (alt, Key::Alt)]
            .into_iter()
            .filter(|m| m.0)
            .map(|m| m.1.into())
            .collect();
    let win = ui.window();
    for m in &mods {
        win.dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    }
    win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    win.dispatch_event(WindowEvent::KeyReleased { text });
    for m in mods.iter().rev() {
        win.dispatch_event(WindowEvent::KeyReleased { text: m.clone() });
    }
    println!("測試：winkey {spec} → 狀態列「{}」", ui.get_status());
}

/// 測試用：在歌詞表按一組鍵（`tablekey:`，寫法同 [`test_key`]），再印狀態列與選取那一列的單位與開始時間。
fn test_table_key(ui: &StudioWindow, doc: &RefCell<Doc>, spec: &str) {
    let (text, ctrl, shift, alt) = test_key(spec);
    ui.global::<StudioTable>()
        .invoke_key(text, shift, ctrl, alt, false);
    let (row, units, times) = doc
        .borrow()
        .session
        .as_ref()
        .and_then(|s| {
            let (t, l) = s.selection().line?;
            let r = s.row_of(t, l)?;
            let v = s.row_view(r)?;
            Some((
                r.to_string(),
                v.units
                    .iter()
                    .map(|u| u.text.as_str())
                    .collect::<Vec<_>>()
                    .join("｜"),
                v.units
                    .iter()
                    .map(|u| u.start.map_or_else(|| "-".to_string(), |x| x.to_string()))
                    .collect::<Vec<_>>()
                    .join("｜"),
            ))
        })
        .unwrap_or_else(|| ("-".into(), String::new(), String::new()));
    println!(
        "測試：tablekey {spec} → 狀態列「{}」｜第 {row} 列 單位「{units}」｜開始「{times}」",
        ui.get_status()
    );
}

/// 讀進來已切好、比目前切分規則粗的行（PV-170；歌詞表行號旁的資訊記號）。
fn seg_info(
    layer: Option<&karastella_core::settings::Layer>,
    s: &karastella_core::edit::session::Session,
) -> std::collections::HashSet<(karastella_core::ir::Id, karastella_core::ir::Id)> {
    let rules = crate::studio_seg::rules(
        effective_value(layer, s, &["editor", "segment_rules"]).as_ref(),
        effective_value(layer, s, &["editor", "latin_split"]).as_ref(),
    );
    s.seg_differs(&rules).into_iter().collect()
}

/// 對話框目前的選項（Qt 版 `choice`）。
fn dialog_choice(d: &StudioExportDialog) -> (String, Choice) {
    let fmt = studio_export::formats()
        .into_iter()
        .nth(usize::try_from(d.get_format_index()).unwrap_or(0))
        .map_or_else(|| "a2".to_string(), |b| b.0);
    use slint::Model;
    let enc = d
        .get_encodings()
        .row_data(usize::try_from(d.get_encoding_index()).unwrap_or(0))
        .map(|e| e.to_string());
    let choice = Choice {
        encoding: enc,
        bom: Some(d.get_bom()),
        newline: studio_export::NEWLINES
            .get(usize::try_from(d.get_newline_index()).unwrap_or(0))
            .map(|n| n.0.to_string()),
        // 字幕格式沒有偏移標籤：固定換算進時間
        offset: (d.get_offset_enabled() || studio_export::SUBTITLE_FORMATS.contains(&fmt.as_str()))
            .then(|| {
                if d.get_offset_index() == 1 {
                    "apply"
                } else {
                    "keep_tag"
                }
                .to_string()
            }),
        stake_tags: d.get_stake_enabled() && d.get_stake(),
        // 讀音、翻譯、要輸出的軌、小數位數、演唱者前綴、行尾守護空格（只在這個格式有作用的才給）
        reading: pick(studio_export::READINGS, d.get_reading_index()),
        translation: pick(studio_export::TRANSLATIONS, d.get_translation_index()),
        tracks: d
            .get_tracks_enabled()
            .then(|| {
                let i = usize::try_from(d.get_tracks_index()).ok()?;
                d.get_tracks_keys().row_data(i).map(|k| k.to_string())
            })
            .flatten(),
        decimals: if d.get_decimals_enabled() {
            pick(
                &studio_export::decimals_of_format(&fmt),
                d.get_decimals_index(),
            )
        } else {
            None
        },
        prefix: pick(studio_export::PREFIXES, d.get_prefix_index()),
        guard_space: d.get_guard_enabled().then(|| d.get_guard()),
        // 隨格式出現的選項：畫面上有的、能改的才給（Qt 版 `_extra_choice`）
        extra: d
            .get_extras_content()
            .iter()
            .chain(d.get_extras_details().iter())
            .filter(|r| r.enabled)
            .filter_map(|r| studio_export::extra_value(&r))
            .collect(),
    };
    (fmt, choice)
}

/// 「要輸出的軌」選到這一個值（沒有這一條軌＝自動）。
fn pick_tracks(d: &StudioExportDialog, v: &str) {
    use slint::Model;
    let i = d.get_tracks_keys().iter().position(|k| k == v).unwrap_or(0);
    d.set_tracks_index(i32::try_from(i).unwrap_or(0));
}

/// 匯出對話框照（鍵 → 值）填（上次匯出的選擇、慣用輸出設定；只動畫面上有的那幾項）。
fn fill_export(d: &StudioExportDialog, m: &std::collections::BTreeMap<String, String>) {
    use slint::Model;
    for (k, v) in m {
        match k.as_str() {
            "reading" => d.set_reading_index(index_of(studio_export::READINGS, v)),
            "translation" => d.set_translation_index(index_of(studio_export::TRANSLATIONS, v)),
            "tracks" => pick_tracks(d, v),
            "decimals" => {
                let (fmt, _) = dialog_choice(d);
                d.set_decimals_index(index_of(&studio_export::decimals_of_format(&fmt), v));
            }
            "prefix" => d.set_prefix_index(index_of(studio_export::PREFIXES, v)),
            "guard_space" if d.get_guard_enabled() => d.set_guard(v == "true"),
            "bom" => d.set_bom(v == "true"),
            "newline" => d.set_newline_index(
                i32::try_from(
                    studio_export::NEWLINES
                        .iter()
                        .position(|n| n.0 == v.as_str())
                        .unwrap_or(0),
                )
                .unwrap_or(0),
            ),
            "offset" if d.get_offset_enabled() => d.set_offset_index(i32::from(v == "apply")),
            "encoding" if d.get_encoding_enabled() => {
                let encs = d.get_encodings();
                if let Some(i) = (0..encs.row_count())
                    .find(|&i| encs.row_data(i).is_some_and(|e| e == v.as_str()))
                {
                    d.set_encoding_index(i32::try_from(i).unwrap_or(0));
                }
            }
            key => {
                for model in [d.get_extras_content(), d.get_extras_details()] {
                    for i in 0..model.row_count() {
                        let Some(mut r) = model.row_data(i) else {
                            continue;
                        };
                        if r.key != key {
                            continue;
                        }
                        if r.fixed {
                            // 現在固定著：記成你選的，解開時放回
                            r.own = v == "true";
                            model.set_row_data(i, r);
                            continue;
                        }
                        if !r.enabled {
                            continue;
                        }
                        if studio_export::fill_plugin(&mut r, v) {
                            model.set_row_data(i, r);
                            continue;
                        }
                        if r.combo {
                            if let Some(pos) = studio_export::EXTRAS
                                .iter()
                                .find(|x| x.0 == key)
                                .and_then(|x| x.2.iter().position(|o| o.0 == v.as_str()))
                            {
                                r.index = i32::try_from(pos).unwrap_or(0);
                            }
                        } else {
                            r.checked = v == "true";
                        }
                        model.set_row_data(i, r);
                    }
                }
            }
        }
    }
    d.set_tracks_enabled(d.get_translation_index() != 2);
    sync_extras(d);
}

/// 核心算出的預設（「照來源」一類沒寫時用；讀音、ASS 的樣式與效果）。
fn computed_of(o: Option<&studio_export::Outcome>) -> std::collections::BTreeMap<String, String> {
    let mut m = std::collections::BTreeMap::new();
    if let Some(o) = o {
        m.insert("reading".to_string(), o.reading.to_string());
        for (k, v) in &o.extra {
            m.insert(k.clone(), v.clone());
        }
    }
    m
}

/// 沒有能用的工作目錄、不能存檔時：說明，並可以當場變更（dialogs §1；換好之後再存一次）。
fn ask_workdir(ui: &slint::Weak<crate::StudioWindow>) {
    let w = ui.clone();
    crate::shell::confirm_then(
        &tdoc("無法儲存"),
        &tdoc("請先設定工作目錄：專案僅儲存於工作目錄中。"),
        &tdoc("變更工作目錄…(&C)"),
        move |go| {
            if let Some(ui) = w.upgrade().filter(|_| go) {
                Commands::trigger(&ui, "file.workdir.change");
            }
        },
    );
}

/// 匯出對話框目前選的讀音的鍵。
fn dialog_reading(d: &StudioExportDialog) -> &'static str {
    studio_export::READINGS
        .get(usize::try_from(d.get_reading_index()).unwrap_or(0))
        .map_or("ruby", |r| r.0)
}

/// 匯出對話框目前選的翻譯的鍵。
fn dialog_translation(d: &StudioExportDialog) -> &'static str {
    studio_export::TRANSLATIONS
        .get(usize::try_from(d.get_translation_index()).unwrap_or(0))
        .map_or("inline", |r| r.0)
}

/// 隨格式出現的選項能不能改（雙行冗餘摺疊、翻譯與假名行跟著別項；Qt 版 `_sync_extra`）。
fn sync_extras(d: &StudioExportDialog) {
    use slint::Model;
    let (fmt, _) = dialog_choice(d);
    let layout = d
        .get_extras_content()
        .iter()
        .filter_map(|r| studio_export::extra_value(&r))
        .find(|(k, _)| k == "subtitle_layout")
        .map_or_else(String::new, |x| x.1);
    let around = studio_export::Around {
        fmt: &fmt,
        reading: dialog_reading(d),
        translation: dialog_translation(d),
        layout: &layout,
    };
    for m in [d.get_extras_content(), d.get_extras_details()] {
        for i in 0..m.row_count() {
            let Some(mut r) = m.row_data(i) else { continue };
            if studio_export::relock(&mut r, around) {
                m.set_row_data(i, r);
            }
        }
    }
}

/// 選單第 `i` 項的值。
fn pick(list: &[(&str, &str)], i: i32) -> Option<String> {
    list.get(usize::try_from(i).unwrap_or(0))
        .map(|x| x.0.to_string())
}

/// 值在選單裡的位置（找不到時 0）。
fn index_of(list: &[(&str, &str)], v: &str) -> i32 {
    i32::try_from(list.iter().position(|x| x.0 == v).unwrap_or(0)).unwrap_or(0)
}

/// 專案記的音檔的檔名（沒有時 None）。
fn studio_export_name(r: &karastella_core::project::AudioRef) -> Option<String> {
    r.absolute
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            r.path
                .as_ref()
                .map(|p| p.rsplit(['/', '\\']).next().unwrap_or("").to_string())
        })
        .filter(|n| !n.is_empty())
}

/// `p` 在不在資料夾 `dir` 裡（照實際的路徑比；有一邊找不到就照字面比）。
fn inside(p: &Path, dir: &Path) -> bool {
    let real = |x: &Path| std::fs::canonicalize(x).unwrap_or_else(|_| x.to_path_buf());
    real(p).starts_with(real(dir))
}

/// 自動存檔在背景寫的結果（寫好的路徑，或錯誤碼與說明）
type AutosaveWritten = std::sync::Arc<std::sync::Mutex<Option<Result<PathBuf, (String, String)>>>>;

/// 建好、還開著的 Studio（design/tablet-adaptation §9 A-5）：留著它 Studio 就活著——要一直跑的計時器、
/// 只為了活到結束才存在的守衛與主視窗都收在裡面。[`Running::finish`] 做結束清理（等背景存檔、清執行中記號、
/// 存介面狀態），之後才放掉這些。
pub struct Running {
    /// 播放／暫停（Android 的耳機與通知的播放鍵）
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    play: Box<dyn Fn()>,
    /// 播放器裡的設定頁改了設定：照設定檔重讀
    #[cfg(target_os = "android")]
    settings_changed: Rc<dyn Fn()>,
    window: slint::Weak<StudioWindow>,
    finish: Box<dyn FnOnce()>,
    keep: Box<dyn std::any::Any>,
}

impl Running {
    /// 主視窗（測試核對關閉之後真的放掉了：手機版一個行程裡開關很多次，每次留一份會越積越多）。
    #[must_use]
    pub fn window(&self) -> slint::Weak<StudioWindow> {
        self.window.clone()
    }

    /// 結束清理，然後放掉 Studio。
    pub fn finish(self) {
        let Running { finish, keep, .. } = self;
        finish();
        drop(keep);
    }
}

#[cfg(target_os = "android")]
thread_local! {
    /// Android：疊在播放器上、還開著的 Studio（一次一個；[`open_on_android`] 放進來，[`quit_studio`] 收掉）
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    /// 這一次開 Studio 用的參數
    static ARGV: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// 換了介面語言、選「現在重新啟動」：接著的 file.quit 拿走它；真的關掉時叫它問目前的檔
    static RESTART_ASKED: RefCell<Option<Rc<dyn Fn() -> Option<PathBuf>>>> = const { RefCell::new(None) };
    /// 畫面重建好之後用這些參數把 Studio 開回來（[`reopen_on_android`]）
    static REOPEN: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// 測試的時間到了：定時指令還沒做完（電腦忙得停頓過）就等它做完、再多留一秒；最多多等一分鐘。`waited`＝等過幾次（每次 0.1 秒）。
fn quit_after(left: Rc<std::cell::Cell<bool>>, waited: u32) {
    use std::time::Duration;
    if left.get() && waited < 600 {
        slint::Timer::single_shot(Duration::from_millis(100), move || {
            quit_after(left, waited + 1);
        });
    } else if waited > 0 {
        slint::Timer::single_shot(Duration::from_secs(1), quit_studio);
    } else {
        quit_studio();
    }
}

/// Studio 結束：PC＝結束事件迴圈（[`run`] 接著做結束清理）；Android＝Studio 疊在播放器上，下一輪做結束清理、
/// 放掉它（不在它自己的回呼裡放）。呼叫前主視窗已經從疊上拿下來。
/// 下一輪用事件佇列、不用計時器：在計時器的回呼裡放掉時，同一輪也到期的重複計時器要等輪到它才被 Slint 刪掉，
/// 那時計時器清單正借著；它的回呼抓著的對話框裡也有計時器，跟著放掉會再借一次而當掉。
fn quit_studio() {
    #[cfg(target_os = "android")]
    let _ = slint::invoke_from_event_loop(|| {
        if let Some(r) = RUNNING.with(|c| c.borrow_mut().take()) {
            r.finish();
            // 狀態列放回來（開的時候藏起來，PV-470）
            crate::intent::status_bar_hidden(false);
            // say!：Android 的 stdout 不進系統記錄（println! 在實機看不到，Android 平板）
            crate::say!("Studio：關掉，回到播放器");
            // 播放器的畫面照現在的檔與設定重建：存好的歌詞、標的間奏、換的介面語言都看得到（位置不變）
            crate::android::rebuild();
        }
    });
    #[cfg(not(target_os = "android"))]
    {
        QUITTING.with(|q| q.set(true));
        let _ = slint::quit_event_loop();
    }
}

/// Android：從播放器打開 Studio（`argv` 和桌面的命令列一樣，例：`--config-dir <資料夾> <歌詞檔>`），疊在播放器上。
/// 已經開著就不再開一個。
#[cfg(target_os = "android")]
pub fn open_on_android(argv: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    if RUNNING.with(|c| c.borrow().is_some()) {
        return Ok(());
    }
    ARGV.with(|a| a.borrow_mut().clone_from(&argv));
    let r = start(argv)?;
    RUNNING.with(|c| *c.borrow_mut() = Some(r));
    // 選單列（Slint 內建的 MenuBar）不照安全區留邊、會在狀態列底下：Studio 開著時藏起狀態列（PV-470）
    if !crate::intent::status_bar_hidden(true) {
        crate::say!("Studio：狀態列藏不起來（舊的打包）");
    }
    Ok(())
}

/// Android：換介面語言之後把 Studio 開回來（播放器每次建好畫面時叫；沒有要開的就什麼都不做）。
#[cfg(target_os = "android")]
pub fn reopen_on_android() {
    if let Some(argv) = REOPEN.with(|r| r.borrow_mut().take())
        && let Err(e) = open_on_android(argv)
    {
        crate::say!("Studio 開不起來：{e}");
    }
}

/// 換介面語言之後開回來用的參數：設定資料夾照舊、換成目前的檔；還是原來那個檔時，一起帶進來的那一首也照舊。
#[cfg(any(target_os = "android", test))]
fn reopen_args(argv: &[String], path: Option<&Path>) -> Vec<String> {
    let path = path.map(|p| p.to_string_lossy().into_owned());
    let same = path.is_some() && argv.last() == path.as_ref();
    let mut out = Vec::new();
    for w in argv.windows(2) {
        if w[0] == "--config-dir" || (same && w[0] == "--with-audio") {
            out.extend_from_slice(w);
        }
    }
    out.extend(path);
    out
}

/// Android：Studio 開著時的耳機與通知按鍵。播放、暫停＝Studio 的播放／暫停；上一首、下一首、跳轉不做。
/// 回傳有沒有處理（Studio 沒開、或是別的事件時沒有）。
#[cfg(target_os = "android")]
pub fn media_on_android(ev: &str) -> bool {
    let key =
        matches!(ev, "play" | "pause" | "toggle" | "next" | "prev") || ev.starts_with("seek:");
    if !key {
        return false;
    }
    RUNNING.with(|c| {
        let c = c.borrow();
        let Some(r) = c.as_ref() else { return false };
        if matches!(ev, "play" | "pause" | "toggle") {
            (r.play)();
        }
        true
    })
}

/// Android：播放器裡的設定頁關掉了，Studio 開著的話照設定檔重讀。
#[cfg(target_os = "android")]
pub fn settings_changed_on_android() {
    let f = RUNNING.with(|c| c.borrow().as_ref().map(|r| r.settings_changed.clone()));
    if let Some(f) = f {
        f();
    }
}

/// Android：Studio 開著沒（播放器的返回鍵與「編輯」用）。
#[cfg(target_os = "android")]
pub fn is_open_on_android() -> bool {
    RUNNING.with(|c| c.borrow().is_some())
}

/// 桌面：讀命令列、建好 Studio、跑事件迴圈，結束後做結束清理。
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let running = start(std::env::args().skip(1).collect())?;
    slint::run_event_loop()?;
    running.finish();
    // 介面語言改了、選了現在重新啟動：清理完（單一執行個體的名稱已放出）才開新的
    #[cfg(not(target_os = "android"))]
    if let Some(args) = RESTART.with(|r| r.borrow_mut().take()) {
        std::process::Command::new(std::env::current_exe()?)
            .args(args)
            .spawn()?;
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
thread_local! {
    /// 結束之後用這些參數再開一次自己（介面語言改了）
    static RESTART: RefCell<Option<Vec<std::ffi::OsString>>> = const { RefCell::new(None) };
    /// 已經決定要結束（[`quit_studio`] 叫過）
    static QUITTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 重新啟動時沿用的參數：設定資料夾、開發用、執行個體的名稱；加上目前的檔。
#[cfg(not(target_os = "android"))]
fn restart_args(
    argv: impl Iterator<Item = std::ffi::OsString>,
    path: Option<&Path>,
) -> Vec<std::ffi::OsString> {
    let mut out: Vec<std::ffi::OsString> =
        path.map(|p| p.as_os_str().to_owned()).into_iter().collect();
    let mut it = argv;
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--dev") => out.push(a),
            Some("--config-dir" | "--instance") => {
                if let Some(v) = it.next() {
                    out.push(a);
                    out.push(v);
                }
            }
            _ => {}
        }
    }
    out
}

/// 介面語言改了：問要不要現在重新啟動（Qt 版 `offer_restart`；dialogs §9）。重新啟動＝照平常的流程結束
/// （有未存變更先問，按取消就不重開），結束完再開一次，目前的檔一併帶過去。
#[cfg(not(target_os = "android"))]
fn offer_restart(ui: &StudioWindow, path: Option<&Path>) {
    let ts = |s: &str| crate::tc("Studio", "", s);
    if !crate::shell::confirm(
        &ts("介面語言"),
        &ts("介面語言已變更，重新啟動 Studio 後生效。要立即重新啟動嗎？"),
        &ts("現在重新啟動(&R)"),
    ) {
        return;
    }
    let args = restart_args(std::env::args_os().skip(1), path);
    RESTART.with(|r| *r.borrow_mut() = Some(args));
    Commands::trigger(ui, "file.quit");
    if !QUITTING.with(std::cell::Cell::get) {
        // 在「未儲存的變更」按了取消：不重開
        RESTART.with(|r| *r.borrow_mut() = None);
    }
}

/// Android 的 [`offer_restart`]：照平常的流程關掉 Studio（有未存變更先問），重建播放器的畫面，再開回目前的檔。
#[cfg(target_os = "android")]
fn offer_restart(ui: &StudioWindow, path: Rc<dyn Fn() -> Option<PathBuf>>) {
    let ts = |s: &str| crate::tc("Studio", "", s);
    let w = ui.as_weak();
    crate::shell::confirm_then(
        &ts("介面語言"),
        &ts("介面語言已變更，重新啟動 Studio 後生效。要立即重新啟動嗎？"),
        &ts("現在重新啟動(&R)"),
        move |yes| {
            if let Some(ui) = w.upgrade().filter(|_| yes) {
                RESTART_ASKED.with(|r| *r.borrow_mut() = Some(path));
                Commands::trigger(&ui, "file.quit");
            }
        },
    );
}

/// 讀參數、建好 Studio 並顯示；不跑事件迴圈（桌面由 [`run`] 跑，Android 用播放器那一個）。
pub fn start(argv: Vec<String>) -> Result<Running, Box<dyn std::error::Error>> {
    let mut file: Option<PathBuf> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut seconds: Option<f64> = None;
    let mut save_after: Option<PathBuf> = None;
    let mut export_after: Option<PathBuf> = None;
    let mut export_format: Option<String> = None;
    let mut simulate_export: Option<PathBuf> = None;
    let mut simulate_format: Option<i32> = None;
    let mut load_audio_after: Option<PathBuf> = None;
    // 從播放器按「編輯」時一起帶進來的那一首
    let mut with_audio: Option<PathBuf> = None;
    let mut play_check = false;
    let mut stop_check = false;
    let mut open_preview = false;
    let mut set_after: Vec<String> = Vec::new();
    // 測試用：開檔後依序觸發這些指令（和按選單同一條路）；impact.apply／impact.cancel＝按影響預覽的按鈕
    let mut commands_after: Vec<String> = Vec::new();
    // 測試用：音訊載好之後照時間（毫秒，從載好起算）依序執行；支援選單指令與 tablekey:
    let mut commands_at: Vec<(u64, String)> = Vec::new();
    // --command-at 從視窗出現起算，不等音訊
    let mut at_start = false;
    let mut tap_check = false;
    let mut loop_check = false;
    let mut exitfill_check = false;
    let mut unsaved_answer: Option<String> = None;
    // 另一個程式啟動 Studio 時帶的要求（--audio=、--import-embedded=、--open-options=）；單一執行個體的名稱（測試用自己的）
    #[cfg(windows)]
    let mut request = crate::single::Request::default();
    let mut instance: Option<String> = None;
    // 測試用：「檔案 ▸ 工作目錄 ▸ 變更…」依序選到的資料夾（不跳選資料夾的對話框；用完＝取消）
    let mut pick_folder_answers: Vec<String> = Vec::new();
    // 開延遲校正、跟著滴答聲按完、套用（true＝校正手把，用假的手把按）
    let mut calibrate_check = None;
    let mut timeline_check = false;
    // 測試用：自動存檔的間隔改成秒（正式照設定的分鐘）
    let mut autosave_secs: Option<u64> = None;
    // 測試用：復原清單一出現就照這個答案按（recover＝復原第一列、discard＝捨棄第一列並確認、later＝稍後再決定）
    let mut recovery_answer: Option<String> = None;
    // 測試用：慣例 Profile 的名稱對話框直接用這個名稱、另存時同名的詢問直接用這個答案、
    // 匯出入直接用這個檔（不開檔案對話框）
    let mut profile_name: Option<String> = None;
    let mut profile_confirm: Option<bool> = None;
    let mut profile_file: Option<PathBuf> = None;
    // 測試用：我的讀音表的詢問（刪除、清除、匯入）當場回答；匯出入直接用這個檔
    let mut readings_confirm: Option<bool> = None;
    let mut readings_file: Option<PathBuf> = None;
    let mut args = argv.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config-dir" => {
                config_dir = Some(args.next().ok_or("--config-dir 後面要接設定資料夾")?.into())
            }
            "--dev" => {
                let root = std::env::current_dir()?;
                config_dir = Some(root.join("target").join("studio").join("config"));
            }
            "--seconds" => seconds = Some(args.next().ok_or("--seconds 後面要接秒數")?.parse()?),
            "--autosave-seconds" => {
                autosave_secs = Some(
                    args.next()
                        .ok_or("--autosave-seconds 後面要接秒數")?
                        .parse()?,
                )
            }
            // 測試用：開檔後存成這個專案檔（和「儲存」同一條路）
            "--save" => save_after = Some(args.next().ok_or("--save 後面要接專案檔的路徑")?.into()),
            // 測試用：開檔後照預設選項匯出到這裡（格式沒給時照讀入時的格式）
            "--export" => {
                export_after = Some(args.next().ok_or("--export 後面要接歌詞檔的路徑")?.into())
            }
            "--format" => export_format = Some(args.next().ok_or("--format 後面要接格式 id")?),
            // 測試用：打開匯出對話框、（換格式）填路徑、按「匯出」
            "--simulate-export" => {
                simulate_export = Some(args.next().ok_or("--simulate-export 後面要接路徑")?.into())
            }
            // 測試用：開檔後載入這個音檔；載入好就播 1.5 秒、印位置，再停止、印位置
            "--load-audio" => {
                load_audio_after = Some(args.next().ok_or("--load-audio 後面要接音檔")?.into())
            }
            // 開檔後載入這個音檔，不算未存變更（從播放器按「編輯」進來：只看不改就離開時不必問要不要儲存）
            "--with-audio" => {
                let p: PathBuf = args.next().ok_or("--with-audio 後面要接音檔")?.into();
                load_audio_after = Some(p.clone());
                with_audio = Some(p);
            }
            "--play-check" => play_check = true,
            // 測試用：播放檢查播了 1.5 秒之後當作輸出裝置被拔掉，看重開、停在原位
            "--stop-check" => {
                play_check = true;
                stop_check = true;
            }
            // 測試用：一開始就打開預覽
            "--preview" => open_preview = true,
            // 測試用：載入好就進打點模式、播，0.6 秒按 F、1.3 秒按 J（走歌詞表的按鍵），再停止、復原一次
            "--tap-check" => tap_check = true,
            "--loop-check" => loop_check = true,
            // 測試用：打點時「離開時列出來」——進去、蓋一下、離開，看影響預覽有沒有開
            "--exitfill-check" => exitfill_check = true,
            // 測試用：未存變更的詢問直接用這個答案（save、discard、cancel），不跳框
            "--profile-name" => {
                profile_name = Some(args.next().ok_or("--profile-name 後面要接名稱")?)
            }
            "--profile-confirm" => {
                profile_confirm =
                    Some(args.next().ok_or("--profile-confirm 後面要接 yes 或 no")? == "yes")
            }
            "--profile-file" => {
                profile_file = Some(args.next().ok_or("--profile-file 後面要接檔案")?.into())
            }
            "--readings-confirm" => {
                readings_confirm =
                    Some(args.next().ok_or("--readings-confirm 後面要接 yes 或 no")? == "yes")
            }
            "--readings-file" => {
                readings_file = Some(args.next().ok_or("--readings-file 後面要接檔案")?.into())
            }
            "--recovery-answer" => {
                recovery_answer = Some(
                    args.next()
                        .ok_or("--recovery-answer 後面要接 recover、discard 或 later")?,
                )
            }
            "--unsaved-answer" => {
                unsaved_answer = Some(
                    args.next()
                        .ok_or("--unsaved-answer 後面要接 save、discard 或 cancel")?,
                )
            }
            "--pick-folder" => {
                pick_folder_answers.push(args.next().ok_or("--pick-folder 後面要接資料夾")?)
            }
            "--calibrate-check" => calibrate_check = Some(false),
            "--calibrate-check-pad" => calibrate_check = Some(true),
            "--timeline-check" => timeline_check = true,
            // 測試用：開頭套用這個播放的設定（例：play.speed.050）
            "--set" => set_after.push(args.next().ok_or("--set 後面要接指令 ID")?),
            "--command" => commands_after.push(args.next().ok_or("--command 後面要接指令 ID")?),
            "--at-start" => at_start = true,
            "--command-at" => {
                let ms: u64 = args.next().ok_or("--command-at 後面要接毫秒")?.parse()?;
                commands_at.push((ms, args.next().ok_or("--command-at 的毫秒後面要接指令")?));
            }
            // 測試用：同 --command-at，從檔案讀（一行一個：毫秒、空白、指令；指令列的長度有上限）
            "--commands-from" => {
                let path = args.next().ok_or("--commands-from 後面要接檔案")?;
                let bytes = karastella_core::sandbox::read_any(Path::new(&path), 8 << 20)
                    .map_err(|e| format!("--commands-from：{e:?}"))?;
                for line in String::from_utf8_lossy(&bytes).lines() {
                    if let Some((ms, id)) = line.split_once(' ') {
                        commands_at.push((ms.parse()?, id.to_string()));
                    }
                }
            }
            "--simulate-format" => {
                simulate_format = Some(
                    args.next()
                        .ok_or("--simulate-format 後面要接格式的索引")?
                        .parse()?,
                )
            }
            // 測試用：單一執行個體用這個名稱（小寫英文字母）；測試沒給時不搶
            "--instance" => {
                instance = Some(args.next().ok_or("--instance 後面要接名稱")?);
            }
            #[cfg(windows)]
            s if request.take(s) => {}
            _ => file = Some(a.into()),
        }
    }
    // 平常啟動（不是自動化測試）
    let normal = unsaved_answer.is_none() && seconds.is_none();
    // 單一執行個體（dialogs §3.2）：先搶，搶到才讀設定、寫「執行中」記號；搶不到就把要求交給在執行的那一個、結束
    #[cfg(windows)]
    let server = {
        match instance.or_else(|| normal.then(|| "studio".to_string())) {
            None => None,
            Some(name) => match crate::single::claim(&name, &request.messages(file.as_deref())) {
                crate::single::Claim::First(s) => Some(s),
                crate::single::Claim::HandedOff => {
                    println!("已經有一個 Studio 在執行：要求交給它");
                    std::process::exit(0);
                }
                crate::single::Claim::Alone(why) => {
                    println!("單一執行個體：照常執行（{why}）");
                    None
                }
            },
        }
    };
    #[cfg(not(windows))]
    let _ = instance;
    // 設定資料夾：平常啟動用這台電腦的（和 Qt 版、桌面歌詞同一個）；自動化測試沒指定時不讀設定、不記這首的設定。
    // 開不了、建不出來（唯讀、沒有權限）時照樣執行，只是設定不會記住（狀態列會說）
    let mut moved = None;
    if config_dir.is_none() && normal && !cfg!(target_os = "android") {
        let (dir, how) = crate::home::default_dir();
        config_dir = dir;
        moved = Some(how);
    }
    let cfg = config_dir.as_ref().and_then(|d| {
        // 改名前的設定檔（kotonoha.toml）複製一份成新的名稱（docs/design/branding.md §4）
        karastella_core::settings::migrate::migrate_file(d);
        // 沒有就建（經核心的設定資料夾；Qt 版開發用的也是第一次開時建）
        match karastella_core::sandbox::ConfigDir::open(d, true) {
            Ok(cd) => {
                crate::remember_folders(cd.path());
                Some(Rc::new(cd))
            }
            Err(e) => {
                eprintln!("設定資料夾：{e}");
                None
            }
        }
    });
    let layer = cfg
        .as_deref()
        .map(|d| karastella_core::settings::store::load(d).layer);
    // 擴充外掛：開第一個檔之前建好。開發版（設定資料夾是工作區的 target/studio/config）另外加上工作區裡建好的外掛
    let dev = std::env::current_dir().is_ok_and(|w| {
        config_dir.as_deref().is_some_and(|d| {
            d.ends_with(Path::new("target").join("studio").join("config"))
                && w.join("target").is_dir()
        })
    });
    let no_plugins = crate::ext::install_for(layer.as_ref(), dev);
    // 記錄檔（工作目錄的 logs/studio.log；[logging] studio 關掉時不寫；Qt 版 app.py 的 Logger("studio")）
    crate::logs::studio(|l| {
        l.configure(layer.as_ref());
        for d in crate::ext::take_diagnostics(true) {
            l.write(&d);
        }
    });
    // 主視窗到處都拿著這一份；設定改了就換新（`reload_settings`）
    let layer = Rc::new(crate::live_layer::LiveLayer::new(layer));
    crate::shell::QUIET.store(
        unsaved_answer.is_some(),
        std::sync::atomic::Ordering::Relaxed,
    );
    let unsaved_answer = Rc::new(unsaved_answer);

    // 檢視 ▸ 外觀（[general] appearance；look.rs）：建立視窗之前定好，之後建立的視窗都帶這個主題
    crate::look::set(
        match layer.get().and_then(|l| l.get(&["general", "appearance"])) {
            Some(karastella_core::settings::Value::Str(s)) => crate::look::index_of(s).unwrap_or(0),
            _ => 0,
        },
    );
    #[cfg(not(target_os = "android"))]
    crate::look::select_backend();
    println!("外觀：{}", crate::look::name());

    let ui = StudioWindow::new()?;
    // 「點一下、停一下」開改字框的計時（接線在下面）；開右鍵選單時要停
    let slow_click = Rc::new(slint::Timer::default());
    {
        use crate::touch_down::Turn;
        let w = ui.as_weak();
        // 打點模式：時間軸上兩指照舊是縮放與捲動，其他地方後按的手指優先
        crate::touch_down::wire(
            ui.window(),
            &ui.global::<crate::Kit>(),
            "studio",
            move || match w.upgrade() {
                Some(u) if crate::window_stack::is_visible(&u) => {
                    let quick = u.global::<crate::StudioQuick>().get_on();
                    if !quick && !u.global::<crate::StudioTransport>().get_tap_on() {
                        return Turn::Both;
                    }
                    let top = if quick { 0.0 } else { u.get_tl_top() };
                    let height = if quick { 0.0 } else { u.get_tl_height() };
                    Turn::Last {
                        gesture: (top, top + height),
                        button: u.global::<crate::Kit>().get_on_button(),
                    }
                }
                _ => Turn::Away,
            },
        );
    }
    // 平板：還原尺寸之前就標成觸控（顯示時才標的話，直放啟動會先照電腦的規則把右欄縮窄；PV-567）
    if crate::window_stack::single() {
        crate::window_stack::Hosted::touch_sizes(&ui);
    }
    // 記錄檔寫不進去：狀態列說一次（Qt 版 app.py）
    crate::logs::studio(|l| {
        let w = ui.as_weak();
        l.on_failed(move |d| {
            if let Some(ui) = w.upgrade() {
                ui.set_status(crate::tf("Studio", "無法寫入記錄檔：{0}", &[d]).into());
            }
        });
    });
    // 面板標籤的 Alt＋字母（PV-502）：選單列頂層的字母留給選單列
    ui.set_menu_letters(crate::studio_menus::menubar_letters().into());
    // 時間軸不加修飾鍵的滾輪（[editor] timeline_wheel：預設上下捲）
    ui.global::<StudioTimeline>().set_wheel_mode(
        match layer
            .get()
            .and_then(|l| l.get(&["editor", "timeline_wheel"]))
        {
            Some(karastella_core::settings::Value::Str(m)) if m == "horizontal" => 1,
            Some(karastella_core::settings::Value::Str(m)) if m == "zoom" => 2,
            _ => 0,
        },
    );
    // 外掛在背景編譯：載不進來的原因，編好之後才知道（啟動時收的那一次還沒有）
    crate::ext::when_ready(|| {
        crate::logs::studio(|l| {
            for d in crate::ext::take_diagnostics(false) {
                l.write(&d);
            }
        });
    });
    // 主視窗與對話框記住大小與位置（dialogs §1、settings §9.2）
    crate::window_stack::remember_places(cfg.clone());
    // 右欄的寬、時間軸的高、預覽的高（三條分隔線拖過的）：介面狀態 `state/ui.json` 的 `studio_slint_main`（不動 Qt 版的鍵）；
    // 開啟時還原、結束時存回（讀改寫：其他鍵照留）
    if let Some(d) = cfg.as_deref() {
        let st =
            karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now()).state;
        if let Some(m) = st.get(MAIN_KEY).and_then(|v| v.as_object()) {
            if let Some(w) = m.get("side_w").and_then(serde_json::Value::as_f64) {
                ui.set_side_w((w as f32).clamp(300.0, 4000.0));
            }
            if let Some(h) = m.get("pv_h").and_then(serde_json::Value::as_f64) {
                ui.set_pv_h((h as f32).clamp(0.0, 4000.0));
            }
            if let Some(h) = m.get("side_h").and_then(serde_json::Value::as_f64) {
                ui.set_side_h((h as f32).clamp(140.0, 4000.0));
            }
            if let Some(h) = m.get("tl_h").and_then(serde_json::Value::as_f64) {
                ui.set_tl_h(if h < 0.0 {
                    -1.0
                } else {
                    (h as f32).min(4000.0)
                });
            }
        }
    }
    // 程式附的字型（明體包）與使用者字型資料夾：預覽建字型表之前註冊（font-library §1）
    // （Android 的明體包在播放器啟動時就註冊了）
    #[cfg(not(target_os = "android"))]
    let _ = crate::register_font_folders(config_dir.as_deref());
    crate::use_for_tr_studio(&ui);
    let ui_lang = Rc::new(crate::select_language(layer.get()).to_string());
    println!("介面語言：{ui_lang}");
    ui.set_window_title(title().into());
    let h = studio_table::headers();
    ui.global::<StudioTable>()
        .set_headers(slint::ModelRc::new(slint::VecModel::from(
            h.iter()
                .map(|s| slint::SharedString::from(s.as_str()))
                .collect::<Vec<_>>(),
        )));
    ui.global::<StudioTable>()
        .set_end_text(crate::tc("LyricsTable", "", "行尾").into());
    // 一啟動就有一份空文件（同 Qt 版）：還沒開檔就能貼上、打字、載入音訊，載入的音檔也留得住
    let doc = Rc::new(RefCell::new(Doc {
        session: Some(karastella_core::edit::session::Session::new_empty()),
        path: None,
        outside: false,
        serial: 0,
    }));
    // 設定的介面語言變了就問一次要不要重新啟動（在這裡改的，或桌面歌詞那邊改的）
    let check_language: Rc<dyn Fn(&karastella_core::settings::Layer)> = {
        let asked = Rc::new(std::cell::Cell::new(crate::codes::language()));
        let (w, doc) = (ui.as_weak(), doc.clone());
        Rc::new(move |now| {
            let lang = crate::language_of(Some(now));
            if asked.replace(lang) == lang {
                return;
            }
            let (w, doc) = (w.clone(), doc.clone());
            // 等選項視窗關好再問
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if let Some(ui) = w.upgrade() {
                    #[cfg(not(target_os = "android"))]
                    {
                        let path = doc.borrow().path.clone();
                        offer_restart(&ui, path.as_deref());
                    }
                    #[cfg(target_os = "android")]
                    offer_restart(&ui, Rc::new(move || doc.borrow().path.clone()));
                }
            });
        })
    };
    // 自動存檔（沒有畫面的部分；Qt 版 autosave.py）：這個視窗的狀態，與「刪掉一份」
    let autosaver = Rc::new(RefCell::new(studio_autosave::Autosaver::new()));
    let autosave_drop = {
        let (layer, cd) = (layer.clone(), config_dir.clone());
        Rc::new(move |gone: Option<(PathBuf, PathBuf)>| {
            let Some((p, w)) = gone else { return };
            let wd = workdir_of(layer.get());
            match studio_autosave::remove(&p, &w, wd.as_deref(), cd.as_deref()) {
                Ok(()) => println!("自動存檔：刪掉 {}", p.display()),
                Err((code, m)) => eprintln!("自動存檔刪不掉（{code}）：{m}"),
            }
        })
    };
    ui.set_empty_text(
        crate::tc(
            "LyricsTable",
            "",
            // 平板多半沒有鍵盤：說選單在哪裡，不寫快捷鍵
            if cfg!(target_os = "android") {
                "從「檔案」選單開啟檔案或新增專案，也可以從「編輯」選單貼上歌詞文字。"
            } else {
                "開啟檔案（Ctrl+O）、貼上歌詞文字（Ctrl+V），或新增專案（Ctrl+N）。"
            },
        )
        .into(),
    );
    let audio: Rc<RefCell<Audio>> = Rc::default();
    audio.borrow_mut().device = studio_audio::chosen_device(layer.get());
    // 打點模式的狀態（tap-flow §1、§2.4、§2.5；src/studio_tap.rs）
    let tap: Rc<RefCell<Tap>> = Rc::default();
    // 這次在「延遲校正」套用的（裝置, 毫秒）：設定層是開程式時讀的，查校正量時先看這一份
    let fresh_calib: Rc<RefCell<Option<(String, f64)>>> = Rc::default();
    // 快速打點（後面才建）
    let quick_late: Rc<RefCell<Option<Rc<crate::studio_quick::Quick>>>> = Rc::default();
    // 指令表（選單的勾選要在建好之後才能改）
    let cmds_cell: Rc<RefCell<Option<Rc<Commands>>>> = Rc::default();
    // 多段選取時停用的指令與狀態列說明（studio_multisel）
    let msel: Rc<crate::studio_multisel::Lock> = Rc::default();
    // 檢視 ▸ 面板 ▸ 打點區：開著嗎（介面狀態；沒改過的觸控裝置打開、其他關）
    let pad_open = Rc::new(std::cell::Cell::new({
        let state = cfg.as_deref().map(|d| {
            karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now()).state
        });
        studio_table::tap_pad_shown(&state.unwrap_or_default(), crate::window_stack::single())
    }));
    // 指令面範圍的改派與打點鍵（設定檔的 [shortcuts]；開程式時與「鍵盤快捷鍵…」確定之後重建）
    let surface_keys: Rc<RefCell<crate::studio_shortcuts::SurfaceKeys>> =
        Rc::new(RefCell::new(crate::studio_shortcuts::SurfaceKeys::new(
            &std::collections::BTreeMap::new(),
            &crate::studio_shortcuts::default_taps(),
        )));
    // 播放的設定：（音量 0～100, 靜音, 速率）；換音檔時照樣套用（Qt 版預設：100、不靜音、1.0×）
    let playback = Rc::new(std::cell::Cell::new((100u8, false, 1.0f64)));
    // 預覽（獨立的視窗；「檢視 ▸ 面板 ▸ 預覽」）
    let preview: Rc<RefCell<Option<crate::studio_preview::Preview>>> = Rc::default();
    // 預覽嵌在主視窗右欄：啟動就建好，「檢視 ▸ 面板 ▸ 即時預覽」開關的是右欄的預覽
    *preview.borrow_mut() = Some(crate::studio_preview::Preview::embedded(&ui, layer.get()));
    {
        let name = crate::studio_shortcuts::name_of;
        ui.set_pv_title(name("view.panel.preview").into());
        ui.set_pv_close_text(crate::tc("Document", "", "關閉").into());
        let w = ui.as_weak();
        ui.on_pv_command(move |id| {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, &id);
            }
        });
        // 鍵盤停在預覽上：只有播放鍵照常（studio-ui §4.1），走和歌詞表同一條路
        let (w, keys) = (ui.as_weak(), surface_keys.clone());
        ui.on_pv_key(move |text, shift, ctrl, alt, repeat| {
            let id = keys.borrow().lookup(text.as_str(), shift, ctrl, alt);
            let space = text == " " && !shift && !ctrl && !alt;
            (space || id.is_some_and(|id| id.starts_with("play.")))
                && w.upgrade().is_some_and(|ui| {
                    ui.global::<StudioTable>()
                        .invoke_key(text, shift, ctrl, alt, repeat)
                })
        });
        let (w, pv, layer) = (ui.as_weak(), preview.clone(), layer.clone());
        ui.on_pv_resized(move || {
            if let (Some(ui), Some(p)) = (w.upgrade(), pv.borrow().as_ref()) {
                p.refit(
                    f64::from(ui.get_pv_frame_w()),
                    f64::from(ui.get_pv_frame_h()),
                    layer.get(),
                );
            }
        });
        ui.set_side_tabs(slint::ModelRc::new(slint::VecModel::from(
            SIDE_TABS
                .iter()
                .map(|id| slint::SharedString::from(name(id)))
                .collect::<Vec<_>>(),
        )));
    }
    // 播放時跟著的位置（主歌詞每一列的列號、行頭、位置、高）與目前標出的那一列
    let follow: Rc<RefCell<Follow>> = Rc::default();
    {
        let g = ui.global::<StudioTransport>();
        let ss = |v: Vec<String>| {
            slint::ModelRc::new(slint::VecModel::from(
                v.into_iter()
                    .map(slint::SharedString::from)
                    .collect::<Vec<_>>(),
            ))
        };
        let name = crate::studio_shortcuts::name_of;
        // 打點對象的短名：選單文字括號前那一段（「行頭（第 1 段）」→「行頭」；英文的「 (」也一樣）
        let short = |id: &str| {
            let n = name(id);
            let cut = n.find('（').or_else(|| n.find(" (")).unwrap_or(n.len());
            n[..cut].trim().to_string()
        };
        g.set_labels(ss(vec![
            ttr("開頭"),
            // 倒退、前進、速度的字照目前的步距與快捷鍵（`transport_tips` 填）
            String::new(),
            ttr("播放／暫停"),
            ttr("停止"),
            String::new(),
            String::new(),
            ttr("A-B 循環"),
            name("tag.tapMode"),
            ttr("音量"),
            name("play.volume.mute"),
        ]));
        let mut speed_ids: Vec<&str> = studio_audio::SPEEDS.iter().map(|s| s.0).collect();
        speed_ids.push("play.speed.custom");
        g.set_speed_items(ss(speed_ids.iter().map(|id| name(id)).collect()));
        g.set_speed_ids(ss(speed_ids.iter().map(|s| (*s).to_string()).collect()));
        g.set_targets(ss(TARGET_IDS.iter().map(|id| short(id)).collect()));
        g.set_target_ids(ss(TARGET_IDS.iter().map(|s| (*s).to_string()).collect()));
        g.set_time_text(ttr("--:--.--- / --:--.---").into());
        g.set_audio_text(ttr("尚未載入音訊（Ctrl+Shift+O）").into());
    }
    // 檢視 ▸ 時間格式（[editor] time_format：mmss／seconds；Qt 版 viewprefs、transport.set_time_format）：
    // 只改傳輸控制列的時間
    let time_secs = Rc::new(std::cell::Cell::new(matches!(
        layer.get()
            .and_then(|l| l.get(&["editor", "time_format"])),
        Some(karastella_core::settings::Value::Str(s)) if s == "seconds"
    )));
    // 檢視 ▸ 空白可視化（[editor] show_whitespace 沒寫＝開，切換不寫回，同 Qt 版；樣式 [editor] whitespace_style）
    // 與 檢視 ▸ 歌詞表欄位（介面狀態的 sheet_columns，沒寫＝都顯示）
    {
        let shown = !matches!(
            layer
                .get()
                .and_then(|l| l.get(&["editor", "show_whitespace"])),
            Some(karastella_core::settings::Value::Bool(false))
        );
        let style = studio_table::whitespace_style(layer.get());
        let g = ui.global::<StudioTable>();
        g.set_ws_style(if shown { style } else { 0 });
        let cols = cfg.as_deref().map_or((true, true), |d| {
            studio_table::sheet_columns(
                &karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
                    .state,
            )
        });
        g.set_col_head(cols.0);
        g.set_col_singer(cols.1);
    }
    // 傳輸控制列的顯示（Qt 版 _refresh、_update_time）
    let refresh_transport = {
        let (w, audio, doc, follow, secs) = (
            ui.as_weak(),
            audio.clone(),
            doc.clone(),
            follow.clone(),
            time_secs.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<StudioTransport>();
            let a = audio.borrow();
            let t = |ms: f64| {
                let ms = ms.round() as i64;
                if secs.get() {
                    studio_table::seconds_text(ms)
                } else {
                    studio_table::time_text(ms)
                }
            };
            match &a.transport {
                Some(tr) => {
                    let (pos, playing) = tr.position();
                    g.set_has_audio(true);
                    g.set_playing(playing);
                    g.set_duration_ms(tr.duration_ms as f32);
                    g.set_position_ms(pos as f32);
                    // 歌詞表標出正在唱的那一行；跑出看得到的範圍時才捲過去
                    let mut f = follow.borrow_mut();
                    let now = studio_table::current_point(&f.points, pos);
                    if now.map(|c| c.0) != f.current {
                        f.current = now.map(|c| c.0);
                        let row = now.map_or(-1, |c| i32::try_from(c.0).unwrap_or(-1));
                        ui.global::<StudioTable>().set_current_row(row);
                        if let Some((_, top, h)) = now {
                            ui.invoke_show_row(top, h);
                        }
                    }
                    g.set_time_text(
                        crate::tf(
                            "Transport",
                            "{0} / {1}",
                            &[&t(pos), &t(tr.duration_ms as f64)],
                        )
                        .into(),
                    );
                }
                None => {
                    g.set_has_audio(false);
                    g.set_playing(false);
                    g.set_time_text(ttr("--:--.--- / --:--.---").into());
                }
            }
            let recorded = doc
                .borrow()
                .session
                .as_ref()
                .and_then(|s| s.audio().map(studio_export_name));
            // 時間軸上的說明（藍圖 -empty、-missing、-loadfail；Qt 版 timeline.py 的 empty_text）
            {
                let tl = |x: &str| crate::tc("Timeline", "", x);
                let (mut title, mut detail, mut buttons) =
                    (String::new(), String::new(), Vec::new());
                let idle = a.transport.is_none() && a.loading.is_none();
                if let Some(b) = a.broken.as_ref().filter(|_| idle) {
                    title = tl("音訊載入失敗：{0}").replace("{0}", &studio_audio::name_of(&b.path));
                    detail.clone_from(&b.why);
                    buttons = vec![
                        tl("重試"),
                        crate::studio_shortcuts::name_of("file.loadAudio"),
                    ];
                } else if let Some(name) = a.missing.as_ref().filter(|_| idle) {
                    title = tl("音檔遺失：{0}").replace("{0}", name);
                    let at = doc.borrow().session.as_ref().and_then(|s| {
                        let r = s.audio()?;
                        let abs = r.absolute.as_ref().map(|p| p.display().to_string());
                        abs.or_else(|| r.path.clone())
                    });
                    detail = crate::tf(
                        "TapTablet",
                        "專案記錄的位置：{0}。若檔案已移動或重新命名，請重新定位；程式會確認是否為同一個檔案。",
                        &[&at.unwrap_or_else(|| "—".into())],
                    );
                    buttons = vec![tl("重新定位音訊…")];
                }
                let note = if a.transport.is_some() || a.failed.is_some() {
                    String::new()
                } else if a.loading.is_some() {
                    tl("載入音訊中…")
                } else {
                    tl("尚未載入音訊（Ctrl+Shift+O）")
                };
                let g = ui.global::<StudioTimeline>();
                g.set_note(note.into());
                g.set_fail_title(title.into());
                g.set_fail_detail(detail.into());
                g.set_fail_buttons(slint::ModelRc::new(slint::VecModel::from(
                    buttons
                        .into_iter()
                        .map(slint::SharedString::from)
                        .collect::<Vec<_>>(),
                )));
            }
            g.set_loading(a.loading.is_some());
            let text = if let Some((job, ..)) = &a.loading {
                // 音檔沒寫總長時不知道進度
                job.progress().map_or_else(
                    || ttr("載入中…"),
                    |p| format!("{} {:.0}%", ttr("載入中…"), p * 100.0),
                )
            } else if let Some(name) = a
                .failed
                .clone()
                .or_else(|| a.broken.as_ref().map(|b| studio_audio::name_of(&b.path)))
            {
                crate::tf("Transport", "{0}（無法播放）", &[&name])
            } else if a.transport.is_some() {
                recorded.clone().flatten().unwrap_or_default()
            } else if let Some(name) = &a.missing {
                crate::tf("Transport", "音檔遺失：{0}", &[name])
            } else if let Some(Some(name)) = recorded {
                crate::tf("Transport", "音檔未載入：{0}", &[&name])
            } else {
                ttr("尚未載入音訊（Ctrl+Shift+O）")
            };
            g.set_audio_text(text.into());
            let full = doc
                .borrow()
                .session
                .as_ref()
                .and_then(|s| s.audio())
                .and_then(|x| x.absolute.as_ref())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            g.set_audio_tip(full.into());
        })
    };
    // 時間軸（studio-ui §1.3）：看得到的範圍、跟隨播放頭、上次畫的是什麼（範圍、寬、文件的版本、選取、有沒有波形）
    let snap_zero = matches!(
        layer
            .get()
            .and_then(|l| l.get(&["editor", "snap_zero_crossing"])),
        Some(karastella_core::settings::Value::Bool(true))
    );
    // 軌道列（[editor] track_lanes；Qt 版 timeline.py：沒寫的都顯示）
    let lanes_shown = {
        let table = match layer.get().and_then(|l| l.get(&["editor", "track_lanes"])) {
            Some(karastella_core::settings::Value::Table(t)) => Some(t.clone()),
            _ => None,
        };
        let on = |k: &str| {
            !matches!(
                table.as_ref().and_then(|t| t.get(k)),
                Some(karastella_core::settings::Value::Bool(false))
            )
        };
        studio_timeline::Lanes {
            simultaneous: on("simultaneous"),
            translation: on("translation"),
            reading: on("reading"),
        }
    };
    let timeline: Rc<RefCell<Timeline>> = Rc::new(RefCell::new(Timeline {
        follow: true,
        show: lanes_shown,
        snap_zero,
        ..Timeline::default()
    }));
    // 時間軸有多長（縮放、捲動的範圍照它）；縮放時浮出的顯示範圍什麼時候收掉
    let timeline_len: Rc<dyn Fn() -> f64> = {
        let (audio, doc, tl) = (audio.clone(), doc.clone(), timeline.clone());
        Rc::new(move || {
            let dur = audio
                .borrow()
                .transport
                .as_ref()
                .map(|t| t.duration_ms as f64);
            let show = tl.borrow().show;
            doc.borrow()
                .session
                .as_ref()
                .map_or(dur.unwrap_or(60_000.0), |s| {
                    studio_timeline::length_ms(s, dur, show)
                })
        })
    };
    let zoom_toast: Rc<slint::Timer> = Rc::default();
    let refresh_timeline = {
        let (w, audio, doc, tl) = (ui.as_weak(), audio.clone(), doc.clone(), timeline.clone());
        let (tp, keys_tip) = (tap.clone(), surface_keys.clone());
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<StudioTimeline>();
            if !g.get_shown() {
                return;
            }
            let width = f64::from(ui.get_timeline_width()).max(1.0);
            let a = audio.borrow();
            let (pos, playing, dur) = match a.transport.as_ref() {
                Some(t) => {
                    let (p, pl) = t.position();
                    (Some(p), pl, Some(t.duration_ms as f64))
                }
                None => (None, false, None),
            };
            let mut tl = tl.borrow_mut();
            // 拖曳方塊、拉範圍中：不翻頁、不重建清單（座標會跑掉，按著的那一塊也不能不見）
            if tl.drag.is_some() || (g.get_band_on() && !g.get_band_scrolling()) {
                let x = pos.map_or(-1.0, |p| tl.view.x_of(p));
                g.set_playhead(if (0.0..=width).contains(&x) {
                    x as f32
                } else {
                    -1.0
                });
                return;
            }
            // 停下來再播就重新跟隨；播放中自己捲過的先停幾秒
            if !playing
                || tl
                    .scrolled
                    .is_some_and(|t| t.elapsed() >= studio_timeline::FOLLOW_IDLE)
            {
                tl.scrolled = None;
            }
            if let (Some(p), true) = (pos, tl.follow && playing && tl.scrolled.is_none()) {
                let mut v = tl.view;
                if tl.center {
                    v.center(p, width, dur);
                } else {
                    v.follow(p, width, dur);
                }
                tl.view = v;
            }
            let d = doc.borrow();
            let key = d.session.as_ref().map(|s| {
                (
                    (d.serial, s.revision()),
                    tl.view.start_ms.to_bits(),
                    tl.view.mpp.to_bits(),
                    width.to_bits(),
                    s.selection().line,
                    // 起點與多段選取的段：只有它們變了、目前的站沒變時也要重畫
                    format!(
                        "{:?}{:?}{:?}",
                        s.selection().station,
                        s.selection().anchor,
                        s.segment_spans()
                    ),
                    a.peaks.is_some(),
                    // 波形高度（Alt＋滾輪、兩指上下）：不看它的話，要等下一次別的東西變了才重畫
                    tl.wave_gain.to_bits(),
                )
            });
            if key != tl.drawn {
                tl.drawn = key;
                if let Some(s) = d.session.as_ref() {
                    let (blocks, rows) =
                        studio_timeline::blocks(s, &tl.view, width, dur.map(|x| x as i64), tl.show);
                    tl.hits = blocks.iter().map(|b| b.hit).collect();
                    tl.spans = blocks.iter().map(|b| (b.start_ms, b.end_ms)).collect();
                    tl.unit_ends = blocks.iter().map(|b| b.unit_end).collect();
                    tl.kana = blocks.iter().map(|b| b.kana).collect();
                    put_rows(
                        &g.get_seg_spans(),
                        studio_timeline::segment_bands(s, &blocks)
                            .into_iter()
                            .map(|(x, w)| crate::StudioSpan {
                                x: x as f32,
                                w: w as f32,
                            })
                            .collect(),
                        |m| g.set_seg_spans(m),
                    );
                    g.set_rows(i32::try_from(rows).unwrap_or(1));
                    // 列名欄與縮放列的顯示範圍
                    tl.lanes = studio_timeline::lane_roles(s, dur.map(|x| x as i64), tl.show);
                    put_rows(
                        &g.get_lane_names(),
                        studio_timeline::lane_names(s, dur.map(|x| x as i64), tl.show)
                            .into_iter()
                            .map(slint::SharedString::from)
                            .collect(),
                        |m| g.set_lane_names(m),
                    );
                    g.set_range_text(studio_timeline::range_text(&tl.view, width).into());
                    let len = studio_timeline::length_ms(s, dur, tl.show);
                    g.set_zoom_pos(studio_timeline::slider_of(
                        tl.view.mpp,
                        studio_timeline::mpp_range(width, Some(len)),
                    ) as f32);
                    let fonts = crate::studio_table::track_families(s.document());
                    let mut shown: Vec<StudioBlock> = blocks
                        .into_iter()
                        .map(|b| studio_timeline::to_ui(b, &fonts))
                        .collect();
                    // 按住中鍵拖曳時按著的那一塊不能從清單拿掉（拿掉了收不到放開）：少的補成看不見的
                    if g.get_panning() || g.get_band_on() {
                        let had = slint::Model::row_count(&g.get_blocks());
                        shown.resize_with(had.max(shown.len()), || StudioBlock {
                            x: -10_000.0,
                            ..StudioBlock::default()
                        });
                    }
                    put_rows(&g.get_blocks(), shown, |m| g.set_blocks(m));
                    put_rows(
                        &g.get_ticks(),
                        studio_timeline::ticks(&tl.view, width)
                            .into_iter()
                            .map(|(x, label)| StudioTick {
                                x: x as f32,
                                label: label.into(),
                            })
                            .collect(),
                        |m| g.set_ticks(m),
                    );
                }
                match a.peaks.as_ref() {
                    Some(pk) => {
                        let (wpx, hpx) = (width.round() as usize, 72usize);
                        let gain = tl.wave_gain.max(1.0) as f32;
                        let rgba = studio_timeline::wave_mask(pk, &tl.view, wpx, hpx, gain);
                        if rgba.len() == wpx * hpx * 4 {
                            let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(
                                wpx as u32, hpx as u32,
                            );
                            buf.make_mut_bytes().copy_from_slice(&rgba);
                            g.set_wave(slint::Image::from_rgba8(buf));
                        }
                    }
                    None => g.set_wave(slint::Image::default()),
                }
            }
            let x = pos.map_or(-1.0, |p| tl.view.x_of(p));
            g.set_playhead(if (0.0..=width).contains(&x) {
                x as f32
            } else {
                -1.0
            });
            // A-B 循環區（循環目前行的範圍；關掉時範圍留著、畫淡的，同 Qt 版）
            let t = tp.borrow();
            let (lx, lw) = t.loop_line.map_or((0.0, 0.0), |l| {
                let x0 = tl.view.x_of(l.a_ms as f64).clamp(0.0, width);
                let x1 = tl.view.x_of(l.b_ms as f64).clamp(0.0, width);
                (x0, (x1 - x0).max(0.0))
            });
            g.set_loop_x(lx as f32);
            g.set_loop_w(lw as f32);
            g.set_loop_active(t.loop_on);
            let tip = match (t.loop_line, t.loop_a) {
                (Some(l), _) => crate::tf(
                    "Transport",
                    "A-B 循環：{0}～{1}",
                    &[
                        &studio_table::time_text(l.a_ms),
                        &studio_table::time_text(l.b_ms),
                    ],
                ),
                (None, Some(a)) => crate::tf(
                    "Transport",
                    "A-B 循環：{0}～{1}",
                    &[&studio_table::time_text(a), "—"],
                ),
                (None, None) => {
                    let k = keys_tip.borrow();
                    crate::tf(
                        "Transport",
                        "A-B 循環（先設定 A 點（{0}）與 B 點（{1}））",
                        &[
                            &k.first_key("play.loop.setA"),
                            &k.first_key("play.loop.setB"),
                        ],
                    )
                }
            };
            let tr = ui.global::<StudioTransport>();
            if tr.get_loop_tip() != tip.as_str() {
                tr.set_loop_tip(tip.into());
            }
        })
    };
    // 「翻譯」面板（後面才建；週期計時器在文件或選取改了時叫它 refresh）
    // 「讀音」面板（建好之後才放進來；計時器在它之前）
    let readingpanel_late: Rc<RefCell<Option<Rc<crate::studio_readingpanel::ReadingPanel>>>> =
        Rc::default();
    let pairpanel_late: Rc<RefCell<Option<Rc<crate::studio_translation::Panel>>>> = Rc::default();
    // 「屬性」分頁（要用標註與時間的指令，後面才建）
    let props_late: Rc<RefCell<Option<Rc<crate::studio_props::Panel>>>> = Rc::default();
    // 原地改字：正在改哪一軌的哪一行、改之前的字
    let edit_target: Rc<
        RefCell<Option<(karastella_core::ir::Id, karastella_core::ir::Id, String)>>,
    > = Rc::default();
    // 正在打、離開才套用的框（原地改字、翻譯的格子、屬性的時間）先收尾：進打點模式、儲存、關閉、換文件之前叫。
    // 只靠「焦點離開」不夠——快捷鍵、標題列的 ✕ 不會讓框失去焦點，存到的是打字之前的內容。
    // 回 false＝跳出要先回答的對話框（影響預覽）：這次先不往下做，回答之後再做一次
    let finish_typing: Rc<dyn Fn() -> bool> = {
        let (w, ppl) = (ui.as_weak(), pairpanel_late.clone());
        let props = props_late.clone();
        let (doc, target) = (doc.clone(), edit_target.clone());
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return true };
            let revision = || doc.borrow().session.as_ref().map(|s| s.revision());
            // 這次改的不收（狀態列寫了原因）
            let mut refused = false;
            let before = crate::window_stack::waiting(&ui);
            if ui.get_line_editing() {
                // 焦點先放回去：輸入法還沒確定的字這時才進到框裡
                ui.invoke_focus_table();
                let text = ui.get_line_edit_text();
                let (from, old) = (revision(), target.borrow().clone());
                ui.invoke_line_edit_done(true, text.clone());
                refused = old.is_some_and(|x| x.2 != text.as_str()) && revision() == from;
            }
            let panel = ppl.borrow().clone();
            refused |= panel.is_some_and(|p| !p.finish());
            let panel = props.borrow().clone();
            refused |= panel.is_some_and(|p| !p.finish());
            !refused && crate::window_stack::waiting(&ui) <= before
        })
    };
    // 文字、讀音兩個面板上打了、還沒按「套用」的（面板的名稱, 字）
    type Unapplied = Rc<dyn Fn() -> Vec<(String, String)>>;
    let unapplied: Unapplied = {
        let (w, rpl) = (ui.as_weak(), readingpanel_late.clone());
        Rc::new(move || {
            let mut out = Vec::new();
            let Some(ui) = w.upgrade() else { return out };
            let g = ui.global::<crate::StudioTextTab>();
            if g.get_dirty() {
                let name = crate::plain(&crate::tc("TextPanel", "", "文字"));
                out.push((name, g.get_text().to_string()));
            }
            if rpl.borrow().as_ref().is_some_and(|p| p.unapplied()) {
                let name = crate::plain(&crate::tc("Panels", "", "讀音"));
                let kana = ui.global::<crate::StudioReadingTab>().get_kana();
                out.push((name, kana.to_string()));
            }
            out
        })
    };
    // 文字大小（後面才建；計時器寫狀態列那一欄）
    let zoom_late: Rc<RefCell<Option<Rc<crate::studio_zoom::Zoom>>>> = Rc::default();
    // 打樁模式（後面才建；歌詞表的按鍵最前面交給它、開檔時告訴它）
    let staking_late: Rc<RefCell<Option<Rc<crate::studio_staking::Staking>>>> = Rc::default();
    // 曲目資訊的指令（後面才建；開了歌詞檔要看要不要清除舊檔的臨時記號）
    let meta_late: Rc<RefCell<Option<Rc<crate::studio_meta::Meta>>>> = Rc::default();
    // 預覽的選項指令（後面才建；選項對話框寫完設定要叫它照設定檔重讀）
    type CmdFn = Rc<dyn Fn(&str)>;
    let preview_opt_late: Rc<RefCell<Option<CmdFn>>> = Rc::default();
    // 驗證面板（後面才建；週期計時器與開檔要叫它）
    let validation_late: Rc<RefCell<Option<Rc<crate::studio_validation::Panel>>>> = Rc::default();
    // 軌的指令（後面才建；S14 快速修正 ▸ 移到軌 ▸ 要叫它搬）
    let tracks_late: Rc<RefCell<Option<Rc<crate::studio_tracks::Tracks>>>> = Rc::default();
    // S14 這一次按右鍵的快速修正 ▸（local-items 的第幾項）與移到軌 ▸（第幾項 → 軌；None＝新的軌…）
    let s14_fixes: Rc<RefCell<Vec<crate::studio_validation::Fix>>> = Rc::default();
    let s14_moves: Rc<RefCell<Vec<Option<karastella_core::ir::Id>>>> = Rc::default();
    // 讀音的指令（後面才建；S14 快速修正 ▸ 清除此字讀音的時間要叫它）
    let reading_late: Rc<RefCell<Option<Rc<crate::studio_reading::Reading>>>> = Rc::default();
    // 換音檔：離開打點、清掉循環與播放選取範圍的停止點（都是舊的那一首的）。開始載入與換上新的那一首時都要
    let leave_song: Rc<dyn Fn()> = {
        let (tap, doc, cc, audio) = (tap.clone(), doc.clone(), cmds_cell.clone(), audio.clone());
        Rc::new(move || {
            audio.borrow_mut().stop_at = None;
            let idle = {
                let t = tap.borrow();
                !t.active() && t.loop_line.is_none() && t.loop_a.is_none()
            };
            if idle {
                return;
            }
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                s.tap_exit();
                s.tap_set_autofill(None);
            }
            {
                let mut t = tap.borrow_mut();
                t.exit();
                t.loop_line = None;
                t.loop_on = false;
                t.loop_a = None;
            }
            if let Some(c) = cc.borrow().as_ref() {
                c.check("tag.tapMode", false);
                c.check("play.loop.enable", false);
            }
        })
    };
    // 載入一個音檔（背景執行緒）；`expect`：開專案時自動找的，記的雜湊（對不上時不綁定）
    let load_audio = {
        let (w, audio, rt) = (ui.as_weak(), audio.clone(), refresh_transport.clone());
        let (doc, leave) = (doc.clone(), leave_song.clone());
        Rc::new(move |path: PathBuf, expect: Option<Option<String>>| {
            let Some(ui) = w.upgrade() else { return };
            if audio.borrow().loading.is_some() {
                ui.set_status(ttr("還在載入上一個音檔，請稍候。").into());
                return;
            }
            let job = std::sync::Arc::new(studio_audio::Job::default());
            let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
            let (j2, s2, p2) = (job.clone(), slot.clone(), path.clone());
            let device = audio.borrow().device.clone();
            // 只有名稱、不是完整路徑：專案檔裡嵌入的那一份
            let embedded = (!path.is_absolute())
                .then(|| {
                    let d = doc.borrow();
                    let e = d.session.as_ref().and_then(|s| s.embedded_audio().cloned());
                    e.map(|(_, b)| b)
                })
                .flatten();
            std::thread::spawn(move || {
                let r = studio_audio::load(&p2, embedded.as_ref(), device.as_deref(), &j2);
                if let Ok(mut s) = s2.lock() {
                    *s = Some(r);
                }
            });
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // 原本的那一首留到新的載好（同 Qt 版；載不進來時照樣能播）
            audio.borrow_mut().loading = Some((job, slot, expect, name.clone(), path));
            leave();
            ui.set_status(crate::tf("Transport", "載入音訊：{0}", &[&name]).into());
            rt();
        })
    };
    // 開好的播放器照目前的音量、速度、循環（換音檔、換裝置、輸出被停掉後重開都要）；點擊音照 `epoch` 重算
    let dress_player: Rc<dyn Fn(&studio_audio::Transport)> = {
        let (pb, tap) = (playback.clone(), tap.clone());
        let (layer, fresh) = (layer.clone(), fresh_calib.clone());
        Rc::new(move |t| {
            let (vol, muted, rate) = pb.get();
            t.set_gain(studio_audio::gain_of(vol, muted));
            t.set_rate(rate);
            // 校正量跟著裝置：打點中換了裝置（或拔掉後改用系統預設的），下一下就照新的（tap-flow §1.2、§6）
            if tap.borrow().active() {
                let cal = calibration_ms(layer.get(), fresh.borrow().as_ref(), &t.device);
                tap.borrow_mut().calib_ns = (cal.unwrap_or(0.0) * 1e6).round() as i64;
                println!(
                    "打點模式：裝置 {}、校正 {} ms",
                    t.device,
                    cal.unwrap_or(0.0)
                );
            }
            let l = tap.borrow();
            t.set_loop(l.loop_line.filter(|_| l.loop_on).map(|x| (x.a_ms, x.b_ms)));
        })
    };
    // 使用者自己開的檔、指定的音檔在別台主機上時，記住那台主機：之後檔案裡記著同一台的位置就直接去看（project-format §2）
    let host_used: Rc<dyn Fn(&Path)> = {
        let cfg = cfg.clone();
        Rc::new(move |p| {
            if let Some(d) = cfg.as_deref()
                && let Err(e) =
                    karastella_core::settings::files::remember_host(d, &p.to_string_lossy())
            {
                println!("記不住用過的主機：{e:?}");
            }
        })
    };
    // 音檔載好了：綁定、開播放器（Qt 版 transport.py 的 `_loaded`、`_open_player`）。`found`＝專案記的那一個（只更新路徑，不算改動）
    let attach_audio: Rc<dyn Fn(studio_audio::Loaded, bool)> = {
        let (w, audio, doc, dress, rt, leave, used) = (
            ui.as_weak(),
            audio.clone(),
            doc.clone(),
            dress_player.clone(),
            refresh_transport.clone(),
            leave_song.clone(),
            host_used.clone(),
        );
        Rc::new(move |l: studio_audio::Loaded, found: bool| {
            let Some(ui) = w.upgrade() else { return };
            let name = studio_audio::name_of(&l.path);
            // 載入的時候可能又在舊的那一首上打點、設了循環
            leave();
            if !found {
                used(&l.path);
            }
            audio.borrow_mut().sound = Some((l.ready.clone(), l.duration_ms));
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                if !found {
                    let untouched = !s.dirty() && with_audio.as_ref() == Some(&l.path);
                    s.set_audio(karastella_core::project::AudioRef::bound(
                        l.path.clone(),
                        l.sha256.clone(),
                        l.duration_ms,
                    ));
                    if untouched {
                        s.mark_saved();
                    }
                } else if l.path.is_absolute() {
                    // 嵌入的那一份沒有路徑
                    s.audio_found(l.path.clone());
                }
            }
            let device = audio.borrow().device.clone();
            match studio_audio::Transport::open(&l.ready, l.duration_ms, device.as_deref()) {
                Ok((t, other_device)) => {
                    dress(&t);
                    {
                        let mut a = audio.borrow_mut();
                        a.transport = Some(t);
                        a.peaks = Some(l.peaks.clone());
                        a.failed = None;
                        a.missing = None;
                        a.broken = None;
                        a.epoch += 1;
                    }
                    let skipped = i64::try_from(l.skipped_packets).unwrap_or(i64::MAX);
                    let text = if other_device {
                        studio_audio::output_failed_text("device_not_found")
                    } else if skipped > 0 {
                        crate::tn(
                            "Transport",
                            "音檔中有 %n 個毀損的片段已略過，該處將以靜音播放。",
                            skipped,
                        )
                    } else {
                        // 長度與取樣率（dialogs §3）
                        crate::tf(
                            "Transport",
                            "已載入音訊：{0}（{1}，{2} kHz）",
                            &[
                                &name,
                                &studio_table::time_text(
                                    i64::try_from(l.duration_ms).unwrap_or(i64::MAX),
                                ),
                                &(f64::from(l.rate) / 1000.0).to_string(),
                            ],
                        )
                    };
                    ui.set_status(text.into());
                    println!("載入音訊：{}（{} ms）", l.path.display(), l.duration_ms);
                }
                Err((why, e)) => {
                    println!("開不了輸出裝置：{e}");
                    crate::logs::studio(|l| {
                        l.event(
                            karastella_core::diag::Severity::Warning,
                            "audio.output_failed",
                            &e,
                            &[],
                        );
                    });
                    {
                        let mut a = audio.borrow_mut();
                        a.transport = None;
                        // 開不了輸出裝置：波形照樣畫，只是不能播
                        a.peaks = Some(l.peaks.clone());
                        a.failed = Some(name);
                        a.missing = None;
                        a.broken = None;
                    }
                    ui.set_status(studio_audio::output_failed_text(why).into());
                }
            }
            rt();
        })
    };
    // 選到、找到的音檔和專案記的不同（dialogs §3；Qt 版 `confirm_mismatch`）：說明可能的原因，問要不要仍然綁定
    let ask_audio: Rc<dyn Fn(studio_audio::Loaded)> = {
        let (w, audio, doc, attach, rt) = (
            ui.as_weak(),
            audio.clone(),
            doc.clone(),
            attach_audio.clone(),
            refresh_transport.clone(),
        );
        Rc::new(move |l: studio_audio::Loaded| {
            let text = match doc.borrow().session.as_ref() {
                Some(s) => studio_audio::mismatch_text(s, &l.path, l.duration_ms),
                None => return,
            };
            let (w, audio, attach, rt) = (w.clone(), audio.clone(), attach.clone(), rt.clone());
            let epoch = audio.borrow().epoch;
            let act = ttr("仍要綁定（時間可能不一致）");
            crate::shell::confirm_then(&ttr("音檔不同"), &text, &act, move |bind| {
                // 問的時候換了文件（另一個程式要求開檔）：不能綁到新的那一份
                if audio.borrow().epoch != epoch {
                    return;
                }
                if bind {
                    attach(l, false);
                    return;
                }
                let name = studio_audio::name_of(&l.path);
                println!("沒有綁定：{name} 的雜湊和專案記的不同");
                if let Some(ui) = w.upgrade() {
                    ui.set_status(
                        crate::tf("Transport", "沒有綁定：{0} 和專案記的音檔不同。", &[&name])
                            .into(),
                    );
                }
                {
                    let mut a = audio.borrow_mut();
                    if a.transport.is_none() {
                        a.missing = Some(name);
                    }
                }
                rt();
            });
        })
    };
    // 每一格：載入好了就接上；播放中更新時間（閒置時不做事）
    let tick = slint::Timer::default();
    {
        let (w, audio, doc, rt, pv, pb) = (
            ui.as_weak(),
            audio.clone(),
            doc.clone(),
            refresh_transport.clone(),
            preview.clone(),
            playback.clone(),
        );
        let rtl = refresh_timeline.clone();
        let (tp, fol) = (tap.clone(), follow.clone());
        let ccl = cmds_cell.clone();
        let msl = msel.clone();
        let vlt = validation_late.clone();
        let vseen = Rc::new(std::cell::Cell::new((None::<u64>, false, false)));
        let steps_seen: Cell<Option<(u64, Option<u64>)>> = Cell::new(None);
        let ppl = pairpanel_late.clone();
        let ppseen: Rc<RefCell<String>> = Rc::default();
        let rpl = readingpanel_late.clone();
        let rpseen: Rc<RefCell<String>> = Rc::default();
        let props = props_late.clone();
        let zoom = zoom_late.clone();
        // 工作目錄（上次看到的）與能不能用（`workdir_check` 的代碼）
        let wd_look: Rc<RefCell<(Option<PathBuf>, &'static str)>> =
            Rc::new(RefCell::new((None, "ok")));
        let wd_seen = Cell::new(false);
        let wd_cfg = config_dir.clone();
        let lay = layer.clone();
        let fcal = fresh_calib.clone();
        let pad_open = pad_open.clone();
        let quick = quick_late.clone();
        tick.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(33),
            move || {
                let Some(ui) = w.upgrade() else { return };
                // 對話框：從標題列關掉的、剛建好的
                crate::window_stack::sweep();
                // 快速打點的時間；打點模式開著時才讀手把
                let q = quick.borrow().clone();
                if let Some(q) = q {
                    q.tick();
                }
                // 歌詞表拖曳選取：在視窗外面放開時收不到「放開」，照滑鼠左鍵實際的狀態收尾
                #[cfg(windows)]
                {
                    let g = ui.global::<StudioTable>();
                    if g.get_dragging() && !karastella_shell::winutil::left_button_down() {
                        g.set_dragging(false);
                    }
                }
                // 現在能不能改文件（打點中、原始碼模式中不能）：翻譯、讀音兩頁的格子照它，進出時要重填
                let fixed = tp.borrow().active() || ui.get_source_mode();
                // 「翻譯」面板：文件、選取或能不能改變了就重排（面板沒開著時它直接回來）
                if let Some(pp) = ppl.borrow().clone() {
                    let d = doc.borrow();
                    let sig = d.session.as_ref().map_or_else(String::new, |s| {
                        format!("{}|{}|{:?}|{fixed}", d.serial, s.revision(), s.selection())
                    });
                    drop(d);
                    if *ppseen.borrow() != sig {
                        *ppseen.borrow_mut() = sig;
                        slint::Timer::single_shot(std::time::Duration::ZERO, move || pp.refresh());
                    }
                }
                // 「讀音」面板：換文件、文件改了（含復原重做）、選到別行、進出打點模式與原始碼模式時重填
                if let Some(rp) = rpl.borrow().clone() {
                    let d = doc.borrow();
                    let sig = d.session.as_ref().map_or_else(String::new, |s| {
                        format!(
                            "{}|{}|{:?}|{fixed}",
                            d.serial,
                            s.revision(),
                            s.selection().line,
                        )
                    });
                    drop(d);
                    if *rpseen.borrow() != sig {
                        *rpseen.borrow_mut() = sig;
                        slint::Timer::single_shot(std::time::Duration::ZERO, move || rp.refresh());
                    }
                }
                // 狀態列的主要輸出（換文件、匯出記住、復原重做之後都跟著變）
                {
                    let t = crate::studio_output::main_output_text(doc.borrow().session.as_ref());
                    if ui.get_output_text() != t.as_str() {
                        ui.set_output_text(t.into());
                    }
                }
                // 狀態列的輸出裝置欄（studio-ui §1.6；Qt 版 calibration.device_text）：「裝置名稱（校正 −42 ms）」或「（未校正）」；
                // 沒載音檔時不顯示
                {
                    let t = audio
                        .borrow()
                        .transport
                        .as_ref()
                        .map_or_else(String::new, |tr| {
                            let name = tr.device_name();
                            match calibration_ms(
                                lay.get(),
                                fcal.borrow().as_ref(),
                                &tr.device,
                            ) {
                                Some(c) => crate::tc("Calibration", "", "{0}（校正 {1} ms）")
                                    .replace("{0}", &name)
                                    .replace("{1}", &format!("{c:+.0}").replace('-', "−")),
                                None => crate::tc("Transport", "", "{0}（未校正）")
                                    .replace("{0}", &name),
                            }
                        });
                    if ui.get_status_device() != t.as_str() {
                        ui.set_status_device(t.into());
                    }
                }
                // 驗證面板：文件改了（150 ms 合併）、音訊載好、離開打點時重跑（Qt 版 validation.py 的時機）；
                // 延到這一圈之後，不和這裡的借用撞
                if let Some(p) = vlt.borrow().clone() {
                    let rev = doc.borrow().session.as_ref().map(|s| s.revision());
                    let has_audio = audio.borrow().transport.is_some();
                    let busy = tp.borrow().busy();
                    let (r0, a0, t0) = vseen.get();
                    vseen.set((rev, has_audio, busy));
                    let call = |f: fn(&Rc<crate::studio_validation::Panel>)| {
                        let p = p.clone();
                        slint::Timer::single_shot(std::time::Duration::ZERO, move || f(&p));
                    };
                    if rev != r0 {
                        call(|p| p.changed());
                    }
                    if has_audio && !a0 {
                        call(|p| p.refresh());
                    }
                    if t0 && !busy {
                        call(|p| p.settled());
                    }
                }
                let done = {
                    let a = audio.borrow();
                    match &a.loading {
                        Some((job, slot, ..)) => {
                            let got = slot.lock().ok().and_then(|mut s| s.take());
                            if got.is_none() {
                                let pct = job
                                    .progress()
                                    .map(|p| format!("（{:.0}%）", p * 100.0))
                                    .unwrap_or_default();
                                let name =
                                    a.loading.as_ref().map(|l| l.3.clone()).unwrap_or_default();
                                ui.set_status(
                                    format!(
                                        "{}{pct}",
                                        crate::tf("Transport", "載入音訊：{0}", &[&name])
                                    )
                                    .into(),
                                );
                                if let Some(p) = job.progress() {
                                    ui.global::<StudioTransport>().set_audio_text(
                                        format!("{} {:.0}%", ttr("載入中…"), p * 100.0).into(),
                                    );
                                }
                            }
                            got
                        }
                        None => None,
                    }
                };
                if let Some(result) = done {
                    let (_, _, expect, name, path) =
                        audio.borrow_mut().loading.take().expect("正在載入");
                    match result {
                        Ok(l) => {
                            // 「載入音訊…」時已經綁定別的：歌詞有時間就也比對、先問（dialogs §3）
                            let bound = || {
                                let d = doc.borrow();
                                let s = d.session.as_ref()?;
                                s.audio()
                                    .and_then(|a| a.sha256.clone())
                                    .filter(|_| studio_audio::has_times(s))
                            };
                            let want = expect.clone().unwrap_or_else(bound);
                            let differs = want.is_some_and(|sha| sha != l.sha256);
                            if differs {
                                // 訊息框開著時計時器照跑：等這一圈的借用都放開再問
                                let ask = ask_audio.clone();
                                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                                    ask(l);
                                });
                            } else {
                                attach_audio(l, expect.is_some());
                            }
                        }
                        Err((code, detail)) if code == "cancelled" => {
                            let _ = detail;
                            ui.set_status(ttr("已取消載入音訊。").into());
                        }
                        Err((code, detail)) => {
                            println!("載入音訊失敗：{code}：{detail}");
                            let gone = expect.is_some() && code == "io.not_found";
                            crate::logs::studio(|l| {
                                l.event(
                                    karastella_core::diag::Severity::Warning,
                                    if gone { "audio.missing" } else { &code },
                                    &detail,
                                    &[("path", &name)],
                                );
                            });
                            let mut args = std::collections::BTreeMap::new();
                            args.insert(
                                "path".to_string(),
                                karastella_core::diag::ArgValue::Str(path.display().to_string()),
                            );
                            let why = crate::codes::code_text(&code, &args);
                            // 原本那一首還在：照樣能播，原因用訊息框說；沒有時寫在時間軸上、可以重試
                            let kept = audio.borrow().transport.is_some();
                            if kept || expect.is_none() {
                                let text = format!("{why}\n{}", path.display());
                                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                                    crate::shell::warning_box(&ttr("無法載入音訊"), &text);
                                });
                            }
                            if !gone {
                                ui.set_status(
                                    ttr("音訊載入失敗：{0}").replace("{0}", &why).into(),
                                );
                            }
                            if !kept {
                                let mut a = audio.borrow_mut();
                                if gone {
                                    a.missing = Some(name.clone());
                                } else {
                                    a.missing = None;
                                    a.broken = Some(Broken { path, expect, why });
                                }
                            }
                        }
                    }
                    rt();
                    return;
                }
                rtl();
                // 狀態列右邊：打點模式的狀態
                let state = tap_state_text(tp.borrow().state, doc.borrow().session.as_ref());
                // 擱置時前面畫警示圖示（向量，不靠字型的 ⚠）
                let warn = matches!(tp.borrow().state, studio_tap::State::Suspended);
                if ui.get_tap_warn() != warn {
                    ui.set_tap_warn(warn);
                    // 歌詞表的上緣也明寫（tap-flow §7）
                    ui.global::<StudioTable>()
                        .set_notice(if warn { state.as_str().into() } else { "".into() });
                }
                if ui.get_tap_state() != state.as_str() {
                    ui.set_tap_state(state.into());
                }
                // 傳輸列：速度、循環、打點模式、打點對象、音量（照指令的勾與播放的設定；有變才設）
                {
                    let g = ui.global::<StudioTransport>();
                    let (vol, muted, rate) = pb.get();
                    // 速度：剛好是選單上的一級就用選單的寫法（1.0×），其他（自訂）照 Qt 版的「{0}×」
                    let speed = studio_audio::SPEEDS
                        .iter()
                        .find(|x| (x.1 - rate).abs() < 1e-9)
                        .map_or_else(
                            || crate::tf("Transport", "{0}×", &[&format!("{rate}")]),
                            |x| crate::studio_shortcuts::name_of(x.0),
                        );
                    if g.get_speed_text() != speed.as_str() {
                        g.set_speed_text(speed.into());
                    }
                    if g.get_volume() != i32::from(vol) {
                        g.set_volume(i32::from(vol));
                    }
                    if g.get_muted() != muted {
                        g.set_muted(muted);
                    }
                    let has_doc = doc.borrow().session.is_some();
                    if g.get_tap_enabled() != has_doc {
                        g.set_tap_enabled(has_doc);
                    }
                    let tap_on = tp.borrow().active();
                    if g.get_tap_on() != tap_on {
                        g.set_tap_on(tap_on);
                    }
                    // 用手指選範圍：下面那一列寫什麼；選好之後選取變回一個單位、打點模式打開就收起來
                    {
                        let t = ui.global::<StudioTable>();
                        if t.get_pick() != 0 {
                            let d = doc.borrow();
                            match d
                                .session
                                .as_ref()
                                .filter(|_| !tp.borrow().active())
                                .and_then(|s| pick_text(s, t.get_pick()))
                            {
                                Some(text) => {
                                    if t.get_pick_text() != text.as_str() {
                                        t.set_pick_text(text.into());
                                    }
                                }
                                None => t.set_pick(0),
                            }
                        }
                    }
                    // 觸控打點鈕：打點模式開著、打點區打開時才出現；放哪裡照設定
                    let bar = matches!(
                        lay.get().and_then(|l| l.get(&["editor", "tap_pad"])),
                        Some(karastella_core::settings::Value::Str(s)) if s == "toolbar"
                    );
                    let pad = match (tap_on && pad_open.get(), bar) {
                        (false, _) => 0,
                        (true, false) => 1,
                        (true, true) => 2,
                    };
                    if g.get_pad() != pad {
                        g.set_pad(pad);
                    }
                    let ready = g.get_has_audio()
                        && doc
                            .borrow()
                            .session
                            .as_ref()
                            .and_then(karastella_core::edit::session::Session::tap)
                            .is_some_and(|t| !t.at_end);
                    if g.get_pad_ready() != ready {
                        g.set_pad_ready(ready);
                    }
                    let track = tap_on
                        .then(|| tap_track(doc.borrow().session.as_ref()))
                        .flatten()
                        .map_or_else(String::new, |n| crate::tf("Validation", "〈{0}〉", &[&n]));
                    if g.get_tap_track() != track.as_str() {
                        g.set_tap_track(track.into());
                    }
                    let target = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| s.tap())
                        .and_then(|t| crate::tapping::TARGETS.iter().position(|x| *x == t.target));
                    let ti = target.map_or(-1, |i| i32::try_from(i).unwrap_or(-1));
                    if g.get_target() != ti {
                        g.set_target(ti);
                        if let Some(c) = ccl.borrow().as_ref() {
                            for (i, id) in TARGET_IDS.iter().enumerate() {
                                c.check(id, target == Some(i));
                            }
                        }
                    }
                    let loop_on = ccl
                        .borrow()
                        .as_ref()
                        .is_some_and(|c| c.is_checked("play.loop.enable"));
                    if g.get_loop_on() != loop_on {
                        g.set_loop_on(loop_on);
                    }
                }
                // 右欄的屬性分頁：值一樣就不重填
                if ui.get_side_tab() == 0
                    && let Some(p) = props.borrow().as_ref()
                {
                    p.refresh();
                }
                {
                    let tab = usize::try_from(ui.get_side_tab()).unwrap_or(0);
                    let open = SIDE_TABS
                        .get(tab)
                        .filter(|_| tab > 0)
                        .map(|id| crate::studio_shortcuts::name_of(id))
                        .unwrap_or_default();
                    if ui.get_side_open_text().as_str() != open {
                        ui.set_side_open_text(open.into());
                    }
                }
                // 狀態列右邊的固定欄位（Qt 版 statusbar.py）：檔名＋●、工作目錄、表的縮放（不是 100% 時加粗）
                {
                    let project = {
                        let d = doc.borrow();
                        match (d.session.as_ref(), d.path.as_ref()) {
                            (None, _) => String::new(),
                            (Some(s), p) => {
                                let mut n = p.map_or_else(
                                    || crate::tc("StatusBar", "", "未命名"),
                                    |p| karastella_view::idle::file_label(p),
                                );
                                if s.dirty() {
                                    n.push_str(" ●");
                                }
                                n
                            }
                        }
                    };
                    if ui.get_status_project().as_str() != project {
                        ui.set_status_project(project.into());
                    }
                    // 換了工作目錄（含啟動時）才查能不能用；要實際寫一個暫存檔，一律在背景
                    let folder = workdir_of(lay.get());
                    if !wd_seen.get() || wd_look.borrow().0 != folder {
                        wd_seen.set(true);
                        *wd_look.borrow_mut() = (folder.clone(), "ok");
                        if let (Some(p), Some(dir)) = (folder.clone(), wd_cfg.clone()) {
                            let (look, asked) = (wd_look.clone(), p.clone());
                            crate::later::run_then(
                                move || {
                                    karastella_core::sandbox::ConfigDir::open(&dir, false).map_or(
                                        "ok",
                                        |cd| {
                                            crate::workdir_check::check_workdir_with(&cd, &p, true)
                                        },
                                    )
                                },
                                || {},
                                move |code| {
                                    let mut look = look.borrow_mut();
                                    if look.0.as_ref() == Some(&asked) {
                                        look.1 = code;
                                    }
                                },
                            );
                        }
                    }
                    let code = wd_look.borrow().1;
                    let outside = doc.borrow().outside;
                    let ts = |s: &str| crate::tc("Studio", "", s);
                    let (wd, tip) = match &folder {
                        None => (
                            ts("工作目錄：未設定"),
                            ts("要寫檔的功能（存檔、匯出、自動存檔、記錄檔）先停用；從「檔案 ▸ 工作目錄 ▸ 變更…」設定。"),
                        ),
                        Some(p) => {
                            let full = p.display().to_string();
                            let name = if app_folder().as_ref() == Some(p) {
                                crate::tc("Player", "", "App 資料夾")
                            } else {
                                p.file_name().map_or_else(
                                    || full.clone(),
                                    |n| n.to_string_lossy().into_owned(),
                                )
                            };
                            if code == "ok" && outside {
                                // 開的檔不在工作目錄裡（studio-ui §1.6、§1.7）
                                (
                                    crate::tf("Studio", "工作目錄：{0}／檔案唯讀", &[&name]),
                                    format!(
                                        "{full}\n{}",
                                        ts("目前的檔案不在工作目錄裡：以唯讀方式開啟，儲存時將另存至工作目錄。")
                                    ),
                                )
                            } else if code == "ok" {
                                (crate::tf("Studio", "工作目錄：{0}", &[&name]), full)
                            } else {
                                (
                                    crate::tf("Studio", "工作目錄：{0}（無法使用）", &[&name]),
                                    format!("{full}\n{}", crate::workdir_check::reason_text(code)),
                                )
                            }
                        }
                    };
                    if ui.get_status_workdir().as_str() != wd {
                        ui.set_status_workdir(wd.into());
                    }
                    if ui.get_status_workdir_tip().as_str() != tip {
                        ui.set_status_workdir_tip(tip.into());
                    }
                    if let Some(c) = ccl.borrow().as_ref() {
                        c.enable("file.workdir.open", folder.is_some() && code != "missing");
                    }
                    if let Some((text, plain)) = zoom.borrow().as_ref().map(|z| z.status())
                        && ui.get_status_table().as_str() != text
                    {
                        ui.set_status_table(text.into());
                        ui.set_status_table_bold(!plain);
                    }
                }
                // 縮放列的「跟隨：翻頁 ▾」照目前勾的那一個
                {
                    let text = follow_text(ccl.borrow().as_ref());
                    let g = ui.global::<StudioTimeline>();
                    if g.get_follow_text().as_str() != text {
                        g.set_follow_text(text.into());
                    }
                }
                // 打點中時間軸不拉選取範圍（Qt 版：打點中按時間尺直接跳過去）
                let band_ok = matches!(tp.borrow().state, studio_tap::State::Off);
                if ui.global::<StudioTimeline>().get_band_ok() != band_ok {
                    ui.global::<StudioTimeline>().set_band_ok(band_ok);
                }
                // 行的指令：有文件、不在打點模式時才能按（tap-flow §1.2：會動到時間的編輯指令打點中停用）
                if let Some(c) = ccl.borrow().as_ref() {
                    let on = doc.borrow().session.is_some()
                        && matches!(tp.borrow().state, studio_tap::State::Off);
                    for (id, _) in crate::studio_lineops::IDS {
                        c.enable(id, on);
                    }
                    for id in crate::studio_seg::IDS {
                        c.enable(id, on);
                    }
                    // 分割單位：選到的單位有分割點才能按（同 Qt 版；一個字的單位灰掉，不再按了才說不能分割）
                    c.enable(
                        "lyric.seg.split",
                        on && doc
                            .borrow()
                            .session
                            .as_ref()
                            .is_some_and(crate::studio_split::can_split),
                    );
                    {
                        let lyric = doc
                            .borrow()
                            .path
                            .as_ref()
                            .is_some_and(|p| !karastella_core::project::is_project_path(p));
                        c.enable("file.reopenAs.encoding", lyric);
                        c.enable("file.reopenAs.format", lyric);
                    }
                    {
                        let a = audio.borrow();
                        let missing = a.transport.is_none() && a.loading.is_none();
                        let has_ref = doc
                            .borrow()
                            .session
                            .as_ref()
                            .is_some_and(|s| s.audio().is_some());
                        c.enable("file.relinkAudio", missing && has_ref);
                    }
                    // 復原、重做：能不能按，後面接步驟的名稱（文件或位置變了才重組）
                    {
                        let d = doc.borrow();
                        let key = (
                            audio.borrow().epoch,
                            d.session.as_ref().map(|s| s.revision()),
                        );
                        if steps_seen.replace(Some(key)) != Some(key) {
                            let s = d.session.as_ref();
                            let (undo, redo) = s.map_or_else(
                                || (String::new(), String::new()),
                                |s| {
                                    let name = crate::studio_history::menu_suffix;
                                    (name(s, s.undo_step()), name(s, s.redo_step()))
                                },
                            );
                            c.set_step_names(&undo, &redo);
                            c.enable("edit.undo", s.is_some_and(|s| s.undo_step().is_some()));
                            c.enable("edit.redo", s.is_some_and(|s| s.redo_step().is_some()));
                        }
                    }
                    c.enable(
                        "tag.stamp",
                        !matches!(tp.borrow().state, studio_tap::State::Off),
                    );
                    // 文字面板沒有未套用的變更時，套用、捨棄停用（Qt 版 textpanel.py）
                    let unapplied = ui.global::<crate::StudioTextTab>().get_dirty();
                    for id in ["lyric.applyText", "lyric.discardText"] {
                        c.enable(id, unapplied);
                    }
                    // 打點中、原始碼模式：整批停用（tap-flow §1.2、source-mode §1；Qt 版同）。播放選取範圍那三個只有單鍵停用，
                    // 選單上照常能按（打點中也能從選取處開始播）
                    c.block(
                        crate::studio_menus::Block::Tapping,
                        !matches!(tp.borrow().state, studio_tap::State::Off),
                        |id| studio_tap::MENU_OFF.contains(&id),
                    );
                    c.block(
                        crate::studio_menus::Block::Source,
                        ui.get_source_mode(),
                        crate::studio_source::locked,
                    );
                    // 間奏（Qt 版 interlude.update_checks）：標記三項選取裡有空白行才能按、勾第一行的值（各行不一樣時都不勾）；
                    // 門檻七項文件可以改時才能按、勾目前的
                    {
                        let d = doc.borrow();
                        let s = d.session.as_ref();
                        let writable = s.filter(|s| s.read_only().is_none());
                        let st = writable.and_then(|s| s.interlude_state());
                        let gap = s.map(|s| s.song_interlude().gap_ms);
                        for (id, v) in crate::studio_interlude::MARKS {
                            c.enable(id, st.is_some());
                            c.check(id, st.is_some_and(|(x, mixed)| !mixed && x == v));
                        }
                        for (id, ms) in crate::studio_interlude::GAPS {
                            c.enable(id, writable.is_some());
                            c.check(id, gap == Some(ms));
                        }
                    }
                    // 整理工具：「補完選取範圍」另外要選到一行
                    let has_sel = doc
                        .borrow()
                        .session
                        .as_ref()
                        .is_some_and(|s| s.selection().line.is_some());
                    // 軌的指令：刪除目前軌另外要目前軌不是主軌（Qt 版 update_enabled）
                    let cur = doc.borrow().session.as_ref().and_then(|s| {
                        crate::studio_tracks::current_role(
                            s,
                            ppl.borrow().as_ref().and_then(|p| p.current_track()),
                        )
                    });
                    // 讀音：換顯示的打點中也能用；勾選照文件的顯示方式（單選）
                    {
                        let shown = doc.borrow().session.as_ref().map(|s| s.reading_display());
                        let tapping = !matches!(tp.borrow().state, studio_tap::State::Off);
                        let paired = doc
                            .borrow()
                            .session
                            .as_ref()
                            .is_some_and(crate::studio_reading::on_paired);
                        for id in crate::studio_reading::IDS {
                            c.enable(
                                id,
                                crate::studio_reading::enabled(
                                    id,
                                    shown.is_some(),
                                    tapping,
                                    paired,
                                ),
                            );
                            if let Some(d) = crate::studio_reading::display_of(id) {
                                c.check(id, shown == Some(d));
                            }
                        }
                        // 自動推測讀音：打點中停用（design/auto-reading §1；Qt 版同）
                        c.enable("lyric.reading.auto", shown.is_some() && !tapping);
                    }
                    for id in crate::studio_tracks::IDS {
                        c.enable(
                            id,
                            crate::studio_tracks::enabled(
                                id,
                                doc.borrow().session.is_some(),
                                !matches!(tp.borrow().state, studio_tap::State::Off),
                                cur,
                            ),
                        );
                    }
                    for id in crate::studio_recog::IDS {
                        c.enable(
                            id,
                            crate::studio_recog::enabled(
                                id,
                                doc.borrow().session.is_some(),
                                !matches!(tp.borrow().state, studio_tap::State::Off),
                            ),
                        );
                    }
                    for id in crate::studio_meta::IDS {
                        c.enable(
                            id,
                            crate::studio_meta::enabled(
                                id,
                                doc.borrow().session.is_some(),
                                !matches!(tp.borrow().state, studio_tap::State::Off),
                            ),
                        );
                    }
                    for id in crate::studio_tidy::IDS {
                        c.enable(
                            id,
                            crate::studio_tidy::enabled(
                                id,
                                doc.borrow().session.is_some(),
                                !matches!(tp.borrow().state, studio_tap::State::Off),
                                has_sel,
                            ),
                        );
                    }
                }
                // 多段選取：停用只作用在一段的指令（放在上面照各自條件設完之後），狀態列寫段數與行
                if let Some(c) = ccl.borrow().as_ref() {
                    let info = doc
                        .borrow()
                        .session
                        .as_ref()
                        .filter(|s| s.tap().is_none())
                        .and_then(crate::studio_multisel::describe);
                    if let Some(text) = msl.refresh(c, info, &ui.get_status()) {
                        ui.set_status(text.into());
                    }
                }
                // 標題的 ●：蓋章、復原、存檔之後跟著變
                let title = title_of(&doc.borrow());
                if ui.get_window_title() != title.as_str() {
                    ui.set_window_title(title.into());
                }
                // 預覽開著：跟著播放器的位置（和桌面歌詞跟著播放器同一套規則）
                if let (Some(p), Some(t)) =
                    (pv.borrow().as_ref(), audio.borrow().transport.as_ref())
                {
                    let (pos, playing) = t.position();
                    // 打點中：每打一下才前進，不照時間掃
                    let line = {
                        let f = fol.borrow();
                        let heads = f.points.iter().map(|x| x.1 as f64);
                        heads.filter(|h| *h <= pos).reduce(f64::max)
                    };
                    match tp.borrow().preview_at(pos, line) {
                        Some(at) => p.update(at, false, t.speed()),
                        None => p.update(pos, playing, t.speed()),
                    }
                }
                // 播放選取範圍：播到結束就停（在這個計時器的間隔內；Qt 版 transport.py 的 _stop_at）
                {
                    let mut a = audio.borrow_mut();
                    let reached = match (a.stop_at, a.transport.as_ref()) {
                        (Some(b), Some(t)) => {
                            let (pos, pl) = t.position();
                            pl && pos >= b
                        }
                        _ => false,
                    };
                    if reached {
                        if let Some(t) = a.transport.as_ref() {
                            t.pause();
                            println!("播放選取範圍：播到結束，停在 {:.0} ms", t.position().0);
                        }
                        a.stop_at = None;
                    }
                }
                // 播放中：時間跟著走；剛播到曲尾時說一聲
                let playing = {
                    let a = audio.borrow();
                    a.transport.as_ref().map(|t| t.position().1)
                };
                if let Some(p) = playing {
                    let was = audio.borrow().was_playing;
                    if p != was {
                        let now = audio.borrow().transport.as_ref().map_or(0, |t| t.now_ns());
                        tp.borrow_mut().playing_changed(p, now);
                    }
                    if p || was {
                        rt();
                    }
                    if was && !p {
                        let at_end = audio
                            .borrow()
                            .transport
                            .as_ref()
                            .is_some_and(|t| t.position().0 + 50.0 >= t.duration_ms as f64);
                        if at_end {
                            ui.set_status(ttr("已到曲尾。").into());
                        }
                    }
                    audio.borrow_mut().was_playing = p;
                }
            },
        );
    }
    // 播放的指令：還不能播時照 Qt 版說原因
    let play_cmd = {
        let (w, audio, rt, pv) = (
            ui.as_weak(),
            audio.clone(),
            refresh_transport.clone(),
            preview.clone(),
        );
        let (tap, doc) = (tap.clone(), doc.clone());
        Rc::new(move |what: &str, ms: f64| {
            let Some(ui) = w.upgrade() else { return };
            let a = audio.borrow();
            let Some(t) = a.transport.as_ref() else {
                ui.set_status(why_silent(&a).into());
                return;
            };
            let (pos, playing) = t.position();
            let sel = doc
                .borrow()
                .session
                .as_ref()
                .map(karastella_core::edit::session::Session::selection)
                .unwrap_or_default();
            // 播放選取範圍的停止點：只有「selection」會設，其他（跳轉、暫停、停止）都清掉（同 Qt 版 seek、toggle）
            let mut stop_at = None;
            let target = match what {
                "toggle" => {
                    // 打點模式的待命用「播放／暫停」開始：先預捲（tap-flow §2.5）
                    let base = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(karastella_core::edit::session::Session::tap_preroll_base);
                    let start = if playing {
                        None
                    } else {
                        let mut tp = tap.borrow_mut();
                        let ab = tp.loop_line.map(|l| (l.a_ms as f64, l.b_ms as f64));
                        tp.preroll_start(base.map(|b| b as f64), pos, ab)
                    };
                    match start {
                        Some(st) => t.play_from(st),
                        None => t.toggle(),
                    }
                    if playing {
                        // 暫停：寬限期限從這一刻算（遲到的鍵照暫停前聽到的位置）
                        tap.borrow_mut().playing_changed(false, t.now_ns());
                    }
                    start
                }
                // 停止：回到這次播放的起點（studio-ui §2.2）
                "stop" => {
                    let to = t.stop();
                    tap.borrow_mut().stopped_to_start();
                    Some(to)
                }
                "home" => {
                    t.seek(0.0);
                    tap.borrow_mut()
                        .jumped(0.0, true, playing, t.now_ns(), None, sel);
                    Some(0.0)
                }
                // 倒退／前進：只動播放頭，打點游標不動（tap-flow §1.2、PV-2）
                "skip" => {
                    t.seek(ms);
                    tap.borrow_mut()
                        .jumped(ms, false, playing, t.now_ns(), None, sel);
                    Some(ms)
                }
                // 播放選取範圍（studio-ui §2.2；Qt 版 play_selection）：從選取的開始播到它的結束就停
                "selection" => {
                    let dur = t.duration_ms as i64;
                    let got = doc
                        .borrow()
                        .session
                        .as_ref()
                        .map(|s| s.selection_span(Some(dur)));
                    match got {
                        Some(Ok((a0, b0))) => {
                            let from = a0 as f64;
                            t.play_from(from);
                            tap.borrow_mut()
                                .jumped(from, true, playing, t.now_ns(), None, sel);
                            let b0 = b0.unwrap_or(dur);
                            stop_at = Some(b0 as f64);
                            ui.set_status(
                                crate::tf(
                                    "Transport",
                                    "播放選取範圍：{0}～{1}",
                                    &[&studio_table::time_text(a0), &studio_table::time_text(b0)],
                                )
                                .into(),
                            );
                            Some(from)
                        }
                        Some(Err(karastella_core::edit::session::LoopRefusal::NoSelection))
                        | None => {
                            ui.set_status(ttr("先選一行或一段。").into());
                            None
                        }
                        Some(Err(_)) => {
                            ui.set_status(ttr("選取範圍的開頭尚無時間，無法播放。").into());
                            None
                        }
                    }
                }
                // 從按右鍵的那一點播（Qt 版 play_from）：跳過去，停著的話開始播
                "from" => {
                    let ms = ms.clamp(0.0, t.duration_ms as f64);
                    t.play_from(ms);
                    tap.borrow_mut()
                        .jumped(ms, true, playing, t.now_ns(), None, sel);
                    Some(ms)
                }
                // 播放頭移到選取處（Qt 版 to_selection）：選到的那一站的時間；打點游標照跳轉的規則
                "toSelection" => {
                    let at = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(karastella_core::edit::session::Session::selection_time);
                    if let Some(ms) = at {
                        let ms = (ms as f64).clamp(0.0, t.duration_ms as f64);
                        t.seek(ms);
                        tap.borrow_mut()
                            .jumped(ms, true, playing, t.now_ns(), None, sel);
                        Some(ms)
                    } else {
                        ui.set_status(ttr("選取處沒有時間。").into());
                        None
                    }
                }
                // 點時間尺、拖位置：打點游標移到新位置之後的第一站（播放中等寬限，tap-flow §2.1、§2.4）
                _ => {
                    t.seek(ms);
                    tap.borrow_mut()
                        .jumped(ms, true, playing, t.now_ns(), None, sel);
                    Some(ms)
                }
            };
            drop(a);
            audio.borrow_mut().stop_at = stop_at;
            if let (Some(to), Some(p)) = (target, pv.borrow().as_ref()) {
                p.seek(to);
            }
            rt();
        })
    };
    {
        let g = ui.global::<StudioTransport>();
        let p = play_cmd.clone();
        g.on_toggle(move || p("toggle", 0.0));
        let p = play_cmd.clone();
        g.on_stop(move || p("stop", 0.0));
        let p = play_cmd.clone();
        g.on_home(move || p("home", 0.0));
        let p = play_cmd.clone();
        g.on_seek(move |ms| p("seek", f64::from(ms)));
    }

    // 檔案 ▸ 最近開啟（studio_recent；兩版共用同一份清單）
    let recent = Rc::new(crate::studio_recent::Recent::new(cfg.clone()));
    // 以指定方式重新開啟：下一次開檔用的編碼與格式（用一次就清掉）
    type OpenOverride = Rc<RefCell<Option<(Option<String>, Option<String>)>>>;
    let open_override: OpenOverride = Rc::default();
    // 原始碼模式（後面才建）：要換掉文件或結束時先讀回；文件換了就一定要離開
    struct SourceExit {
        leave: Rc<dyn Fn(Then<()>)>,
        drop: Rc<dyn Fn()>,
    }
    let source_late: Rc<RefCell<Option<SourceExit>>> = Rc::default();
    // 換上這一份文件（開檔、新增專案、關閉共用）：歌詞表、提示列、預覽、打樁、驗證、自動存檔、標題、音訊、打點模式都重設；
    // `p`＝檔案路徑（新增專案、關閉時 None）；`done`＝要寫在狀態列的字（空字串＝不改）
    type UseSession = Rc<dyn Fn(karastella_core::edit::session::Session, Option<&Path>, &str)>;
    // 讀音自動推測的提示列等前一則（開檔時的辨識結果）關掉才出（auto-reading §2.4、PV-460）
    let auto_prompt_pending: Rc<Cell<bool>> = Rc::default();
    // 開檔的票號：又開了別的檔、按了新增或關閉，都換一張——還在背景讀的那一次讀好了也不換上
    let opening: Rc<Cell<u64>> = Rc::default();
    // 剛開的這個檔是不是照「記住的編碼」讀的（換文件時寫進提示列，用一次就清掉）
    let remembered_encoding: Rc<Cell<bool>> = Rc::default();
    let use_session: UseSession = {
        let app = auto_prompt_pending.clone();
        let (recent, by_record, opening) =
            (recent.clone(), remembered_encoding.clone(), opening.clone());
        let (asv, asd) = (autosaver.clone(), autosave_drop.clone());
        let (w, doc, layer, cfg) = (ui.as_weak(), doc.clone(), layer.clone(), cfg.clone());
        let (tap, cc) = (tap.clone(), cmds_cell.clone());
        let vlo = validation_late.clone();
        let sto = staking_late.clone();
        let met = meta_late.clone();
        let (audio, la, rt, follow, pv) = (
            audio.clone(),
            load_audio.clone(),
            refresh_transport.clone(),
            follow.clone(),
            preview.clone(),
        );
        let source = source_late.clone();
        let (editing, pairs) = (edit_target.clone(), pairpanel_late.clone());
        let readings = readingpanel_late.clone();
        Rc::new(
            move |mut s: karastella_core::edit::session::Session, p: Option<&Path>, done: &str| {
                let Some(ui) = w.upgrade() else { return };
                // 打到一半的框記著舊文件的行編號：收掉，不能套到新文件的行上
                editing.borrow_mut().take();
                if ui.get_line_editing() {
                    ui.set_line_editing(false);
                    ui.invoke_focus_table();
                }
                if let Some(p) = pairs.borrow().as_ref() {
                    p.forget();
                }
                if let Some(p) = readings.borrow().as_ref() {
                    p.forget();
                }
                let outside =
                    p.is_some_and(|p| workdir_of(layer.get()).is_none_or(|w| !inside(p, &w)));
                // 專案檔寫著使用者沒有用過的主機上的音檔時，不自動連過去
                s.hold_back_audio(p, |h| {
                    cfg.as_deref().is_some_and(|d| {
                        karastella_core::settings::files::known_hosts(d)
                            .iter()
                            .any(|k| k == h)
                    })
                });
                // 還留在原始碼模式的話，舊文件的原始碼之後會整份套進這一份
                let leave = source.borrow().as_ref().map(|x| x.drop.clone());
                if let Some(leave) = leave {
                    leave();
                }
                opening.set(opening.get() + 1);
                // 換了文件：點擊音照新的文件重算
                audio.borrow_mut().epoch += 1;
                let rows = studio_table::rows_marked(
                    &s,
                    &seg_info(layer.get(), &s),
                    &studio_table::Problems::new(),
                );
                ui.global::<StudioTable>().set_rows(rows);
                *follow.borrow_mut() = Follow {
                    points: studio_table::follow_points(&s),
                    current: None,
                    places: studio_table::row_places(&s),
                    selected: None,
                    told: None,
                };
                ui.global::<StudioTable>().set_selected_row(-1);
                ui.global::<StudioTable>().set_current_row(-1);
                {
                    // 提示列：開檔時辨識了什麼＋照這首記住的設定做了什麼（studio-ui §1.7）
                    let mut prompt = studio_table::summary_text(&s);
                    if let Some(r) = s.record_report() {
                        let rec = crate::studio_recog::report_text(&r, s.record_roles());
                        if !rec.is_empty() {
                            if !prompt.is_empty() {
                                prompt.push(' ');
                            }
                            prompt.push_str(&rec);
                        }
                    }
                    // 提示列的按鈕（Qt 版 document.py：檢視…、還原、角色不對？、照紀錄有對不回的項目時「從紀錄中移除」）
                    let ready = !prompt.is_empty()
                        && s.recognition_status()
                            == karastella_core::edit::session::RecognitionStatus::Ready;
                    // 編碼可能不對、或照記住的編碼讀的：寫在最前面，附「指定編碼…」（encoding-detection §7.2）
                    let encoding = encoding_prompt(&s, by_record.replace(false));
                    if let Some(e) = &encoding {
                        prompt = if prompt.is_empty() {
                            e.clone()
                        } else {
                            format!("{e} {prompt}")
                        };
                    }
                    let show = !prompt.is_empty();
                    let forget = cfg.is_some()
                        && s.song_record_key().is_some()
                        && s.record_report().is_some_and(|r| r.unmatched > 0);
                    ui.set_prompt(prompt.into());
                    let ss = |v: Vec<String>| {
                        slint::ModelRc::new(slint::VecModel::from(
                            v.into_iter()
                                .map(slint::SharedString::from)
                                .collect::<Vec<_>>(),
                        ))
                    };
                    let dt = |x: &str| crate::tc("Document", "", x);
                    let (mut labels, mut ids) = (Vec::new(), Vec::new());
                    let mut button = |label: &str, id: &str| {
                        labels.push(dt(label));
                        ids.push(id.to_string());
                    };
                    if ready {
                        button("檢視…", "tools.conventions.openResults");
                        button("還原", "tools.conventions.revert");
                        button("角色不對？", "tools.conventions.roles");
                    }
                    if forget {
                        button("從紀錄中移除", PROMPT_FORGET);
                    }
                    if encoding.is_some() {
                        button("指定編碼…", "file.reopenAs.encoding");
                    }
                    ui.set_prompt_labels(ss(labels));
                    ui.set_prompt_ids(ss(ids));
                    ui.set_prompt_close_text(dt("關閉").into());
                    // 讀音自動推測（§2.4）：別的提示在的時候先等；沒有時馬上問
                    let never = auto_reading_never(layer.get(), &s);
                    match crate::studio_autoread::prompt_offer(&s, never) {
                        Some(text) if !show => {
                            app.set(false);
                            show_auto_prompt(&ui, &text);
                        }
                        Some(_) => app.set(true),
                        None => app.set(false),
                    }
                }
                if let Some(pr) = pv.borrow().as_ref() {
                    pr.set_session(&s, None, layer.get());
                }
                println!("提示列：{}", studio_table::summary_text(&s));
                // 開檔失敗的說明收起來；讀檔與辨識的診斷寫進記錄檔（diagnostics §1.6）
                ui.set_open_fail_title(slint::SharedString::default());
                if p.is_some() {
                    crate::logs::studio(|l| {
                        for d in s
                            .read_diagnostics()
                            .iter()
                            .chain(&s.recognition().diagnostics)
                            .chain(s.notes())
                        {
                            l.write(d);
                        }
                    });
                }
                if !done.is_empty() {
                    ui.set_status(done.into());
                }
                // 打樁：換了文件
                let st = sto.borrow().clone();
                if let Some(st) = st {
                    st.document_changed();
                }
                // 開的是歌詞檔（不是專案、不是新文件）：文件換好之後看要不要清除舊檔的臨時記號
                if p.is_some_and(|p| !karastella_core::project::is_project_path(p))
                    && let Some(m) = met.borrow().clone()
                {
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || m.strip_opened());
                }
                // 驗證面板：換了文件（略過的清單清掉、重跑）
                if let Some(p) = vlo.borrow().clone() {
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || p.new_document());
                }
                // 專案檔裡嵌入的優先（一定是綁定的那一個），再來是記的位置
                let embedded = s.embedded_audio().map(|(n, _)| PathBuf::from(n));
                let recorded = s
                    .audio()
                    .map(|r| (r.candidates(p), r.sha256.clone(), studio_export_name(r)));
                let held = s
                    .audio()
                    .and_then(|r| r.held_back())
                    .map(|p| p.display().to_string());
                {
                    let mut d = doc.borrow_mut();
                    d.session = Some(s);
                    d.serial += 1;
                    d.path = p.map(Path::to_path_buf);
                    d.outside = outside;
                }
                if let Some(note) = p.and_then(|p| recent.add(p)) {
                    ui.set_status(note.into());
                }
                // 換了文件：先前那一份自動存檔不需要了，換新的工作階段 id
                let gone = asv.borrow_mut().session_changed();
                asd(gone);
                ui.set_window_title(title_of(&doc.borrow()).into());
                {
                    let mut a = audio.borrow_mut();
                    a.transport = None;
                    a.peaks = None;
                    a.failed = None;
                    a.missing = None;
                    a.broken = None;
                    a.sound = None;
                    if let Some((job, ..)) = a.loading.take() {
                        job.cancel();
                    }
                }
                {
                    let mut t = tap.borrow_mut();
                    t.exit();
                    t.loop_line = None;
                    t.loop_on = false;
                    t.loop_a = None;
                }
                if let Some(c) = cc.borrow().as_ref() {
                    c.check("tag.tapMode", false);
                    c.check("play.loop.enable", false);
                }
                if let Some((cands, sha, name)) = recorded {
                    match embedded.or_else(|| cands.into_iter().find(|c| c.is_file())) {
                        Some(found) => la(found, Some(sha)),
                        None => {
                            let name = name.unwrap_or_default();
                            println!("音檔遺失：{name}");
                            audio.borrow_mut().missing = Some(name);
                            if let Some(at) = held {
                                ui.set_status(crate::tf("Transport", "音檔位於網路位置，未自動開啟：{0}。請使用「檔案 ▸ 重新定位音訊…」指定。", &[&at]).into());
                            }
                        }
                    }
                }
                rt();
            },
        )
    };
    // 開檔失敗（dialogs §3；藍圖 -openfail）：認不出格式時直接開「指定格式」；其他的寫原因與能做的事——沒有別的文件開著時
    // 寫在歌詞表的位置，有的話寫在提示列（不蓋住它）
    type OpenAgain = (PathBuf, (Option<String>, Option<String>), String);
    let open_again_at: Rc<RefCell<Option<OpenAgain>>> = Rc::default();
    let reopen_late: Rc<RefCell<Option<Rc<crate::studio_reopen::Reopen>>>> = Rc::default();
    let open_failed = {
        let (w, doc, at, ro) = (
            ui.as_weak(),
            doc.clone(),
            open_again_at.clone(),
            reopen_late.clone(),
        );
        Rc::new(
            move |p: &Path,
                  how: (Option<String>, Option<String>),
                  f: &crate::studio_reopen::Failure| {
                use crate::studio_reopen::{FailureKind, Mode};
                let Some(ui) = w.upgrade() else { return };
                println!("開檔失敗：{}：{}", p.display(), f.text.replace('\n', "／"));
                crate::logs::studio(|l| {
                    l.event(
                        karastella_core::diag::Severity::Warning,
                        &f.code,
                        "open failed",
                        &[("path", &p.display().to_string())],
                    );
                });
                if let FailureKind::Unknown { plugin } = f.kind
                    && let Some(r) = ro.borrow().clone()
                {
                    ui.set_status(slint::SharedString::default());
                    r.open(Mode::Format, Some(p.to_path_buf()), &f.text, plugin);
                    return;
                }
                *at.borrow_mut() = Some((p.to_path_buf(), how, f.text.clone()));
                let dt = |x: &str| crate::tc("Document", "", x);
                let mut labels = Vec::new();
                let mut ids = Vec::new();
                if f.kind != FailureKind::Io {
                    labels.extend([dt("指定編碼…(&E)"), dt("指定格式…(&F)")]);
                    ids.extend([OPEN_ENCODING, OPEN_FORMAT]);
                }
                labels.push(dt("重試(&R)"));
                ids.push(OPEN_RETRY);
                let list = |v: Vec<String>| {
                    slint::ModelRc::new(slint::VecModel::from(
                        v.into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    ))
                };
                let title = crate::tf("TapTablet", "無法開啟：{0}", &[&studio_audio::name_of(p)]);
                let empty = doc
                    .borrow()
                    .session
                    .as_ref()
                    .is_none_or(|s| s.row_count() == 0);
                if empty {
                    ui.set_open_fail_detail(format!("{}\n{}", f.text, p.display()).into());
                    // 主視窗裡的按鈕不寫助記符：Alt＋字母留給選單列
                    ui.set_open_fail_buttons(list(labels.iter().map(|l| plain_label(l)).collect()));
                    ui.set_open_fail_title(title.as_str().into());
                } else {
                    let plain = labels.iter().map(|l| plain_label(l)).collect();
                    ui.set_prompt(format!("{title}  {}", f.text.replace('\n', " ")).into());
                    ui.set_prompt_labels(list(plain));
                    ui.set_prompt_ids(list(ids.iter().map(ToString::to_string).collect()));
                }
                ui.set_status(title.into());
            },
        )
    };
    // 開一個檔、或從自動存檔復原：在背景讀，還沒好時寫「開啟中」；好了才換上。`then` 拿到有沒有開成。
    // 測試一啟動就要接著做的事（`--command`、`--save`…）要等它開好：`wait_open` 開著時當場讀完
    let wait_open: Rc<Cell<bool>> = Rc::default();
    type Confirm = Rc<dyn Fn(Then<()>)>;
    let confirm_late: Rc<RefCell<Option<Confirm>>> = Rc::default();
    let open_job: Rc<dyn Fn(ToOpen, Then<bool>)> = {
        let oov = open_override.clone();
        let (us, failed, by_record) = (
            use_session.clone(),
            open_failed.clone(),
            remembered_encoding.clone(),
        );
        let (w, layer, dir, doc) = (ui.as_weak(), layer.clone(), config_dir.clone(), doc.clone());
        let (wait, opening, confirm) = (wait_open.clone(), opening.clone(), confirm_late.clone());
        let used = host_used.clone();
        let (settle, unapplied) = (finish_typing.clone(), unapplied.clone());
        Rc::new(move |what: ToOpen, then: Then<bool>| {
            // 要讀的檔、開好之後算是哪個檔（復原時是原來的檔，不是自動存檔那一份）
            let (p, shown, recover) = match what {
                ToOpen::File(p) => (p.clone(), Some(p), false),
                ToOpen::Recover(e) => {
                    (e.path.clone(), e.origin_path().map(Path::to_path_buf), true)
                }
            };
            let name = studio_audio::name_of(&p);
            let t0 = std::time::Instant::now();
            // 照「這個檔記住的編碼與格式」開（Qt 版 Session.open）；重新開啟時用指定的
            let how = oov.borrow_mut().take().unwrap_or((None, None));
            opening.set(opening.get() + 1);
            let ticket = opening.get();
            let revision = |d: &Doc| {
                d.session
                    .as_ref()
                    .map(karastella_core::edit::session::Session::revision)
            };
            let before = revision(&doc.borrow());
            let work = {
                let (p, dir, kept, how, origin) = (
                    p.clone(),
                    dir.clone(),
                    layer.get().cloned(),
                    how.clone(),
                    shown.clone(),
                );
                move || {
                    // 設定照設定檔現在的值（套用慣例 Profile、改選項之後下次開檔就照新的；Qt 版每次開檔都重讀）
                    let cfg =
                        dir.and_then(|d| karastella_core::sandbox::ConfigDir::open(&d, false).ok());
                    let fresh = cfg
                        .as_ref()
                        .map(|d| karastella_core::settings::store::load(d).layer);
                    let (mut s, by) = crate::studio_reopen::open(
                        &p,
                        fresh.as_ref().or(kept.as_ref()),
                        cfg.as_ref(),
                        how.0.as_deref(),
                        how.1.as_deref(),
                    )?;
                    if recover {
                        // 自動存檔不帶嵌入的音檔：從原專案檔拿回來。存檔前都算未存變更
                        if s.embed_wanted()
                            && let Some(o) = &origin
                            && let Ok(b) = karastella_core::sandbox::read_any(
                                o,
                                karastella_core::project::read_limit(o, 0),
                            )
                        {
                            s.restore_embedded(&b);
                        }
                        s.mark_recovered();
                    }
                    Ok((s, by))
                }
            };
            let finish = {
                let (us, failed, by_record, doc, opening, confirm, used) = (
                    us.clone(),
                    failed.clone(),
                    by_record.clone(),
                    doc.clone(),
                    opening.clone(),
                    confirm.clone(),
                    used.clone(),
                );
                let name = name.clone();
                let asked = w.clone();
                let (settle, unapplied, typed) = (settle.clone(), unapplied.clone(), unapplied());
                move |r: Result<_, crate::studio_reopen::Failure>| {
                    // 讀的時候又開了別的檔、按了新增：這一份不要了
                    if opening.get() != ticket {
                        then(false);
                        return;
                    }
                    let (s, by): (karastella_core::edit::session::Session, (bool, bool)) = match r {
                        Ok(x) => x,
                        Err(f) => {
                            failed(&p, how, &f);
                            then(false);
                            return;
                        }
                    };
                    println!(
                        "開啟：{}（{} 列、{:.1} ms）",
                        p.display(),
                        s.row_count(),
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                    if !recover {
                        used(&p);
                    }
                    // 讀的時候開始打的字也算舊文件的新修改
                    let stay = "已取消開啟：讀檔期間此文件有新的修改。";
                    if !settle() {
                        // 影響預覽還在等回答或沒辦法套用：留在舊文件
                        if let Some(ui) = asked.upgrade() {
                            ui.set_status(crate::tc("Document", "", stay).into());
                        }
                        then(false);
                        return;
                    }
                    let edited = unapplied() != typed || {
                        let d = doc.borrow();
                        d.session.as_ref().is_some_and(|x| x.dirty()) && revision(&d) != before
                    };
                    let go = move || {
                        // 問要不要儲存的時候又開了別的檔
                        if opening.get() != ticket {
                            then(false);
                            return;
                        }
                        by_record.set(by.0);
                        let done = if recover {
                            String::new()
                        } else {
                            crate::tf("Document", "已開啟：{0}", &[&name])
                        };
                        us(s, shown.as_deref(), &done);
                        then(true);
                    };
                    // 讀的時候舊文件又被改了：換上之前再問一次（Qt 版 `_still_leaving`）
                    let ask = confirm.borrow().clone().filter(|_| edited);
                    match ask {
                        Some(ask) => {
                            // 選了取消就留著這一句；選了繼續，換上新文件時會改寫
                            if let Some(ui) = asked.upgrade() {
                                ui.set_status(crate::tc("Document", "", stay).into());
                            }
                            ask(Box::new(move |()| go()));
                        }
                        None => go(),
                    }
                }
            };
            if wait.get() {
                finish(work());
                return;
            }
            let (w, text) = (w.clone(), crate::tf("Document", "開啟中：{0}", &[&name]));
            crate::later::run_then(
                work,
                move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(text.into());
                    }
                },
                finish,
            );
        })
    };
    type OpenPath = Rc<dyn Fn(&Path, Then<bool>)>;
    let open_path: OpenPath = {
        let open_job = open_job.clone();
        Rc::new(move |p: &Path, then: Then<bool>| open_job(ToOpen::File(p.to_path_buf()), then))
    };

    // 存到 path；成功時更新標題與狀態列，失敗跳「無法儲存」
    let saver = {
        let (layer, asv, asd, ids) = (
            layer.clone(),
            autosaver.clone(),
            autosave_drop.clone(),
            autosaver.clone(),
        );
        Rc::new(Saver {
            ui: ui.as_weak(),
            doc: doc.clone(),
            workdir: Box::new(move || workdir_of(layer.get())),
            config_dir: config_dir.clone(),
            session_id: Box::new(move || ids.borrow().session_id.clone()),
            saved: Box::new(move || {
                let gone = asv.borrow_mut().discard_own();
                asd(gone);
            }),
            wrote: {
                let recent = recent.clone();
                Box::new(move |p| recent.add(p))
            },
            busy: Cell::new(false),
            again: RefCell::default(),
            waiting: RefCell::default(),
        })
    };
    // 另存專案…（Qt 版 save_as）：選工作目錄裡的位置，檔名預設是原檔名＋.kstproj
    // 存檔類都是「做完再接著做」（`then` 拿到有沒有存成）：Android 的選檔畫面要等回來才知道（design/tablet-adaptation §9 A-3）
    let save_as: Rc<dyn Fn(Then<bool>)> = {
        let (doc, layer, sp) = (doc.clone(), layer.clone(), saver.clone());
        let w = ui.as_weak();
        Rc::new(move |then: Then<bool>| {
            let Some(wd) = workdir_of(layer.get()) else {
                ask_workdir(&w);
                then(false);
                return;
            };
            // 檔名預設：專案檔照原本的；還不是專案時用綁定的音檔的主檔名，沒有音檔才用歌詞檔的（dialogs §3）
            let stem = {
                let d = doc.borrow();
                let stem_of = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned());
                let project = d
                    .path
                    .as_deref()
                    .filter(|p| karastella_core::project::is_project_path(p));
                project
                    .and_then(stem_of)
                    .or_else(|| {
                        let audio = d.session.as_ref()?.audio()?;
                        stem_of(Path::new(&studio_export_name(audio)?))
                    })
                    .or_else(|| d.path.as_deref().and_then(stem_of))
                    .unwrap_or_else(|| tdoc("未命名"))
            };
            // 有綁定音檔時多一個「嵌入音訊」，寫明檔案會大多少
            let check = {
                let d = doc.borrow();
                d.session.as_ref().and_then(|s| {
                    let size = studio_audio::embed_size(s, d.path.as_deref())?;
                    let mb = format!("{:.1}", (size as f64 / 1_048_576.0).max(0.1));
                    Some((
                        crate::tf("Document", "嵌入音訊（檔案約增加 {0} MB）(&E)", &[&mb]),
                        s.embed_wanted(),
                    ))
                })
            };
            let offered = check.is_some();
            let (sp, doc) = (sp.clone(), doc.clone());
            crate::shell::save_file_then(
                0,
                &karastella_shell::SaveOptions {
                    check,
                    common: karastella_shell::Common {
                        title: Some(tdoc("另存專案")),
                        folder: Some(wd),
                        client_guid: Some(SAVE_GUID),
                        ..Default::default()
                    },
                    filters: vec![karastella_shell::Filter {
                        name: tdoc("{app} 專案"),
                        patterns: vec![format!("*.{}", karastella_core::project::EXTENSION)],
                    }],
                    file_name: Some(format!("{stem}.{}", karastella_core::project::EXTENSION)),
                    default_extension: Some(karastella_core::project::EXTENSION.into()),
                    overwrite_prompt: true,
                    ..Default::default()
                },
                move |picked| {
                    let Some(saved) = picked else {
                        then(false);
                        return;
                    };
                    if offered && let Some(s) = doc.borrow_mut().session.as_mut() {
                        s.set_embed_wanted(saved.checked);
                    }
                    sp.save(&saved.path, then);
                },
            );
        })
    };
    // 儲存（Qt 版 save）：工作目錄裡已經是專案檔就存回去，其他情況改開另存
    let save: Rc<dyn Fn(Then<bool>)> = {
        let (doc, layer, sp, sa) = (doc.clone(), layer.clone(), saver.clone(), save_as.clone());
        Rc::new(move |then: Then<bool>| {
            let target = {
                let d = doc.borrow();
                let wd = workdir_of(layer.get());
                d.path.clone().filter(|p| {
                    karastella_core::project::is_project_path(p)
                        && wd.as_ref().is_some_and(|w| inside(p, w))
                })
            };
            match target {
                Some(p) => sp.save(&p, then),
                None => sa(then),
            }
        })
    };
    // 未儲存的變更（Qt 版 Document.confirm_unsaved）：有未存變更時先問「要先儲存嗎？」——是＝儲存（存不成就不繼續）、
    // 否＝不儲存、取消＝不繼續。可以繼續回 true。測試用 --unsaved-answer 給定答案，不跳框。
    // 「可以繼續」才呼叫 `go`（問完再接著做；PC 上當場問、當場接著做，design/tablet-adaptation §9 A-3）。
    type LeaveTap = Rc<dyn Fn(Then<()>)>;
    let leave_tap_late: Rc<RefCell<Option<LeaveTap>>> = Rc::default();
    fn ask_unapplied(
        mut names: std::vec::IntoIter<String>,
        forced: Rc<Option<String>>,
        go: Then<()>,
    ) {
        let Some(name) = names.next() else {
            go(());
            return;
        };
        let answer = forced.as_deref().map(|a| matches!(a, "save" | "discard"));
        let decide = move |yes: bool| {
            println!("尚未套用的變更：{}", if yes { "捨棄" } else { "取消" });
            if yes {
                ask_unapplied(names, forced, go);
            }
        };
        match answer {
            Some(yes) => decide(yes),
            None => crate::shell::confirm_then(
                &tdoc("尚未套用的變更"),
                &crate::tf(
                    "Document",
                    "「{0}」面板中有尚未套用的變更，繼續將會捨棄。\n若要保留，請取消，並先按「套用」。",
                    &[&name],
                ),
                &tdoc("捨棄並繼續(&D)"),
                decide,
            ),
        }
    }
    let confirm_unsaved: Rc<dyn Fn(Then<()>)> = {
        let (doc, sv, forced) = (doc.clone(), save.clone(), unsaved_answer.clone());
        let ask: Rc<dyn Fn(Then<()>)> = Rc::new(move |go: Then<()>| {
            use crate::shell::Answer;
            // 先放開文件再接著做（接著做的可能要改文件）
            let name = {
                let d = doc.borrow();
                d.session.as_ref().filter(|s| s.dirty()).map(|_| {
                    d.path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map_or_else(|| tdoc("未命名"), |n| n.to_string_lossy().into_owned())
                })
            };
            let Some(name) = name else {
                go(());
                return;
            };
            let sv = sv.clone();
            let decide = move |answer: Answer| {
                println!("未儲存的變更：{answer:?}");
                match answer {
                    Answer::Save => sv(Box::new(move |saved| {
                        if saved {
                            go(());
                        }
                    })),
                    Answer::Discard => go(()),
                    Answer::Cancel => {}
                }
            };
            match forced.as_deref() {
                Some("save") => decide(Answer::Save),
                Some("discard") => decide(Answer::Discard),
                Some(_) => decide(Answer::Cancel),
                None => crate::shell::ask_save_then(
                    &tdoc("未儲存的變更"),
                    &format!(
                        "{}\n{}",
                        crate::tf("Document", "{0} 有未儲存的變更", &[&name]),
                        tdoc("要先儲存嗎？")
                    ),
                    &tdoc("儲存(&S)"),
                    &tdoc("不儲存(&N)"),
                    decide,
                ),
            }
        });
        let (sp, source, tapl) = (saver.clone(), source_late.clone(), leave_tap_late.clone());
        let finish = finish_typing.clone();
        let (unapplied, forced) = (unapplied.clone(), unsaved_answer.clone());
        Rc::new(move |go: Then<()>| {
            // 打到一半的先收尾，才知道有沒有未存變更
            if !finish() {
                return;
            }
            let (ask, sp, tapl) = (ask.clone(), sp.clone(), tapl.clone());
            let next: Then<()> = Box::new(move |()| {
                // 打點中：先離開打點模式；「離開時列出來」有能補的時候先列完，再決定存不存（Qt 版 document.leaving）
                let leave = tapl.borrow().clone();
                let then: Then<()> = Box::new(move |()| sp.when_idle(move || ask(go)));
                match leave {
                    Some(leave) => leave(then),
                    None => then(()),
                }
            });
            // 原始碼模式中：改過的先讀回（預覽、套用或放棄），之後才看有沒有未存變更；選「繼續編輯」就不往下做
            let leave = source.borrow().as_ref().map(|s| s.leave.clone());
            let next: Then<()> = Box::new(move |()| match leave {
                Some(leave) => leave(next),
                None => next(()),
            });
            // 文字、讀音兩個面板上打了、還沒按「套用」的：先問要不要捨棄
            let names: Vec<String> = unapplied().into_iter().map(|(name, _)| name).collect();
            ask_unapplied(names.into_iter(), forced.clone(), next);
        })
    };
    *confirm_late.borrow_mut() = Some(confirm_unsaved.clone());
    let open_again: Rc<dyn Fn(&str)> = {
        let (at, ro, cu, op, ov) = (
            open_again_at.clone(),
            reopen_late.clone(),
            confirm_unsaved.clone(),
            open_path.clone(),
            open_override.clone(),
        );
        Rc::new(move |id: &str| {
            use crate::studio_reopen::Mode;
            let Some((p, how, why)) = at.borrow().clone() else {
                return;
            };
            let mode = match id {
                OPEN_ENCODING => Mode::Encoding,
                OPEN_FORMAT => Mode::Format,
                _ => {
                    let (op, ov) = (op.clone(), ov.clone());
                    cu(Box::new(move |()| {
                        *ov.borrow_mut() = Some(how);
                        op(&p, Box::new(|_| {}));
                    }));
                    return;
                }
            };
            if let Some(r) = ro.borrow().clone() {
                r.open(mode, Some(p), &why, false);
            }
        })
    };
    {
        let (w, again) = (ui.as_weak(), open_again.clone());
        ui.on_open_fail_picked(move |i| {
            let Some(ui) = w.upgrade() else { return };
            // 只有一個按鈕（讀不到檔案）＝重試；三個＝指定編碼、指定格式、重試
            let ids: &[&str] = if slint::Model::row_count(&ui.get_open_fail_buttons()) == 1 {
                &[OPEN_RETRY]
            } else {
                &[OPEN_ENCODING, OPEN_FORMAT, OPEN_RETRY]
            };
            if let Some(id) = usize::try_from(i).ok().and_then(|i| ids.get(i)) {
                again(id);
            }
        });
    }
    // 時間軸上的「重試」「載入音訊…」「重新定位音訊…」（音檔遺失、載入失敗）
    {
        let (w, audio, la) = (ui.as_weak(), audio.clone(), load_audio.clone());
        ui.global::<StudioTimeline>().on_fail_picked(move |i| {
            let Some(ui) = w.upgrade() else { return };
            let again = audio.borrow_mut().broken.take();
            match again {
                Some(b) if i == 0 => la(b.path, b.expect),
                Some(b) => {
                    audio.borrow_mut().broken = Some(b);
                    Commands::trigger(&ui, "file.loadAudio");
                }
                None => {
                    Commands::trigger(&ui, "file.relinkAudio");
                }
            }
        });
    }
    // 批次轉換（後面才建；結束前要問它）
    let batch_cell: Rc<RefCell<Option<Rc<crate::studio_batch::Batch>>>> = Rc::default();
    let batch_meta_cell: Rc<RefCell<Option<Rc<crate::studio_batch::Batch>>>> = Rc::default();
    // 多版本對齊（後面才建；正在寫檔時結束要等它寫完）
    let align_cell: Rc<RefCell<Option<Rc<crate::studio_align::Align>>>> = Rc::default();
    // 按視窗的關閉鈕：同上；可以關才結束（預覽等其他視窗一起收）；批次轉換還在跑就先問
    {
        let cu = confirm_unsaved.clone();
        let (bq, bmq, alq) = (
            batch_cell.clone(),
            batch_meta_cell.clone(),
            align_cell.clone(),
        );
        let w_close = ui.as_weak();
        let quick = quick_late.clone();
        crate::window_stack::on_close(&ui, move || {
            // 快速打點開著時（Alt+F4）：回編輯器，不是關掉程式
            let q = quick.borrow().clone();
            if let Some(q) = q.filter(|q| q.active()) {
                q.exit();
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            // 批次轉換（兩個）還在跑就先問，再問未存變更；當場答完（PC）＝這一輪就關，之後才答（Android）＝答完時自己收起來
            let (now, done) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
            let (n2, d2, w2) = (now.clone(), done.clone(), w_close.clone());
            let finish: crate::studio_batch::Then<()> = Box::new(move |()| {
                println!("標題列 ✕：問完了，結束");
                if n2.get() {
                    d2.set(true);
                } else {
                    if let Some(ui) = w2.upgrade() {
                        let _ = crate::window_stack::hide(&ui);
                    }
                    quit_studio();
                }
            });
            let cu = cu.clone();
            let mut chain: crate::studio_batch::Then<()> = Box::new(move |()| cu(finish));
            if let Some(al) = alq.borrow().clone() {
                let next = chain;
                chain = Box::new(move |()| al.after_writing(next));
            }
            for cell in [&bmq, &bq] {
                if let Some(b) = cell.borrow().clone() {
                    let next = chain;
                    chain = Box::new(move |()| b.confirm_quit(next));
                }
            }
            chain(());
            now.set(false);
            if done.get() {
                quit_studio();
                slint::CloseRequestResponse::HideWindow
            } else {
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
    }
    // 對話框關掉、換回編輯器（Android）：鍵盤焦點放回歌詞表，打點鍵、手把、快捷鍵馬上能用
    {
        let w = ui.as_weak();
        crate::window_stack::on_return(&ui, move || {
            if let Some(ui) = w.upgrade()
                && !ui.get_source_mode()
                && !ui.get_line_editing()
            {
                ui.invoke_focus_table();
            }
        });
    }
    // 返回鍵（Android）：原地改字開著時＝放棄這次改字（同 Esc），Studio 不關。鍵盤收起之後文字框的焦點狀態會先掉，
    // 原本第二下返回鍵直接關掉整個 Studio、改的字沒套用也沒問（Android 平板）
    {
        let (w, quick) = (ui.as_weak(), quick_late.clone());
        let pairs = pairpanel_late.clone();
        crate::window_stack::on_back(&ui, move || {
            let Some(ui) = w.upgrade() else { return false };
            // 快速打點開著時：回編輯器
            let q = quick.borrow().clone();
            if let Some(q) = q.filter(|q| q.active()) {
                q.exit();
                return true;
            }
            // 用手指選範圍中：返回鍵＝取消
            let g = ui.global::<StudioTable>();
            if g.get_pick() != 0 && !ui.get_line_editing() {
                g.invoke_pick_cancel();
                return true;
            }
            if !ui.get_line_editing() {
                // 翻譯的格子打到一半：收尾（同按 Enter），這一下不關 Studio
                let panel = pairs.borrow().clone();
                return panel.filter(|p| p.typing()).is_some_and(|p| {
                    p.finish();
                    true
                });
            }
            crate::say!("原地改字：返回鍵＝放棄");
            ui.invoke_focus_table();
            ui.invoke_line_edit_done(false, ui.get_line_edit_text());
            true
        });
    }

    {
        let g = ui.global::<StudioTimeline>();
        let (pc, tl, rtl) = (play_cmd.clone(), timeline.clone(), refresh_timeline.clone());
        g.on_seek(move |x| {
            let ms = tl.borrow().view.ms_of(f64::from(x)).max(0.0);
            pc("seek", ms);
            rtl();
        });
        // 雙指縮放（PV-442）、中鍵拖曳：開始時的檢視，之後每次都從它算（不一格一格疊，捏多少、拖多少就是多少）
        let base: Rc<Cell<Option<crate::studio_timeline::View>>> = Rc::default();
        {
            let (tl, b) = (timeline.clone(), base.clone());
            g.on_pinch_start(move || b.set(Some(tl.borrow().view)));
            let (tl, b) = (timeline.clone(), base.clone());
            g.on_pan_start(move || b.set(Some(tl.borrow().view)));
        }
        // 換上新的檢視再重畫：縮放碰到上下限時說一次、浮出目前的範圍；捲動時跟隨播放頭先停一下
        type Move = dyn Fn(&mut crate::studio_timeline::View, f64, f64) -> Option<bool>;
        type Turn = Rc<dyn Fn(&Move, Option<f32>, bool)>;
        let turn: Turn = {
            let (w, tl, rtl, len) = (
                ui.as_weak(),
                timeline.clone(),
                refresh_timeline.clone(),
                timeline_len.clone(),
            );
            let hide = zoom_toast.clone();
            Rc::new(move |change, toast_x, scrolls| {
                let Some(ui) = w.upgrade() else { return };
                let width = f64::from(ui.get_timeline_width()).max(1.0);
                let dur = len();
                {
                    let mut t = tl.borrow_mut();
                    let mut v = t.view;
                    let hit = change(&mut v, width, dur);
                    t.view = v;
                    if scrolls {
                        t.scrolled = Some(std::time::Instant::now());
                    } else {
                        after_zoom(&ui, &mut t, hit, toast_x, &hide);
                    }
                }
                rtl();
            })
        };
        {
            let (turn, b) = (turn.clone(), base.clone());
            g.on_pinch(move |scale, x0, x| {
                let Some(from) = b.get() else { return };
                turn(
                    &move |v, width, dur| {
                        // 開始時兩指中間的那一刻，跟到現在兩指的中間：兩指一起移就是捲動
                        *v = from;
                        let hit = v.zoom_by(f64::from(scale), f64::from(x0), width, Some(dur));
                        v.start_ms -= f64::from(x - x0) * v.mpp;
                        v.clamp(width, Some(dur));
                        hit
                    },
                    Some(x),
                    false,
                );
            });
        }
        {
            let (turn, b) = (turn.clone(), base);
            g.on_pan(move |dx| {
                let Some(from) = b.get() else { return };
                turn(
                    &move |v, width, dur| {
                        *v = from;
                        v.start_ms -= f64::from(dx) * v.mpp;
                        v.clamp(width, Some(dur));
                        None
                    },
                    None,
                    true,
                );
            });
        }
        // 拉範圍拉到邊緣：捲一點、回實際捲了多少（到頭就是 0）
        {
            let (turn, tl) = (turn.clone(), timeline.clone());
            g.on_band_scroll(move |dx| {
                let before = tl.borrow().view.start_ms;
                turn(
                    &move |v, width, dur| {
                        v.start_ms += f64::from(dx) * v.mpp;
                        v.clamp(width, Some(dur));
                        None
                    },
                    None,
                    true,
                );
                let v = tl.borrow().view;
                ((v.start_ms - before) / v.mpp) as f32
            });
        }
        {
            let (w, tl, rtl) = (ui.as_weak(), timeline.clone(), refresh_timeline.clone());
            let hide = zoom_toast.clone();
            g.on_wave_wheel(move |dy, x| {
                let Some(ui) = w.upgrade() else { return };
                let notch = f64::from(dy) / crate::studio_timeline::WHEEL_NOTCH;
                let gain = {
                    let mut t = tl.borrow_mut();
                    t.wave_gain = crate::studio_timeline::wave_gain(t.wave_gain, notch);
                    t.wave_gain
                };
                rtl();
                let text = crate::tf("Timeline", "波形高度 {0} 倍", &[&format!("{gain:.1}")]);
                show_toast(&ui, &text, x, &hide);
                // 放開 Alt 時不跳進選單列
                #[cfg(windows)]
                if let Some(h) = crate::native_handle(ui.window()) {
                    karastella_shell::winutil::skip_next_alt_menu(h);
                }
            });
        }
        g.on_wheel(move |dy, x, ctrl| {
            // 照滾動量算：高解析度的滾輪、觸控板每次只送一小段，不能每次都當成一整格
            let notch = f64::from(dy) / crate::studio_timeline::WHEEL_NOTCH;
            if ctrl {
                let factor = crate::studio_timeline::ZOOM_STEP.powf(notch);
                turn(
                    &move |v, width, dur| v.zoom_by(factor, f64::from(x), width, Some(dur)),
                    Some(x),
                    false,
                );
            } else {
                // 一格滾輪平移看得到的寬的 1/8；往上捲＝往前
                turn(
                    &move |v, width, dur| {
                        v.start_ms -= notch * width * v.mpp / 8.0;
                        v.clamp(width, Some(dur));
                        None
                    },
                    None,
                    true,
                );
            }
        });
    }
    // 放大、縮小、整首符合視窗、跟隨播放頭、面板開關（檢視 ▸ 時間軸、檢視 ▸ 面板）
    let timeline_cmd = {
        let (w, tl, audio, rtl, len) = (
            ui.as_weak(),
            timeline.clone(),
            audio.clone(),
            refresh_timeline.clone(),
            timeline_len.clone(),
        );
        let toast = zoom_toast.clone();
        let zdoc = doc.clone();
        let fcc = cmds_cell.clone();
        let fcfg = cfg.clone();
        Rc::new(move |id: &str| {
            let Some(ui) = w.upgrade() else { return };
            let width = f64::from(ui.get_timeline_width()).max(1.0);
            let (dur, pos) = {
                let a = audio.borrow();
                match a.transport.as_ref() {
                    Some(t) => (Some(t.duration_ms as f64), Some(t.position().0)),
                    None => (None, None),
                }
            };
            let length = len();
            {
                let mut t = tl.borrow_mut();
                let mut v = t.view;
                // 縮放的中心：播放頭看得到時照它，否則畫面中間
                let cx = pos
                    .map(|p| v.x_of(p))
                    .filter(|x| (0.0..=width).contains(x))
                    .unwrap_or(width / 2.0);
                match id {
                    "view.timeline.in" | "view.timeline.out" => {
                        let step = crate::studio_timeline::ZOOM_STEP;
                        let factor = if id == "view.timeline.in" {
                            step
                        } else {
                            1.0 / step
                        };
                        let hit = v.zoom_by(factor, cx, width, Some(length));
                        after_zoom(&ui, &mut t, hit, None, &toast);
                    }
                    // 縮放列的刻度滑桿、直接打的顯示範圍
                    _ if id.starts_with(ZOOM_TO) => {
                        let Ok(mpp) = id[ZOOM_TO.len()..].parse::<f64>() else {
                            return;
                        };
                        let hit = v.set_mpp(mpp, cx, width, Some(length));
                        after_zoom(&ui, &mut t, hit, None, &toast);
                    }
                    "view.timeline.fit" => v.fit(width, length),
                    // 縮放到選取範圍：前後各留一成（至少 0.2 秒）；沒有範圍時照選到的單位或那一行
                    "view.timeline.zoomSelection" => {
                        let tt = |s: &str| crate::tc("Timeline", "", s);
                        let got = zdoc
                            .borrow()
                            .session
                            .as_ref()
                            .map(|s| s.selection_span(dur.map(|d| d as i64)));
                        match got {
                            Some(Ok((a, b))) => {
                                let (a, b) = (a as f64, b.map_or(a as f64 + 2000.0, |b| b as f64));
                                let (lo, hi) =
                                    crate::studio_timeline::mpp_range(width, Some(length));
                                v.mpp = ((b - a) * 1.2 / width).clamp(lo, hi);
                                let span = v.mpp * width;
                                v.start_ms = a - (span - (b - a)) / 2.0;
                                v.clamp(width, Some(length));
                            }
                            Some(Err(karastella_core::edit::session::LoopRefusal::NoSelection))
                            | None => {
                                ui.set_status(
                                    crate::tc("Editing", "", "先選一個單位或行。").into(),
                                );
                            }
                            Some(Err(_)) => ui.set_status(tt("選到的行沒有時間。").into()),
                        }
                    }
                    // 跟隨播放頭三選一（studio-ergonomics）：翻頁、置中、不跟隨
                    "view.timeline.follow.page"
                    | "view.timeline.follow.center"
                    | "view.timeline.follow.off" => {
                        t.follow = id != "view.timeline.follow.off";
                        t.center = id == "view.timeline.follow.center";
                        if let Some(c) = fcc.borrow().as_ref() {
                            for x in [
                                "view.timeline.follow.page",
                                "view.timeline.follow.center",
                                "view.timeline.follow.off",
                            ] {
                                c.check(x, x == id);
                            }
                        }
                        // 記在設定 [editor] timeline_follow（同 Qt 版 timeline.py 的 set_follow_mode；選項外觀頁讀同一個鍵）。
                        // 和設定檔一樣時不寫（啟動時照設定檔切、選項套用時也走這裡）
                        if let Some(d) = fcfg.as_deref() {
                            let mode = &id["view.timeline.follow.".len()..];
                            let now = karastella_core::settings::store::load(d).layer;
                            let same = matches!(
                                now.get(&["editor", "timeline_follow"]),
                                Some(karastella_core::settings::Value::Str(m)) if m == mode
                            ) || (mode == "page"
                                && now.get(&["editor", "timeline_follow"]).is_none());
                            if !same
                                && let Err(e) = karastella_core::settings::store::save(
                                    d,
                                    &[karastella_core::settings::edit::Change::set(
                                        &["editor", "timeline_follow"],
                                        karastella_core::settings::Value::Str(mode.into()),
                                    )],
                                )
                            {
                                println!(
                                    "時間軸：跟隨的設定寫不進設定檔（{}）",
                                    e.diagnostic().code
                                );
                            }
                        }
                    }
                    // 時間軸捲動（檢視 ▸ 時間軸 ▸ 捲動；Qt 版 timeline.py 的 scroll_page、scroll_to）：
                    // 左右一成寬、一頁、到開頭、到結尾；和滾輪一樣，跟隨播放頭先停一下
                    "view.timeline.scroll.left"
                    | "view.timeline.scroll.right"
                    | "view.timeline.scroll.pageLeft"
                    | "view.timeline.scroll.pageRight"
                    | "view.timeline.scroll.start"
                    | "view.timeline.scroll.end" => {
                        let page = width * v.mpp;
                        let frac = crate::studio_timeline::SCROLL_FRACTION;
                        v.start_ms = match id {
                            "view.timeline.scroll.left" => v.start_ms - page * frac,
                            "view.timeline.scroll.right" => v.start_ms + page * frac,
                            "view.timeline.scroll.pageLeft" => v.start_ms - page,
                            "view.timeline.scroll.pageRight" => v.start_ms + page,
                            "view.timeline.scroll.start" => 0.0,
                            _ => length - page,
                        };
                        v.clamp(width, Some(length));
                        t.scrolled = Some(std::time::Instant::now());
                        println!("時間軸：左緣 {:.0} ms（看得到 {:.0} ms）", v.start_ms, page);
                    }
                    // 軌道列（Qt 版 _set_lanes）：切換、勾選跟著（照假名編輯時直接叫，不經過選單）
                    "view.timeline.lanes.reading"
                    | "view.timeline.lanes.simultaneous"
                    | "view.timeline.lanes.translation" => {
                        let v = match id {
                            "view.timeline.lanes.reading" => &mut t.show.reading,
                            "view.timeline.lanes.simultaneous" => &mut t.show.simultaneous,
                            _ => &mut t.show.translation,
                        };
                        *v = !*v;
                        let on = *v;
                        if let Some(c) = fcc.borrow().as_ref() {
                            c.check(id, on);
                        }
                        t.drawn = None;
                        println!(
                            "時間軸的列：同時歌詞 {}、翻譯 {}、讀音 {}",
                            t.show.simultaneous, t.show.translation, t.show.reading
                        );
                    }
                    "view.timeline.snap.zeroCrossing" => {
                        t.snap_zero = !t.snap_zero;
                        println!("吸附波形零交越：{}", t.snap_zero);
                    }
                    "view.panel.timeline" => {
                        let g = ui.global::<StudioTimeline>();
                        g.set_shown(!g.get_shown());
                        t.drawn = None;
                    }
                    _ => {}
                }
                t.view = v;
            }
            rtl();
        })
    };
    // 縮放列的刻度滑桿與直接打的顯示範圍（studio-ergonomics §1）：換算成每像素幾毫秒，和放大、縮小同一條路
    {
        let g = ui.global::<StudioTimeline>();
        let (w, len, cmd) = (ui.as_weak(), timeline_len.clone(), timeline_cmd.clone());
        g.on_zoom_slid(move |at| {
            let Some(ui) = w.upgrade() else { return };
            let width = f64::from(ui.get_timeline_width()).max(1.0);
            let range = crate::studio_timeline::mpp_range(width, Some(len()));
            let mpp = crate::studio_timeline::mpp_of_slider(f64::from(at), range);
            cmd(&format!("{ZOOM_TO}{mpp}"));
        });
        let (w, cmd) = (ui.as_weak(), timeline_cmd.clone());
        g.on_range_typed(move |text| {
            let Some(ui) = w.upgrade() else { return };
            // 看不懂的字：不動，欄位回到目前的範圍
            if let Some(sec) = crate::studio_timeline::parse_range(&text) {
                let width = f64::from(ui.get_timeline_width()).max(1.0);
                cmd(&format!("{ZOOM_TO}{}", sec * 1000.0 / width));
            }
        });
    }
    // 匯出歌詞…（Qt 版 ExportDialog）：一開就照這個格式的預設試寫一次，選項一改就重寫；匯出寫進工作目錄
    let export_dlg: Rc<RefCell<Option<StudioExportDialog>>> = Rc::default();
    let outcome: Rc<RefCell<Option<Outcome>>> = Rc::default();
    // 檔案 ▸ 輸出設定…＝匯出對話框、「設為主要輸出」預設勾（Qt 版 X-1；studio_output）
    let export_as_main: Rc<std::cell::Cell<bool>> = Rc::default();
    // 跳到一站（後面才建；匯出被擋下時「跳至問題位置」要用）
    type GoTo = Rc<dyn Fn(karastella_core::edit::selection::Selection)>;
    let go_export: Rc<RefCell<Option<GoTo>>> = Rc::default();
    // 換好工作目錄之後要接著做的事（開著的匯出對話框照新的位置重算）
    type AfterMove = Option<Rc<dyn Fn()>>;
    let workdir_moved: Rc<RefCell<AfterMove>> = Rc::default();
    let export_dialog = {
        let workdir_moved = workdir_moved.clone();
        let go_export = go_export.clone();
        let eam = export_as_main.clone();
        let (w, doc, layer, cfg, cfg_path) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            cfg.clone(),
            config_dir.clone(),
        );
        let (holder, outcome) = (export_dlg.clone(), outcome.clone());
        Rc::new(move |reason: String| {
            if doc.borrow().session.is_none() {
                return;
            }
            let Ok(dlg) = StudioExportDialog::new() else {
                return;
            };
            // 欄名、清單、組的標題（程式庫裡，ui-shots 也用同一份）
            studio_export::dialog_texts(&dlg);
            // 「格式細節」上次展開著就展開
            dlg.set_details_open(ui_flag(cfg.as_deref(), EXPORT_DETAILS));
            {
                let cfg = cfg.clone();
                dlg.on_details_toggled(move |open| {
                    set_ui_flag(cfg.as_deref(), EXPORT_DETAILS, open)
                });
            }
            let fallback = !reason.is_empty();
            dlg.set_reason(reason.into());
            // 預設組：新文件不預選
            dlg.set_preset_index(0);
            // 設為主要輸出：還沒有主要輸出、或快速匯出回退成對話框時預設勾
            {
                let d = doc.borrow();
                let has_main = d
                    .session
                    .as_ref()
                    .is_some_and(|s| s.quick_export().is_some());
                dlg.set_set_main(crate::studio_output::set_main_default(
                    eam.replace(false),
                    has_main,
                    fallback,
                ));
            }
            {
                let d = doc.borrow();
                let s = d.session.as_ref().expect("有文件");
                let settings = settings_for(layer.get(), s);
                // 三層起點的第一層：這個專案上次匯出的格式
                let fmt: String = match studio_export::last_of(s) {
                    Some((f, _)) => f,
                    None => s.default_export_format(&settings).as_str().to_string(),
                };
                let k = studio_export::formats()
                    .iter()
                    .position(|b| b.0 == fmt.as_str())
                    .unwrap_or(0);
                dlg.set_format_index(k as i32);
                dlg.set_offset_enabled(s.document().meta.offset.is_some());
                // 有兩條以上的翻譯軌：可以只輸出其中一條
                let (keys, names): (Vec<_>, Vec<_>) = studio_export::track_items(s)
                    .into_iter()
                    .map(|(k, n)| (slint::SharedString::from(k), slint::SharedString::from(n)))
                    .unzip();
                dlg.set_tracks_keys(slint::ModelRc::new(slint::VecModel::from(keys)));
                dlg.set_tracks(slint::ModelRc::new(slint::VecModel::from(names)));
            }
            let auto_path: Rc<RefCell<String>> = Rc::default();
            // 檔名照這個格式與現在的工作目錄帶入
            let default_name = {
                let (dw, doc, layer) = (dlg.as_weak(), doc.clone(), layer.clone());
                let auto_path = auto_path.clone();
                move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else { return };
                    let (fmt, _) = dialog_choice(&dlg);
                    let wd = workdir_of(layer.get());
                    if let Some(p) =
                        studio_export::default_path(s, d.path.as_deref(), wd.as_deref(), &fmt)
                    {
                        dlg.set_path(p.to_string_lossy().into_owned().into());
                    }
                    // 自動帶入的檔名（你改過就不再動它）
                    *auto_path.borrow_mut() = dlg.get_path().to_string();
                }
            };
            // 選項照這個格式的預設（原檔的寫法 ＞ 設定 ＞ 內建）；再試寫一次
            let apply_defaults = {
                let (dw, doc, layer) = (dlg.as_weak(), doc.clone(), layer.clone());
                let default_name = default_name.clone();
                move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else { return };
                    let settings = settings_for(layer.get(), s);
                    let (fmt, _) = dialog_choice(&dlg);
                    let mut encs: Vec<String> = studio_export::ENCODINGS
                        .iter()
                        .map(|e| (*e).to_string())
                        .collect();
                    let run = studio_export::run(s, &settings, &fmt, &Choice::default()).ok();
                    let (enc, bom, nl, off) = match &run {
                        Some(o) => (o.encoding.clone(), o.bom, o.newline, o.offset),
                        None => ("utf-8".into(), false, "lf", "keep_tag"),
                    };
                    // 同一件事在各格式的叫法、這個格式沒有的位數（dialogs §3.1）
                    let ss = |v: Vec<String>| {
                        slint::ModelRc::new(slint::VecModel::from(
                            v.into_iter()
                                .map(slint::SharedString::from)
                                .collect::<Vec<_>>(),
                        ))
                    };
                    let decimals = studio_export::decimals_of_format(&fmt);
                    dlg.set_readings(ss(studio_export::reading_items(&fmt)));
                    dlg.set_offsets(ss(studio_export::offset_items(&fmt)));
                    dlg.set_decimals(ss(decimals
                        .iter()
                        .map(|(k, zh)| {
                            if *k == "auto" {
                                texp(zh)
                            } else {
                                (*zh).to_string()
                            }
                        })
                        .collect()));
                    // 讀音、翻譯、軌、小數位數、演唱者前綴、行尾守護空格的預設（照核心算的）
                    if let Some(o) = &run {
                        dlg.set_reading_index(index_of(studio_export::READINGS, o.reading));
                        dlg.set_translation_index(index_of(
                            studio_export::TRANSLATIONS,
                            o.translation,
                        ));
                        pick_tracks(&dlg, &o.tracks);
                        dlg.set_decimals_index(index_of(&decimals, &o.decimals));
                        dlg.set_prefix_index(index_of(studio_export::PREFIXES, o.prefix));
                        dlg.set_guard(o.guard_space);
                    }
                    // 隨格式出現的選項（不適用的不列；值照核心算的預設）
                    {
                        let has_simul = s
                            .document()
                            .tracks
                            .iter()
                            .any(|t| t.role == karastella_core::ir::TrackRole::Simultaneous);
                        let vals = run.as_ref().map(|o| o.extra.clone()).unwrap_or_default();
                        let (c, mut dt) = studio_export::extra_rows(
                            &fmt,
                            has_simul,
                            (dialog_reading(&dlg), dialog_translation(&dlg)),
                            &vals,
                        );
                        // 外掛格式自己的寫選項（extension-and-abi §2.2）
                        dt.extend(
                            crate::ext::options_of(
                                &fmt,
                                karastella_core::plugins::descriptor::Direction::Write,
                                layer.get(),
                                s.document().source.as_ref().map(|x| &x.options),
                            )
                            .iter()
                            .map(studio_export::plugin_row),
                        );
                        dlg.set_extras_content(slint::ModelRc::new(slint::VecModel::from(c)));
                        dlg.set_extras_details(slint::ModelRc::new(slint::VecModel::from(dt)));
                    }
                    dlg.set_decimals_enabled(
                        studio_export::DECIMAL_FORMATS.contains(&fmt.as_str()),
                    );
                    dlg.set_guard_enabled(studio_export::LRC_FORMATS.contains(&fmt.as_str()));
                    dlg.set_tracks_enabled(dlg.get_translation_index() != 2);
                    if !encs.contains(&enc) {
                        encs.push(enc.clone());
                    }
                    // WebVTT 只有 UTF-8（formats/webvtt §6.1）
                    let enc = if fmt == "vtt" {
                        "utf-8".to_string()
                    } else {
                        enc
                    };
                    dlg.set_encoding_enabled(fmt != "vtt");
                    let ei = encs.iter().position(|e| *e == enc).unwrap_or(0);
                    dlg.set_encodings(slint::ModelRc::new(slint::VecModel::from(
                        encs.into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    )));
                    dlg.set_encoding_index(ei as i32);
                    dlg.set_bom(bom);
                    dlg.set_newline_index(
                        studio_export::NEWLINES
                            .iter()
                            .position(|n| n.0 == nl)
                            .unwrap_or(0) as i32,
                    );
                    // 字幕格式沒有偏移標籤：只能換算進時間
                    let sub = studio_export::SUBTITLE_FORMATS.contains(&fmt.as_str());
                    dlg.set_offset_enabled(s.document().meta.offset.is_some() && !sub);
                    dlg.set_offset_index(i32::from(sub || off == "apply"));
                    default_name();
                    dlg.set_stake_enabled(studio_export::STAKE_FORMATS.contains(&fmt.as_str()));
                    dlg.set_stake(false);
                    // 第一層：這個專案上次匯出的選擇（別種格式時讀音照樣對映；dialogs §3.1）
                    if let Some((lf, last)) = studio_export::last_of(s) {
                        let computed = computed_of(run.as_ref());
                        let m = studio_export::carry_last(
                            &lf,
                            &last,
                            &fmt,
                            computed.get("reading").map(String::as_str),
                        );
                        fill_export(&dlg, &m);
                    }
                }
            };
            // 擋下匯出的第一個位置（「跳至問題位置」）
            let blocked_at: Rc<Cell<Option<karastella_core::edit::selection::Selection>>> =
                Rc::default();
            {
                let (dw, at, go) = (dlg.as_weak(), blocked_at.clone(), go_export.clone());
                dlg.set_jump_text(texp("跳至問題位置").into());
                dlg.on_jump(move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    dlg.invoke_cancel();
                    let go = go.borrow().clone();
                    if let (Some(sel), Some(go)) = (at.get(), go) {
                        go(sel);
                    }
                });
            }
            let refresh = {
                let (dw, doc, layer, outcome) =
                    (dlg.as_weak(), doc.clone(), layer.clone(), outcome.clone());
                let (blocked_at, auto_path) = (blocked_at.clone(), auto_path.clone());
                Rc::new(move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else { return };
                    let settings = settings_for(layer.get(), s);
                    let (fmt, choice) = dialog_choice(&dlg);
                    let wd = workdir_of(layer.get());
                    match studio_export::run(s, &settings, &fmt, &choice) {
                        Ok(o) => {
                            dlg.set_can_jump(false);
                            // 仕様書的副檔名（lrc-family §7.10）；先決定，提示裡寫的檔名才是最後的
                            let shown = dlg.get_path();
                            let (to, hint) =
                                studio_export::suggest_ext(&o, shown.trim(), &auto_path.borrow());
                            if let Some(p) = to {
                                dlg.set_path(p.as_str().into());
                                *auto_path.borrow_mut() = p;
                            }
                            let path = dlg.get_path();
                            let mut lines = studio_export::summary(&o, s, path.trim());
                            if lines.is_empty() {
                                lines.push(texp("沒有會失去的資訊。"));
                            }
                            lines.extend(hint);
                            if !path.trim().is_empty() {
                                let audio = s.audio().and_then(studio_export_name);
                                lines.push(studio_export::lyrics_hint(
                                    audio.as_deref(),
                                    Path::new(path.trim()),
                                    wd.as_deref(),
                                    layer.get(),
                                ));
                            }
                            if wd.is_none() {
                                lines.push(texp("請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。"));
                            }
                            dlg.set_summary(lines.join("\n").into());
                            dlg.set_can_export(wd.is_some());
                            dlg.set_need_workdir(wd.is_none());
                            *outcome.borrow_mut() = Some(o);
                        }
                        Err(e) => {
                            dlg.set_need_workdir(false);
                            let (text, first) = studio_export::blocked_lines(&e, s);
                            dlg.set_summary(text.into());
                            dlg.set_can_jump(first.is_some());
                            blocked_at.set(first);
                            dlg.set_can_export(false);
                            *outcome.borrow_mut() = None;
                        }
                    }
                })
            };
            apply_defaults();
            refresh();
            let (r1, ad) = (refresh.clone(), apply_defaults.clone());
            dlg.on_format_changed(move || {
                ad();
                r1();
            });
            // 沒有能用的工作目錄：當場變更，換好之後照新的位置帶入檔名（選好的選項不動）
            {
                let (w, name, r) = (w.clone(), default_name.clone(), refresh.clone());
                dlg.set_workdir_text(texp("變更工作目錄…").into());
                let moved = workdir_moved.clone();
                dlg.on_change_workdir(move || {
                    let (name, r) = (name.clone(), r.clone());
                    *moved.borrow_mut() = Some(Rc::new(move || {
                        name();
                        r();
                    }));
                    if let Some(ui) = w.upgrade() {
                        Commands::trigger(&ui, "file.workdir.change");
                    }
                });
            }
            let (r2, dw2) = (refresh.clone(), dlg.as_weak());
            dlg.on_changed(move || {
                // 翻譯不輸出時，要輸出的軌不能選
                if let Some(d) = dw2.upgrade() {
                    d.set_tracks_enabled(d.get_translation_index() != 2);
                    sync_extras(&d);
                }
                r2();
            });
            // 隨格式出現的選項改了：記回那一列、重新試寫
            let (r4, dw4) = (refresh.clone(), dlg.as_weak());
            dlg.on_extra_set(move |key, v| {
                use slint::Model;
                let Some(d) = dw4.upgrade() else { return };
                for m in [d.get_extras_content(), d.get_extras_details()] {
                    for i in 0..m.row_count() {
                        let Some(mut r) = m.row_data(i) else { continue };
                        if r.key == key {
                            studio_export::set_extra(&mut r, v);
                            m.set_row_data(i, r);
                        }
                    }
                }
                r4();
            });
            // 預設組：格式與那幾個選項照它
            let (r3, ad3, dw3) = (refresh.clone(), apply_defaults.clone(), dlg.as_weak());
            let (doc3, layer3h, cfg3) = (doc.clone(), layer.clone(), cfg.clone());
            dlg.on_preset_changed(move || {
                let Some(d) = dw3.upgrade() else { return };
                // 「慣用輸出設定」＝載入預設值（只換對話框裡的值，按「匯出」才算數）
                if d.get_preset_index() == studio_export::HABIT_PRESET {
                    let fresh = cfg3
                        .as_deref()
                        .map(|c| karastella_core::settings::store::load(c).layer);
                    let vals = studio_export::habit_values(fresh.as_ref());
                    if let Some(karastella_core::settings::Value::Str(f)) = vals.get("format")
                        && let Some(k) = studio_export::formats()
                            .iter()
                            .position(|b| b.0 == f.as_str())
                    {
                        d.set_format_index(i32::try_from(k).unwrap_or(0));
                    }
                    ad3();
                    let (fmt, _) = dialog_choice(&d);
                    let computed = {
                        let dd = doc3.borrow();
                        dd.session.as_ref().and_then(|s| {
                            let settings = settings_for(layer3h.get(), s);
                            studio_export::run(s, &settings, &fmt, &Choice::default()).ok()
                        })
                    };
                    let computed = computed_of(computed.as_ref());
                    fill_export(&d, &studio_export::habit_choice(&vals, &fmt, &computed));
                    // 外掛格式自己的寫選項：照選項「外掛」頁的預設
                    {
                        let dd = doc3.borrow();
                        let source = dd
                            .session
                            .as_ref()
                            .and_then(|s| s.document().source.clone());
                        let fresh = crate::ext::options_of(
                            &fmt,
                            karastella_core::plugins::descriptor::Direction::Write,
                            layer3h.get(),
                            source.as_ref().map(|x| &x.options),
                        );
                        fill_export(
                            &d,
                            &fresh
                                .iter()
                                .map(|o| (format!("plugin.{}", o.key), o.value.clone()))
                                .collect(),
                        );
                    }
                    r3();
                    return;
                }
                let Some(p) = usize::try_from(d.get_preset_index() - 2)
                    .ok()
                    .and_then(|i| studio_export::PRESETS.get(i))
                else {
                    return;
                };
                if let Some(k) = studio_export::formats().iter().position(|b| b.0 == p.2) {
                    d.set_format_index(i32::try_from(k).unwrap_or(0));
                }
                ad3();
                for (k, v) in p.3 {
                    match *k {
                        "reading" => d.set_reading_index(index_of(studio_export::READINGS, v)),
                        "translation" => {
                            d.set_translation_index(index_of(studio_export::TRANSLATIONS, v))
                        }
                        "decimals" => {
                            d.set_decimals_index(index_of(
                                &studio_export::decimals_of_format(p.2),
                                v,
                            ));
                        }
                        "tracks" => pick_tracks(&d, v),
                        "prefix" => d.set_prefix_index(index_of(studio_export::PREFIXES, v)),
                        _ => {}
                    }
                }
                d.set_tracks_enabled(d.get_translation_index() != 2);
                r3();
            });
            // 「儲存為慣用設定…」：先列出會改的項目（只存這個格式用得到的），按「儲存」才寫進設定
            let ask: Rc<RefCell<Option<crate::StudioTrackDeleteDialog>>> = Rc::default();
            let (dw5, doc5, layer5, cfg5) =
                (dlg.as_weak(), doc.clone(), layer.clone(), cfg.clone());
            dlg.on_store_habit(move || {
                let Some(d) = dw5.upgrade() else { return };
                let Some(c) = cfg5.clone() else { return };
                let note = |d: &StudioExportDialog, line: &str| {
                    let s = d.get_summary();
                    d.set_summary(format!("{s}\n{line}").into());
                };
                let fresh = karastella_core::settings::store::load(&c).layer;
                let vals = studio_export::habit_values(Some(&fresh));
                let (fmt, choice) = dialog_choice(&d);
                let computed = {
                    let dd = doc5.borrow();
                    dd.session.as_ref().and_then(|s| {
                        let settings = settings_for(layer5.get(), s);
                        studio_export::run(s, &settings, &fmt, &Choice::default()).ok()
                    })
                };
                let changes = studio_export::habit_changes(
                    &vals,
                    &fmt,
                    &choice.flat(),
                    &computed_of(computed.as_ref()),
                );
                if changes.is_empty() {
                    note(&d, &texp("慣用輸出設定已與目前相同，不需儲存。"));
                    return;
                }
                let Ok(q) = crate::StudioTrackDeleteDialog::new() else {
                    return;
                };
                // 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸
                let e = |s: &str| texp(s).replace('▸', "›");
                q.set_text(crate::TrackDeleteText {
                    title: e("儲存為慣用設定").into(),
                    cancel: crate::studio_transform::plain(crate::tc(
                        "Document",
                        "",
                        "取消",
                    ))
                    .into(),
                });
                let lines: Vec<String> = changes
                    .iter()
                    .map(|c| format!("　{}", studio_export::change_line(c)))
                    .collect();
                q.set_message(
                    format!(
                        "{}\n\n{}\n{}\n\n{}",
                        e("將這次的選擇儲存為慣用輸出設定（工具 ▸ 選項 ▸ 輸出）。之後新開的歌曲，以及沒有上次匯出紀錄的專案，都會以此為起點。"),
                        e("將變更的項目："),
                        lines.join("\n"),
                        e("僅儲存此格式使用的項目；其他格式專用的設定不變。已記住上次匯出選擇的專案不受影響。"),
                    )
                    .into(),
                );
                q.set_ok(crate::studio_transform::plain(e("儲存(&S)")).into());
                let (qw, dw6, ask2) = (q.as_weak(), d.as_weak(), ask.clone());
                q.on_remove(move || {
                    if let Some(q) = qw.upgrade() {
                        let _ = crate::window_stack::hide(&q);
                    }
                    *ask2.borrow_mut() = None;
                    let edits: Vec<karastella_core::settings::edit::Change> = changes
                        .iter()
                        .map(|x| {
                            karastella_core::settings::edit::Change::set(
                                &["output", x.setting.as_str()],
                                x.value.clone(),
                            )
                        })
                        .collect();
                    let msg = match karastella_core::settings::store::save(&c, &edits) {
                        Ok(()) => crate::tf(
                            "Export",
                            "已儲存為慣用輸出設定（{0} 項）。",
                            &[&edits.len().to_string()],
                        ),
                        Err(_) => texp("慣用輸出設定未能儲存。"),
                    };
                    println!("匯出：{msg}");
                    if let Some(d) = dw6.upgrade() {
                        let s = d.get_summary();
                        d.set_summary(format!("{s}\n{msg}").into());
                    }
                });
                let (qw, ask3) = (q.as_weak(), ask.clone());
                q.on_cancel(move || {
                    if let Some(q) = qw.upgrade() {
                        let _ = crate::window_stack::hide(&q);
                    }
                    *ask3.borrow_mut() = None;
                });
                let _ = crate::window_stack::show(&q);
                *ask.borrow_mut() = Some(q);
            });
            let (dw, layer2, r5) = (dlg.as_weak(), layer.clone(), refresh.clone());
            dlg.on_browse(move || {
                let Some(dlg) = dw.upgrade() else { return };
                let r5 = r5.clone();
                let (fmt, _) = dialog_choice(&dlg);
                let ext = studio_export::ext_of(&fmt);
                let current = std::path::PathBuf::from(dlg.get_path().as_str());
                let dw = dlg.as_weak();
                crate::shell::save_file_then(
                    0,
                    &karastella_shell::SaveOptions {
                        common: karastella_shell::Common {
                            title: Some(texp("匯出歌詞")),
                            folder: workdir_of(layer2.get()),
                            client_guid: Some(EXPORT_GUID),
                            ..Default::default()
                        },
                        filters: vec![karastella_shell::Filter {
                            name: studio_export::format_name(&fmt),
                            patterns: vec![format!("*.{ext}")],
                        }],
                        file_name: current
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned()),
                        default_extension: Some(ext),
                        overwrite_prompt: false,
                        ..Default::default()
                    },
                    move |picked| {
                        if let (Some(saved), Some(dlg)) = (picked, dw.upgrade()) {
                            dlg.set_path(saved.path.to_string_lossy().into_owned().into());
                            // 摘要裡寫的檔名、另存的翻譯檔名都照新的位置
                            r5();
                        }
                    },
                );
            });
            let (dw, w2, doc2, layer3, cfg2, cfgp, outcome2, holder2) = (
                dlg.as_weak(),
                w.clone(),
                doc.clone(),
                layer.clone(),
                cfg.clone(),
                cfg_path.clone(),
                outcome.clone(),
                holder.clone(),
            );
            dlg.on_do_export(move || {
                let Some(dlg) = dw.upgrade() else { return };
                let Some(wd) = workdir_of(layer3.get()) else {
                    return;
                };
                let mut path = std::path::PathBuf::from(dlg.get_path().as_str());
                if !path.is_absolute() {
                    path = wd.join(path);
                }
                // 已經有同名的檔：先問要不要取代，答「是」才寫（問完再接著做，design/tablet-adaptation §9 A-3）
                // 另存的翻譯檔也算
                let old: Vec<PathBuf> = outcome2
                    .borrow()
                    .as_ref()
                    .map(|o| studio_export::output_paths(&path, o))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.exists())
                    .collect();
                let exists = !old.is_empty();
                let write = {
                    let (dw, w2, doc2, cfg2, cfgp, outcome2, holder2) = (
                        dw.clone(),
                        w2.clone(),
                        doc2.clone(),
                        cfg2.clone(),
                        cfgp.clone(),
                        outcome2.clone(),
                        holder2.clone(),
                    );
                    move || {
                        let Some(dlg) = dw.upgrade() else { return };
                        let o = outcome2.borrow();
                        let Some(o) = o.as_ref() else { return };
                        let (fmt, choice) = dialog_choice(&dlg);
                        let note = {
                            let d = doc2.borrow();
                            let Some(s) = d.session.as_ref() else { return };
                            studio_export::transfer_records(s, cfg2.as_deref(), &path, o)
                        };
                        let lost = studio_export::word_times_lost(&fmt, o).0 > 0;
                        match studio_export::write(&wd, cfgp.as_deref(), &path, o) {
                            Ok((paths, links)) => {
                                // 三層起點的第一層：每次匯出都記這個專案的選擇（不算未存變更）
                                if let Some(s) = doc2.borrow_mut().session.as_mut() {
                                    studio_export::remember_last(s, &fmt, &choice, lost);
                                }
                                // 勾了「設為主要輸出」才記
                                if dlg.get_set_main()
                                    && let Some(s) = doc2.borrow_mut().session.as_mut()
                                {
                                    studio_export::remember(s, &wd, &paths, &fmt, &choice, lost);
                                }
                                let text = studio_export::report(&paths, o, &note, &links);
                                println!("匯出：{}", paths[0].display());
                                // 桌面歌詞正在用這個檔、或它記住的設定換了：重讀（Qt 版 Exporter.write）
                                crate::shell::notify_lyrics("records");
                                if let Some(ui) = w2.upgrade() {
                                    ui.set_status(text.into());
                                }
                                let _ = crate::window_stack::hide(&dlg);
                                *holder2.borrow_mut() = None;
                            }
                            Err(e) => {
                                dlg.set_summary(format!("{}\n{e}", dlg.get_summary()).into());
                            }
                        }
                    }
                };
                let go = move || {
                    if exists {
                        let names: Vec<String> =
                            old.iter().map(|p| studio_audio::name_of(p)).collect();
                        let ask =
                            crate::tf("Export", "{0} 已經存在，要取代嗎？", &[&names.join("、")]);
                        crate::shell::confirm_then(
                            &texp("取代檔案"),
                            &format!("{ask}\n\n{}", studio_export::replaced_text(&old)),
                            &texp("取代(&R)"),
                            move |ok| {
                                if ok {
                                    write();
                                }
                            },
                        );
                    } else {
                        write();
                    }
                };
                // 所選的格式不會保留逐字時間：同一份歌詞、同一種格式先問一次
                let (fmt, _) = dialog_choice(&dlg);
                let (lost, paired) = outcome2
                    .borrow()
                    .as_ref()
                    .map_or((0, false), |o| studio_export::word_times_lost(&fmt, o));
                let asked = doc2
                    .borrow()
                    .session
                    .as_ref()
                    .is_none_or(|s| studio_export::agreed(s, &fmt));
                if lost > 0 && !asked {
                    let (title, text, act) = studio_export::lost_question(&fmt, lost, paired);
                    crate::shell::confirm_then(&title, &text, &act, move |ok| {
                        if ok {
                            go();
                        }
                    });
                } else {
                    go();
                }
            });
            let (dw, holder3) = (dlg.as_weak(), holder.clone());
            dlg.on_cancel(move || {
                if let Some(d) = dw.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
                *holder3.borrow_mut() = None;
            });
            let _ = crate::window_stack::show(&dlg);
            *holder.borrow_mut() = Some(dlg);
        })
    };
    // 快速匯出（Qt 版 quick_export）：照上次的直接寫；不能直接匯出時改開「匯出歌詞」並說明原因
    let quick_export = {
        let (w, doc, layer, cfg, cfg_path, ed) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            cfg.clone(),
            config_dir.clone(),
            export_dialog.clone(),
        );
        Rc::new(move || {
            let decision = {
                let d = doc.borrow();
                let Some(s) = d.session.as_ref() else { return };
                studio_export::quick(s, workdir_of(layer.get()).as_deref())
            };
            match decision {
                Quick::Dialog(reason) => ed(reason),
                Quick::Write(path, fmt, choice) => {
                    let Some(ui) = w.upgrade() else { return };
                    let wd = workdir_of(layer.get()).expect("quick 已經確認過工作目錄");
                    let r = {
                        let d = doc.borrow();
                        let s = d.session.as_ref().expect("有文件");
                        let settings = settings_for(layer.get(), s);
                        studio_export::run(s, &settings, &fmt, &choice)
                    };
                    match r {
                        Err(e) => ui.set_status(
                            format!("{}{}", texp("無法匯出："), studio_export::blocked_text(&e))
                                .into(),
                        ),
                        Ok(o) => {
                            let foreign = {
                                let d = doc.borrow();
                                let state = d.session.as_ref().and_then(|s| s.quick_export());
                                studio_export::foreign_sides(
                                    &studio_export::output_paths(&path, &o),
                                    state,
                                )
                            };
                            // 上次匯出時還沒有逐字時間（或那時沒有問過）：不默默丟掉
                            let lost = studio_export::word_times_lost(&fmt, &o).0 > 0;
                            let asked = doc
                                .borrow()
                                .session
                                .as_ref()
                                .is_none_or(|s| studio_export::agreed(s, &fmt));
                            if lost && !asked {
                                ed(studio_export::lost_reason(&fmt));
                                return;
                            }
                            if !foreign.is_empty() {
                                ed(crate::tf(
                                    "Export",
                                    "另存的翻譯檔已經存在：{0}",
                                    &[&foreign.join("、")],
                                ));
                                return;
                            }
                            let note = {
                                let d = doc.borrow();
                                studio_export::transfer_records(
                                    d.session.as_ref().expect("有文件"),
                                    cfg.as_deref(),
                                    &path,
                                    &o,
                                )
                            };
                            match studio_export::write(&wd, cfg_path.as_deref(), &path, &o) {
                                Ok((paths, links)) => {
                                    if let Some(s) = doc.borrow_mut().session.as_mut() {
                                        studio_export::remember_last(s, &fmt, &choice, lost);
                                        studio_export::remember(
                                            s, &wd, &paths, &fmt, &choice, lost,
                                        );
                                    }
                                    println!("快速匯出：{}", paths[0].display());
                                    crate::shell::notify_lyrics("records");
                                    ui.set_status(
                                        studio_export::report(&paths, &o, &note, &links).into(),
                                    );
                                }
                                Err(e) => ui.set_status(e.into()),
                            }
                        }
                    }
                }
            }
        })
    };

    let w = ui.as_weak();
    let op = open_path.clone();
    let us = use_session.clone();
    let (sv, sa, cu) = (save.clone(), save_as.clone(), confirm_unsaved.clone());
    let (ex, qe) = (export_dialog.clone(), quick_export.clone());
    let (la, pc) = (load_audio.clone(), play_cmd.clone());
    let relinked = host_used.clone();
    // 預覽的開關（右欄的預覽）：開的時候照目前的文件與播放位置
    let toggle_preview = {
        let (w, doc, layer, audio, pv) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            audio.clone(),
            preview.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let now = !ui.get_pv_shown();
            ui.set_pv_shown(now);
            if !now {
                return;
            }
            if let Some(p) = pv.borrow().as_ref() {
                let dur = audio
                    .borrow()
                    .transport
                    .as_ref()
                    .map(|t| t.duration_ms as i64);
                if let Some(s) = doc.borrow().session.as_ref() {
                    p.set_session(s, dur, layer.get());
                }
                if let Some(t) = audio.borrow().transport.as_ref() {
                    p.seek(t.position().0);
                }
            }
        })
    };
    let tp = toggle_preview.clone();
    // 速度與音量（Qt 版 transport.set_speed／set_volume／set_muted）
    let set_playback = {
        let (w, audio, pb) = (ui.as_weak(), audio.clone(), playback.clone());
        Rc::new(move |id: &str| {
            let (mut vol, mut muted, mut rate) = pb.get();
            if let Some((_, r)) = studio_audio::SPEEDS.iter().find(|s| s.0 == id) {
                rate = *r;
                if let Some(ui) = w.upgrade() {
                    let x = crate::tf("Transport", "{0}×", &[&format!("{r}")]);
                    ui.set_status(crate::tf("Transport", "速度 {0}", &[&x]).into());
                }
            }
            match id {
                "play.volume.up" => vol = vol.saturating_add(studio_audio::VOLUME_STEP).min(100),
                "play.volume.down" => vol = vol.saturating_sub(studio_audio::VOLUME_STEP),
                "play.volume.mute" => muted = !muted,
                // 傳輸列的音量拉桿（Qt 版 set_volume）
                v if v.starts_with("play.volume.set:") => {
                    if let Ok(n) = v["play.volume.set:".len()..].parse::<u8>() {
                        vol = n.min(100);
                        muted = false;
                    }
                }
                _ => {}
            }
            pb.set((vol, muted, rate));
            if let Some(t) = audio.borrow().transport.as_ref() {
                t.set_gain(studio_audio::gain_of(vol, muted));
                t.set_rate(rate);
            }
            println!("播放的設定：音量 {vol}、靜音 {muted}、速度 {rate}");
        })
    };
    let spb = set_playback.clone();
    // 「播放 ▸ 混入點擊音」（Qt 版 transport.set_clicks）：勾選照選單（先切換再分派），位置由打點的定時工作照文件版本交給播放器
    let play_click = {
        let (audio, cc) = (audio.clone(), cmds_cell.clone());
        Rc::new(move || {
            let on = cc
                .borrow()
                .as_ref()
                .is_some_and(|c| c.is_checked("play.click"));
            audio.borrow_mut().click_on = on;
            println!("混入點擊音：{on}");
        })
    };
    let pclk = play_click.clone();
    // 「編輯 ▸ 複製時間」（Qt 版 timeclip.py 的 copy）：記在文件的工作狀態，說明寫在狀態列
    let copy_times = {
        let (w, doc) = (ui.as_weak(), doc.clone());
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let done = doc.borrow_mut().session.as_mut().map(|s| s.copy_times());
            let msg = match done {
                None => return,
                Some(Ok(n)) => crate::studio_timeclip::copied_text(n),
                Some(Err(e)) => crate::studio_timeclip::refusal_text(e),
            };
            println!("複製時間：{msg}");
            ui.set_status(msg.into());
        })
    };
    let cpt = copy_times.clone();
    // 傳輸列：其他按鈕照選單的指令走；音量拉桿
    {
        let g = ui.global::<StudioTransport>();
        let w = ui.as_weak();
        g.on_command(move |id| {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, &id);
            }
        });
        let sp = set_playback.clone();
        g.on_volume_set(move |v| sp(&format!("play.volume.set:{v}")));
        // 取消載入：背景那邊下一次回報進度時就停，結果照「已取消載入音訊。」處理
        g.set_cancel_text(crate::plain(&ttr("取消")).into());
        let aud = audio.clone();
        g.on_cancel_load(move || {
            if let Some((job, ..)) = &aud.borrow().loading {
                job.cancel();
            }
        });
    }

    // ── 打點（tap-flow；規則在核心的 Session，打點模式的狀態在 studio_tap::Tap，說明文字和平板共用 tapping::*）──
    // 文件改了（蓋章、復原…）或游標動了：重建歌詞表、把游標那一行標出來並捲過去
    // 標在歌詞表上的驗證問題（驗證面板重跑時換；打點時蓋得比前一站早也先標在這裡）
    let problems: Rc<RefCell<studio_table::Problems>> = Rc::default();
    let refresh_rows = {
        let quick = quick_late.clone();
        let (w, doc, follow) = (ui.as_weak(), doc.clone(), follow.clone());
        let (layer, problems) = (layer.clone(), problems.clone());
        let (cfg, colors) = (
            cfg.clone(),
            RefCell::<crate::studio_interlude::Colors>::default(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let d = doc.borrow();
            let Some(s) = d.session.as_ref() else { return };
            // 「管理演唱者」改了顏色（含復原、重做）：這首記住的設定跟著改，桌面歌詞重讀（singer-display §3.4）
            if colors.borrow_mut().moved(s)
                && let Some(dir) = cfg.as_deref()
            {
                match crate::studio_interlude::remember(dir, s) {
                    Ok(true) => crate::shell::notify_lyrics("records"),
                    Ok(false) => {}
                    Err(text) => ui.set_status(text.into()),
                }
            }
            let g = ui.global::<StudioTable>();
            let new = studio_table::rows_marked(s, &seg_info(layer.get(), s), &problems.borrow());
            if let Err(new) = studio_table::update_rows(&g.get_rows(), new) {
                g.set_rows(new);
            }
            {
                // 「正在唱的那一行」照新的時間（打點、復原之後）
                let mut f = follow.borrow_mut();
                f.points = studio_table::follow_points(s);
                f.places = studio_table::row_places(s);
            }
            {
                // 標出來的那一列一律照現在的選取：單位的框、屬性面板、接著的指令都照它，標在別的列會改錯行
                let row = s.selection().line.and_then(|(t, l)| s.row_of(t, l));
                let mut f = follow.borrow_mut();
                f.selected = row;
                if f.told != row {
                    f.told = None;
                }
                g.set_selected_row(row.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1));
                if s.tap().is_some()
                    && let Some(p) = row.and_then(|r| f.places.get(r))
                {
                    ui.invoke_show_row(p.top, p.height);
                }
            }
            drop(d);
            let q = quick.borrow().clone();
            if let Some(q) = q {
                q.refresh();
            }
        })
    };
    let set_tap_checked = {
        let cc = cmds_cell.clone();
        move |on: bool| {
            if let Some(c) = cc.borrow().as_ref() {
                c.check("tag.tapMode", on);
            }
        }
    };
    // 進入／離開打點模式（tap-flow §1.2：沒有音訊不進入；行尾一站照 `tap.word_line_end_stop`、預捲照 `tap.preroll_s`；
    // 校正量照播放器實際的裝置，沒有校正值時提示）
    // 整理工具（後面才建；離開打點時「列出這次蓋過的行裡能補的」要用）
    let tidy_late: Rc<RefCell<Option<Rc<crate::studio_tidy::Tidy>>>> = Rc::default();
    // 打點時自動補停留字元的說明（Qt 版 autofill_intro.py；space-pullback §7.1 P-2、PV-106）：第一次進打點模式時跳
    let autofill_intro: Rc<RefCell<Option<crate::StudioAutofillIntro>>> = Rc::default();
    // 離開打點模式之後（列完能補的停留字元之後）接著要做的事
    let after_list: Rc<RefCell<Option<Then<()>>>> = Rc::default();
    let toggle_tap = {
        let tl = tidy_late.clone();
        let after_list = after_list.clone();
        let (w, doc, layer, tap, audio, fc, rr) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            tap.clone(),
            audio.clone(),
            fresh_calib.clone(),
            refresh_rows.clone(),
        );
        let (cfgt, intro) = (cfg.clone(), autofill_intro.clone());
        let stc = set_tap_checked.clone();
        let staking = staking_late.clone();
        let finish = finish_typing.clone();
        Rc::new(move |on: bool| {
            use karastella_core::settings::Value;
            let Some(ui) = w.upgrade() else { return };
            // 設定照設定檔現在的值（選項改了、說明對話框按了「開啟」，下次進出打點模式就照新的；Qt 版每次都讀）
            let fresh = cfgt
                .as_deref()
                .map(|d| karastella_core::settings::store::load(d).layer);
            let lay_now = fresh.as_ref().or(layer.get());
            if !on {
                // 「離開打點模式時列出來」（`stall_autofill_write = "exit"`，space-pullback §7.1 P-2 的 B；Qt 版 exit_mode）：
                // 這次蓋過的行裡有能補的才跳影響預覽（沒有就安靜）
                let mut list = false;
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    let was = tap.borrow().active();
                    s.tap_exit();
                    s.tap_set_autofill(None);
                    list = was
                        && s.tap_touched() > 0
                        && matches!(
                            effective_value(lay_now, s, &["timing", "stall_autofill_write"]),
                            Some(Value::Str(m)) if m == "exit"
                        );
                }
                tap.borrow_mut().exit();
                stc(false);
                println!("打點模式：關");
                rr();
                ui.set_status("".into());
                let after = after_list.borrow_mut().take();
                if list {
                    let tl = tl.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        let then = move || {
                            if let Some(f) = after {
                                f(());
                            }
                        };
                        let Some(t) = tl.borrow().clone() else {
                            then();
                            return;
                        };
                        use karastella_core::edit::session::{TidyKind, TidyScope};
                        println!("打點模式：離開時列出這次蓋過的行");
                        t.open_then(TidyKind::StallFill, TidyScope::Tapped, Box::new(then));
                    });
                } else if let Some(f) = after {
                    f(());
                }
                return;
            }
            // 打點模式中不能改字：打到一半的先收尾
            if !finish() {
                stc(false);
                return;
            }
            let (has_audio, playing, dev) = {
                let a = audio.borrow();
                match a.transport.as_ref() {
                    Some(t) => (true, t.position().1, t.device.clone()),
                    None => (false, false, String::new()),
                }
            };
            if tap.borrow_mut().enter(has_audio, playing).is_err() {
                println!("打點模式：沒有音訊，不進入");
                stc(false);
                ui.set_status(
                    crate::tc(
                        "Tapping",
                        "",
                        "無法進入打點模式：尚未載入音訊（或音檔遺失、載入失敗）。",
                    )
                    .into(),
                );
                return;
            }
            let mut show_intro = false;
            let msg = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else {
                    tap.borrow_mut().exit();
                    stc(false);
                    return;
                };
                let lay = lay_now;
                let end_stop = !matches!(
                    effective_value(lay, s, &["tap", "word_line_end_stop"]),
                    Some(Value::Bool(false))
                );
                let preroll_ms = match effective_value(lay, s, &["tap", "preroll_s"]) {
                    Some(Value::Float(x)) => (x * 1000.0).round() as i64,
                    Some(Value::Int(x)) => x * 1000,
                    _ => studio_tap::PREROLL_DEFAULT_MS,
                };
                // 還沒分段的讀音一份一站（`timing.kana_whole_reading`，預設開；Qt 版 _apply_whole_readings）
                let whole = !matches!(
                    effective_value(lay, s, &["timing", "kana_whole_reading"]),
                    Some(Value::Bool(false))
                );
                s.tap_set_whole_readings(whole);
                // 讀音切成一拍一拍時也照切分規則（打點對象 3、4 的站序；PV-160，Qt 版 apply_piece_rules）
                s.set_segment_rules(crate::studio_seg::rules(
                    effective_value(lay, s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(lay, s, &["editor", "latin_split"]).as_ref(),
                ));
                let target = tap.borrow().target;
                match s.tap_enter(target, end_stop) {
                    Ok(_) => {
                        let fill = tap_autofill(lay, s);
                        // 自動補完還沒開、也沒勾過「不再提醒」：跳說明（Qt 版 autofill_intro.should_show）
                        show_intro = crate::studio_autofill::should_show(
                            effective_value(lay, s, &["timing", "stall_autofill_write"]).as_ref(),
                            lay.and_then(|l| l.get(&["reminders", "stall_autofill_intro"])),
                        );
                        println!(
                            "自動補停留字元：{}",
                            if fill.is_some() {
                                "每蓋一下"
                            } else {
                                "關"
                            }
                        );
                        s.tap_set_autofill(fill);
                        let cal = calibration_ms(lay, fc.borrow().as_ref(), &dev);
                        {
                            let mut t = tap.borrow_mut();
                            t.preroll_ms = preroll_ms;
                            t.calib_ns = (cal.unwrap_or(0.0) * 1e6).round() as i64;
                        }
                        ui.invoke_focus_table();
                        println!(
                            "打點模式：開（裝置 {dev}、校正 {} ms、預捲 {preroll_ms} ms、行尾一站 {end_stop}）",
                            cal.unwrap_or(0.0)
                        );
                        let hint = crate::tapping::hint_of(s);
                        match cal {
                            Some(_) => hint,
                            None => format!(
                                "{hint}　{}",
                                crate::tc(
                                    "Tapping",
                                    "",
                                    "尚未校正此輸出裝置，打點可能有固定偏差（播放 ▸ 延遲校正…）。"
                                )
                            ),
                        }
                    }
                    Err(e) => {
                        tap.borrow_mut().exit();
                        stc(false);
                        crate::tapping::refusal_text(&e)
                    }
                }
            };
            // 從「快速打點」「邊打樁邊蓋」進來時，選單上的打點模式也要打勾
            let active = tap.borrow().active();
            stc(active);
            // 不論從哪裡進來，打點模式開了就離開打樁：兩個都開著時，打點鍵會先交給打樁
            let stake = staking.borrow().clone();
            if active && let Some(s) = stake {
                s.exit();
            }
            rr();
            link_calibration(&ui, &msg);
            ui.set_status(msg.into());
            if show_intro {
                crate::studio_autofill::open(&intro, cfgt.clone(), {
                    let (doc, tap, layer) = (doc.clone(), tap.clone(), layer.clone());
                    let cfg = cfgt.clone();
                    // 按了「開啟」：還在打點模式中就馬上照新的設定補（設定檔重讀）
                    Rc::new(move || {
                        if !tap.borrow().active() {
                            return;
                        }
                        let fresh = cfg
                            .as_deref()
                            .map(|d| karastella_core::settings::store::load(d).layer);
                        if let Some(s) = doc.borrow_mut().session.as_mut() {
                            let fill = tap_autofill(fresh.as_ref().or(layer.get()), s);
                            println!(
                                "自動補停留字元：{}（說明對話框）",
                                if fill.is_some() {
                                    "每蓋一下"
                                } else {
                                    "關"
                                }
                            );
                            s.tap_set_autofill(fill);
                        }
                    })
                });
            }
        })
    };
    *leave_tap_late.borrow_mut() = Some({
        let (tt, tap, after_list) = (toggle_tap.clone(), tap.clone(), after_list.clone());
        Rc::new(move |then: Then<()>| {
            if !tap.borrow().active() {
                then(());
                return;
            }
            *after_list.borrow_mut() = Some(then);
            tt(false);
        })
    });
    // 循環目前行（L、Ctrl+＼；tap-flow §2.4；Qt 版 transport.loop_current_line）：範圍在按 L 時決定；播放中而播放頭
    // 不在範圍裡才跳到 A（打點中游標等寬限過後回到那一行的第一站）；沒在播放時只設定範圍。再按 L＝照現在選的行重設；
    // 關掉用＼（播放 ▸ 循環 ▸ 啟用）
    let toggle_loop = {
        let (w, doc, audio, tap, layer, fc, cc) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            layer.clone(),
            fresh_calib.clone(),
            cmds_cell.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let a = audio.borrow();
            let Some(tr) = a.transport.as_ref() else {
                ui.set_status(why_silent(&a).into());
                return;
            };
            let dur = tr.duration_ms as i64;
            let span = doc
                .borrow()
                .session
                .as_ref()
                .map(|s| s.line_loop_span(Some(dur)));
            let (track, line, start, end) = match span {
                Some(Ok(x)) => x,
                Some(Err(e)) => {
                    use karastella_core::edit::session::LoopRefusal;
                    let why = match e {
                        LoopRefusal::BeforeFirstLine => ttr("此列位於第一行之前，沒有可循環的行。"),
                        LoopRefusal::NoStart => ttr("這一行的行頭尚無時間，無法循環。"),
                        _ => ttr("先選一行。"),
                    };
                    ui.set_status(why.into());
                    return;
                }
                None => return,
            };
            let range = {
                let mut t = tap.borrow_mut();
                if !t.active() {
                    // 打點模式外也照這個裝置的校正量算寬限
                    let cal = calibration_ms(layer.get(), fc.borrow().as_ref(), &tr.device);
                    t.calib_ns = (cal.unwrap_or(0.0) * 1e6).round() as i64;
                }
                t.loop_range(start, end, dur)
            };
            let Some((a_ms, b_ms)) = range else {
                ui.set_status(ttr("這一行沒有可循環的長度。").into());
                return;
            };
            {
                let mut t = tap.borrow_mut();
                t.loop_line = Some(LoopLine {
                    line: Some((track, line)),
                    start_ms: start,
                    a_ms,
                    b_ms,
                });
                t.loop_a = None;
                t.loop_on = true;
            }
            tr.set_loop(Some((a_ms, b_ms)));
            if let Some(c) = cc.borrow().as_ref() {
                c.check("play.loop.enable", true);
            }
            let (pos, playing) = tr.position();
            if playing && !(a_ms as f64 <= pos && pos <= b_ms as f64) {
                tr.seek(a_ms as f64);
                let sel = doc
                    .borrow()
                    .session
                    .as_ref()
                    .map(karastella_core::edit::session::Session::selection)
                    .unwrap_or_default();
                tap.borrow_mut().wrapped(tr.now_ns(), None, sel);
            }
            println!("循環：{a_ms}～{b_ms}");
            ui.set_status(
                crate::tf(
                    "Transport",
                    "循環目前行：{0}～{1}",
                    &[
                        &studio_table::time_text(a_ms),
                        &studio_table::time_text(b_ms),
                    ],
                )
                .into(),
            );
        })
    };
    // 循環的開關（＼、播放 ▸ 循環 ▸ 啟用）與清除（播放 ▸ 循環 ▸ 清除循環）：範圍留著，關掉再開照原範圍
    let loop_switch = {
        let (w, audio, tap, cc) = (ui.as_weak(), audio.clone(), tap.clone(), cmds_cell.clone());
        let keys_need = surface_keys.clone();
        Rc::new(move |what: &str| {
            // 還沒有範圍：說明怎麼設（Qt 版傳輸列的循環鈕）；沒有音訊時也一樣
            if what != "clear" && tap.borrow().loop_line.is_none() {
                if let Some(c) = cc.borrow().as_ref() {
                    c.check("play.loop.enable", false);
                }
                if let Some(ui) = w.upgrade() {
                    let k = keys_need.borrow();
                    ui.set_status(
                        crate::tf(
                            "Transport",
                            "先設定 A 點（{0}）與 B 點（{1}）。",
                            &[
                                &k.first_key("play.loop.setA"),
                                &k.first_key("play.loop.setB"),
                            ],
                        )
                        .into(),
                    );
                }
                return;
            }
            let a = audio.borrow();
            let Some(tr) = a.transport.as_ref() else {
                return;
            };
            let (on, range) = {
                let mut t = tap.borrow_mut();
                if what == "clear" {
                    t.loop_line = None;
                    t.loop_on = false;
                    t.loop_a = None;
                } else {
                    t.loop_on = !t.loop_on && t.loop_line.is_some();
                }
                (t.loop_on, t.loop_line.map(|l| (l.a_ms, l.b_ms)))
            };
            tr.set_loop(range.filter(|_| on));
            if let Some(c) = cc.borrow().as_ref() {
                c.check("play.loop.enable", on);
            }
            println!("循環：{}", if on { "開" } else { "關" });
            if let Some(ui) = w.upgrade() {
                let text = match range.filter(|_| on) {
                    Some((a_ms, b_ms)) => crate::tf(
                        "Transport",
                        "循環目前行：{0}～{1}",
                        &[
                            &studio_table::time_text(a_ms),
                            &studio_table::time_text(b_ms),
                        ],
                    ),
                    None => crate::tc("TapTablet", "", "已關閉循環"),
                };
                ui.set_status(text.into());
            }
        })
    };
    // A-B 循環（播放 ▸ 循環 ▸ 設定 A 點、設定 B 點：取播放頭位置，設好 B 點就開始循環）與循環選取範圍
    // （和循環目前行一樣往前預捲、結束之後加寬限，PV-34）——Qt 版 transport.py 的 set_a、set_b、loop_selection。
    // 範圍不綁行：繞回時打點游標不跳（同 Qt 版 loop_line = None）
    // 時間軸上按右鍵的那一點的時間（毫秒）：「從這裡播放」這幾個指令用
    let ctx_ms: Rc<Cell<f64>> = Rc::new(Cell::new(0.0));
    let range_loop = {
        let (w, doc, audio, tap, layer, fc, cc) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            layer.clone(),
            fresh_calib.clone(),
            cmds_cell.clone(),
        );
        // `at`：A、B 點設在這個時間（時間軸右鍵按的位置）；None＝播放頭
        Rc::new(move |what: &str, at: Option<f64>| {
            let Some(ui) = w.upgrade() else { return };
            let a = audio.borrow();
            let Some(tr) = a.transport.as_ref() else {
                ui.set_status(why_silent(&a).into());
                return;
            };
            let dur = tr.duration_ms as i64;
            let (pos, playing) = tr.position();
            let here = at.map_or(pos, |t| t.clamp(0.0, dur as f64)).round() as i64;
            let two = |k: &str, x: i64, y: i64| {
                crate::tf(
                    "Transport",
                    k,
                    &[&studio_table::time_text(x), &studio_table::time_text(y)],
                )
            };
            let span = if what == "selection" {
                let got = doc
                    .borrow()
                    .session
                    .as_ref()
                    .map(|s| s.selection_span(Some(dur)));
                match got {
                    Some(Ok(x)) => Some(x),
                    Some(Err(karastella_core::edit::session::LoopRefusal::NoSelection)) | None => {
                        ui.set_status(ttr("先選一行或一段。").into());
                        return;
                    }
                    Some(Err(_)) => {
                        ui.set_status(ttr("選取範圍的開頭尚無時間，無法播放。").into());
                        return;
                    }
                }
            } else {
                None
            };
            let mut t = tap.borrow_mut();
            let mut jump = None;
            let text = match (what, span) {
                // A 點：已經有在 A 之後的 B 點就照新的 A 點循環（開關不變），否則只記下 A 點、循環關掉
                ("setA", _) => {
                    match t.loop_line.filter(|l| l.b_ms > here) {
                        Some(l) => {
                            t.loop_line = Some(LoopLine {
                                line: None,
                                start_ms: here,
                                a_ms: here,
                                b_ms: l.b_ms,
                            });
                            t.loop_a = None;
                        }
                        None => {
                            t.loop_line = None;
                            t.loop_on = false;
                            t.loop_a = Some(here);
                        }
                    }
                    crate::tf("Transport", "A 點：{0}", &[&studio_table::time_text(here)])
                }
                // B 點：A 點沒設過時從 0 開始；設好就開始循環
                ("setB", _) => {
                    let a0 = t
                        .loop_a
                        .or_else(|| t.loop_line.map(|l| l.a_ms))
                        .unwrap_or(0);
                    if here <= a0 {
                        ui.set_status(ttr("B 點要在 A 點之後。").into());
                        return;
                    }
                    t.loop_line = Some(LoopLine {
                        line: None,
                        start_ms: a0,
                        a_ms: a0,
                        b_ms: here,
                    });
                    t.loop_a = None;
                    t.loop_on = true;
                    two("A-B 循環：{0}～{1}", a0, here)
                }
                // 循環選取範圍：播放中而播放頭不在新範圍裡才跳到 A
                (_, Some((start, end))) => {
                    if !t.active() {
                        // 打點模式外也照這個裝置的校正量算寬限（同循環目前行）
                        let cal = calibration_ms(layer.get(), fc.borrow().as_ref(), &tr.device);
                        t.calib_ns = (cal.unwrap_or(0.0) * 1e6).round() as i64;
                    }
                    let Some((a_ms, b_ms)) = t.loop_range(start, end, dur) else {
                        ui.set_status(ttr("選取範圍沒有可循環的長度。").into());
                        return;
                    };
                    t.loop_line = Some(LoopLine {
                        line: None,
                        start_ms: start,
                        a_ms,
                        b_ms,
                    });
                    t.loop_a = None;
                    t.loop_on = true;
                    if playing && !(a_ms as f64 <= pos && pos <= b_ms as f64) {
                        jump = Some(a_ms);
                    }
                    two("循環選取範圍：{0}～{1}", a_ms, b_ms)
                }
                _ => return,
            };
            let (on, range) = (t.loop_on, t.loop_line.map(|l| (l.a_ms, l.b_ms)));
            drop(t);
            tr.set_loop(range.filter(|_| on));
            if let Some(a_ms) = jump {
                tr.seek(a_ms as f64);
            }
            if let Some(c) = cc.borrow().as_ref() {
                c.check("play.loop.enable", on);
            }
            match range.filter(|_| on) {
                Some((x, y)) => println!("循環：{x}～{y}"),
                None => println!("循環：關（A 點 {here}）"),
            }
            ui.set_status(text.into());
        })
    };
    // 打點模式的定時工作（tap-flow §2.4）：播放器的事件（循環繞回、外部停止）、跳轉後等寬限時間移游標、寬限期限
    let tap_watch = slint::Timer::default();
    {
        let (w, doc, audio, tap, rr, rtl, dress) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
            dress_player.clone(),
        );
        tap_watch.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(15),
            move || {
                // 混入點擊音（Qt 版 transport._apply_clicks：文件改了、換了音檔或文件就重算位置）
                {
                    let mut a = audio.borrow_mut();
                    let rev = doc.borrow().session.as_ref().map(|s| s.revision());
                    let want = if a.click_on {
                        rev.map(|r| (r, a.epoch))
                    } else {
                        None
                    };
                    if want != a.clicks_at
                        && let Some(t) = a.transport.as_ref()
                    {
                        let at = want.and_then(|_| {
                            doc.borrow().session.as_ref().map(|s| {
                                studio_audio::click_times(s, i64::try_from(t.duration_ms).ok())
                            })
                        });
                        t.set_clicks(at.as_deref());
                        match &at {
                            Some(v) => println!("點擊音：{} 個位置", v.len()),
                            None => println!("點擊音：關"),
                        }
                        a.clicks_at = want;
                    }
                }
                let (now, events, stopped) = {
                    let a = audio.borrow();
                    let Some(t) = a.transport.as_ref() else {
                        return;
                    };
                    (t.now_ns(), t.take_events(), t.take_stopped())
                };
                let (sel, at_end) = {
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else {
                        return;
                    };
                    (s.selection(), s.tap().is_some_and(|t| t.at_end))
                };
                if events
                    .iter()
                    .any(|e| e.kind == karastella_audio::events::EventKind::Wrapped)
                {
                    println!("繞回");
                    tap.borrow_mut().wrapped(now, None, sel);
                }
                if let Some(r) = stopped {
                    // 外部停止（裝置拔除、串流錯誤、系統中斷；tap-flow §1.2）：寫明原因，改用系統預設的裝置重開、暫停在原位
                    // （Qt 版 transport.py 的 _external_stop）
                    tap.borrow_mut().playing_changed(false, now);
                    let reopened = {
                        let mut a = audio.borrow_mut();
                        match a.transport.as_ref().map(studio_audio::Transport::reopen) {
                            Some(Ok(t)) => {
                                dress(&t);
                                a.transport = Some(t);
                                a.was_playing = false;
                                a.epoch += 1;
                                Ok(())
                            }
                            Some(Err(e)) => Err(e),
                            None => Ok(()),
                        }
                    };
                    match &reopened {
                        Ok(()) => {
                            println!("播放已停止：{}；改用系統預設的裝置、停在原位", r.name())
                        }
                        Err(e) => println!("播放已停止：{}；重開不了（{e}）", r.name()),
                    }
                    if let Some(ui) = w.upgrade() {
                        let mut args = std::collections::BTreeMap::new();
                        args.insert(
                            "reason".to_string(),
                            karastella_core::diag::ArgValue::Str(r.name().to_string()),
                        );
                        ui.set_status(
                            crate::codes::code_text("audio.playback_stopped", &args).into(),
                        );
                        crate::logs::studio(|l| {
                            l.event(
                                karastella_core::diag::Severity::Warning,
                                "audio.playback_stopped",
                                r.name(),
                                &[("reason", r.name())],
                            );
                        });
                    }
                }
                let act = tap.borrow_mut().tick(now, sel, at_end);
                if let Some(studio_tap::Action::MoveAfter(ms)) = act {
                    let moved = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .is_some_and(|s| s.tap_after(ms.round() as i64).is_ok());
                    if moved {
                        rr();
                        rtl();
                        // 狀態列跟著寫新的那一站：留著上一站的「將覆寫」會讓你蓋錯地方
                        let hint = doc.borrow().session.as_ref().map(crate::tapping::hint_of);
                        if let (Some(ui), Some(hint)) = (w.upgrade(), hint) {
                            ui.set_status(hint.into());
                        }
                    }
                }
            },
        );
    }
    // 文件的時間改了：預覽開著就照新的時間重建（打點中預覽跟著，studio-ui §1.8）
    let preview_doc = {
        let (doc, pv, layer, audio) = (doc.clone(), preview.clone(), layer.clone(), audio.clone());
        Rc::new(move || {
            let p = pv.borrow();
            let Some(p) = p.as_ref() else { return };
            let d = doc.borrow();
            let Some(s) = d.session.as_ref() else { return };
            let dur = audio
                .borrow()
                .transport
                .as_ref()
                .map(|t| t.duration_ms as i64);
            p.set_session(s, dur, layer.get());
        })
    };
    // 蓋章：按下的那一刻問播放器「這一下聽到的是哪一刻」（扣延遲校正），交給核心
    let stamp_any = {
        let (w, doc, audio, tap, rr, pd) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
        );
        let problems = problems.clone();
        // split：Shift＋打點鍵＝邊打點邊切（照全假名打點時切讀音的第一拍再蓋）；
        // pad：手把按下的時刻、手把的校正量比鍵盤多多少（毫秒）
        Rc::new(move |split: bool, pad: Option<(std::time::Instant, f64)>| {
            let Some(ui) = w.upgrade() else { return };
            let heard = audio.borrow().transport.as_ref().and_then(|t| {
                let tp = tap.borrow();
                let extra = pad.map_or(0, |p| (p.1 * 1e6).round() as i64);
                t.heard_at(pad.map(|p| p.0), tp.calib_ns + extra, tp.live_until())
            });
            let msg = match heard {
                Some((ms, live)) => {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    let (m, st) = crate::tapping::stamp_with(s, ms.round() as i64, live, split);
                    if let Some(st) = st {
                        // 比前一站早、同值：那個單位馬上標出來；重蓋成正常的就拿掉
                        let late = st.order != karastella_core::edit::session::Order::Ok;
                        let tip = if late {
                            Some(crate::tc("Tapping", "", "⚠ 比前一個時間早（或同值）。"))
                        } else {
                            st.reading_out
                                .then(|| crate::tc("Tapping", "", crate::tapping::READING_OUT))
                        };
                        studio_table::mark_stamp(s, &mut problems.borrow_mut(), st.at, tip);
                    }
                    tap.borrow_mut().stamped(s.selection(), ms);
                    m
                }
                None => crate::tc("TapTablet", "", "尚未開始播放，此次未蓋章"),
            };
            println!("打點：{msg}");
            rr();
            pd();
            ui.set_status(msg.into());
        })
    };
    let stamp = {
        let s = stamp_any.clone();
        Rc::new(move |split: bool| s(split, None))
    };
    // 游標、對象（核心的 tap_move、tap_set_target）
    let tap_do = {
        let (w, doc, rr) = (ui.as_weak(), doc.clone(), refresh_rows.clone());
        let tp = tap.clone();
        Rc::new(
            move |f: &dyn Fn(&mut karastella_core::edit::session::Session) -> Option<String>| {
                let Some(ui) = w.upgrade() else { return };
                let msg = {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    let msg = f(s);
                    if let Some(t) = s.tap() {
                        tp.borrow_mut().target = t.target;
                    }
                    msg
                };
                tp.borrow_mut().cursor_moved();
                rr();
                if let Some(m) = msg {
                    ui.set_status(m.into());
                }
            },
        )
    };
    // 選取換了之後：選到的那一列標出來、捲到看得到；行號旁有記號的行，說明寫在狀態列（Qt 版是游標停在圖示上的提示；
    // `again`＝同一列也再說一次）
    let show_selected = {
        let (w, doc, follow, layer) = (ui.as_weak(), doc.clone(), follow.clone(), layer.clone());
        let problems = problems.clone();
        Rc::new(move |again: bool| {
            let Some(ui) = w.upgrade() else { return };
            let d = doc.borrow();
            let Some(s) = d.session.as_ref() else { return };
            let Some((t, l)) = s.selection().line else {
                return;
            };
            let Some(row) = s.row_of(t, l) else { return };
            let mut f = follow.borrow_mut();
            if again || f.told != Some(row) {
                // 即時驗證的問題（工具提示只有滑鼠看得到）、行號旁的記號
                let mut tips: Vec<String> = problems
                    .borrow()
                    .get(&(t, l))
                    .map(|p| studio_table::problem_tip(p).replace('\n', " "))
                    .into_iter()
                    .collect();
                tips.extend(studio_table::mark_tip(s, &seg_info(layer.get(), s), t, l));
                if !tips.is_empty() {
                    ui.set_status(tips.join(" ").into());
                }
            }
            (f.selected, f.told) = (Some(row), Some(row));
            ui.global::<StudioTable>()
                .set_selected_row(i32::try_from(row).unwrap_or(-1));
            if let Some(p) = f.places.get(row) {
                ui.invoke_show_row(p.top, p.height);
            }
        })
    };
    // 影響預覽沒有套用就關了、或重新試算過：標出來的列對回現在的選取
    crate::studio_impact::set_resync(refresh_rows.clone());
    // 跳到一站（點選、尋找、移至、驗證、影響預覽；Qt 版 editing.on_click，不進復原歷史）：藏起來的軌先顯示；打點模式中移
    // 打點游標（停在哪一站照核心的規則，翻譯、羅馬字列不動），平常是選取
    let go_to = {
        let (doc, tap, tap_do, shown, rr, rtl) = (
            doc.clone(),
            tap.clone(),
            tap_do.clone(),
            show_selected.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move |sel: karastella_core::edit::selection::Selection| {
            if let Some(s) = doc.borrow_mut().session.as_mut()
                && let Some((t, l)) = sel.line
                && s.row_of(t, l).is_none()
                && s.hidden_tracks().contains(&t)
            {
                let _ = s.set_track_hidden(t, false);
            }
            if tap.borrow().active() {
                tap_do(&move |s| {
                    Some(match s.tap_click(sel) {
                        Ok(_) => crate::tapping::hint_of(s),
                        Err(e) => crate::tapping::refusal_text(&e),
                    })
                });
            } else {
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    s.select(sel);
                }
                rr();
                shown(true);
            }
            rtl();
        })
    };
    let late: GoTo = go_to.clone();
    *go_export.borrow_mut() = Some(late);
    // 選到第幾列（行頭）；讀音列選到它那一行
    let select_row = {
        let (follow, go) = (follow.clone(), go_to.clone());
        Rc::new(move |row: usize| {
            use karastella_core::edit::selection::{Selection, Station};
            let place = follow.borrow().places.get(row).copied();
            if let Some(p) = place {
                go(Selection::at(p.track, p.line, Station::Head));
            }
        })
    };
    // 上一個／下一個單位、上一行／下一行（方向鍵與選單）：打點模式中移打點游標；平常移選取，停在哪一列照核心
    // （↑／↓ 只停主歌詞列與同時歌詞列，單位照原本的序號）
    let move_by = {
        let (doc, tap, tap_do, shown, rr, rtl) = (
            doc.clone(),
            tap.clone(),
            tap_do.clone(),
            show_selected.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move |dir: karastella_core::edit::session::Move| {
            use karastella_core::edit::session::{Move, TapMove};
            if tap.borrow().active() {
                let to = match dir {
                    Move::Left => TapMove::Prev,
                    Move::Right => TapMove::Next,
                    Move::Up => TapMove::PrevLine,
                    Move::Down => TapMove::NextLine,
                };
                tap_do(&move |s| {
                    Some(match s.tap_move(to) {
                        Ok(_) => crate::tapping::hint_of(s),
                        Err(e) => crate::tapping::refusal_text(&e),
                    })
                });
            } else {
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    s.move_selection(dir);
                }
                rr();
                shown(false);
            }
            rtl();
        })
    };
    {
        use karastella_core::edit::session::Move;
        let mv = move_by.clone();
        ui.global::<StudioTable>().on_move_selection(move |step| {
            mv(if step < 0 { Move::Up } else { Move::Down });
        });
    }
    // 延伸選取（Shift＋方向鍵、Home、End、PgUp、PgDown，Ctrl+Shift＋Home、End）：錨點不動，只在同一條軌裡
    let extend_by = {
        let (w, doc, shown, rr, rtl) = (
            ui.as_weak(),
            doc.clone(),
            show_selected.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move |id: &str| {
            let Some(ui) = w.upgrade() else { return };
            // 一頁＝看得到的列數減一（PV-35）
            let rows = ui.get_table_view_h()
                / studio_table::row_height(karastella_core::edit::groups::RowKind::Main);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let page = (rows.max(2.0) as usize) - 1;
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                studio_table::extend(s, id, page);
            }
            rr();
            shown(false);
            rtl();
        })
    };
    // 倒退／前進（，．；選單、傳輸列也是）：步距照按下時的修飾鍵與選項；只動播放頭，打點游標不動（PV-2、PV-142）
    let step_play = {
        let (audio, pc, layer) = (audio.clone(), play_cmd.clone(), layer.clone());
        Rc::new(move |back: bool, shift: bool, ctrl: bool, alt: bool| {
            let pos = audio.borrow().transport.as_ref().map(|t| t.position().0);
            let d = studio_audio::seek_step(layer.get(), shift, ctrl, alt);
            pc(
                "skip",
                (pos.unwrap_or(0.0) + if back { -d } else { d }).max(0.0),
            );
        })
    };
    // 時間軸上點一下方塊：跳到那一站，歌詞表跟著選到那一列
    {
        let (tl, tap_on, go) = (timeline.clone(), tap.clone(), go_to.clone());
        ui.global::<StudioTimeline>().on_block_clicked(move |i| {
            use karastella_core::edit::selection::{Selection, Station};
            let hit = usize::try_from(i).ok().and_then(|i| {
                let g = tl.borrow();
                Some((*g.hits.get(i)?, g.kana.get(i).copied().flatten()))
            });
            let Some(((t, l, unit), kana)) = hit else {
                return;
            };
            let st = match kana {
                Some(k) if !tap_on.borrow().active() => Station::Kana(k),
                _ => unit.map_or(Station::Head, Station::Unit),
            };
            go(Selection::at(t, l, st));
        });
    }
    // 每次點單位之前的選取：(這一次點之前, 上一次點之前)。「點一下、停一下」看這一次點之前是不是同一站；
    // 打點中連按兩下要把打點游標放回第一下之前（Slint 的第二下也會送按下，所以要往前多記一次）
    type PreClick = Option<karastella_core::edit::selection::Selection>;
    let pre_click: Rc<RefCell<(PreClick, PreClick)>> = Rc::default();
    // 歌詞表點一個單位：打點模式中移打點游標；平常選到那個單位（框起來）。點一列（行頭）也重畫，舊的框拿掉
    {
        let pc = pre_click.clone();
        let doc_seg = doc.clone();
        // 按著 Ctrl 按下的那一站：接著拖曳是加一段（點一般的地方就清掉）
        let ctrl_from: Rc<std::cell::Cell<Option<karastella_core::edit::selection::Selection>>> =
            Rc::default();
        let (pick_doc, pick_places) = (doc.clone(), follow.clone());
        let (tap_on, go, shown, doc, rr, rtl) = (
            tap.clone(),
            go_to.clone(),
            show_selected.clone(),
            doc.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        let places = follow.clone();
        let (cf, slow) = (ctrl_from.clone(), slow_click.clone());
        ui.global::<StudioTable>()
            .on_unit_clicked(move |row, k, shift| {
                use karastella_core::edit::selection::Selection;
                // 又按下了：上一下的「停一下」不算（觸控的 unit-pressed 抬起才叫，接著按住不放時計時會在中途到）
                slow.stop();
                cf.set(None);
                let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                    return;
                };
                let Some(p) = places.borrow().places.get(row).copied() else {
                    return;
                };
                if !shift {
                    let before = doc.borrow().session.as_ref().map(|s| s.selection());
                    let mut h = pc.borrow_mut();
                    *h = (before, h.0);
                }
                // 最後一個單位的下一格是行尾
                let Some(st) = doc
                    .borrow()
                    .session
                    .as_ref()
                    .map(|s| studio_table::station_of_cell(s, row, k))
                else {
                    return;
                };
                let sel = Selection::at(p.track, p.line, st);
                if shift && !tap_on.borrow().active() {
                    // Shift＋點：從錨點延伸到這個單位（範圍只在同一條軌裡）
                    if let Some(s) = doc.borrow_mut().session.as_mut() {
                        s.select_to(sel);
                    }
                    rr();
                    shown(false);
                    rtl();
                } else {
                    // 打點模式中 Shift＋點照一般的點選（移動游標）
                    go(sel);
                }
            });
        // 點單位上面的讀音：選到那一段（Qt 版 readingClicked）
        {
            let (doc, places) = (doc_seg.clone(), follow.clone());
            ui.global::<StudioTable>().on_reading_tip(move |row, k| {
                let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                    return slint::SharedString::default();
                };
                let place = places.borrow().places.get(row).copied();
                let d = doc.borrow();
                match (place, d.session.as_ref()) {
                    (Some(p), Some(s)) => studio_table::reading_tip(s, p.track, p.line, k).into(),
                    _ => slint::SharedString::default(),
                }
            });
        }
        {
            let (doc, places, go) = (doc_seg.clone(), follow.clone(), go_to.clone());
            let (tap_on, w) = (tap.clone(), ui.as_weak());
            ui.global::<StudioTable>()
                .on_ruby_clicked(move |row, k, at| {
                    use karastella_core::edit::selection::{Selection, Station};
                    let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                        return;
                    };
                    let Some(p) = places.borrow().places.get(row).copied() else {
                        return;
                    };
                    if tap_on.borrow().active() {
                        // 打點中照點那個單位（打點游標的規則不變）
                        go(Selection::at(p.track, p.line, Station::Unit(k)));
                        return;
                    }
                    let st = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| studio_table::ruby_station(s, p.track, p.line, k, at))
                        .unwrap_or(Station::Unit(k));
                    go(Selection::at(p.track, p.line, st));
                    // 選到的是哪一段讀音、它的時間
                    let Station::Kana(n) = st else { return };
                    let text = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| s.kana_stations(p.track, p.line)?.0.into_iter().nth(n))
                        .map(|(_, text, time, _)| {
                            let time =
                                time.map_or_else(|| "—".to_string(), studio_table::time_text);
                            crate::tf("Editing", "讀音「{0}」：{1}", &[&text, &time])
                        });
                    if let (Some(ui), Some(text)) = (w.upgrade(), text) {
                        ui.set_status(text.into());
                    }
                });
        }
        let (sr, cf) = (select_row.clone(), ctrl_from.clone());
        ui.global::<StudioTable>().on_row_clicked(move |i| {
            cf.set(None);
            if let Ok(i) = usize::try_from(i) {
                sr(i);
            }
        });
        // Shift＋點行號、行頭：從錨點延伸到那一行（只在同一條軌裡，照核心）；打點模式中照一般的點選
        {
            let (tap_on, sr, shown, doc, places) = (
                tap.clone(),
                select_row.clone(),
                show_selected.clone(),
                doc_seg.clone(),
                follow.clone(),
            );
            let (rr, rtl) = (refresh_rows.clone(), refresh_timeline.clone());
            let cf = ctrl_from.clone();
            ui.global::<StudioTable>().on_row_shift_clicked(move |i| {
                use karastella_core::edit::selection::{Selection, Station};
                cf.set(None);
                let Ok(i) = usize::try_from(i) else { return };
                if tap_on.borrow().active() {
                    sr(i);
                    return;
                }
                let Some(p) = places.borrow().places.get(i).copied() else {
                    return;
                };
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    s.select_to(Selection::at(p.track, p.line, Station::Head));
                }
                rr();
                shown(false);
                rtl();
            });
        }
        // 按住滑鼠拖曳（studio-ui §1.9；Qt 版 lyrics_table 的 stationDragged）：從按下的那一站延伸到拖到的那一格，只選起點那條軌；
        // 打點模式中不選
        {
            let (w, doc, places) = (ui.as_weak(), doc_seg.clone(), follow.clone());
            let (tap_on, rr, rtl) = (tap.clone(), refresh_rows.clone(), refresh_timeline.clone());
            let cf = ctrl_from.clone();
            ui.global::<StudioTable>().on_drag_over(move |row, k| {
                use karastella_core::edit::selection::Selection;
                let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                    return;
                };
                let Some(p) = places.borrow().places.get(row).copied() else {
                    return;
                };
                if tap_on.borrow().active() {
                    return;
                }
                {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    if s.selection().line.is_none_or(|(t, _)| t != p.track) {
                        return;
                    }
                    let to =
                        Selection::at(p.track, p.line, studio_table::station_of_cell(s, row, k));
                    if let Some(from) = cf.get() {
                        // Ctrl＋拖曳＝加一段（起點在已選的段裡也一樣）
                        s.drag_segment(from, to, false);
                    } else {
                        if s.selection() == to {
                            return;
                        }
                        s.select_to(to);
                    }
                }
                places.borrow_mut().selected = Some(row);
                if let Some(ui) = w.upgrade() {
                    ui.global::<StudioTable>()
                        .set_selected_row(i32::try_from(row).unwrap_or(-1));
                }
                rr();
                rtl();
            });
        }
        // Ctrl＋點選（多段選取；Qt 版 multisel.add_segment）：加一段或取消點到的那一段。
        // 打點模式中不能多選（游標就是選取）：照一般的點選
        let add_seg = {
            let (w, doc, follow, places) = (ui.as_weak(), doc_seg, follow.clone(), follow.clone());
            let (tap_on, rr, rtl) = (tap.clone(), refresh_rows.clone(), refresh_timeline.clone());
            let cf = ctrl_from.clone();
            // `toggle`：點在已選的段裡＝取消那一段（Ctrl＋點）；手指「再加一段」一律是加
            Rc::new(move |row: i32, unit: Option<i32>, toggle: bool| {
                use karastella_core::edit::selection::{Selection, Station};
                let Some(ui) = w.upgrade() else { return };
                if tap_on.borrow().active() {
                    match unit {
                        Some(k) => ui
                            .global::<StudioTable>()
                            .invoke_unit_clicked(row, k, false),
                        None => ui.global::<StudioTable>().invoke_row_clicked(row),
                    }
                    return;
                }
                let Some(p) = usize::try_from(row)
                    .ok()
                    .and_then(|r| places.borrow().places.get(r).copied())
                else {
                    return;
                };
                let shown = {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    let cell = unit.and_then(|k| usize::try_from(k).ok());
                    let st = match (cell, usize::try_from(row)) {
                        (Some(k), Ok(r)) => studio_table::station_of_cell(s, r, k),
                        _ => Station::Head,
                    };
                    let at = Selection::at(p.track, p.line, st);
                    if toggle {
                        s.add_segment(at);
                    } else {
                        s.drag_segment(at, at, true);
                    }
                    cf.set(Some(at));
                    s.selection().line.and_then(|(t, l)| s.row_of(t, l))
                };
                follow.borrow_mut().selected = shown;
                ui.global::<StudioTable>()
                    .set_selected_row(shown.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1));
                rr();
                rtl();
            })
        };
        let a1 = add_seg.clone();
        ui.global::<StudioTable>()
            .on_unit_ctrl_clicked(move |row, k| a1(row, Some(k), true));
        // 用手指選一段（tablet-adaptation §4）：點終點＝Shift＋點、「再加一段」的起點＝Ctrl＋點，和滑鼠同一套規則
        {
            let g = ui.global::<StudioTable>();
            let t = |s: &str| slint::SharedString::from(crate::tc("Table", "", s));
            g.set_pick_labels(slint::ModelRc::new(slint::VecModel::from(vec![
                t("再加一段"),
                t("取消"),
            ])));
            let w = ui.as_weak();
            g.on_pick_start(move || {
                if let Some(ui) = w.upgrade() {
                    ui.global::<StudioTable>().set_pick(1);
                }
            });
            let w = ui.as_weak();
            g.on_pick_more(move || {
                if let Some(ui) = w.upgrade() {
                    ui.global::<StudioTable>().set_pick(3);
                }
            });
            let (w, doc, rr, rtl) = (
                ui.as_weak(),
                pick_doc.clone(),
                refresh_rows.clone(),
                refresh_timeline.clone(),
            );
            g.on_pick_cancel(move || {
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    let mut at = s.selection();
                    at.anchor = None;
                    s.clear_segments();
                    s.select(at);
                }
                if let Some(ui) = w.upgrade() {
                    ui.global::<StudioTable>().set_pick(0);
                }
                rr();
                rtl();
            });
            let (w, places, doc) = (ui.as_weak(), pick_places, pick_doc);
            let a2 = add_seg.clone();
            g.on_pick_tap(move |row, k| {
                let Some(ui) = w.upgrade() else { return };
                let g = ui.global::<StudioTable>();
                let pick = g.get_pick();
                // 範圍、再加的一段都只在同一條軌裡：點到別的軌就說明、繼續等（不清掉已經選好的）
                if matches!(pick, 1 | 3) {
                    let track = usize::try_from(row)
                        .ok()
                        .and_then(|r| places.borrow().places.get(r).map(|p| p.track));
                    let same = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| s.selection().line)
                        .is_some_and(|(t, _)| Some(t) == track);
                    if !same {
                        ui.set_status(crate::tc("Table", "", "請點同一條軌的行。").into());
                        return;
                    }
                }
                match pick {
                    1 => {
                        if k < 0 {
                            g.invoke_row_shift_clicked(row);
                        } else {
                            g.invoke_unit_clicked(row, k, true);
                        }
                        g.set_pick(2);
                    }
                    3 => {
                        a2(row, (k >= 0).then_some(k), false);
                        g.set_pick(1);
                    }
                    _ => {
                        // 選好之後點別的地方＝平常的點選
                        g.set_pick(0);
                        if k < 0 {
                            g.invoke_row_clicked(row);
                        } else {
                            g.invoke_unit_clicked(row, k, false);
                        }
                    }
                }
            });
        }
        ui.global::<StudioTable>()
            .on_row_ctrl_clicked(move |row| add_seg(row, None, true));
    }
    // 時間軸的列名欄與縮放列的字；縮放列的按鈕照選單的指令走
    {
        let g = ui.global::<StudioTimeline>();
        let tt = |x: &str| crate::tc("Timeline", "", x);
        let ss = |v: Vec<String>| {
            slint::ModelRc::new(slint::VecModel::from(
                v.into_iter()
                    .map(slint::SharedString::from)
                    .collect::<Vec<_>>(),
            ))
        };
        g.set_wave_name(tt("波形").into());
        g.set_zoom_texts(ss(vec![tt("整首"), tt("選取")]));
        g.set_follow_items(ss(FOLLOW.iter().map(|(_, n)| tt(n)).collect()));
        g.set_follow_ids(ss(FOLLOW.iter().map(|(id, _)| (*id).to_string()).collect()));
        let w = ui.as_weak();
        g.on_command(move |id| {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, &id);
            }
        });
    }
    // 現在不能改文件：打點中，或原始碼模式中（切回來時整份照原始碼換上，這裡改的會被蓋掉）。指令已經整批停用；
    // 不經過指令的地方（面板、驗證清單的快速修正）靠各模組問這個
    let locked: Rc<dyn Fn() -> bool> = {
        let (tap, w) = (tap.clone(), ui.as_weak());
        Rc::new(move || tap.borrow().active() || in_source(&w))
    };
    // 右鍵選單（studio-ui §3.2；主視窗第 6 塊）：照左鍵同一條路先選到那一格（Qt 版也是先選再開選單），
    // 再照那一列的記號設條件（studio_context.rs 的 Cond 序號），回實際要顯示的區
    {
        let (w, doc, audio, places, tl) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            follow.clone(),
            timeline.clone(),
        );
        let ltap = tap.clone();
        let (lk, cst) = (locked.clone(), cmds_cell.clone());
        let cxm = ctx_ms.clone();
        let s17_panel = pairpanel_late.clone();
        let ftidy = tidy_late.clone();
        let vctx = validation_late.clone();
        let (s14f, s14m) = (s14_fixes.clone(), s14_moves.clone());
        // S14 的「複製」與「快速修正 ▸」（只在右鍵出現的動作與程式填的子選單）
        {
            let v1 = validation_late.clone();
            ui.global::<StudioContext>().on_local(move |id| {
                if let Some(v) = v1.borrow().clone()
                    && id.as_str() == "validation.copy"
                {
                    v.copy();
                }
            });
            let (v2, fx, rl) = (
                validation_late.clone(),
                s14_fixes.clone(),
                reading_late.clone(),
            );
            ui.global::<StudioContext>().on_local_item(move |id, i| {
                let fix = usize::try_from(i)
                    .ok()
                    .and_then(|i| fx.borrow().get(i).cloned());
                if let (Some(v), Some(fix)) = (v2.borrow().clone(), fix)
                    && id.as_str() == "validation.quickFix"
                    && v.run_fix(&fix)
                    && fix == crate::studio_validation::Fix::ClearUnitReadingTimes
                    && let Some(r) = rl.borrow().clone()
                {
                    r.run(crate::studio_validation::CLEAR_UNIT_READING_TIMES);
                }
            });
            let (v3, mv, tl) = (
                validation_late.clone(),
                s14_moves.clone(),
                tracks_late.clone(),
            );
            ui.global::<StudioContext>()
                .on_local_sub_item(move |id, i| {
                    let target = usize::try_from(i)
                        .ok()
                        .and_then(|i| mv.borrow().get(i).copied());
                    let (Some(v), Some(t), Some(target)) =
                        (v3.borrow().clone(), tl.borrow().clone(), target)
                    else {
                        return;
                    };
                    if id.as_str() != "validation.quickFix" {
                        return;
                    }
                    v.run_fix(&crate::studio_validation::Fix::MoveToTrack);
                    println!("快速修正：移到軌 第 {i} 項");
                    match target {
                        Some(track) => t.move_to(track),
                        None => t.open_move_new(),
                    }
                });
        }
        {
            let (w, doc, places) = (ui.as_weak(), doc.clone(), follow.clone());
            ui.global::<StudioContext>().on_key_target(move || {
                use karastella_core::edit::selection::Station;
                use slint::Model;
                let none = crate::StudioCtxAt::default();
                let Some(ui) = w.upgrade() else { return none };
                let Some(sel) = doc.borrow().session.as_ref().map(|s| s.selection()) else {
                    return none;
                };
                let Some((t, l)) = sel.line else { return none };
                let pl = places.borrow();
                let Some((row, p)) = pl
                    .places
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.track == t && p.line == l && !p.reading)
                else {
                    return none;
                };
                let kind = ui
                    .global::<StudioTable>()
                    .get_rows()
                    .row_data(row)
                    .map(|r| r.kind);
                let (area, unit) = match (kind, sel.station) {
                    (Some(0), Station::Unit(k)) => ("S2", k),
                    (Some(2), Station::Unit(k)) => ("S23", k),
                    (Some(2), _) => ("S23", usize::MAX),
                    (Some(3), _) => ("S5", usize::MAX),
                    _ => ("S1", usize::MAX),
                };
                crate::StudioCtxAt {
                    area: area.into(),
                    row: i32::try_from(row).unwrap_or(-1),
                    unit: i32::try_from(unit).unwrap_or(-1),
                    mid: p.top + p.height / 2.0,
                }
            });
        }
        ui.global::<StudioContext>()
            .on_label(|t| crate::menu_label(&t).into());
        // 時間軸的鍵盤右鍵：選到的那一塊（focus）整塊所在的列看得到、方塊有一部分在時間區裡才算
        let kw = w.clone();
        ui.global::<StudioTimeline>()
            .on_key_block(move |ly, h, width| {
                use slint::Model;
                let Some(ui) = kw.upgrade() else { return -1 };
                let blocks = ui.global::<StudioTimeline>().get_blocks();
                blocks
                    .iter()
                    .position(|b| {
                        let y = 88.0 + b.row as f32 * 26.0 + ly;
                        b.focus && y >= 88.0 && y + 26.0 <= h && b.x + b.w > 0.0 && b.x < width
                    })
                    .and_then(|i| i32::try_from(i).ok())
                    .unwrap_or(-1)
            });
        let slow = slow_click.clone();
        ui.global::<StudioContext>()
            .on_prepare(move |area, a, b, x| {
                use slint::Model;
                // 開右鍵選單就不接著開改字框（開在選單底下的拿不到焦點、關不掉）
                slow.stop();
                let Some(ui) = w.upgrade() else {
                    return slint::SharedString::new();
                };
                let mut cond = [false; 16];
                cond[0] = true;
                let area = area.to_string();
                // 按在目前的範圍裡（同一條軌、範圍裡的行；按在單位上時還要在那一行的單位範圍裡）：給多選的那一份（S3），不重選
                let in_range = matches!(area.as_str(), "S1" | "S2" | "S5" | "S23")
                    && usize::try_from(a).ok().is_some_and(|row| {
                        let Some(p) = places.borrow().places.get(row).copied() else {
                            return false;
                        };
                        doc.borrow()
                            .session
                            .as_ref()
                            .and_then(|s| s.range_lines())
                            .is_some_and(|(t, ls)| {
                                t == p.track
                                    && !p.reading
                                    && ls.iter().any(|(l, u)| {
                                        *l == p.line
                                            && (b < 0
                                                || u.is_some_and(|(lo, hi)| {
                                                    usize::try_from(b)
                                                        .is_ok_and(|k| lo <= k && k <= hi)
                                                }))
                                    })
                            })
                    });
                let shown = match area.as_str() {
                    _ if in_range => "S3".to_string(),
                    "S1" | "S4" | "S23" if b < 0 => {
                        ui.global::<StudioTable>().invoke_row_clicked(a);
                        area.clone()
                    }
                    "S5" if b < 0 => {
                        ui.global::<StudioTable>().invoke_row_clicked(a);
                        area.clone()
                    }
                    "S1" | "S2" | "S5" | "S23" => {
                        ui.global::<StudioTable>().invoke_unit_clicked(a, b, false);
                        area.clone()
                    }
                    // 方塊在選取範圍裡：給範圍的那一份（S10），不改選取（Qt 版 _in_range_at）
                    "S9" => {
                        let hit = usize::try_from(a)
                            .ok()
                            .and_then(|i| tl.borrow().hits.get(i).copied());
                        let ranged = hit.is_some_and(|(t, l, unit)| {
                            doc.borrow()
                                .session
                                .as_ref()
                                .and_then(|s| s.range_lines())
                                .is_some_and(|(rt, ls)| {
                                    rt == t
                                        && ls.iter().any(|(id, units)| {
                                            *id == l
                                                && match (unit, units) {
                                                    (Some(k), Some((lo, hi))) => {
                                                        *lo <= k && k <= *hi
                                                    }
                                                    _ => true,
                                                }
                                        })
                                })
                        });
                        if ranged {
                            "S10".to_string()
                        } else {
                            ui.global::<StudioTimeline>().invoke_block_clicked(a);
                            area.clone()
                        }
                    }
                    // 時間尺與波形：按的時間在選取範圍裡時給範圍的那一份（S10；範圍的開頭沒有時間時不算）；
                    // 按在 A-B 循環區裡＝S11（Qt 版 context_menu 的 in_loop）
                    "S8" => {
                        let t_ms = {
                            let v = tl.borrow().view;
                            v.start_ms + f64::from(x) * v.mpp
                        };
                        cxm.set(t_ms.max(0.0));
                        let dur = audio
                            .borrow()
                            .transport
                            .as_ref()
                            .map(|t| t.duration_ms as i64);
                        let ranged = doc.borrow().session.as_ref().is_some_and(|s| {
                            s.range_lines().is_some()
                                && s.selection_span(dur).is_ok_and(|(from, to)| {
                                    from as f64 <= t_ms && t_ms <= to.unwrap_or(from) as f64
                                })
                        });
                        let in_loop = ltap.borrow().loop_line.is_some_and(|l| {
                            l.a_ms as f64 <= t_ms && t_ms <= l.b_ms as f64
                        });
                        if ranged {
                            "S10".to_string()
                        } else if in_loop {
                            "S11".to_string()
                        } else {
                            "S8".to_string()
                        }
                    }
                    // 列名、列內空白處：「從這裡播放」照按的那一點（列名＝畫面左緣的時間）
                    "S24" => {
                        let v = tl.borrow().view;
                        cxm.set((v.start_ms + f64::from(x) * v.mpp).max(0.0));
                        area.clone()
                    }
                    _ => area.clone(),
                };
                // 那一列的記號：2＝假名對不上（Cond::KanaMisaligned）、1＝比切分規則粗（Cond::SegDiffers）
                if a >= 0
                    && matches!(shown.as_str(), "S1" | "S2" | "S23")
                    && let Some(r) = ui
                        .global::<StudioTable>()
                        .get_rows()
                        .row_data(usize::try_from(a).unwrap_or(usize::MAX))
                {
                    cond[1] = r.mark == 2;
                    cond[2] = r.mark == 1;
                }
                // 停留字元補完 ▸（Cond::Fillable）：選到的單位後面接著能補的停留字元（先選到那一格才算；Qt 版 tidy.fillable_here）
                if matches!(shown.as_str(), "S2" | "S9") {
                    let t = ftidy.borrow().clone();
                    cond[3] = t.is_some_and(|t| t.fillable_here() > 0);
                }
                // 狀態列：按的欄位（1＝工作目錄 Cond::FieldWorkdir、2＝輸出裝置 Cond::FieldDevice、3＝診斷計數 Cond::FieldDiagnostics）
                if shown == "S22" {
                    cond[10] = a == 1;
                    cond[11] = a == 2;
                    cond[12] = a == 3;
                }
                // 時間軸的列名：同時歌詞列 Cond::LaneSimultaneous、翻譯與羅馬字列 Cond::LaneTranslation。
                // 「軌 ▸」（Cond::LaneTrack）：先選到那條軌上、畫面左緣那個時間附近的行（studio_timeline::line_near；
                // 和歌詞表點那一列同一條路），軌的指令才作用在那條軌；軌是空的時不出現
                if shown == "S24"
                    && let Some(Some((role, track))) = usize::try_from(a)
                        .ok()
                        .and_then(|i| tl.borrow().lanes.get(i).copied())
                {
                    use karastella_core::ir::TrackRole;
                    cond[5] = role == TrackRole::Simultaneous;
                    cond[6] = matches!(role, TrackRole::Translation | TrackRole::Romanization);
                    if cond[5] || cond[6] {
                        let t_ms = cxm.get();
                        let line = doc.borrow().session.as_ref().and_then(|s| {
                            crate::studio_timeline::line_near(s, track, t_ms)
                        });
                        let row = line.and_then(|l| {
                            places
                                .borrow()
                                .places
                                .iter()
                                .position(|p| p.track == track && p.line == l && !p.reading)
                        });
                        if std::env::var_os("KARASTELLA_CTX_TRACE").is_some() {
                            println!(
                                "測試：S24 軌 {track:?} 時間 {t_ms} 行 {line:?} 列 {row:?}（表 {} 列）",
                                places.borrow().places.len()
                            );
                        }
                        if let Some(row) = row {
                            ui.global::<StudioTable>()
                                .invoke_row_clicked(i32::try_from(row).unwrap_or(-1));
                            cond[7] = true;
                        }
                    }
                }
                // 驗證項目（S14）：選到那一項；快速修正 ▸ 的內容（照診斷代碼的那個指令）、不再顯示、略過照那一項
                // 快速修正 ▸ 照 Qt 版 build_context_menu：照診斷代碼的指令、清除此字讀音的時間、移到軌 ▸（同時歌詞的建議）、依慣例辨識
                let mut local: Vec<crate::DynItem> = Vec::new();
                let mut sub: Vec<crate::DynItem> = Vec::new();
                s14f.borrow_mut().clear();
                s14m.borrow_mut().clear();
                if shown == "S14"
                    && let (Some(v), Ok(row)) = (vctx.borrow().clone(), usize::try_from(a))
                {
                    use crate::studio_validation::Fix;
                    let item = |title: String, enabled: bool| crate::DynItem {
                        title: title.into(),
                        enabled,
                        checkable: false,
                        checked: false,
                    };
                    let (list, dont, skip) = v.context_at(row);
                    // 和選單列同一個狀態：停用的指令在這裡也是灰的；不是指令的那兩種照「現在能不能改文件」
                    let editable = !lk();
                    let on = |id: &str| cst.borrow().as_ref().is_none_or(|c| c.is_enabled(id));
                    for f in &list {
                        match f {
                            Fix::Command(id) => {
                                let text = crate::studio_menus::text_of(id).unwrap_or(id);
                                local.push(item(crate::menu_label(&crate::tc("Menu", id, text)), on(id)));
                                s14f.borrow_mut().push(f.clone());
                            }
                            Fix::ClearUnitReadingTimes => {
                                local.push(item(
                                    crate::menu_label(&crate::tc("Validation", "", "清除此字讀音的時間(&R)")),
                                    editable,
                                ));
                                s14f.borrow_mut().push(f.clone());
                            }
                            Fix::MoveToTrack => {
                                // 定位到那一行之後（context_at 已跳過去）能搬去的軌；最後是「新的軌…」
                                let targets = doc.borrow().session.as_ref().map_or_else(Vec::new, |s| {
                                    if s.selection().line.is_some() {
                                        crate::studio_tracks::move_targets(s)
                                    } else {
                                        Vec::new()
                                    }
                                });
                                for (id, name) in targets {
                                    sub.push(item(name, editable));
                                    s14m.borrow_mut().push(Some(id));
                                }
                                let new = "lyric.moveToTrack.new";
                                let text = crate::studio_menus::text_of(new).unwrap_or(new);
                                sub.push(item(crate::menu_label(&crate::tc("Menu", new, text)), editable));
                                s14m.borrow_mut().push(None);
                            }
                        }
                    }
                    cond[13] = !list.is_empty();
                    cond[14] = dont;
                    cond[15] = skip;
                }
                let mtt = "menu.lyric.moveToTrack";
                let mtt_text = crate::studio_menus::text_of(mtt).unwrap_or("移到軌(&O)");
                ui.global::<StudioContext>()
                    .set_local_sub_title(crate::menu_label(&crate::tc("Menu", mtt, mtt_text)).into());
                ui.global::<StudioContext>()
                    .set_local_sub_items(slint::ModelRc::new(slint::VecModel::from(sub)));
                ui.global::<StudioContext>()
                    .set_local_items(slint::ModelRc::new(slint::VecModel::from(local)));
                // 音檔遺失（Cond::AudioMissing：「重新定位音訊…」）
                cond[4] = audio.borrow().missing.is_some();
                // 翻譯分頁的軌（S17）：焦點算在面板，條件照那條軌的種類
                if shown == "S17" {
                    use karastella_core::ir::TrackRole;
                    let track = s17_panel.borrow().as_ref().and_then(|p| p.focus_for_menu());
                    let role = track.and_then(|t| {
                        doc.borrow()
                            .session
                            .as_ref()
                            .and_then(|s| crate::studio_tracks::current_role(s, Some(t)))
                    });
                    cond[8] = role == Some(TrackRole::Simultaneous);
                    cond[9] = matches!(role, Some(TrackRole::Translation | TrackRole::Romanization));
                }
                if std::env::var_os("KARASTELLA_CTX_TRACE").is_some() {
                    println!("測試：右鍵準備 {area} → {shown}");
                }
                ui.global::<StudioContext>()
                    .set_cond(slint::ModelRc::new(slint::VecModel::from(cond.to_vec())));
                shown.into()
            });
    }
    // 時間軸上拉選取範圍（Qt 版 select_band；S10、PV-36）：那條軌在拉過的時間裡碰到的單位，從第一個選到最後一個（不進復原歷史）
    {
        let (w, tl, doc, audio, tap_on, shown, rr, rtl) = (
            ui.as_weak(),
            timeline.clone(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            show_selected.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        ui.global::<StudioTimeline>()
            .on_band(move |x0, x1, row, ctrl| {
                use karastella_core::edit::selection::{Selection, Station};
                let Some(ui) = w.upgrade() else { return };
                if tap_on.borrow().active() {
                    return;
                }
                let (view, reading) = {
                    let t = tl.borrow();
                    (t.view, t.show)
                };
                let (a, b) = (
                    view.ms_of(f64::from(x0)).max(0.0),
                    view.ms_of(f64::from(x1)).max(0.0),
                );
                let dur = audio
                    .borrow()
                    .transport
                    .as_ref()
                    .map(|t| t.duration_ms as i64);
                let row = usize::try_from(row).ok();
                let picked = {
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else { return };
                    studio_timeline::band_select(s, dur, reading, row, a, b)
                };
                let Some(((t0, l0, u0), (t1, l1, u1))) = picked else {
                    ui.set_status(crate::tc("Timeline", "", "這段時間裡沒有單位。").into());
                    return;
                };
                if let Some(s) = doc.borrow_mut().session.as_mut() {
                    let from = Selection::at(t0, l0, Station::Unit(u0));
                    let to = Selection::at(t1, l1, Station::Unit(u1));
                    if ctrl {
                        // Ctrl＋拖曳＝多段選取加一段（放開時才算一次）
                        s.drag_segment(from, to, true);
                    } else {
                        s.select(from);
                        s.select_to(to);
                    }
                }
                rr();
                if !ctrl {
                    shown(false);
                }
                rtl();
            });
    }
    // 時間軸上拖方塊的邊緣（Qt 版 drag_to）：放開時選那一站、改成拖到的時間（一個復原步驟）；拖不到 3 像素不改。
    // 開著「吸附 ▸ 波形零交越」而且有音檔時，拖到的時間吸到前後 SNAP_MS 內最近的零交越（Qt 版 snap；PV-66）
    let snap_at = {
        let audio = audio.clone();
        Rc::new(move |on: bool, ms: f64| -> f64 {
            if !on {
                return ms;
            }
            audio
                .borrow()
                .transport
                .as_ref()
                .and_then(|t| t.zero_crossing(ms, studio_timeline::SNAP_MS))
                .map_or(ms, f64::round)
        })
    };
    {
        let g = ui.global::<StudioTimeline>();
        let (w, tl) = (ui.as_weak(), timeline.clone());
        g.on_drag_start(move |i, edge| {
            use karastella_core::edit::selection::Station;
            let Some(ui) = w.upgrade().filter(|ui| !ui.get_source_mode()) else {
                return;
            };
            let mut t = tl.borrow_mut();
            let Some(k) = usize::try_from(i).ok() else {
                return;
            };
            let (Some(&(tr, l, unit)), Some(&(a, z))) = (t.hits.get(k), t.spans.get(k)) else {
                return;
            };
            let unit_end = edge == 2 && t.unit_ends.get(k) == Some(&true);
            let (st, from) = match (t.kana.get(k).copied().flatten(), unit) {
                (Some(kn), _) => (Station::Kana(kn), a),
                (None, Some(u)) if unit_end => (Station::Unit(u), z),
                (None, _) if edge == 2 => (Station::End, z),
                (None, Some(u)) => (Station::Unit(u), a),
                (None, None) => (Station::Head, a),
            };
            t.drag = Some((tr, l, st, from as f64, from as f64));
            t.drag_unit_end = unit_end;
            let g = ui.global::<StudioTimeline>();
            g.set_drag_x(t.view.x_of(from as f64) as f32);
            g.set_drag_label(studio_table::time_text(from).into());
        });
        let (w, tl, snap) = (ui.as_weak(), timeline.clone(), snap_at.clone());
        // 停著時聽得到拖到的那個位置（tap-flow §3.3；`[editor] drag_audition`，預設開）：拖曳中至少隔 80 ms 才換一段
        let (aud, layer) = (audio.clone(), layer.clone());
        let heard: std::cell::Cell<Option<(std::time::Instant, f64)>> = std::cell::Cell::new(None);
        g.on_drag_move(move |dx| {
            let Some(ui) = w.upgrade() else { return };
            let mut t = tl.borrow_mut();
            let (view, on) = (t.view, t.snap_zero);
            let Some(d) = t.drag.as_mut() else { return };
            d.4 = snap(on, (d.3 + f64::from(dx) * view.mpp).max(0.0).round());
            let (x, ms) = (view.x_of(d.4), d.4);
            let due = heard.get().is_none_or(|(at, was)| {
                was != ms && at.elapsed().as_millis() >= studio_audio::AUDITION_EVERY_MS
            });
            let wanted = !matches!(
                layer
                    .get()
                    .and_then(|l| l.get(&["editor", "drag_audition"])),
                Some(karastella_core::settings::Value::Bool(false))
            );
            if due
                && wanted
                && f64::from(dx.abs()) >= studio_timeline::DRAG_PX
                && let Some(p) = aud.borrow().transport.as_ref()
            {
                p.audition(ms);
                heard.set(Some((std::time::Instant::now(), ms)));
            }
            let g = ui.global::<StudioTimeline>();
            g.set_drag_x(x as f32);
            g.set_drag_label(studio_table::time_text(ms as i64).into());
        });
        let (w, tl, doc, rr, pd, rtl) = (
            ui.as_weak(),
            timeline.clone(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let snap = snap_at.clone();
        g.on_drag_end(move |dx| {
            use karastella_core::edit::selection::{Selection, Station};
            let Some(ui) = w.upgrade() else { return };
            let (drag, unit_end) = {
                let mut t = tl.borrow_mut();
                (t.drag.take(), std::mem::take(&mut t.drag_unit_end))
            };
            ui.global::<StudioTimeline>().set_drag_x(-1.0);
            let Some((tr, l, st, from, _)) = drag else {
                return;
            };
            if f64::from(dx.abs()) < studio_timeline::DRAG_PX {
                rtl();
                return;
            }
            let (mpp, on) = {
                let t = tl.borrow();
                (t.view.mpp, t.snap_zero)
            };
            let ms = snap(on, (from + f64::from(dx) * mpp).max(0.0).round()) as i64;
            let msg = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                s.select(Selection::at(tr, l, st));
                let done = match st {
                    Station::Unit(u) if unit_end => s.set_unit_end(tr, l, u, ms),
                    _ => s.apply_time(karastella_core::edit::actions::TimeAction::Set {
                        station: st,
                        eff: ms,
                    }),
                };
                match done {
                    Ok(_) => {
                        println!("拖曳：{st:?} → {ms} ms");
                        studio_table::time_text(ms)
                    }
                    Err(e) => studio_table::edit_refusal_text(e),
                }
            };
            ui.set_status(msg.into());
            rr();
            pd();
            rtl();
        });
    }
    // 歌詞表的焦點（tap-flow §1.3）：離開＝擱置（打點鍵停用、寬限取消），回來照播放狀態
    // 縮放跟著焦點（Qt 版 zoomfocus.py）要知道歌詞表有沒有焦點
    let table_focus = Rc::new(std::cell::Cell::new(false));
    {
        let (tap, audio, tf) = (tap.clone(), audio.clone(), table_focus.clone());
        let ppf = pairpanel_late.clone();
        ui.global::<StudioTable>()
            .on_focus_changed(move |table, surface| {
                tf.set(table);
                // 目前軌改看歌詞表、時間軸的選取（焦點到別的面板時照最後用的那一個；studio-ui §2.2）
                if surface && let Some(p) = ppf.borrow().as_ref() {
                    p.surface_focused();
                }
                let playing = audio
                    .borrow()
                    .transport
                    .as_ref()
                    .is_some_and(|t| t.position().1);
                tap.borrow_mut().focus(surface, playing);
            });
    }
    // 指令面（歌詞表、時間軸）有焦點時的按鍵（studio-ui §4.3、§4.4）：照快捷鍵表（連同改派）找指令，和選單走同一條路。
    // 打樁、打點模式先看自己的鍵：打點鍵蓋章、方向鍵移打點游標、Esc 離開；打點中不能用的單鍵吃掉，免得誤觸
    {
        let (tap, stamp, toggle_tap, pc) = (
            tap.clone(),
            stamp.clone(),
            toggle_tap.clone(),
            play_cmd.clone(),
        );
        let (tlx, wx, kdoc, krr, krtl) = (
            timeline.clone(),
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        let (kstl, ksk, kcc) = (
            staking_late.clone(),
            surface_keys.clone(),
            cmds_cell.clone(),
        );
        let (mv, ext, step) = (move_by.clone(), extend_by.clone(), step_play.clone());
        let quick = quick_late.clone();
        {
            // 手把的按鍵（Android）在裡面的元件之前先看：打點時不論焦點在哪一個鈕上都照對應表做
            let quick = quick_late.clone();
            ui.global::<crate::StudioCommands>()
                .on_pad_key(move |text, repeat, typing| {
                    let Some(p) = crate::quick_tap::pad_of_text(&text) else {
                        return false;
                    };
                    // 沒在打點：交給系統（B 是返回、A 是確定）；正在打字時收下，不讓文字框收到這個字
                    let q = quick.borrow().clone();
                    q.is_some_and(|q| q.pad_key(p, repeat)) || typing
                });
        }
        ui.global::<StudioTable>()
            .on_key(move |text, shift, ctrl, alt, repeat| {
                use karastella_core::edit::session::Move;
                use slint::platform::Key;
                let k = |key: Key| text == slint::SharedString::from(key);
                let t = text.as_str();
                let plain = !shift && !ctrl && !alt;
                let is_tap = ksk.borrow().is_tap(t);
                // 打樁模式開著：按鍵先交給它（空白鍵不攔，照常播放／暫停）
                let stk = kstl.borrow().clone();
                if let Some(st) = stk
                    && st.active()
                    && st.key(t, ctrl, shift, alt, repeat, is_tap)
                {
                    return true;
                }
                let Some(ui) = wx.upgrade() else { return false };
                let id = ksk.borrow().lookup(t, shift, ctrl, alt);
                let in_tap = tap.borrow().active();
                if in_tap {
                    // 打點貼上（PV-471；Qt 版 tapping 的 _is_paste_key）：特殊貼上的鍵在打點中就是打點貼上，入口第一個動作讀時鐘
                    if id == Some("edit.pasteTimes") {
                        if !repeat {
                            Commands::trigger(&ui, "edit.pasteTimes");
                        }
                        return true;
                    }
                    if id.is_some_and(|id| !studio_tap::usable(id)) {
                        return true;
                    }
                    // 打點鍵；Shift＋打點鍵＝邊打點邊切。按住的自動重複不算（會把後面幾站蓋成幾乎一樣的時間）
                    if is_tap && !ctrl && !alt {
                        if !repeat {
                            stamp(shift);
                        }
                        if let Some(q) = quick.borrow().as_ref() {
                            q.keyboard_used();
                        }
                        return true;
                    }
                    let q = quick.borrow().clone();
                    if let Some(q) = q {
                        q.keyboard_used();
                        if q.active() {
                            if k(Key::Escape) && plain {
                                if !repeat {
                                    q.exit();
                                }
                                return true;
                            }
                            // 選單列收起來了：儲存、復原這些全域的快捷鍵在這裡看
                            if let Some(id) = ksk.borrow().lookup_quick(t, shift, ctrl, alt) {
                                if !repeat || crate::studio_shortcuts::repeats(id) {
                                    Commands::trigger(&ui, id);
                                }
                                return true;
                            }
                        }
                    }
                    // 打點模式中按著 Ctrl 的方向鍵也是移打點游標（PV-1；平常是捲時間軸）
                    let dir = if k(Key::LeftArrow) {
                        Some(Move::Left)
                    } else if k(Key::RightArrow) {
                        Some(Move::Right)
                    } else if k(Key::UpArrow) {
                        Some(Move::Up)
                    } else if k(Key::DownArrow) {
                        Some(Move::Down)
                    } else {
                        None
                    };
                    if let Some(dir) = dir.filter(|_| !shift && !alt) {
                        mv(dir);
                        return true;
                    }
                }
                if k(Key::Escape) && plain {
                    // 拉到一半的方塊邊緣先取消；打點模式離開；多段選取回到一段（Qt 版 multisel.eventFilter）
                    if tlx.borrow().drag.is_some() {
                        tlx.borrow_mut().drag = None;
                        ui.global::<StudioTimeline>().set_drag_x(-1.0);
                        return true;
                    }
                    if in_tap {
                        if !repeat {
                            toggle_tap(false);
                        }
                        return true;
                    }
                    let many = kdoc
                        .borrow()
                        .session
                        .as_ref()
                        .is_some_and(|s| s.segment_count() > 1);
                    if many {
                        if let Some(s) = kdoc.borrow_mut().session.as_mut() {
                            s.clear_segments();
                        }
                        krr();
                        krtl();
                    }
                    return many;
                }
                // 空白鍵＝播放／暫停（寬限期限由播放指令與打點狀態處理）
                if t == " " && plain {
                    if !repeat {
                        pc("toggle", 0.0);
                    }
                    return true;
                }
                let Some(id) = id else { return false };
                // 捲時間軸的鍵（Ctrl＋←／→、Home、End…）只在時間軸上作用
                if id.starts_with("view.timeline.scroll.") && !ui.get_tl_focused() {
                    return false;
                }
                if repeat && !crate::studio_shortcuts::repeats(id) {
                    return true;
                }
                // 停用的指令按了不做；只作用在一段的，多段選取時說明
                let off = kcc.borrow().as_ref().is_some_and(|c| !c.is_enabled(id));
                if off {
                    let many = kdoc
                        .borrow()
                        .session
                        .as_ref()
                        .is_some_and(|s| s.segment_count() > 1);
                    if many && crate::studio_multisel::LOCKED.contains(&id) {
                        ui.set_status(crate::studio_multisel::locked_text().into());
                    }
                    return true;
                }
                match id {
                    "tag.prevUnit" => mv(Move::Left),
                    "tag.nextUnit" => mv(Move::Right),
                    "tag.prevLine" => mv(Move::Up),
                    "tag.nextLine" => mv(Move::Down),
                    "play.back" | "play.forward" => step(id == "play.back", shift, ctrl, alt),
                    id if id.starts_with("tag.extend.") => ext(id),
                    id => {
                        Commands::trigger(&ui, id);
                    }
                }
                true
            });
    }
    // 選單列攔不到的快捷鍵（第二組按鍵：Ctrl+W、Ctrl+J、Alt+Enter、Alt+PgDown…）：焦點所在的元件沒有用的鍵才到這裡
    {
        let (w, sk, cc) = (ui.as_weak(), surface_keys.clone(), cmds_cell.clone());
        ui.global::<crate::StudioCommands>()
            .on_other_key(move |text, shift, ctrl, alt, repeat| {
                let blocked = |id: &str| {
                    cc.borrow().as_ref().and_then(|c| c.blocked_by(id))
                        == Some(crate::studio_menus::Block::Source)
                };
                // 原始碼模式中停用的（選單列這時不攔）：狀態列說明原因；復原、重做是打字的框自己的
                let t = text.as_str();
                let first = sk.borrow().lookup_first(t, shift, ctrl, alt);
                if first.is_some_and(|id| !matches!(id, "edit.undo" | "edit.redo") && blocked(id)) {
                    if let Some(ui) = w.upgrade().filter(|_| !repeat) {
                        ui.set_status(source_locked_text().into());
                    }
                    return true;
                }
                let Some(id) = sk.borrow().lookup_window(t, shift, ctrl, alt) else {
                    return false;
                };
                if matches!(id, "edit.undo" | "edit.redo") && blocked(id) {
                    return false;
                }
                if blocked(id)
                    && !repeat
                    && let Some(ui) = w.upgrade()
                {
                    ui.set_status(source_locked_text().into());
                }
                let on = cc.borrow().as_ref().is_some_and(|c| c.is_enabled(id));
                if on
                    && (!repeat || crate::studio_shortcuts::repeats(id))
                    && let Some(ui) = w.upgrade()
                {
                    println!("快捷鍵（第二組）：{id}");
                    Commands::press_menu(&ui, id);
                }
                true
            });
        let cc = cmds_cell.clone();
        ui.on_lend_undo(move |typing| {
            if let Some(c) = cc.borrow().as_ref() {
                c.lend_undo(typing);
            }
        });
    }
    // 讀音自動推測：建好之後放進來；復原、重做「自動推測讀音」那一步時要通知它（學到的條目放回、再學一次）
    let autoread_slot: Rc<RefCell<Option<Rc<crate::studio_autoread::AutoRead>>>> = Rc::default();
    // 復原、重做（核心的復原歷史）
    let undo_redo = {
        let (w, doc, rr, pd, ars) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            autoread_slot.clone(),
        );
        let shown = show_selected.clone();
        let cfgu = cfg.clone();
        Rc::new(move |redo: bool| {
            let Some(ui) = w.upgrade() else { return };
            let auto_step;
            let mut recorded = Ok(());
            let msg = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                let cs = if redo { s.redo() } else { s.undo() };
                let done = cs.is_some();
                // 剛復原的那一步在變更集的 redo、剛重做的在 undo
                auto_step = cs
                    .as_ref()
                    .and_then(|c| {
                        if redo {
                            c.undo.as_ref()
                        } else {
                            c.redo.as_ref()
                        }
                    })
                    .is_some_and(|l| l.kind == "auto_reading");
                // 辨識結果的套用：這首記住的設定跟著改（照目前的狀態重寫；Qt 版 recognition._applied）
                let recog_step = cs
                    .as_ref()
                    .and_then(|c| {
                        if redo {
                            c.undo.as_ref()
                        } else {
                            c.redo.as_ref()
                        }
                    })
                    .is_some_and(|l| ["recognition_apply", "recognize_roles"].contains(&l.kind));
                if recog_step && let Some(dir) = cfgu.as_deref() {
                    recorded = crate::studio_recog::remember(dir, s);
                    if recorded.is_ok() {
                        crate::shell::notify_lyrics("records");
                    }
                }
                // 打點中寫游標在哪裡，平常寫動了什麼（「編輯此行文字（第 3 行）」）
                let hint = if s.tap().is_some() {
                    crate::tapping::hint_of(s)
                } else {
                    cs.as_ref()
                        .and_then(|c| {
                            if redo {
                                c.undo.as_ref()
                            } else {
                                c.redo.as_ref()
                            }
                        })
                        .map(|l| crate::studio_history::describe(s, l))
                        .unwrap_or_default()
                };
                match (done, redo) {
                    (true, false) => crate::tf("TapTablet", "已復原。{0}", &[&hint]),
                    (true, true) => crate::tf("TapTablet", "已重做。{0}", &[&hint]),
                    (false, false) => crate::tc("TapTablet", "", "沒有可復原的動作"),
                    (false, true) => crate::tc("TapTablet", "", "沒有可重做的動作"),
                }
            };
            if auto_step && let Some(a) = ars.borrow().clone() {
                if redo {
                    a.redone();
                } else {
                    a.undone();
                }
            }
            rr();
            pd();
            // 選取回到那一步的行：捲過去（Qt 版也是），不然接著的指令會改到看不見的行
            shown(false);
            ui.set_status(recorded.err().unwrap_or(msg).into());
        })
    };
    // 延遲校正…（Qt 版 CalibrationDialog；tap-flow §4）：開的時候先停歌；量好按「套用」照這個輸出裝置記進設定
    let calib_dlg: Rc<RefCell<Option<StudioCalibrationDialog>>> = Rc::default();
    let calib_timer = Rc::new(slint::Timer::default());
    // 量完存好了（哪一個裝置）：選項開著的話換上那一筆
    type Measured = Rc<dyn Fn(&str)>;
    let calibrated_late: Rc<RefCell<Option<Measured>>> = Rc::default();
    let open_calibration = {
        let (w, audio, pc, cfg, cn, fc) = (
            ui.as_weak(),
            audio.clone(),
            play_cmd.clone(),
            cfg.clone(),
            tap.clone(),
            fresh_calib.clone(),
        );
        let (holder, timer) = (calib_dlg.clone(), calib_timer.clone());
        let (told_late, ksk) = (calibrated_late.clone(), surface_keys.clone());
        let (quick_cal, lay_cal) = (quick_late.clone(), layer.clone());
        // with_pad：校正的是手把（quick-tap §3.2）
        Rc::new(move |with_pad: bool| {
            if let Some(d) = holder.borrow().as_ref() {
                let _ = crate::window_stack::show(d);
                return;
            }
            let quick = quick_cal.borrow().clone().filter(|_| with_pad);
            if with_pad && quick.is_none() {
                return;
            }
            let Ok(dlg) = StudioCalibrationDialog::new() else {
                return;
            };
            if audio
                .borrow()
                .transport
                .as_ref()
                .is_some_and(|t| t.position().1)
            {
                pc("toggle", 0.0);
            }
            let tcal = |s: &str| crate::tc("Calibration", "", s);
            let labels = crate::calibration::dialog_labels;
            // 標題、說明、按鍵區、按鈕（程式庫裡，ui-shots 也用同一份）
            crate::calibration::dialog_texts(&dlg);
            if let Some(q) = &quick {
                use karastella_core::pad::Action;
                let keys = crate::studio_gamepad::keys_text(q.map().keys(Action::Stamp));
                crate::calibration::pad_texts(&dlg, &keys);
            }
            // 輸出裝置的下拉：「系統預設」＋這台電腦的裝置（Qt 版 calibration.py 的 device_box）
            let dev_ids: Rc<Vec<Option<String>>> = {
                let mut names = vec![slint::SharedString::from(tcal("系統預設"))];
                let mut ids = vec![None];
                if let Ok(list) = karastella_audio::player::devices() {
                    for d in list {
                        let name = if d.name.is_empty() {
                            d.id.clone()
                        } else {
                            d.name
                        };
                        names.push(name.into());
                        ids.push(Some(d.id));
                    }
                }
                dlg.set_devices(slint::ModelRc::new(slint::VecModel::from(names)));
                // 預設是目前播歌的那個裝置（tap-flow §4）
                let now = audio.borrow().device.clone();
                let at = ids.iter().position(|x| *x == now).unwrap_or(0);
                dlg.set_device_index(i32::try_from(at).unwrap_or(0));
                Rc::new(ids)
            };
            let chosen = {
                let (dw, dev_ids) = (dlg.as_weak(), dev_ids.clone());
                move || -> Option<String> {
                    let i = dw.upgrade().map_or(0, |d| d.get_device_index());
                    usize::try_from(i)
                        .ok()
                        .and_then(|i| dev_ids.get(i).cloned())
                        .flatten()
                }
            };
            let run: Rc<RefCell<Option<crate::calibration::Calibrating>>> = Rc::default();
            let measured: Rc<RefCell<Option<karastella_core::calibrate::Outcome>>> = Rc::default();
            // 按的是哪一支手把（編號, 名稱）；它的校正量比鍵盤多多少
            let who: Rc<RefCell<(String, String)>> = Rc::default();
            let pad_diff: Rc<std::cell::Cell<Option<f64>>> = Rc::default();
            if let Some(q) = &quick {
                use karastella_core::pad::Action;
                let (run, who, wq) = (run.clone(), who.clone(), Rc::downgrade(q));
                q.set_grab(Some(Rc::new(move |p, at, pad: &str| {
                    let Some(q) = wq.upgrade() else { return };
                    if q.map().action(p) != Some(Action::Stamp) {
                        return;
                    }
                    // 一次只量一種手把：這一輪第一下用的那一種，別種的不算（混在一起量出來的差哪一種都不對）
                    let mut run = run.borrow_mut();
                    let Some(c) = run.as_mut() else { return };
                    if c.taps() > 0 && who.borrow().0 != pad {
                        return;
                    }
                    // 第一個動作：記下按下那一刻聽到的位置
                    c.tap_at(Some(at));
                    let name = q.pads().into_iter().find(|x| x.0 == pad).map(|x| x.1);
                    *who.borrow_mut() = (pad.to_string(), name.unwrap_or_default());
                })));
            }
            {
                let (dw, run, measured, timer, has_cfg, chosen) = (
                    dlg.as_weak(),
                    run.clone(),
                    measured.clone(),
                    timer.clone(),
                    cfg.is_some(),
                    chosen.clone(),
                );
                let (diff, lay, fresh) = (pad_diff.clone(), lay_cal.clone(), fc.clone());
                let base = Rc::new(move |dev: &str| {
                    calibration_ms(lay.get(), fresh.borrow().as_ref(), dev)
                });
                dlg.on_start(move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    timer.stop();
                    *run.borrow_mut() = None;
                    *measured.borrow_mut() = None;
                    dlg.set_can_apply(false);
                    match crate::calibration::Calibrating::start_on(chosen().as_deref()) {
                        Ok(c) => *run.borrow_mut() = Some(c),
                        Err(e) => {
                            dlg.set_result(
                                crate::tf("Calibration", "無法開啟輸出裝置：{0}", &[&e]).into(),
                            );
                            return;
                        }
                    }
                    dlg.set_result("".into());
                    dlg.set_labels(labels("重測"));
                    dlg.invoke_focus_keys();
                    println!("校正：開始");
                    let (dw, run, measured) = (dw.clone(), run.clone(), measured.clone());
                    let (diff, base, chosen) = (diff.clone(), base.clone(), chosen.clone());
                    let t2 = timer.clone();
                    timer.start(
                        slint::TimerMode::Repeated,
                        std::time::Duration::from_millis(100),
                        move || {
                            use crate::calibration::{Progress, progress_text};
                            let Some(dlg) = dw.upgrade() else {
                                t2.stop();
                                return;
                            };
                            let mut g = run.borrow_mut();
                            let Some(c) = g.as_mut() else {
                                t2.stop();
                                return;
                            };
                            match c.poll() {
                                Progress::Done(o) => {
                                    let taps = c.taps();
                                    *g = None;
                                    t2.stop();
                                    let mut text = crate::calibration::result_text(&o);
                                    let mut ok = o.can_apply() && has_cfg;
                                    if with_pad && ok {
                                        // 記的是和鍵盤的差：這個輸出裝置要先用鍵盤校正過
                                        let dev = chosen().or_else(studio_audio::default_device_id);
                                        diff.set(
                                            dev.and_then(|d| base(&d)).map(|b| o.offset_ms - b),
                                        );
                                        ok = diff.get().is_some();
                                        text.push('\n');
                                        text.push_str(&crate::calibration::pad_result_text(
                                            diff.get(),
                                        ));
                                    }
                                    println!("校正：{text}（按了 {taps} 下）");
                                    dlg.set_result(text.into());
                                    dlg.set_progress(tcal("量測完成").into());
                                    dlg.set_can_apply(ok);
                                    *measured.borrow_mut() = Some(o);
                                }
                                p => dlg.set_progress(progress_text("Calibration", &p).into()),
                            }
                        },
                    );
                });
            }
            {
                let (run, keys) = (run.clone(), ksk.clone());
                dlg.on_key(move |text| {
                    // 打點鍵照改派過的（和打點面同一份）；校正手把時鍵盤不算
                    if with_pad || !keys.borrow().is_tap(&text) {
                        return false;
                    }
                    // 第一個動作：讀聽到的位置
                    if let Some(c) = run.borrow_mut().as_mut() {
                        c.tap();
                    }
                    true
                });
            }
            let close = {
                let (holder, run, timer) = (holder.clone(), run.clone(), timer.clone());
                let quick = quick.clone();
                move || {
                    timer.stop();
                    *run.borrow_mut() = None;
                    if let Some(q) = &quick {
                        q.set_grab(None);
                    }
                    if let Some(d) = holder.borrow_mut().take() {
                        let _ = crate::window_stack::hide(&d);
                    }
                }
            };
            {
                let (dw, w, measured, cfg, cn, fc, chosen) = (
                    dlg.as_weak(),
                    w.clone(),
                    measured.clone(),
                    cfg.clone(),
                    cn.clone(),
                    fc.clone(),
                    chosen.clone(),
                );
                let close = close.clone();
                let (told, audio) = (told_late.clone(), audio.clone());
                let (quick, who, diff) = (quick.clone(), who.clone(), pad_diff.clone());
                dlg.on_apply(move || {
                    let Some(dlg) = dw.upgrade() else { return };
                    let (Some(o), Some(cd)) = (measured.borrow().clone(), cfg.as_ref()) else {
                        return;
                    };
                    if let Some(q) = &quick {
                        let (id, name) = who.borrow().clone();
                        let Some(d) = diff.get() else { return };
                        if let Err(e) = crate::calibration::save_pad(cd, &id, &name, d, o.jitter_ms)
                        {
                            dlg.set_result(
                                crate::tf("Calibration", "存不進設定：{0}", &[&e]).into(),
                            );
                            return;
                        }
                        println!("校正：套用（手把 {id}、比鍵盤多 {d:.1} ms）");
                        if let Some(ui) = w.upgrade() {
                            ui.set_status(crate::calibration::pad_result_text(Some(d)).into());
                        }
                        close();
                        q.reload();
                        return;
                    }
                    // 記在選的裝置底下（「系統預設」＝目前的預設裝置）
                    let playing = studio_audio::default_device_id();
                    let picked = chosen();
                    let dev = picked
                        .clone()
                        .or_else(|| playing.clone())
                        .unwrap_or_default();
                    if let Err(e) = crate::calibration::save(cd, &dev, &o) {
                        dlg.set_result(crate::tf("Calibration", "存不進設定：{0}", &[&e]).into());
                        return;
                    }
                    let ms = (o.offset_ms * 10.0).round() / 10.0;
                    // 只有量的是目前播歌的裝置才馬上套到這次的打點
                    let used = audio
                        .borrow()
                        .transport
                        .as_ref()
                        .map_or_else(|| playing.clone(), |t| Some(t.device.clone()));
                    if used.as_deref() == Some(dev.as_str()) {
                        *fc.borrow_mut() = Some((dev.clone(), ms));
                        cn.borrow_mut().calib_ns = (ms * 1e6).round() as i64;
                    }
                    println!("校正：套用（裝置 {dev}、{ms} ms）");
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(crate::calibration::result_text(&o).into());
                    }
                    close();
                    let told = told.borrow().clone();
                    if let Some(told) = told {
                        told(&dev);
                    }
                });
            }
            dlg.on_cancel(close.clone());
            crate::window_stack::on_close(&dlg, move || {
                close();
                slint::CloseRequestResponse::HideWindow
            });
            let _ = crate::window_stack::show(&dlg);
            *holder.borrow_mut() = Some(dlg);
        })
    };
    // 行的指令（Qt 版 lineops.py）：核心試算，要給你看的開影響預覽、按「套用」才寫進去（一個復原步驟）
    let impact_dlg: Rc<RefCell<Option<crate::StudioImpactDialog>>> = Rc::default();
    // 切在、刪到跨單位的ルビ時問那份ルビ怎麼辦（開著的留在這裡）
    let cross_dlg: Rc<RefCell<Option<crate::StudioCrossReadingDialog>>> = Rc::default();
    type RunLine = Rc<dyn Fn(&str, karastella_core::edit::session::LineAction)>;
    let run_line_late: Rc<RefCell<Option<RunLine>>> = Rc::default();
    let run_line: RunLine = {
        let (w, doc, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (holder, tap) = (impact_dlg.clone(), tap.clone());
        let (cross, again) = (cross_dlg.clone(), run_line_late.clone());
        Rc::new(
            move |id: &str, action: karastella_core::edit::session::LineAction| {
                use crate::{studio_impact, studio_lineops, studio_reading};
                use karastella_core::edit::session::{LineAction, LineRefusal};
                let Some(ui) = w.upgrade() else { return };
                if tap.borrow().active() {
                    ui.set_status(
                        crate::tc(
                            "TapTablet",
                            "",
                            "打點模式中無法變更行；請先離開打點模式（Esc）。",
                        )
                        .into(),
                    );
                    return;
                }
                let title = studio_lineops::title(action);
                let applied = crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title]);
                let got = {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    match s.line_apply(action) {
                        Err(why) => Err(why),
                        Ok(Ok(_)) => Ok(None),
                        Ok(Err(plan)) => {
                            let (rows, jumps) = studio_lineops::rows(s, &plan);
                            Ok(Some((
                                plan.revision,
                                rows,
                                jumps,
                                studio_lineops::summary(&plan, s),
                                plan.losses(),
                            )))
                        }
                    }
                };
                // 切在跨單位ルビ中間：先問那份ルビ怎麼辦，再照選的分割一次
                if matches!(got, Err(LineRefusal::CrossingReading)) && action == LineAction::Split {
                    let at = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(studio_reading::crossing_at);
                    if let Some(at) = at {
                        println!("行的指令：{id} 切在跨單位的ルビ中間，先問");
                        let (again, id) = (again.clone(), id.to_string());
                        let opened = studio_reading::open_cross_reading(&at, move |choice| {
                            let run = again.borrow().clone();
                            if let Some(run) = run {
                                run(&id, LineAction::SplitWith(choice));
                            }
                        });
                        match opened {
                            Ok(d) => *cross.borrow_mut() = Some(d),
                            Err(e) => println!("跨單位ルビ的對話框打不開（{e}）"),
                        }
                        return;
                    }
                }
                match got {
                    Err(why) => {
                        println!("行的指令：{id} 不做（{why:?}）");
                        ui.set_status(studio_lineops::refusal_text(why).into());
                    }
                    Ok(None) => {
                        println!("行的指令：{id} 直接套用");
                        rr();
                        pd();
                        rtl();
                        ui.set_status(applied.into());
                    }
                    Ok(Some((rev, rows, jumps, summary, losses))) => {
                        println!(
                            "行的指令：{id} 先預覽（{} 列、會丟 {losses} 個時間）",
                            rows.len()
                        );
                        let commit = {
                            let (w, doc, rr, pd, rtl) =
                                (w.clone(), doc.clone(), rr.clone(), pd.clone(), rtl.clone());
                            let applied = applied.clone();
                            move || {
                                let Some(ui) = w.upgrade() else { return };
                                let res = doc
                                    .borrow_mut()
                                    .session
                                    .as_mut()
                                    .map(|s| s.line_commit(rev));
                                match res {
                                    Some(Ok(_)) => {
                                        println!("行的指令：套用");
                                        rr();
                                        pd();
                                        rtl();
                                        ui.set_status(applied.clone().into());
                                    }
                                    Some(Err(why)) => {
                                        ui.set_status(studio_lineops::refusal_text(why).into());
                                    }
                                    None => {}
                                }
                            }
                        };
                        let jump = {
                            move |i: usize| {
                                if let Some(Some((_, l))) = jumps.get(i).copied() {
                                    studio_impact::jump_to(l, None);
                                }
                            }
                        };
                        match studio_impact::open(
                            &title, &rows, &summary, losses, None, commit, jump,
                        ) {
                            Ok(d) => {
                                // 合併行、行層的欄位不同：改選留哪一行的，照選的重算一次
                                if action == LineAction::Join {
                                    let doc = doc.clone();
                                    studio_impact::with_choices(
                                        &d,
                                        |_, _, _| {},
                                        move |dlg, _i, k| {
                                            let act = if k == 1 {
                                                LineAction::JoinKeepSecond
                                            } else {
                                                LineAction::Join
                                            };
                                            let mut dd = doc.borrow_mut();
                                            let Some(s) = dd.session.as_mut() else { return };
                                            if let Ok(plan) = s.line_plan(act) {
                                                let (rows, _) = studio_lineops::rows(s, &plan);
                                                let summary = studio_lineops::summary(&plan, s);
                                                studio_impact::fill(
                                                    dlg,
                                                    &rows,
                                                    &summary,
                                                    plan.losses(),
                                                    None,
                                                );
                                            }
                                        },
                                    );
                                }
                                *holder.borrow_mut() = Some(d);
                            }
                            Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                        }
                    }
                }
            },
        )
    };
    *run_line_late.borrow_mut() = Some(run_line.clone());
    // 影響預覽裡選留哪一個的聲部與強調：記進核心的試算（各種切分、改字、取代的預覽共用）
    {
        let doc = doc.clone();
        crate::studio_impact::set_choose(Rc::new(move |word, k| {
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                s.seg_choose(word, k);
            }
        }));
    }
    let line_op: Rc<dyn Fn(&str)> = Rc::new(move |id: &str| {
        if let Some(action) = crate::studio_lineops::action_of(id) {
            run_line(id, action);
        }
    });
    let lo = line_op.clone();
    // 時間標籤 ▸ 整理工具與全曲偏移（Qt 版 tidy.py）
    let tidy =
        {
            use crate::studio_tidy::{Host, Tidy};
            let (doc1, layer, audio) = (doc.clone(), layer.clone(), audio.clone());
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, holder) = (ui.as_weak(), impact_dlg.clone());
            Tidy::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                setting: Rc::new(
                    move |s: &karastella_core::edit::session::Session, path: &[&str]| {
                        effective_value(layer.get(), s, path)
                    },
                ),
                audio_ms: Rc::new(move || {
                    audio
                        .borrow()
                        .transport
                        .as_ref()
                        .map(|t| i64::try_from(t.duration_ms).unwrap_or(i64::MAX))
                }),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                keep_impact: Rc::new(move |d| *holder.borrow_mut() = Some(d)),
            })
        };
    let tdy = tidy.clone();
    // 歌詞 ▸ 曲目資訊（Qt 版 meta_tools）：同步 [ti] 與顯示標題、由資訊區塊補齊 ar／al、清除舊檔標記。
    // 都走影響預覽、一步復原；測試掛鉤用既有的 impact.*
    let meta =
        {
            use crate::studio_meta::{Host, Meta};
            let (doc1, layer) = (doc.clone(), layer.clone());
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, holder) = (ui.as_weak(), impact_dlg.clone());
            Meta::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                setting: Rc::new(
                    move |s: &karastella_core::edit::session::Session, path: &[&str]| {
                        effective_value(layer.get(), s, path)
                    },
                ),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                keep_impact: Rc::new(move |d| *holder.borrow_mut() = Some(d)),
            })
        };
    *meta_late.borrow_mut() = Some(meta.clone());
    let mta = meta.clone();
    // 工具 ▸ 慣例 Profile ▸ 還原開檔時的辨識（Qt 版 recognition.py）：一步復原、不開預覽
    let recog =
        {
            use crate::studio_recog::{Host, Recog};
            let doc1 = doc.clone();
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, wp) = (ui.as_weak(), ui.as_weak());
            Recog::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                prompt: Rc::new(move |m: &str| {
                    if let Some(ui) = wp.upgrade() {
                        let view = crate::tc("Document", "", "檢視…");
                        show_prompt(&ui, m, vec![(view, "tools.conventions.openResults")]);
                    }
                }),
            })
        };
    let rcg = recog.clone();
    // 檔案 ▸ 開啟工作資料夾、說明 ▸ 開啟記錄檔資料夾（Qt 版 app.py 的 open_folder、open_logs）：用檔案總管開，只開不寫。
    // 記錄檔在工作目錄的 logs/（還沒寫過時開工作目錄）。測試（有 --unsaved-answer）時只印、不開視窗
    let open_dir = {
        let (layer, w, forced) = (layer.clone(), ui.as_weak(), unsaved_answer.clone());
        Rc::new(move |id: &str| {
            let Some(wd) = workdir_of(layer.get()) else {
                if let Some(ui) = w.upgrade() {
                    ui.set_status(crate::tc("Export", "", "尚未設定工作目錄。").into());
                }
                return;
            };
            // Android：App 的資料夾多半打不開，記錄檔改用系統的分享畫面
            #[cfg(target_os = "android")]
            if id == "help.logs" {
                let folders: Vec<PathBuf> =
                    std::iter::once(wd).chain(std::env::current_dir()).collect();
                if let (Some(msg), Some(ui)) = (crate::logs::share(&folders), w.upgrade()) {
                    ui.set_status(msg.into());
                }
                return;
            }
            let target = if id == "help.logs" && wd.join("logs").is_dir() {
                wd.join("logs")
            } else {
                wd
            };
            println!("開資料夾：{id} → {}", target.display());
            if forced.is_none()
                && !crate::shell::open_folder(&target)
                && let Some(ui) = w.upgrade()
            {
                let t = target.display().to_string();
                ui.set_status(crate::tf("TapTablet", "無法開啟資料夾 {0}。", &[&t]).into());
            }
        })
    };
    let odr = open_dir.clone();
    // 工具 ▸ 啟動桌面歌詞（Qt 版 messages.launch_lyrics；lyrics-ui §8「再次啟動」）：已在執行就叫它切到前景（打開控制面板），
    // 沒在執行就啟動它（和 Studio 同一個資料夾、或往上幾層找）。測試（有 --unsaved-answer）時不送、不啟動，只印
    // （lyrics-ui §8；沒在執行就先啟動，啟動後照樣做那件事）
    let deliver_lyrics: DeliverLyrics = {
        let (w, forced) = (ui.as_weak(), unsaved_answer.clone());
        Rc::new(move |what: LyricsDo<'_>| {
            let ts = |s: &str| crate::tc("Studio", "", s);
            let msg = if forced.is_some() {
                format!("（測試，不送也不啟動；{what:?}）")
            } else {
                // Android：同一個 App 的浮動歌詞；設定頁在播放器裡
                #[cfg(target_os = "android")]
                let out = if let LyricsDo::Settings(page) = what {
                    // 等這一輪的選單、按鈕做完再換畫面
                    let page = page.map(str::to_string);
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        crate::player_ui::open_settings_over_studio(page.as_deref());
                    });
                    Some(String::new())
                } else if crate::intent::overlay_granted() == Some(false) {
                    // 還沒有「顯示在其他應用程式上層」：先出說明卡，允許了自己接著打開
                    slint::Timer::single_shot(
                        std::time::Duration::ZERO,
                        crate::player_ui::overlay_card_over_studio,
                    );
                    Some(String::new())
                } else {
                    let on = crate::intent::overlay(true) == Some(true);
                    crate::android::set_floating(on);
                    Some(crate::tc(
                        "Player",
                        "",
                        if on {
                            "浮動歌詞：開"
                        } else {
                            "要先允許「顯示在其他應用程式上層」，再按一次"
                        },
                    ))
                };
                #[cfg(not(target_os = "android"))]
                #[cfg_attr(
                    not(windows),
                    allow(unused_mut, reason = "只有 Windows 會送訊息給桌面歌詞")
                )]
                let mut out = None;
                #[cfg(windows)]
                {
                    use karastella_shell::instance::Message;
                    let m = match what {
                        LyricsDo::Panel => Message::Activate,
                        LyricsDo::Settings(page) => Message::OpenSettings(page.map(str::to_string)),
                    };
                    match karastella_shell::instance::send("lyrics", &m, std::time::Duration::ZERO)
                    {
                        Ok(()) => out = Some(String::new()),
                        Err(karastella_shell::instance::SendError::NoServer) => {}
                        Err(e) => {
                            out = Some(
                                ts("無法啟動桌面歌詞（{0}）。").replace("{0}", &format!("{e:?}")),
                            )
                        }
                    }
                }
                out.unwrap_or_else(|| {
                    let found = std::env::current_exe().ok().and_then(|exe| {
                        use karastella_core::brand::{App, executable};
                        exe.parent()?.ancestors().take(4).find_map(|d| {
                            [executable(App::Lyrics), "lyrics-demo.exe", "lyrics.cmd"]
                                .iter()
                                .map(|n| d.join(n))
                                .find(|p| p.is_file())
                        })
                    });
                    match found {
                        Some(t) => {
                            let mut cmd = std::process::Command::new(&t);
                            match what {
                                LyricsDo::Panel => {}
                                LyricsDo::Settings(None) => {
                                    cmd.arg("--open-settings");
                                }
                                LyricsDo::Settings(Some(page)) => {
                                    cmd.arg(format!("--open-settings={page}"));
                                }
                            }
                            if let Some(d) = t.parent() {
                                cmd.current_dir(d);
                            }
                            match cmd.spawn() {
                                Ok(_) => ts("正在啟動桌面歌詞…"),
                                Err(e) => {
                                    ts("無法啟動桌面歌詞（{0}）。").replace("{0}", &e.to_string())
                                }
                            }
                        }
                        None => ts("無法啟動桌面歌詞（{0}）。").replace("{0}", "not found"),
                    }
                })
            };
            println!("啟動桌面歌詞：{msg}");
            if let Some(ui) = w.upgrade()
                && !msg.is_empty()
            {
                ui.set_status(msg.into());
            }
        })
    };
    let lly = {
        let go = deliver_lyrics.clone();
        move || go(LyricsDo::Panel)
    };
    // 說明選單（Qt 版 helpmenu.py、about.py）：快速上手、快捷鍵一覽、平台、隱私、開發統計、授權、關於、關於 Slint
    let help = {
        use crate::studio_help::{Help, Host};
        let (cfg1, cfg2, lang) = (cfg.clone(), cfg.clone(), ui_lang.clone());
        // 使用手冊：測試（有 --unsaved-answer）時只印、不叫出瀏覽器，照沒有手冊開內建的說明
        let (lang2, forced) = (ui_lang.clone(), unsaved_answer.clone());
        let open_manual = move || {
            let page = crate::notices::manual_page(&lang2);
            println!("使用手冊：{page:?}");
            forced.is_none() && page.is_some_and(|p| crate::shell::open_page(&p))
        };
        Help::new(Host {
            shortcuts: Rc::new(move || {
                let loaded = cfg1.as_deref().map(karastella_core::settings::store::load);
                crate::studio_shortcuts::load(loaded.as_ref())
            }),
            language: Rc::new(move || lang.as_ref().clone()),
            // 程式資料夾的 licenses/（開發版 target/studio/licenses）：從執行檔往上找
            licenses_dir: Rc::new(crate::notices::licenses_dir),
            config_dir: Rc::new(move || cfg2.as_deref().map(|d| d.path().to_path_buf())),
            open_manual: Rc::new(open_manual),
        })
        .map_err(|e| eprintln!("說明選單開不起來：{e}"))
        .ok()
    };
    let hlp = help.clone();
    // 播放 ▸ 速度 ▸ 自訂…（Qt 版 transport 的自訂速度）：和速度選單同一條路
    let speed = {
        use crate::studio_speed::{Host, Speed};
        let (pb, w, audio, cc) = (
            playback.clone(),
            ui.as_weak(),
            audio.clone(),
            cmds_cell.clone(),
        );
        let pb2 = pb.clone();
        Speed::new(Host {
            rate: Rc::new(move || pb2.get().2),
            apply: Rc::new(move |v: f64| {
                let (vol, muted, _) = pb.get();
                pb.set((vol, muted, v));
                if let Some(t) = audio.borrow().transport.as_ref() {
                    t.set_rate(v);
                }
                if let Some(ui) = w.upgrade() {
                    let x = crate::tf("Transport", "{0}×", &[&format!("{v}")]);
                    ui.set_status(crate::tf("Transport", "速度 {0}", &[&x]).into());
                }
                // 速度選單的勾選：正好是其中一檔就勾那一個，不是就都不勾
                if let Some(c) = cc.borrow().as_ref() {
                    for (id, r) in studio_audio::SPEEDS {
                        c.check(id, (r - v).abs() < 1e-9);
                    }
                }
                println!("播放的設定：音量 {vol}、靜音 {muted}、速度 {v}");
            }),
        })
        .map_err(|e| eprintln!("自訂速度開不起來：{e}"))
        .ok()
    };
    let spd = speed.clone();
    // 工具 ▸ 修復捷徑…（Qt 版 links.py）：和 Qt 版一樣只在正式版的 Windows 放進選單
    let links: Option<Rc<crate::studio_links::Links>> = {
        #[cfg(windows)]
        {
            let pd = karastella_core::settings::location::program_dir();
            if crate::studio_links::available(pd.as_deref()) {
                pd.and_then(|d| {
                    crate::studio_links::Links::new(crate::studio_links::os_host(d))
                        .map_err(|e| eprintln!("修復捷徑開不起來：{e}"))
                        .ok()
                })
            } else {
                None
            }
        }
        #[cfg(not(windows))]
        {
            None
        }
    };
    let lnk = links.clone();
    // 測試指令 links.fake：假的狀態與套用（不讀、不寫真的開始功能表與桌面）
    let links_fake: RefCell<Option<Rc<crate::studio_links::Links>>> = RefCell::default();
    // 歌詞 ▸ 讀音 ▸ 我的讀音表…（Qt 版 reading_table.py；design/auto-reading §2.5）：
    // 有設定資料夾才有（讀音表存在設定資料夾的 dictionary/readings.json）
    let reading_table: Option<Rc<crate::studio_readingtable::ReadingTable>> =
        cfg.as_ref().and_then(|_| {
            use crate::studio_readingtable::{Host, ReadingTable, Then};
            let tr = |s: &str| crate::tc("ReadingTable", "", s);
            let (w, cfg1) = (ui.as_weak(), cfg.clone());
            let (rf1, rf2) = (readings_file.clone(), readings_file.clone());
            ReadingTable::new(Host {
                config: cfg.clone(),
                status: Rc::new(move |t: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(t.into());
                    }
                }),
                workdir: Rc::new(move || {
                    workdir_of(
                        cfg1.as_deref()
                            .map(|d| karastella_core::settings::store::load(d).layer)
                            .as_ref(),
                    )
                }),
                confirm: Rc::new(
                    move |title: &str, text: &str, act: &str, then: Then<bool>| {
                        match readings_confirm {
                            // 測試給定的回答：問的內容印出來（端對端核對預覽）
                            Some(yes) => {
                                println!("我的讀音表：問：{}", text.replace('\n', "／"));
                                then(yes);
                            }
                            None => crate::shell::confirm_then(title, text, act, then),
                        }
                    },
                ),
                pick_import: Rc::new(move |then: Then<Option<PathBuf>>| {
                    if let Some(f) = &rf1 {
                        then(Some(f.clone()));
                        return;
                    }
                    crate::shell::open_files_then(
                        0,
                        &karastella_shell::OpenOptions {
                            common: karastella_shell::Common {
                                title: Some(tr("匯入讀音")),
                                client_guid: Some(READINGS_GUID),
                                ..Default::default()
                            },
                            filters: vec![karastella_shell::Filter {
                                name: tr("讀音表（TSV）"),
                                patterns: vec!["*.tsv".into(), "*.txt".into()],
                            }],
                            ..Default::default()
                        },
                        move |paths| then(paths.into_iter().next()),
                    );
                }),
                pick_export: Rc::new(move |wd: &Path, then: Then<Option<PathBuf>>| {
                    if let Some(f) = &rf2 {
                        then(Some(f.clone()));
                        return;
                    }
                    crate::shell::save_file_then(
                        0,
                        &karastella_shell::SaveOptions {
                            common: karastella_shell::Common {
                                title: Some(tr("匯出讀音")),
                                folder: Some(wd.to_path_buf()),
                                client_guid: Some(READINGS_GUID),
                                ..Default::default()
                            },
                            filters: vec![karastella_shell::Filter {
                                name: tr("讀音表（TSV）"),
                                patterns: vec!["*.tsv".into()],
                            }],
                            file_name: Some(format!("{}.tsv", tr("我的讀音表"))),
                            default_extension: Some("tsv".into()),
                            overwrite_prompt: true,
                            ..Default::default()
                        },
                        move |saved| then(saved.map(|saved| saved.path)),
                    );
                }),
            })
            .map_err(|e| eprintln!("我的讀音表開不起來：{e}"))
            .ok()
        });
    let rtb = reading_table.clone();
    // 檔案 ▸ 以指定編碼重新開啟／以指定格式重新開啟（Qt 版 reopen.py）
    let reopen = {
        use crate::studio_reopen::{Host, Reopen};
        let (doc1, layer, cfg1, w, w2) = (
            doc.clone(),
            layer.clone(),
            cfg.clone(),
            ui.as_weak(),
            ui.as_weak(),
        );
        let (ov, op, cu) = (
            open_override.clone(),
            open_path.clone(),
            confirm_unsaved.clone(),
        );
        let doc2 = doc.clone();
        Reopen::new(Host {
            // 目前文件的歌詞檔（專案檔或沒有檔時兩項都停用）
            path: Rc::new(move || {
                doc1.borrow()
                    .path
                    .clone()
                    .filter(|p| !karastella_core::project::is_project_path(p))
            }),
            settings: Rc::new(move || match doc2.borrow().session.as_ref() {
                Some(s) => settings_for(layer.get(), s),
                None => karastella_core::settings::Settings::resolve(&[&layer
                    .get()
                    .cloned()
                    .unwrap_or_default()]),
            }),
            config_dir: Rc::new(move || cfg1.as_deref().map(|d| d.path().to_path_buf())),
            // 先問未存變更（和開檔同一條路），再用指定的編碼與格式開
            reopen: Rc::new(
                move |path: &Path, enc: Option<String>, fmt: Option<String>| {
                    let (ov, op, path) = (ov.clone(), op.clone(), path.to_path_buf());
                    cu(Box::new(move |()| {
                        *ov.borrow_mut() = Some((enc, fmt));
                        op(&path, Box::new(|_| {}));
                    }));
                },
            ),
            status: Rc::new(move |m: &str| {
                if let Some(ui) = w.upgrade() {
                    ui.set_status(m.into());
                }
            }),
            command: Rc::new(move |id: &str| {
                if let Some(ui) = w2.upgrade() {
                    Commands::trigger(&ui, id);
                }
            }),
        })
        .map_err(|e| eprintln!("重新開啟的對話框開不起來：{e}"))
        .ok()
    };
    reopen_late.borrow_mut().clone_from(&reopen);
    let rop = reopen.clone();
    // 工具 ▸ 批次轉換…（design/dialogs §9.1；Qt 版 batch.py）：第一次按才建，
    // 關了再開沿用清單
    let make_batch = {
        let (layer, cfg, tap, w, doc, forced) = (
            layer.clone(),
            cfg.clone(),
            tap.clone(),
            ui.as_weak(),
            doc.clone(),
            unsaved_answer.clone(),
        );
        let (cell, mcell) = (batch_cell.clone(), batch_meta_cell.clone());
        // meta：工具 ▸ 批次整理曲目資訊（同一個模組的整理模式；Qt 版 MetaBatchDialog）
        Rc::new(
            move |meta: bool| -> Option<Rc<crate::studio_batch::Batch>> {
                use crate::studio_batch::{Batch, Host};
                let cell = if meta { mcell.clone() } else { cell.clone() };
                if let Some(b) = cell.borrow().clone() {
                    return Some(b);
                }
                let settings = {
                    let (layer, doc) = (layer.clone(), doc.clone());
                    Rc::new(move || match doc.borrow().session.as_ref() {
                        Some(s) => settings_for(layer.get(), s),
                        None => karastella_core::settings::Settings::resolve(&[&layer
                            .get()
                            .cloned()
                            .unwrap_or_default()]),
                    })
                };
                let tb = |s: &str| crate::tc("Batch", "", s);
                let host = Host {
                    workdir: {
                        let layer = layer.clone();
                        Rc::new(move || workdir_of(layer.get()))
                    },
                    config_dir: {
                        let cfg = cfg.clone();
                        Rc::new(move || cfg.as_deref().map(|d| d.path().to_path_buf()))
                    },
                    settings: settings.clone(),
                    default_format: {
                        let settings = settings.clone();
                        Rc::new(move || {
                            let f = settings().output.format;
                            if f.is_empty() { "a2".into() } else { f }
                        })
                    },
                    tapping: {
                        let tap = tap.clone();
                        Rc::new(move || tap.borrow().busy())
                    },
                    status: {
                        let w = w.clone();
                        Rc::new(move |m: &str| {
                            if let Some(ui) = w.upgrade() {
                                ui.set_status(m.into());
                            }
                        })
                    },
                    // 要不要做（測試用 --unsaved-answer：save＝要、其他＝取消，不跳框）
                    confirm: {
                        let forced = forced.clone();
                        Rc::new(
                            move |title: &str, text: &str, act: &str, then: crate::studio_batch::Then<bool>| {
                                match forced.as_ref().as_deref() {
                                    Some(a) => then(a == "save"),
                                    None => crate::shell::must_confirm_then(title, text, act, then),
                                }
                            },
                        )
                    },
                    pick_files: Rc::new(move |then: crate::studio_batch::Then<Vec<PathBuf>>| {
                        crate::shell::open_files_then(
                            0,
                            &karastella_shell::OpenOptions {
                                common: karastella_shell::Common {
                                    title: Some(tb("加入檔案")),
                                    client_guid: Some(0x6B6F746F_6E6F_6861_0007_000000000001),
                                    ..Default::default()
                                },
                                filters: vec![
                                    karastella_shell::Filter {
                                        name: crate::tc("Document", "", "歌詞檔"),
                                        patterns: lyric_patterns(),
                                    },
                                    karastella_shell::Filter {
                                        name: crate::tc("Document", "", "所有檔案"),
                                        patterns: vec!["*.*".into()],
                                    },
                                ],
                                multi: true,
                                ..Default::default()
                            },
                            then,
                        );
                    }),
                    pick_folder: Rc::new(
                        move |then: crate::studio_batch::Then<Option<PathBuf>>| {
                            crate::shell::pick_folder_then(
                                0,
                                &karastella_shell::Common {
                                    title: Some(tb("加入資料夾")),
                                    client_guid: Some(0x6B6F746F_6E6F_6861_0007_000000000002),
                                    ..Default::default()
                                },
                                then,
                            );
                        },
                    ),
                };
                let b = if meta {
                    // 整理的選項只看全域設定（Qt 版 effective(settings, None)）
                    let layer = layer.clone();
                    Batch::new_meta(
                        host,
                        Rc::new(move |path: &[&str]| {
                            layer.get().and_then(|l| l.get(path).cloned())
                        }),
                    )
                } else {
                    Batch::new(host)
                }
                .map_err(|e| eprintln!("批次轉換開不起來：{e}"))
                .ok()?;
                *cell.borrow_mut() = Some(b.clone());
                Some(b)
            },
        )
    };
    let mkb = make_batch.clone();
    // 工具 ▸ 同曲多版本對齊…（design/dialogs §9；Qt 版 align.py）：第一次按才建，
    // 關了再開沿用清單。選檔、選資料夾、是／否和批次轉換同一組
    let make_align = {
        let (layer, cfg, w, forced) = (
            layer.clone(),
            cfg.clone(),
            ui.as_weak(),
            unsaved_answer.clone(),
        );
        let cell = align_cell.clone();
        Rc::new(move || -> Option<Rc<crate::studio_align::Align>> {
            use crate::studio_align::{Align, Host};
            if let Some(a) = cell.borrow().clone() {
                return Some(a);
            }
            let ta = |s: &str| crate::tc("Align", "", s);
            // 只看全域（Qt 版 effective(settings, None)）
            let settings = {
                let layer = layer.clone();
                Rc::new(move || {
                    karastella_core::settings::Settings::resolve(&[&layer
                        .get()
                        .cloned()
                        .unwrap_or_default()])
                })
            };
            let a = Align::new(Host {
                workdir: {
                    let layer = layer.clone();
                    Rc::new(move || workdir_of(layer.get()))
                },
                config_dir: {
                    let cfg = cfg.clone();
                    Rc::new(move || cfg.as_deref().map(|d| d.path().to_path_buf()))
                },
                settings: settings.clone(),
                join: {
                    let settings = settings.clone();
                    Rc::new(move || {
                        let j = settings().artist_join.as_str().to_string();
                        if j.is_empty() { "、".into() } else { j }
                    })
                },
                status: {
                    let w = w.clone();
                    Rc::new(move |m: &str| {
                        if let Some(ui) = w.upgrade() {
                            ui.set_status(m.into());
                        }
                    })
                },
                confirm: {
                    let forced = forced.clone();
                    Rc::new(
                        move |title: &str,
                              text: &str,
                              act: &str,
                              then: crate::studio_batch::Then<bool>| {
                            match forced.as_ref().as_deref() {
                                Some(a) => then(a == "save"),
                                None => crate::shell::must_confirm_then(title, text, act, then),
                            }
                        },
                    )
                },
                pick_files: Rc::new(move |then: crate::studio_batch::Then<Vec<PathBuf>>| {
                    crate::shell::open_files_then(
                        0,
                        &karastella_shell::OpenOptions {
                            common: karastella_shell::Common {
                                title: Some(ta("加入檔案")),
                                client_guid: Some(0x6B6F746F_6E6F_6861_0007_000000000001),
                                ..Default::default()
                            },
                            filters: vec![
                                karastella_shell::Filter {
                                    name: crate::tc("Document", "", "歌詞檔"),
                                    patterns: lyric_patterns(),
                                },
                                karastella_shell::Filter {
                                    name: crate::tc("Document", "", "所有檔案"),
                                    patterns: vec!["*.*".into()],
                                },
                            ],
                            multi: true,
                            ..Default::default()
                        },
                        then,
                    );
                }),
                pick_folder: Rc::new(move |then: crate::studio_batch::Then<Option<PathBuf>>| {
                    crate::shell::pick_folder_then(
                        0,
                        &karastella_shell::Common {
                            title: Some(ta("加入資料夾")),
                            client_guid: Some(0x6B6F746F_6E6F_6861_0007_000000000002),
                            ..Default::default()
                        },
                        then,
                    );
                }),
            })
            .map_err(|e| eprintln!("同曲多版本對齊開不起來：{e}"))
            .ok()?;
            *cell.borrow_mut() = Some(a.clone());
            Some(a)
        })
    };
    let mka = make_align.clone();
    let bq = batch_cell.clone();
    let (bmq, alq) = (batch_meta_cell.clone(), align_cell.clone());
    let stp = stamp.clone();
    // 打點區與打點鈕：按下的瞬間蓋章（讀時鐘是第一個動作），和打點鍵同一條路
    {
        let (stp, tap) = (stamp.clone(), tap.clone());
        let g = ui.global::<StudioTransport>();
        g.on_stamp(move || {
            if tap.borrow().active() {
                stp(false);
            }
        });
        let t = |s: &str| slint::SharedString::from(crate::tc("Tapping", "", s));
        g.set_pad_texts(slint::ModelRc::new(slint::VecModel::from(vec![
            t("打點"),
            t("打點（左手）"),
            t("打點（右手）"),
            t("打點區"),
            t("收起"),
            t("展開"),
            t("更多"),
            t("速度"),
        ])));
    }
    // 歌詞 ▸ 軌（Qt 版 tracks.py）
    // 檢視 ▸ 面板 ▸ 翻譯（Qt 版 translation_panel.py）
    type JumpTo = Rc<RefCell<Option<Rc<dyn Fn(karastella_core::edit::selection::Selection)>>>>;
    let pp_jump: JumpTo = Rc::default();
    let pairpanel =
        {
            use crate::studio_translation::{Host, Panel};
            let (doc1, w, j) = (doc.clone(), ui.as_weak(), pp_jump.clone());
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            Panel::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                // 跳至某一軌的某一行：和「移至」同一條路（換選取、捲到那一列、重畫）
                jump: Rc::new(move |track, line| {
                    use karastella_core::edit::selection::{Selection, Station};
                    let f = j.borrow().clone();
                    if let Some(f) = f {
                        f(Selection::at(track, line, Station::Head));
                    }
                }),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
            })
        };
    pairpanel.attach(&ui);
    *pairpanel_late.borrow_mut() = Some(pairpanel.clone());
    let tracks =
        {
            use crate::studio_tracks::{Host, Tracks};
            let doc1 = doc.clone();
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, holder) = (ui.as_weak(), impact_dlg.clone());
            Tracks::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                keep_impact: Rc::new(move |d| *holder.borrow_mut() = Some(d)),
                // 「翻譯」面板的目前軌
                panel_track: {
                    let pp = pairpanel.clone();
                    Rc::new(move || pp.current_track())
                },
            })
        };
    let trk = tracks.clone();
    *tracks_late.borrow_mut() = Some(tracks.clone());
    // 歌詞 ▸ 讀音、檢視 ▸ 讀音顯示（Qt 版 readings.py）
    let reading =
        {
            use crate::studio_reading::{Host, Reading};
            let doc1 = doc.clone();
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, holder) = (ui.as_weak(), impact_dlg.clone());
            Reading::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                keep_impact: Rc::new(move |d| *holder.borrow_mut() = Some(d)),
            })
        };
    let rdg = reading.clone();
    *reading_late.borrow_mut() = Some(reading.clone());
    // 從全假名文字檔匯入：挑檔與讀檔由主視窗做（經沙箱、唯讀），模組自己不碰檔案系統
    reading.enable_import(
        Rc::new(|then: Box<dyn FnOnce(Option<PathBuf>)>| {
            crate::shell::open_files_then(
                0,
                &karastella_shell::OpenOptions {
                    common: karastella_shell::Common {
                        title: Some(crate::tc("Document", "", "開啟")),
                        client_guid: Some(OPEN_GUID),
                        ..Default::default()
                    },
                    filters: vec![
                        karastella_shell::Filter {
                            name: crate::tc("Document", "", "歌詞檔"),
                            patterns: lyric_patterns(),
                        },
                        karastella_shell::Filter {
                            name: crate::tc("Document", "", "所有檔案"),
                            patterns: vec!["*.*".into()],
                        },
                    ],
                    ..Default::default()
                },
                move |paths| then(paths.into_iter().next()),
            );
        }),
        Rc::new(|path: &Path| {
            karastella_core::sandbox::read_any(path, 4 << 20).map_err(|e| format!("{e:?}"))
        }),
    );
    // 歌詞 ▸ 標註（Qt 版 marks.py）：演唱者、聲部、強調、結尾標記、資訊行。標註不動時間，打點中照樣可以標
    let marks =
        {
            use crate::studio_singers::{Host, Marks};
            let (doc1, w) = (doc.clone(), ui.as_weak());
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let singers_layer = layer.clone();
            Marks::new(Host {
                singers: Rc::new(move || karastella_view::shown::singers_from(singers_layer.get())),
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
            })
        };
    // 狀態列右邊各欄的顯示開關（「檢視 ▸ 狀態列欄位 ▸」與狀態列右鍵；介面狀態 status_fields，和 Qt 版同一個鍵）
    let status_shown = {
        let shown = cfg.as_deref().map_or([true; 7], |d| {
            crate::studio_statusbar::load(
                &karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
                    .state,
            )
        });
        ui.set_status_show(slint::ModelRc::new(slint::VecModel::from(shown.to_vec())));
        Rc::new(std::cell::Cell::new(shown))
    };
    {
        let w = ui.as_weak();
        ui.on_status_command(move |id| {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, &id);
            }
        });
    }
    // 工具 ▸ 慣例 Profile ▸（Qt 版 profiles.py）：清單是動態子選單，
    // 設定檔改過（自己寫的或外面改的）才重填
    let profiles_dirty = Rc::new(std::cell::Cell::new(true));
    let profiles = {
        use crate::studio_profiles::{Host, Profiles};
        let (w, cfg1, dirty) = (ui.as_weak(), cfg.clone(), profiles_dirty.clone());
        let (pf1, pf2) = (profile_file.clone(), profile_file.clone());
        let tp = |s: &str| crate::tc("Profiles", "", s);
        let made = Profiles::new(Host {
            config: cfg.clone(),
            status: Rc::new(move |t: &str| {
                if let Some(ui) = w.upgrade() {
                    ui.set_status(t.into());
                }
            }),
            // 工作目錄照設定檔現在的值（「變更…」之後不用重開）
            workdir: Rc::new(move || {
                workdir_of(
                    cfg1.as_deref()
                        .map(|d| karastella_core::settings::store::load(d).layer)
                        .as_ref(),
                )
            }),
            // 測試給定的回答（--profile-confirm）當場回；沒給時跳詢問框，回答後接著做
            confirm: Rc::new(
                move |title: &str, text: &str, act: &str, then: Then<bool>| match profile_confirm {
                    Some(yes) => then(yes),
                    None => crate::shell::confirm_then(title, text, act, then),
                },
            ),
            pick_export: Rc::new(move |name: &str, wd: &Path, then: Then<Option<PathBuf>>| {
                if let Some(f) = &pf1 {
                    then(Some(f.clone()));
                    return;
                }
                crate::shell::save_file_then(
                    0,
                    &karastella_shell::SaveOptions {
                        common: karastella_shell::Common {
                            title: Some(tp("匯出 Profile")),
                            folder: Some(wd.to_path_buf()),
                            client_guid: Some(PROFILE_GUID),
                            ..Default::default()
                        },
                        filters: vec![karastella_shell::Filter {
                            name: tp("慣例 Profile"),
                            patterns: vec!["*.toml".into()],
                        }],
                        file_name: Some(format!("{name}.toml")),
                        default_extension: Some("toml".into()),
                        overwrite_prompt: true,
                        ..Default::default()
                    },
                    move |saved| then(saved.map(|saved| saved.path)),
                );
            }),
            pick_import: Rc::new(move |then: Then<Option<PathBuf>>| {
                if let Some(f) = &pf2 {
                    then(Some(f.clone()));
                    return;
                }
                crate::shell::open_files_then(
                    0,
                    &karastella_shell::OpenOptions {
                        common: karastella_shell::Common {
                            title: Some(tp("匯入 Profile")),
                            client_guid: Some(PROFILE_GUID),
                            ..Default::default()
                        },
                        filters: vec![karastella_shell::Filter {
                            name: tp("慣例 Profile"),
                            patterns: vec!["*.toml".into()],
                        }],
                        ..Default::default()
                    },
                    move |paths| then(paths.into_iter().next()),
                );
            }),
            // 選單清單在下一次 0.3 秒重填時跟上
            changed: Rc::new(move || dirty.set(true)),
        });
        match made {
            Ok(p) => {
                *p.auto_name.borrow_mut() = profile_name.clone();
                Some(p)
            }
            Err(e) => {
                eprintln!("慣例 Profile 的對話框建不起來：{e}");
                None
            }
        }
    };
    // 工作區（後面才建；「檢視 ▸ 工作區 ▸」與選項的「啟動時的工作區」要列出來）
    let workspaces_late: Rc<RefCell<Option<std::rc::Weak<crate::studio_workspace::Workspaces>>>> =
        Rc::default();
    // 動態子選單（studio-ui §3.3）：檢視 ▸ 翻譯／同時歌詞＝顯示或隱藏軌、歌詞 ▸ 移到軌。
    // 內容每 0.3 秒照文件重算（一樣時不動）；按下時當場用同一個算法重算、照第幾項
    let dyn_timer = slint::Timer::default();
    // 馬上重算一次（計時器放掉之後就沒有了）
    let dyn_fill: std::rc::Weak<dyn Fn()>;
    // 輸出裝置 ▸ 的清單：問系統要一點時間，在背景問——啟動時、之後每 10 秒（插拔耳機）、輸出被系統停掉之後
    let devices: Rc<RefCell<studio_audio::Devices>> = Rc::default();
    let asking: Rc<RefCell<Option<crate::later::Later<studio_audio::Devices>>>> = Rc::default();
    let ask_devices: Rc<dyn Fn()> = {
        let asking = asking.clone();
        Rc::new(move || {
            // 上一次還沒回來（驅動卡住時）就不再問，不會越積越多
            if asking.borrow().is_none() {
                *asking.borrow_mut() = Some(crate::later::Later::spawn(|out| {
                    out.send(studio_audio::Devices::ask());
                }));
            }
        })
    };
    ask_devices();
    {
        use crate::DynItem;
        use karastella_core::ir::TrackRole;
        let (doc, tracks, cc) = (doc.clone(), tracks.clone(), cmds_cell.clone());
        let (mk, ppm) = (marks.clone(), pairpanel.clone());
        let (ssh, wsl) = (status_shown.clone(), workspaces_late.clone());
        let (prf, prd) = (profiles.clone(), profiles_dirty.clone());
        let (rct, devs, aud, ask) = (
            recent.clone(),
            devices.clone(),
            audio.clone(),
            ask_devices.clone(),
        );
        let ticks = Cell::new(0u32);
        let w = ui.as_weak();
        let none = || DynItem {
            title: crate::tc("Tracks", "", "（沒有這種軌）").into(),
            enabled: false,
            checkable: false,
            checked: false,
        };
        let fill: Rc<dyn Fn()> = Rc::new(move || {
            let Some(c) = cc.borrow().clone() else { return };
            c.set_dynamic(
                "menu.view.statusFields",
                crate::studio_statusbar::items(&ssh.get()),
            );
            c.set_dynamic(crate::studio_recent::MENU, rct.menu_items());
            {
                ticks.set(ticks.get() + 1);
                if ticks.get().is_multiple_of(33) {
                    ask();
                }
                let got = asking.borrow().as_ref().and_then(crate::later::Later::take);
                if let Some(got) = got {
                    *asking.borrow_mut() = None;
                    if let Some(v) = got {
                        *devs.borrow_mut() = v;
                    }
                }
                let now = aud.borrow().device.clone();
                let items = devs
                    .borrow()
                    .items
                    .iter()
                    .map(|(id, name)| DynItem {
                        title: name.as_str().into(),
                        enabled: true,
                        checkable: true,
                        checked: *id == now,
                    })
                    .collect();
                c.set_dynamic("menu.play.device", items);
            }
            if let Some(p) = &prf
                && (prd.replace(false) | p.settings_changed())
            {
                c.set_dynamic(crate::studio_profiles::MENU, p.menu_items());
            }
            // 工作區：自訂的接在內建三種後面，目前的打勾
            let ws = wsl.borrow().as_ref().and_then(std::rc::Weak::upgrade);
            if let Some(ws) = &ws {
                if let Some(items) = ws.menu_items() {
                    c.set_dynamic("menu.view.workspace", items);
                }
                let now = ws.current();
                for k in crate::studio_workspace::BUILTIN {
                    c.check(&format!("view.workspace.{k}"), k == now);
                }
            }
            for (menu, roles) in [
                (
                    "menu.view.translation",
                    &[TrackRole::Translation, TrackRole::Romanization][..],
                ),
                ("menu.view.simultaneous", &[TrackRole::Simultaneous][..]),
            ] {
                let items = if doc.borrow().session.is_some() {
                    tracks.view_track_list(roles)
                } else {
                    Vec::new()
                };
                let shown = if items.is_empty() {
                    vec![none()]
                } else {
                    items
                        .iter()
                        .map(|(_, name, on)| DynItem {
                            title: name.replace('&', "&&").into(),
                            enabled: true,
                            checkable: true,
                            checked: *on,
                        })
                        .collect()
                };
                c.set_dynamic(menu, shown);
            }
            let targets = doc.borrow().session.as_ref().map_or_else(Vec::new, |s| {
                if s.selection().line.is_some() {
                    crate::studio_tracks::move_targets(s)
                } else {
                    Vec::new()
                }
            });
            // 原始碼模式中不能改文件
            let editable = !in_source(&w);
            // 沒有別的軌時清單是空的：底下還有「新的軌…」
            let shown = targets
                .iter()
                .map(|(_, name)| DynItem {
                    title: name.replace('&', "&&").into(),
                    enabled: editable,
                    checkable: false,
                    checked: false,
                })
                .collect();
            c.set_dynamic("menu.lyric.moveToTrack", shown);
            // 標註 ▸ 演唱者：照文件的演唱者（勾選三態；部分的不勾）；沒有選取時停用
            let has = doc.borrow().session.is_some();
            let state = if has { mk.state() } else { None };
            let singers = if has { mk.singer_items() } else { Vec::new() };
            c.set_dynamic(
                "menu.lyric.mark.singer",
                singers
                    .iter()
                    .map(|(_, name, on)| DynItem {
                        title: crate::studio_singers::singer_title(name, *on).into(),
                        enabled: editable && state.is_some(),
                        checkable: true,
                        checked: *on == Some(true),
                    })
                    .collect(),
            );
            // 標註指令：可用照目前軌（翻譯、羅馬字軌不標）；勾選照選取的狀態
            let cur = doc
                .borrow()
                .session
                .as_ref()
                .and_then(|s| crate::studio_tracks::current_role(s, ppm.current_track()));
            for id in crate::studio_singers::IDS {
                c.enable(id, crate::studio_singers::enabled(id, has, cur));
                // 沒有選取時都不勾
                let on = state
                    .as_ref()
                    .and_then(|st| crate::studio_singers::check_of(st, id));
                c.check(id, on == Some(true));
            }
        });
        dyn_fill = Rc::downgrade(&fill);
        dyn_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || fill(),
        );
    }
    {
        let (tracks, doc, mks) = (tracks.clone(), doc.clone(), marks.clone());
        let prf = profiles.clone();
        let (ssh, sw, scfg, scc) = (
            status_shown.clone(),
            ui.as_weak(),
            cfg.clone(),
            cmds_cell.clone(),
        );
        // 播放 ▸ 輸出裝置 ▸（Qt 版 transport.py 的 choose_device）：記進設定；載著音訊時換到那個裝置、停在原位，原本在播就接著播
        let choose_device: Rc<dyn Fn(Option<String>)> = {
            let (w, audio, cfg, dress, rt) = (
                ui.as_weak(),
                audio.clone(),
                cfg.clone(),
                dress_player.clone(),
                refresh_transport.clone(),
            );
            let devs = devices.clone();
            let (layer, fresh) = (layer.clone(), fresh_calib.clone());
            Rc::new(move |device: Option<String>| {
                // 已經在這個裝置上播：不動。設定一樣、實際在別的裝置上（拔掉過、開不了）時要換過去
                {
                    let a = audio.borrow();
                    let known = devs.borrow();
                    let want = device.as_ref().or(known.default.as_ref());
                    let on_it = a
                        .transport
                        .as_ref()
                        .is_some_and(|t| Some(&t.device) == want);
                    if a.device == device && (on_it || a.sound.is_none()) {
                        return;
                    }
                }
                let changed = audio.borrow().device != device;
                audio.borrow_mut().device.clone_from(&device);
                println!("輸出裝置：{}", device.as_deref().unwrap_or("系統預設"));
                if let Some(d) = cfg.as_deref().filter(|_| changed) {
                    use karastella_core::settings::{Value, edit::Change};
                    let key = ["audio", "output_device"];
                    let change = device.as_ref().map_or_else(
                        || Change::reset(&key),
                        |x| Change::set(&key, Value::Str(x.clone())),
                    );
                    if let Err(e) = karastella_core::settings::store::save(d, &[change])
                        && let Some(ui) = w.upgrade()
                    {
                        ui.set_status(
                            crate::tc("StatusBar", "", "設定未能儲存（{0}）。")
                                .replace("{0}", &e.diagnostic().code)
                                .into(),
                        );
                    }
                }
                let (sound, epoch) = {
                    let a = audio.borrow();
                    (a.sound.clone(), a.epoch)
                };
                let Some((pcm, duration)) = sound else { return };
                let (w, audio, dress, rt) = (w.clone(), audio.clone(), dress.clone(), rt.clone());
                let (layer, fresh) = (layer.clone(), fresh.clone());
                let to = device.clone();
                // 取樣率不同時要重新轉換
                crate::later::run_then(
                    move || studio_audio::for_device(&pcm, to.as_deref()),
                    || {},
                    move |ready| {
                        let (pos, playing) = {
                            let a = audio.borrow();
                            // 這段時間換了音檔、又選了別的裝置：這一份不要了
                            if a.epoch != epoch || a.device != device {
                                return;
                            }
                            a.transport
                                .as_ref()
                                .map_or((0.0, false), studio_audio::Transport::position)
                        };
                        let opened = ready.map_err(|e| ("backend", e)).and_then(|p| {
                            studio_audio::Transport::open(&p, duration, device.as_deref())
                        });
                        let text = match opened {
                            Ok((t, other_device)) => {
                                // 換到沒校正過的裝置：先提示（studio-ui §2.2 輸出裝置 ▸、tap-flow §6）
                                let uncalibrated =
                                    calibration_ms(layer.get(), fresh.borrow().as_ref(), &t.device)
                                        .is_none();
                                dress(&t);
                                t.seek(pos);
                                if playing {
                                    t.play();
                                }
                                let mut a = audio.borrow_mut();
                                a.transport = Some(t);
                                a.failed = None;
                                a.epoch += 1;
                                if other_device {
                                    Some(studio_audio::output_failed_text("device_not_found"))
                                } else {
                                    uncalibrated.then(|| {
                                        crate::tc(
                                            "Tapping",
                                            "",
                                            "尚未校正此輸出裝置，打點可能有固定偏差（播放 ▸ 延遲校正…）。",
                                        )
                                    })
                                }
                            }
                            // 開不了：原本的那一個照樣播
                            Err((why, e)) => {
                                println!("開不了輸出裝置：{e}");
                                Some(studio_audio::output_failed_text(why))
                            }
                        };
                        if let (Some(ui), Some(text)) = (w.upgrade(), text) {
                            link_calibration(&ui, &text);
                            ui.set_status(text.into());
                        }
                        rt();
                    },
                );
            })
        };
        let (rct, devs, cu, op) = (
            recent.clone(),
            devices.clone(),
            confirm_unsaved.clone(),
            open_path.clone(),
        );
        let wsp = workspaces_late.clone();
        let ccd = cmds_cell.clone();
        Commands::on_dynamic(&ui, move |menu, j, picked| {
            use karastella_core::ir::TrackRole;
            // 選單開著時內容變了（裝置拔掉、檔案開好後最近開啟的順序換了）：第幾項已經不是按下的那一項，不做、說一聲
            if let Some(picked) = picked {
                if let Some(fill) = dyn_fill.upgrade() {
                    fill();
                }
                let same = ccd
                    .borrow()
                    .as_ref()
                    .is_none_or(|c| c.dynamic_titles(menu) == picked);
                if !same {
                    crate::say!("動態子選單：{menu} 的內容變了，不做第 {j} 項");
                    if let Some(ui) = sw.upgrade() {
                        ui.set_status(crate::tc("Menu", "", "選單內容已變更，請重新選擇。").into());
                    }
                    return;
                }
            }
            // 原始碼模式中：會改文件的不做——切回歌詞表時整份照原始碼換上，這裡改的會不見
            if in_source(&sw)
                && matches!(
                    menu,
                    "menu.lyric.mark.singer"
                        | "menu.lyric.moveToTrack"
                        | crate::studio_profiles::MENU
                )
            {
                println!("原始碼模式：{menu} 停用");
                if let Some(ui) = sw.upgrade() {
                    ui.set_status(source_locked_text().into());
                }
                return;
            }
            if menu == "menu.view.workspace" {
                println!("動態子選單：{menu} 第 {j} 項");
                if let Some(ws) = wsp.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
                    ws.menu_pick(j);
                }
                return;
            }
            if menu == "menu.play.device" {
                let pick = devs.borrow().items.get(j).map(|(id, _)| id.clone());
                if let Some(id) = pick {
                    choose_device(id);
                }
                return;
            }
            // 檔案 ▸ 最近開啟 ▸：開那個檔（不在了就從清單拿掉、不問未存變更），最後一項是清除清單
            if menu == crate::studio_recent::MENU {
                use crate::studio_recent::Pick;
                match rct.pick(j) {
                    Some(Pick::Open(p)) => {
                        println!("最近開啟：{}", p.display());
                        let (rct, sw, cu, op) = (rct.clone(), sw.clone(), cu.clone(), op.clone());
                        let look = p.clone();
                        crate::later::run_then(
                            move || look.is_file(),
                            || {},
                            move |there| {
                                if there {
                                    cu(Box::new(move |()| op(&p, Box::new(|_| {}))));
                                } else if let Some(ui) = sw.upgrade() {
                                    ui.set_status(rct.gone(&p).into());
                                }
                            },
                        );
                    }
                    Some(Pick::Cleared(text)) => {
                        if let Some(ui) = sw.upgrade() {
                            ui.set_status(text.into());
                        }
                    }
                    None => {}
                }
                return;
            }
            // 工具 ▸ 慣例 Profile ▸ 的清單：套用那一個
            if menu == crate::studio_profiles::MENU {
                println!("動態子選單：{menu} 第 {j} 項（套用）");
                if let Some(p) = &prf {
                    p.menu_pick(j);
                }
                return;
            }
            // 狀態列欄位 ▸：那一欄顯示或收起，記進介面狀態（讀改寫）
            if menu == "menu.view.statusFields" {
                let mut shown = ssh.get();
                let Some(on) = shown.get_mut(j) else { return };
                *on = !*on;
                ssh.set(shown);
                if let Some(ui) = sw.upgrade() {
                    ui.set_status_show(slint::ModelRc::new(slint::VecModel::from(shown.to_vec())));
                }
                if let Some(c) = scc.borrow().as_ref() {
                    c.set_dynamic(
                        "menu.view.statusFields",
                        crate::studio_statusbar::items(&shown),
                    );
                }
                if let Some(d) = scfg.as_deref() {
                    let mut state = karastella_core::settings::files::load_ui_state(
                        d,
                        std::time::SystemTime::now(),
                    )
                    .state;
                    crate::studio_statusbar::store(&mut state, &shown);
                    if let Err(e) = karastella_core::settings::files::save_ui_state(d, &state)
                        && let Some(ui) = sw.upgrade()
                    {
                        ui.set_status(
                            crate::tc("StatusBar", "", "設定未能儲存（{0}）。")
                                .replace("{0}", &e.diagnostic().code)
                                .into(),
                        );
                    }
                }
                println!(
                    "狀態列欄位：{}",
                    crate::studio_statusbar::KEYS
                        .iter()
                        .zip(shown)
                        .filter(|(_, on)| *on)
                        .map(|(k, _)| *k)
                        .collect::<Vec<_>>()
                        .join("、")
                );
                return;
            }
            // 當場照文件重算那一份清單（和畫面上的同一個算法；不靠計時器那一份，測試與剛改完都對得上）
            let list: Vec<(karastella_core::ir::Id, bool)> = match menu {
                "menu.lyric.mark.singer" => mks
                    .singer_items()
                    .into_iter()
                    .map(|(id, _, on)| (id, on == Some(true)))
                    .collect(),
                "menu.lyric.moveToTrack" => doc
                    .borrow()
                    .session
                    .as_ref()
                    .filter(|s| s.selection().line.is_some())
                    .map(|s| {
                        crate::studio_tracks::move_targets(s)
                            .into_iter()
                            .map(|(id, _)| (id, false))
                            .collect()
                    })
                    .unwrap_or_default(),
                "menu.view.translation" => tracks
                    .view_track_list(&[TrackRole::Translation, TrackRole::Romanization])
                    .into_iter()
                    .map(|(id, _, on)| (id, on))
                    .collect(),
                _ => tracks
                    .view_track_list(&[TrackRole::Simultaneous])
                    .into_iter()
                    .map(|(id, _, on)| (id, on))
                    .collect(),
            };
            let Some((id, on)) = list.get(j).copied() else {
                return;
            };
            let act = match menu {
                "menu.lyric.moveToTrack" => "搬過去",
                _ if on => "隱藏",
                _ => "顯示",
            };
            println!("動態子選單：{menu} 第 {j} 項（{act}）");
            match menu {
                "menu.lyric.mark.singer" => mks.toggle_singer(id),
                "menu.lyric.moveToTrack" => tracks.move_to(id),
                // 勾著＝顯示中；按一下切換
                _ => tracks.set_hidden(id, on),
            }
        });
    }
    // 驗證面板（studio-ui §1.3；Qt 版 validation.py）：另一個視窗，預設不開，
    // 狀態列右邊一直有計數（按了開；和預覽、文字面板一樣）
    let validation = {
        use crate::studio_validation::{FILTERS, Host, Panel};
        let (doc1, layer, audio, tap) = (doc.clone(), layer.clone(), audio.clone(), tap.clone());
        let (rr, rtl, w, cfg2, cc) = (
            refresh_rows.clone(),
            refresh_timeline.clone(),
            ui.as_weak(),
            cfg.clone(),
            cmds_cell.clone(),
        );
        let cc2 = cc.clone();
        Panel::new(
            Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                setting: Rc::new(
                    move |s: &karastella_core::edit::session::Session, path: &[&str]| {
                        effective_value(layer.get(), s, path)
                    },
                ),
                // [reminders] <鍵> = "never"（經核心的設定模組；沒有設定資料夾時 None）
                save_reminder: Rc::new(move |key: &str| {
                    cfg2.as_deref().map(|dir| {
                        karastella_core::settings::store::save(
                            dir,
                            &[karastella_core::settings::edit::Change::set(
                                &["reminders", key],
                                karastella_core::settings::Value::Str("never".into()),
                            )],
                        )
                        .map_err(|e| e.diagnostic().code)
                    })
                }),
                audio_ms: Rc::new(move || {
                    audio
                        .borrow()
                        .transport
                        .as_ref()
                        .map(|t| i64::try_from(t.duration_ms).unwrap_or(i64::MAX))
                }),
                tapping: {
                    let tap = tap.clone();
                    Rc::new(move || tap.borrow().active())
                },
                busy: Rc::new(move || tap.borrow().busy()),
                go: go_to.clone(),
                marked: {
                    let (rr, problems) = (rr.clone(), problems.clone());
                    Rc::new(move |new: studio_table::Problems| {
                        if *problems.borrow() != new {
                            *problems.borrow_mut() = new;
                            rr();
                        }
                    })
                },
                changed: Rc::new(move || {
                    rr();
                    rtl();
                }),
                status: {
                    let w = w.clone();
                    Rc::new(move |m: &str| {
                        if let Some(ui) = w.upgrade() {
                            ui.set_status(m.into());
                        }
                    })
                },
                command: {
                    let w = w.clone();
                    Rc::new(move |id: &str| {
                        if let Some(ui) = w.upgrade() {
                            Commands::trigger(&ui, id);
                        }
                    })
                },
                filters: Rc::new(move || {
                    FILTERS.map(|id| cc.borrow().as_ref().is_none_or(|c| c.is_checked(id)))
                }),
                updated: Rc::new(move |counts: &str, has, dont, skip| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_validation_count(counts.into());
                    }
                    if let Some(c) = cc2.borrow().as_ref() {
                        for id in [
                            "tools.validate.goto",
                            "tools.validate.next",
                            "tools.validate.prev",
                        ] {
                            c.enable(id, has);
                        }
                        c.enable("tools.validate.dontShow", dont);
                        c.enable("tools.validate.skip", skip);
                    }
                }),
            },
            &ui,
        )
        .map_err(|e| eprintln!("驗證面板開不起來：{e}"))
        .ok()
    };
    *validation_late.borrow_mut() = validation.clone();
    if let Some(p) = validation.clone() {
        ui.on_validation_clicked(move || p.show());
    }
    let vp = validation.clone();
    // 選項的歌詞表字型、基準字級、密度（要在文字大小之前：畫面的倍率＝兩者相乘）
    apply_table_look(&ui, layer.get());
    // 檢視 ▸ 文字大小（studio_zoom.rs）：歌詞表、文字面板、翻譯面板各自一份，每個工作區記一份
    let text_zoom = {
        use crate::studio_zoom::{Area, Host, Zoom};
        let (w1, w2, w3) = (ui.as_weak(), ui.as_weak(), ui.as_weak());
        let (cfg1, cfg2, tf, rr) = (
            cfg.clone(),
            cfg.clone(),
            table_focus.clone(),
            refresh_rows.clone(),
        );
        // 沒有設定資料夾時記在記憶體裡
        let memory: Rc<RefCell<serde_json::Map<String, serde_json::Value>>> = Rc::default();
        let memory2 = memory.clone();
        let start = match layer.get().and_then(|l| l.get(&["general", "text_scale"])) {
            Some(karastella_core::settings::Value::Int(p)) => *p,
            _ => 100,
        };
        // 正在用滾輪縮放歌詞表（中心是游標，不是選取）
        let wheeling: Rc<Cell<bool>> = Rc::default();
        let (by_wheel, fol) = (wheeling.clone(), follow.clone());
        let host = Host {
            focus: Rc::new(move || {
                let ui = w1.upgrade()?;
                if ui.global::<crate::StudioTextTab>().get_editing() {
                    Some(Area::Text)
                } else if tf.get() {
                    Some(Area::Table)
                } else {
                    // 翻譯分頁收起來之後，那裡的焦點記號可能還留著
                    let there = ui.get_side_tab() == crate::studio_translation::TAB
                        && ui.global::<crate::StudioPairTab>().get_focused();
                    there.then_some(Area::Translation)
                }
            }),
            apply: Rc::new(move |a, scale| {
                let Some(ui) = w2.upgrade() else { return };
                match a {
                    Area::Table => {
                        // 鍵盤、選單縮放：選到的那一列留在原來的高度（studio-ergonomics §0 第 3 條）；滾輪的中心由畫面自己算
                        let row = |f: &Follow| {
                            f.selected
                                .and_then(|i| f.places.get(i))
                                .map(|p| (p.top, p.height))
                        };
                        let before =
                            row(&fol.borrow()).map(|(top, h)| top + h / 2.0 + ui.get_table_y());
                        studio_table::set_text_scale(scale);
                        ui.global::<StudioTable>()
                            .set_text_scale(studio_table::effective_scale());
                        rr();
                        if let (false, Some(y), Some((top, h))) =
                            (by_wheel.get(), before, row(&fol.borrow()))
                            && (0.0..=ui.get_table_view_h()).contains(&y)
                        {
                            ui.invoke_scroll_table(y - top - h / 2.0);
                        }
                    }
                    Area::Text => ui.global::<crate::StudioTextTab>().set_scale(scale),
                    Area::Translation => ui.global::<crate::StudioPairTab>().set_scale(scale),
                }
            }),
            load_state: Rc::new(move || match cfg1.as_deref() {
                Some(d) => {
                    karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
                        .state
                }
                None => memory.borrow().clone(),
            }),
            save_state: Rc::new(move |st| match cfg2.as_deref() {
                Some(d) => karastella_core::settings::files::save_ui_state(d, st)
                    .map_err(|e| e.diagnostic().code),
                None => {
                    *memory2.borrow_mut() = st.clone();
                    Ok(())
                }
            }),
            status: Rc::new(move |m| {
                if let Some(ui) = w3.upgrade() {
                    ui.set_status(m.into());
                }
            }),
        };
        let z = Zoom::new(host, start, crate::studio_workspace::DEFAULT);
        let notch = |dy: f32| f64::from(dy) / crate::studio_timeline::WHEEL_NOTCH;
        let z1 = z.clone();
        ui.global::<StudioTable>().on_zoom_wheel(move |dy| {
            wheeling.set(true);
            z1.wheel(Area::Table, notch(dy));
            wheeling.set(false);
        });
        let z1 = z.clone();
        ui.global::<crate::StudioPairTab>()
            .on_zoom_wheel(move |dy| z1.wheel(Area::Translation, notch(dy)));
        let z1 = z.clone();
        ui.global::<crate::StudioTextTab>()
            .on_zoom_wheel(move |dy| z1.wheel(Area::Text, notch(dy)));
        let z1 = z.clone();
        ui.on_status_zoom_clicked(move || z1.reset_shown());
        *zoom_late.borrow_mut() = Some(z.clone());
        z
    };
    let tsz = {
        let z = text_zoom.clone();
        move |id: &str| z.run(id)
    };
    // 工具 ▸ 重設所有提醒（Qt 版 options.reset_reminders）：[reminders] 全部拿掉（回到「詢問」），驗證面板重跑
    let reset_reminders = {
        let (w, cfg, vp) = (ui.as_weak(), cfg.clone(), validation.clone());
        Rc::new(move || {
            let Some(dir) = cfg.as_deref() else { return };
            let to = |s: &str| crate::tc("Options", "", s);
            let keys: Vec<Vec<String>> = karastella_core::settings::store::load(dir)
                .layer
                .values
                .keys()
                .filter(|k| k.first().is_some_and(|f| f == "reminders"))
                .cloned()
                .collect();
            let msg = if keys.is_empty() {
                to("沒有需要重設的提醒。")
            } else {
                let changes: Vec<karastella_core::settings::edit::Change> = keys
                    .iter()
                    .map(|k| karastella_core::settings::edit::Change {
                        path: k.clone(),
                        value: None,
                    })
                    .collect();
                match karastella_core::settings::store::save(dir, &changes) {
                    Ok(()) => {
                        if let Some(p) = &vp {
                            p.refresh();
                        }
                        to("已重設 {0} 個提醒。").replace("{0}", &keys.len().to_string())
                    }
                    Err(e) => to("設定未能儲存（{0}）。").replace("{0}", &e.diagnostic().code),
                }
            };
            println!("重設提醒：{msg}");
            if let Some(ui) = w.upgrade() {
                ui.set_status(msg.into());
            }
        })
    };
    let rrm = reset_reminders.clone();
    let vcc = cmds_cell.clone();
    *tidy_late.borrow_mut() = Some(tidy.clone());
    // 切分（Qt 版 segmenting.py）：合併、與前一單位合併（選到讀音段時合併讀音段）、依規則重切、合併 ん 與拉長的母音
    // 打樁：下一次切分用指定的切法（用一次就清掉）
    let seg_override: Rc<RefCell<Option<karastella_core::edit::session::SegAction>>> =
        Rc::default();
    let seg_op = {
        let sov = seg_override.clone();
        let (w, doc, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (holder, tap, layer) = (impact_dlg.clone(), tap.clone(), layer.clone());
        Rc::new(move |id: &'static str| {
            use crate::{studio_impact, studio_seg};
            use karastella_core::edit::selection::Station;
            let Some(ui) = w.upgrade() else { return };
            if tap.borrow().active() {
                ui.set_status(
                    crate::tc(
                        "TapTablet",
                        "",
                        "打點模式中無法變更行；請先離開打點模式（Esc）。",
                    )
                    .into(),
                );
                return;
            }
            let title = studio_seg::title(id);
            let applied = crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title]);
            let rules_of = {
                let layer = layer.clone();
                move |s: &karastella_core::edit::session::Session| {
                    studio_seg::rules(
                        effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                        effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                    )
                }
            };
            // 選到的是一段讀音：合併讀音段
            if matches!(id, "lyric.seg.merge" | "lyric.seg.mergePrev") {
                let kana = doc
                    .borrow()
                    .session
                    .as_ref()
                    .is_some_and(|s| matches!(s.selection().station, Station::Kana(_)));
                if kana {
                    let got = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .map(|s| s.reading_merge(id == "lyric.seg.mergePrev"));
                    let msg = match got {
                        Some(Ok((_, 0))) => crate::tc("Segmenting", "", "合併了讀音段。"),
                        Some(Ok(_)) => crate::tc(
                            "Segmenting",
                            "",
                            "已合併讀音段，並移除後段的時間（可按 Ctrl+Z 復原）。",
                        ),
                        Some(Err(e)) => studio_seg::reading_refusal_text(e),
                        None => return,
                    };
                    rr();
                    pd();
                    rtl();
                    ui.set_status(msg.into());
                    return;
                }
            }
            let reseg = matches!(id, "lyric.seg.resegLine" | "lyric.seg.resegAll");
            let Some(act) = sov
                .borrow_mut()
                .take()
                .or_else(|| studio_seg::action(id, false))
            else {
                return;
            };
            type Packed = (
                u64,
                Vec<studio_impact::Row>,
                Vec<Option<(karastella_core::ir::Id, karastella_core::ir::Id, usize)>>,
                String,
                usize,
            );
            enum Got {
                Refused(karastella_core::edit::session::SegPlanRefusal),
                Applied,
                Preview(Option<Packed>),
            }
            let pack = |s: &karastella_core::edit::session::Session,
                        plan: &karastella_core::edit::session::SegPlan|
             -> Packed {
                let (rows, jumps, losses) = studio_seg::rows(s, plan);
                (
                    plan.revision,
                    rows,
                    jumps,
                    studio_seg::summary(plan, losses),
                    losses,
                )
            };
            // 依規則重切一律先預覽（勾「手動調整過的行也重切」時重算）；其他照核心：不必看的直接套用
            let got = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                let rules = rules_of(s);
                // 合併單位（M）：選了好幾個單位時合成一個（Qt 版 merge_range）
                let act = if id == "lyric.seg.merge" && s.range().is_some() {
                    karastella_core::edit::session::SegAction::MergeRange
                } else {
                    act
                };
                if reseg {
                    s.seg_forget();
                    match s.seg_plan(act, &rules) {
                        Ok(plan) => Got::Preview(Some(pack(s, &plan))),
                        // 只有手動調整過的行會變：照樣開預覽（清單是空的），讓你勾「一併重切」
                        Err(karastella_core::edit::session::SegPlanRefusal::NothingToDo)
                            if studio_seg::action(id, true)
                                .is_some_and(|a| s.seg_plan(a, &rules).is_ok()) =>
                        {
                            Got::Preview(None)
                        }
                        Err(e) => Got::Refused(e),
                    }
                } else {
                    match s.seg_apply(act, &rules) {
                        Ok(Ok(_)) => Got::Applied,
                        Ok(Err(plan)) => Got::Preview(Some(pack(s, &plan))),
                        Err(e) => Got::Refused(e),
                    }
                }
            };
            let preview = match got {
                Got::Refused(karastella_core::edit::session::SegPlanRefusal::NothingToDo)
                    if id == "lyric.seg.kanaMerge" =>
                {
                    ui.set_status(
                        crate::tc(
                            "Segmenting",
                            "",
                            "沒有可合併的 ん 或拉長的母音（請參閱選項「編輯」頁的切分規則）。",
                        )
                        .into(),
                    );
                    return;
                }
                Got::Refused(why) => {
                    println!("切分：{id} 不做（{why:?}）");
                    ui.set_status(studio_seg::refusal_text(why).into());
                    return;
                }
                Got::Applied => {
                    println!("切分：{id} 直接套用");
                    rr();
                    pd();
                    rtl();
                    ui.set_status(applied.into());
                    return;
                }
                Got::Preview(p) => p,
            };
            let rev = Rc::new(std::cell::Cell::new(preview.as_ref().map(|p| p.0)));
            let jumps = Rc::new(RefCell::new(
                preview.as_ref().map(|p| p.2.clone()).unwrap_or_default(),
            ));
            let empty = crate::tc(
                "Segmenting",
                "",
                "沒有需要變更的行（手動調整過的行需勾選上方的選項才會重切）。",
            );
            let (rows, summary, losses) = match &preview {
                Some(p) => (p.1.clone(), p.3.clone(), p.4),
                None => (Vec::new(), empty.clone(), 0),
            };
            println!(
                "切分：{id} 先預覽（{} 列、會丟 {losses} 個時間）",
                rows.len()
            );
            let commit = {
                let (w, doc, rr, pd, rtl, rev) = (
                    w.clone(),
                    doc.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                    rev.clone(),
                );
                let applied = applied.clone();
                move || {
                    let Some(ui) = w.upgrade() else { return };
                    let Some(r) = rev.get() else { return };
                    let res = doc.borrow_mut().session.as_mut().map(|s| s.seg_commit(r));
                    match res {
                        Some(Ok(_)) => {
                            println!("切分：套用");
                            rr();
                            pd();
                            rtl();
                            ui.set_status(applied.clone().into());
                        }
                        Some(Err(why)) => ui.set_status(studio_seg::refusal_text(why).into()),
                        None => {}
                    }
                }
            };
            let jump = {
                let jumps = jumps.clone();
                move |i: usize| {
                    if let Some(Some((_, l, u))) = jumps.borrow().get(i).copied() {
                        studio_impact::jump_to(l, Some(u));
                    }
                }
            };
            match studio_impact::open(&title, &rows, &summary, losses, None, commit, jump) {
                Ok(d) => {
                    if reseg {
                        let (doc, rev, jumps, rules_of, empty) = (
                            doc.clone(),
                            rev.clone(),
                            jumps.clone(),
                            rules_of.clone(),
                            empty.clone(),
                        );
                        studio_impact::with_option(
                            &d,
                            &crate::tc("Segmenting", "", "手動調整過的行也重切(&M)")
                                .replace("(&M)", "")
                                .replace('&', ""),
                            false,
                            move |dlg, on| {
                                let mut dd = doc.borrow_mut();
                                let Some(s) = dd.session.as_mut() else { return };
                                let rules = rules_of(s);
                                let act = studio_seg::action(id, on).expect("重切");
                                match s.seg_plan(act, &rules) {
                                    Ok(plan) => {
                                        let (rows, j, losses) = studio_seg::rows(s, &plan);
                                        rev.set(Some(plan.revision));
                                        *jumps.borrow_mut() = j;
                                        studio_impact::fill(
                                            dlg,
                                            &rows,
                                            &studio_seg::summary(&plan, losses),
                                            losses,
                                            None,
                                        );
                                    }
                                    Err(_) => {
                                        rev.set(None);
                                        jumps.borrow_mut().clear();
                                        studio_impact::fill(dlg, &[], &empty, 0, None);
                                    }
                                }
                            },
                        );
                    }
                    *holder.borrow_mut() = Some(d);
                }
                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
            }
        })
    };
    let so = seg_op.clone();
    // 分割單位…（Qt 版 SplitDialog）：選分割點（與讀音的分割點）→ 核心的 Split；不必看的直接套用、要看的先預覽
    // 開著的分割單位與它的狀態
    type SplitOpen = (
        crate::StudioSplitDialog,
        Rc<RefCell<crate::studio_split::Split>>,
    );
    let split_dlg: Rc<RefCell<Option<SplitOpen>>> = Rc::default();
    let open_split = {
        let (w, doc, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (holder, impact, tap, layer) = (
            split_dlg.clone(),
            impact_dlg.clone(),
            tap.clone(),
            layer.clone(),
        );
        Rc::new(move || {
            use crate::{studio_impact, studio_seg, studio_split};
            let Some(ui) = w.upgrade() else { return };
            if tap.borrow().active() {
                ui.set_status(
                    crate::tc(
                        "TapTablet",
                        "",
                        "打點模式中無法變更行；請先離開打點模式（Esc）。",
                    )
                    .into(),
                );
                return;
            }
            let got = doc
                .borrow()
                .session
                .as_ref()
                .and_then(studio_split::Split::from_session);
            let Some((state, place)) = got else {
                ui.set_status(crate::tc("Segmenting", "", "只有一個字的單位無法分割。").into());
                return;
            };
            let Ok(dlg) = crate::StudioSplitDialog::new() else {
                return;
            };
            studio_split::texts(&dlg, state.kana);
            dlg.set_info(state.info(&place).into());
            dlg.set_has_reading(state.has_reading());
            let st = Rc::new(RefCell::new(state));
            studio_split::fill(&dlg, &st.borrow_mut().view());
            let refill = {
                let (st, wk) = (st.clone(), dlg.as_weak());
                Rc::new(move || {
                    if let Some(d) = wk.upgrade() {
                        let v = st.borrow_mut().view();
                        studio_split::fill(&d, &v);
                    }
                })
            };
            {
                let (st, rf) = (st.clone(), refill.clone());
                dlg.on_gap(move |i| {
                    st.borrow_mut()
                        .toggle(usize::try_from(i).unwrap_or(usize::MAX));
                    rf();
                });
            }
            {
                let (st, rf) = (st.clone(), refill.clone());
                dlg.on_rgap(move |i| {
                    st.borrow_mut()
                        .rtoggle(usize::try_from(i).unwrap_or(usize::MAX));
                    rf();
                });
            }
            {
                let (st, rf) = (st.clone(), refill.clone());
                dlg.on_whole_toggled(move |on| {
                    st.borrow_mut().whole = on;
                    rf();
                });
            }
            {
                let (st, rf) = (st.clone(), refill.clone());
                dlg.on_keep_toggled(move |on| {
                    st.borrow_mut().keep = on;
                    rf();
                });
            }
            let wk = dlg.as_weak();
            dlg.on_cancel(move || {
                if let Some(d) = wk.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
            });
            // 套用：照狀態的 Split 動作走切分的同一條路
            {
                let (wk, st) = (dlg.as_weak(), st.clone());
                let (w, doc, rr, pd, rtl, impact, layer) = (
                    w.clone(),
                    doc.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                    impact.clone(),
                    layer.clone(),
                );
                dlg.on_apply(move || {
                    if !st.borrow_mut().view().can_apply {
                        return;
                    }
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                    let Some(ui) = w.upgrade() else { return };
                    let same = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .is_some_and(|s| st.borrow().return_to(s));
                    if !same {
                        ui.set_status(
                            crate::tc("Segmenting", "", "文件已變更，請重新執行。").into(),
                        );
                        return;
                    }
                    // 一段讀音：不必看的，直接切
                    if st.borrow().kana {
                        let got = doc
                            .borrow_mut()
                            .session
                            .as_mut()
                            .map(|s| st.borrow().split_kana(s));
                        let Some((cuts, why)) = got else { return };
                        if cuts > 0 {
                            println!("分割讀音段：{cuts} 刀");
                            rr();
                            pd();
                            rtl();
                        }
                        let text = match why {
                            Some(e) if cuts == 0 => studio_seg::reading_refusal_text(e),
                            _ => studio_split::kana_done_text(cuts),
                        };
                        ui.set_status(text.into());
                        return;
                    }
                    let title = studio_seg::title("lyric.seg.split");
                    let applied = crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title]);
                    let act = st.borrow().action();
                    let got = {
                        let mut d = doc.borrow_mut();
                        let Some(s) = d.session.as_mut() else { return };
                        let rules = studio_seg::rules(
                            effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                            effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                        );
                        match s.seg_apply(act, &rules) {
                            Ok(Ok(_)) => Ok(None),
                            Ok(Err(plan)) => {
                                let (rows, jumps, losses) = studio_seg::rows(s, &plan);
                                Ok(Some((
                                    plan.revision,
                                    rows,
                                    jumps,
                                    studio_seg::summary(&plan, losses),
                                    losses,
                                )))
                            }
                            Err(e) => Err(e),
                        }
                    };
                    match got {
                        Err(why) => ui.set_status(studio_seg::refusal_text(why).into()),
                        Ok(None) => {
                            println!("分割單位：直接套用");
                            rr();
                            pd();
                            rtl();
                            ui.set_status(applied.into());
                        }
                        Ok(Some((rev, rows, jumps, summary, losses))) => {
                            println!(
                                "分割單位：先預覽（{} 列、會丟 {losses} 個時間）",
                                rows.len()
                            );
                            let commit = {
                                let (w, doc, rr, pd, rtl, applied) = (
                                    w.clone(),
                                    doc.clone(),
                                    rr.clone(),
                                    pd.clone(),
                                    rtl.clone(),
                                    applied.clone(),
                                );
                                move || {
                                    let Some(ui) = w.upgrade() else { return };
                                    let res = doc
                                        .borrow_mut()
                                        .session
                                        .as_mut()
                                        .map(|s| s.seg_commit(rev));
                                    match res {
                                        Some(Ok(_)) => {
                                            rr();
                                            pd();
                                            rtl();
                                            ui.set_status(applied.clone().into());
                                        }
                                        Some(Err(why)) => {
                                            ui.set_status(studio_seg::refusal_text(why).into())
                                        }
                                        None => {}
                                    }
                                }
                            };
                            let jump = {
                                move |i: usize| {
                                    if let Some(Some((_, l, u))) = jumps.get(i).copied() {
                                        studio_impact::jump_to(l, Some(u));
                                    }
                                }
                            };
                            match studio_impact::open(
                                &title, &rows, &summary, losses, None, commit, jump,
                            ) {
                                Ok(d) => *impact.borrow_mut() = Some(d),
                                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                            }
                        }
                    }
                });
            }
            // 鍵：左右移動、空白鍵切換、Enter 套用、Esc 取消
            {
                let (st, rf, wk) = (st.clone(), refill.clone(), dlg.as_weak());
                dlg.on_key(move |text| {
                    let left: slint::SharedString = slint::platform::Key::LeftArrow.into();
                    let right: slint::SharedString = slint::platform::Key::RightArrow.into();
                    let enter: slint::SharedString = slint::platform::Key::Return.into();
                    let esc: slint::SharedString = slint::platform::Key::Escape.into();
                    let tab: slint::SharedString = slint::platform::Key::Tab.into();
                    let k = if text == left {
                        "left"
                    } else if text == right {
                        "right"
                    } else if text == " " {
                        "space"
                    } else if text == tab {
                        "tab"
                    } else if text == enter {
                        if let Some(d) = wk.upgrade() {
                            d.invoke_apply();
                        }
                        return true;
                    } else if text == esc {
                        if let Some(d) = wk.upgrade() {
                            d.invoke_cancel();
                        }
                        return true;
                    } else {
                        return false;
                    };
                    let took = st.borrow_mut().key(k);
                    rf();
                    took
                });
            }
            let _ = crate::window_stack::show(&dlg);
            crate::raise(dlg.window());
            dlg.invoke_focus_strip();
            println!("分割單位：「{}」", st.borrow().text);
            *holder.borrow_mut() = Some((dlg, st));
        })
    };
    let osp = open_split.clone();
    // 清除時間（Qt 版 editing.clear）：有範圍時清範圍（單位的開始與結束，蓋到第一個、最後一個單位時連行頭、行尾）；否則只清這一站
    let clear_times = {
        let (w, doc, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move || {
            use karastella_core::edit::session::SegAction;
            let Some(ui) = w.upgrade() else { return };
            let title = crate::tc("Editing", "", "清除時間");
            let msg = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                // 多段選取：最後一段只點了一下（沒有拉範圍）時也是每一段都清（time-clipboard §4.4）
                if s.range().is_some() || s.segment_spans().is_some() {
                    let rules = karastella_core::segment::Rules::default();
                    match s.seg_apply(SegAction::ClearRange, &rules) {
                        Ok(Ok(_)) => None,
                        Ok(Err(plan)) => s
                            .seg_commit(plan.revision)
                            .err()
                            .map(crate::studio_seg::refusal_text),
                        Err(e) => Some(crate::studio_seg::refusal_text(e)),
                    }
                } else {
                    let station = s.selection().station;
                    s.apply_time(karastella_core::edit::actions::TimeAction::Clear { station })
                        .err()
                        .map(studio_table::edit_refusal_text)
                }
            };
            rr();
            pd();
            rtl();
            ui.set_status(
                msg.unwrap_or_else(|| {
                    crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title])
                })
                .into(),
            );
        })
    };
    // 在錨點間自動均分（Qt 版 ranges.distribute；dialogs §8）：範圍裡沒有打好的時間就直接補；有的話先預覽，
    // 預設「只補沒有時間的」、另一顆「全部重新均分（會覆寫 N 個）」
    let distribute = {
        let (w, doc, rr, pd, rtl, tap, holder) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            tap.clone(),
            impact_dlg.clone(),
        );
        Rc::new(move || {
            use crate::{studio_impact, studio_seg};
            use karastella_core::edit::session::SegAction;
            let Some(ui) = w.upgrade() else { return };
            if tap.borrow().active() {
                return;
            }
            let title = crate::tc("Ranges", "", "在錨點間自動均分");
            let applied = crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title]);
            let rules = karastella_core::segment::Rules::default();
            let over = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                s.seg_plan(SegAction::Distribute { overwrite: true }, &rules)
                    .ok()
                    .map(|p| {
                        let (rows, jumps, losses) = studio_seg::rows(s, &p);
                        (rows, jumps, losses, p.losses())
                    })
            };
            let overwritten = over.as_ref().map_or(0, |o| o.3);
            if overwritten == 0 {
                // 範圍裡沒有已打的時間：直接補
                let got = doc.borrow_mut().session.as_mut().map(|s| {
                    match s.seg_apply(SegAction::Distribute { overwrite: false }, &rules) {
                        Ok(Ok(_)) => Ok(()),
                        Ok(Err(plan)) => s.seg_commit(plan.revision).map(|_| ()),
                        Err(e) => Err(e),
                    }
                });
                match got {
                    Some(Ok(())) => {
                        rr();
                        pd();
                        rtl();
                        ui.set_status(applied.into());
                    }
                    Some(Err(e)) => ui.set_status(studio_seg::refusal_text(e).into()),
                    None => {}
                }
                return;
            }
            let Some((rows, jumps, losses, _)) = over else {
                return;
            };
            // 套用＝全部重新均分；另一顆＝只補沒有時間的（預設）
            let commit = |overwrite: bool| {
                let (w, doc, rr, pd, rtl, applied) = (
                    w.clone(),
                    doc.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                    applied.clone(),
                );
                move || {
                    let Some(ui) = w.upgrade() else { return };
                    let rules = karastella_core::segment::Rules::default();
                    let res = doc.borrow_mut().session.as_mut().map(|s| {
                        s.seg_plan(SegAction::Distribute { overwrite }, &rules)
                            .and_then(|p| s.seg_commit(p.revision))
                    });
                    match res {
                        Some(Ok(_)) => {
                            rr();
                            pd();
                            rtl();
                            ui.set_status(applied.clone().into());
                        }
                        Some(Err(e)) => ui.set_status(studio_seg::refusal_text(e).into()),
                        None => {}
                    }
                }
            };
            let jump = {
                move |i: usize| {
                    if let Some(Some((_, l, u))) = jumps.get(i).copied() {
                        studio_impact::jump_to(l, Some(u));
                    }
                }
            };
            let summary = crate::tc("Ranges", "", "範圍內已有 {0} 個已標記的時間")
                .replace("{0}", &overwritten.to_string());
            match studio_impact::open(&title, &rows, &summary, losses, None, commit(true), jump) {
                Ok(d) => {
                    d.set_apply_text(
                        crate::tc("Ranges", "", "全部重新均分（會覆寫 {0} 個）(&R)")
                            .replace("{0}", &overwritten.to_string())
                            .replace("(&R)", "")
                            .replace('&', "")
                            .into(),
                    );
                    studio_impact::with_alt(
                        &d,
                        &crate::tc("Ranges", "", "只補沒有時間的(&F)")
                            .replace("(&F)", "")
                            .replace('&', ""),
                        true,
                        commit(false),
                    );
                    *holder.borrow_mut() = Some(d);
                }
                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
            }
        })
    };
    // 選取整行（Qt 版 ranges.select_line）：目前這一行的第一個到最後一個單位（沒有單位的行選行頭）；
    // 第一行／最後一行（Qt 版 ranges：這條軌的第一行、最後一行的行頭）
    let line_select = {
        let (w, doc, rr, rtl, follow) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
            follow.clone(),
        );
        let (tap, go) = (tap.clone(), go_to.clone());
        Rc::new(move |id: &str| {
            use karastella_core::edit::selection::{Selection, Station};
            if id != "edit.selectLine" {
                let to = doc.borrow().session.as_ref().and_then(|s| {
                    let (t, _) = s.selection().line?;
                    let mut lines = (0..s.row_count())
                        .filter_map(|i| s.row_view(i))
                        .filter(|v| {
                            v.track == t
                                && v.kind != karastella_core::edit::groups::RowKind::Reading
                        });
                    let v = if id == "tag.firstLine" {
                        lines.next()
                    } else {
                        lines.last()
                    };
                    v.map(|v| Selection::at(t, v.line, Station::Head))
                });
                if let Some(to) = to {
                    go(to);
                }
                return;
            }
            if tap.borrow().active() {
                return;
            }
            let row = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                let Some((t, l)) = s.selection().line else {
                    return;
                };
                let n = s
                    .row_of(t, l)
                    .and_then(|r| s.row_view(r))
                    .map_or(0, |v| v.units.len());
                if n == 0 {
                    s.select(Selection::at(t, l, Station::Head));
                } else {
                    s.select(Selection::at(t, l, Station::Unit(0)));
                    s.select_to(Selection::at(t, l, Station::Unit(n - 1)));
                }
                s.selection().line.and_then(|(t, l)| s.row_of(t, l))
            };
            if let (Some(r), Some(ui)) = (row, w.upgrade()) {
                let mut f = follow.borrow_mut();
                f.selected = Some(r);
                ui.global::<StudioTable>()
                    .set_selected_row(i32::try_from(r).unwrap_or(-1));
                if let Some(p) = f.places.get(r) {
                    ui.invoke_show_row(p.top, p.height);
                }
            }
            rr();
            rtl();
        })
    };
    let (ctm, dst, lsel) = (clear_times.clone(), distribute.clone(), line_select.clone());
    // 整段平移…、比例縮放…（dialogs §8；Qt 版 transform.py）：每改一個欄位就重新試算，套用＝transform_commit（一步復原）
    let transform_dlg: Rc<RefCell<Option<crate::StudioTransformDialog>>> = Rc::default();
    let open_transform = {
        let (w, doc, rr, pd, rtl, holder) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            transform_dlg.clone(),
        );
        Rc::new(move |scale: bool| {
            use crate::studio_transform::{self as tf, Transform};
            let Some(ui) = w.upgrade() else { return };
            // 多段選取也算有選取範圍（Qt 版 transform.py：selection_range 或 segment_count > 1）
            let Some(has_range) = doc
                .borrow()
                .session
                .as_ref()
                .map(|s| s.range().is_some() || s.segment_count() > 1)
            else {
                return;
            };
            let multi = doc
                .borrow()
                .session
                .as_ref()
                .and_then(crate::studio_multisel::describe);
            let t = ui.global::<StudioTransport>();
            let audio_ms = t
                .get_has_audio()
                .then(|| t.get_duration_ms().round() as i64);
            let Ok(dlg) = crate::StudioTransformDialog::new() else {
                return;
            };
            let st = Rc::new(RefCell::new(Transform::new(scale, has_range, audio_ms)));
            tf::texts(&dlg, &st.borrow());
            // 多段：寫明是哪幾段、每段怎麼動（Qt 版 transform.segments）
            if let Some(info) = &multi {
                let note = format!(
                    "{}\n{}",
                    crate::studio_multisel::transform_note(info, scale),
                    dlg.get_note()
                );
                dlg.set_note(note.into());
            }
            let replan = {
                let (st, doc, wk) = (st.clone(), doc.clone(), dlg.as_weak());
                Rc::new(move || {
                    let Some(d) = wk.upgrade() else { return };
                    {
                        let mut s = st.borrow_mut();
                        s.scope = usize::try_from(d.get_scope_index()).unwrap_or(0);
                        s.mode = usize::try_from(d.get_mode_index()).unwrap_or(0);
                        s.value = d.get_value_text().to_string();
                    }
                    let v = {
                        let mut dd = doc.borrow_mut();
                        let Some(sess) = dd.session.as_mut() else {
                            return;
                        };
                        st.borrow_mut().replan(sess)
                    };
                    tf::fill(&d, &st.borrow(), &v);
                })
            };
            replan();
            {
                let rp = replan.clone();
                dlg.on_changed(move || rp());
            }
            {
                let (rp, st) = (replan.clone(), st.clone());
                dlg.on_delta_edited(move |v| {
                    st.borrow_mut().delta = i64::from(v);
                    rp();
                });
            }
            {
                let (rp, st) = (replan.clone(), st.clone());
                dlg.on_part_toggled(move |i, on| {
                    if let Ok(i) = usize::try_from(i)
                        && i < 7
                    {
                        st.borrow_mut().parts[i] = on;
                    }
                    rp();
                });
            }
            let wk = dlg.as_weak();
            dlg.on_cancel(move || {
                if let Some(d) = wk.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
            });
            {
                let (wk, st, w, doc, rr, pd, rtl) = (
                    dlg.as_weak(),
                    st.clone(),
                    w.clone(),
                    doc.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                );
                dlg.on_apply(move || {
                    let Some(rev) = st.borrow().revision else {
                        return;
                    };
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                    let Some(ui) = w.upgrade() else { return };
                    let res = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .map(|s| s.transform_commit(rev));
                    match res {
                        Some(Ok(_)) => {
                            println!("平移縮放：套用");
                            rr();
                            pd();
                            rtl();
                            let title = crate::tc(
                                "Transform",
                                "",
                                if st.borrow().scale {
                                    "比例縮放"
                                } else {
                                    "整段平移"
                                },
                            );
                            ui.set_status(
                                crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title])
                                    .into(),
                            );
                        }
                        Some(Err(e)) => ui.set_status(tf::refusal_text(e).into()),
                        None => {}
                    }
                });
            }
            let _ = crate::window_stack::show(&dlg);
            crate::raise(dlg.window());
            println!(
                "平移縮放：開（{}）",
                if scale {
                    "比例縮放"
                } else {
                    "整段平移"
                }
            );
            *holder.borrow_mut() = Some(dlg);
        })
    };
    let otf = open_transform.clone();
    // 工具 ▸ 選項…（dialogs §9.2；Qt 版 options.py）：全域經設定模組寫、本專案經 set_project_settings（一步復原）
    let options_dlg: Rc<RefCell<Option<Rc<crate::studio_options::Dialog>>>> = Rc::default();
    *calibrated_late.borrow_mut() = Some(Rc::new({
        let options = options_dlg.clone();
        move |device: &str| {
            let open = options.borrow().clone();
            if let Some(d) = open.filter(|d| crate::window_stack::is_visible(&d.dlg)) {
                d.calibrated(device);
            }
        }
    }));
    // 選項 ▸ 打點 ▸ 手把按鍵…（quick-tap §3；Qt 版 gamepad.py）
    let gamepad_dlg: Rc<RefCell<Option<Rc<crate::studio_gamepad::Dialog>>>> = Rc::default();
    let open_gamepad = {
        let (w, cfg, holder, quick) = (
            ui.as_weak(),
            cfg.clone(),
            gamepad_dlg.clone(),
            quick_late.clone(),
        );
        Rc::new(move || {
            if let Some(d) = holder.borrow().as_ref()
                && crate::window_stack::is_visible(&d.dlg)
            {
                crate::raise(d.dlg.window());
                return;
            }
            let Some(quick) = quick.borrow().clone() else {
                return;
            };
            let w = w.clone();
            *holder.borrow_mut() = crate::studio_gamepad::open(crate::studio_gamepad::Host {
                quick,
                config: cfg.clone(),
                applied: Rc::new(move |saved| {
                    let t = |s: &str| crate::tc("Shortcuts", "", s);
                    let msg = match saved {
                        Some(Ok(())) => crate::tc("Gamepad", "", "手把按鍵已更新。"),
                        Some(Err(code)) => t("快捷鍵未能儲存（{0}）。").replace("{0}", &code),
                        None => t("找不到程式設定資料夾：快捷鍵僅在本次執行期間有效。"),
                    };
                    println!("手把按鍵：確定（{msg}）");
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(msg.into());
                    }
                }),
            });
        })
    };
    let open_options = {
        let check_language = check_language.clone();
        let (pad_keys, calibrate_pad, quick_opt) = (
            open_gamepad.clone(),
            open_calibration.clone(),
            quick_late.clone(),
        );
        let (w, doc, cfg, layer, cdir, holder, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            cfg.clone(),
            layer.clone(),
            config_dir.clone(),
            options_dlg.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (pvl0, keys_opt) = (preview_opt_late.clone(), surface_keys.clone());
        let (workspaces_opt, lyrics_opt, devices_opt) = (
            workspaces_late.clone(),
            deliver_lyrics.clone(),
            devices.clone(),
        );
        Rc::new(move |page: Option<&str>| {
            use crate::studio_options::{self as so, Ctx, Host};
            // 已經開著：換頁、拉到最前
            if let Some(d) = holder.borrow().as_ref()
                && crate::window_stack::is_visible(&d.dlg)
            {
                if let Some(p) = page {
                    d.test_command(&format!("options.page:{p}"));
                }
                crate::raise(d.dlg.window());
                return;
            }
            let (project, proj_allowed) = {
                let dd = doc.borrow();
                match dd.session.as_ref() {
                    Some(s) => (Some(s.project_layer()), s.read_only().is_none()),
                    None => (None, false),
                }
            };
            let ctx = Ctx {
                plugin_options: crate::studio_options::PluginField::all(),
                workdir: workdir_of(layer.get()).map(|p| p.display().to_string()),
                config_path: cdir.as_ref().map(|p| p.display().to_string()),
                // 選項裡的按鈕交給主視窗的這幾個指令（重測＝延遲校正）
                commands: {
                    let mut v: Vec<String> = vec![
                        "play.calibrate".into(),
                        "tools.shortcuts".into(),
                        "tools.plugins".into(),
                        "file.workdir.change".into(),
                        crate::studio_options::PAD_KEYS.into(),
                        crate::studio_options::PAD_CALIBRATE.into(),
                    ];
                    // 桌面歌詞是另一個程式（Windows），或設定頁在播放器裡（Android）
                    if cfg!(any(windows, target_os = "android")) {
                        for c in LYRICS_SETTINGS {
                            v.push(c.0.into());
                        }
                    }
                    v
                },
                // 啟動時的工作區：內建的與自己另存的
                workspaces: workspaces_opt
                    .borrow()
                    .as_ref()
                    .and_then(std::rc::Weak::upgrade)
                    .map(|w| w.entries().into_iter().map(|(k, n, _)| (k, n)).collect())
                    .unwrap_or_default(),
                device: w
                    .upgrade()
                    .map(|ui| ui.get_status_device().to_string())
                    .filter(|x| !x.is_empty()),
                devices: devices_opt
                    .borrow()
                    .items
                    .iter()
                    .filter_map(|(id, name)| Some((id.clone()?, name.replace("&&", "&"))))
                    .collect(),
                plugins: crate::studio_plugins::Host {
                    config: cfg.clone(),
                    workdir: None,
                    program_dir: crate::ext::program_dir(),
                }
                .found()
                .iter()
                .map(|it| {
                    (
                        it.name.clone(),
                        it.version.clone(),
                        crate::studio_plugins::state_text(it),
                    )
                })
                .collect(),
                // 歌詞表能選的字型：這台電腦的字型家族（照名稱排）
                fonts: {
                    let mut v: Vec<String> = crate::installed_families().into_iter().collect();
                    v.sort();
                    v
                },
                ..Ctx::default()
            };
            let set_project = {
                let (doc, rr, pd, rtl) = (doc.clone(), rr.clone(), pd.clone(), rtl.clone());
                Rc::new(move |ch: &[(String, String, Option<serde_json::Value>)]| {
                    use karastella_core::edit::session::ProjectSettingRefusal as R;
                    let res = {
                        let mut dd = doc.borrow_mut();
                        let Some(s) = dd.session.as_mut() else {
                            return Err("no_document".to_string());
                        };
                        s.set_project_settings(ch).map(|_| s.project_layer())
                    };
                    match res {
                        Ok(l) => {
                            rr();
                            pd();
                            rtl();
                            Ok(l)
                        }
                        Err(R::Unchanged) => Err("unchanged".into()),
                        Err(R::ReadOnly) => Err("read_only".into()),
                        Err(R::NotOverridable) => Err("not_overridable".into()),
                        Err(R::Invalid) => Err("invalid".into()),
                    }
                })
                    as Rc<
                        dyn Fn(
                            &[(String, String, Option<serde_json::Value>)],
                        )
                            -> Result<karastella_core::settings::Layer, String>,
                    >
            };
            let written = {
                let (w, cfgw, pvl) = (w.clone(), cfg.clone(), pvl0.clone());
                let (live, keys_now) = (layer.clone(), keys_opt.clone());
                let quick_set = quick_opt.clone();
                let check_language = check_language.clone();
                Rc::new(move |wr: &so::Written| {
                    println!("選項：寫了 全域 {:?}｜本專案 {:?}", wr.global, wr.project);
                    let Some(ui) = w.upgrade() else { return };
                    // 外觀頁的預覽與時間軸：寫好就照設定檔的新值套用
                    let has = |k: &str| wr.global.iter().any(|x| x == k);
                    let fresh = cfgw
                        .as_deref()
                        .map(|d| karastella_core::settings::store::load(d).layer);
                    // 用到時才讀設定的（匯出預設、切分規則、補完設定、曲目資訊、工作目錄、自動存檔間隔…）下次就是新的
                    live.set(fresh.clone());
                    // 兩邊共用的設定：桌面歌詞開著就照新的（lyrics-ui §2）
                    if !wr.global.is_empty() {
                        crate::shell::notify_lyrics("config");
                    }
                    let get = |path: &[&str]| -> Option<String> {
                        match fresh.as_ref().and_then(|l| l.get(path)) {
                            Some(karastella_core::settings::Value::Str(v)) => Some(v.clone()),
                            _ => None,
                        }
                    };
                    if wr.global.iter().any(|k| k.starts_with("editor.seek_step")) {
                        transport_tips(&ui, &keys_now.borrow(), live.get());
                    }
                    let q = quick_set.borrow().clone();
                    if let Some(q) = q {
                        q.reload();
                    }
                    if has("editor.timeline_wheel") {
                        let mode = match get(&["editor", "timeline_wheel"]).as_deref() {
                            Some("horizontal") => 1,
                            Some("zoom") => 2,
                            _ => 0,
                        };
                        ui.global::<StudioTimeline>().set_wheel_mode(mode);
                        println!("選項：即時套用 時間軸的滾輪 {mode}");
                    }
                    if has("editor.table_font")
                        || has("editor.table_font_size")
                        || has("editor.table_density")
                    {
                        // 列高、字型都綁在 StudioTable 的全域屬性上，畫面自己跟著變（不必重建列）
                        apply_table_look(&ui, fresh.as_ref());
                        println!("選項：即時套用 歌詞表的字型、基準字級、密度");
                    }
                    if has("editor.timeline_follow")
                        && let Some(m) = get(&["editor", "timeline_follow"])
                            .filter(|m| matches!(m.as_str(), "page" | "center" | "off"))
                    {
                        Commands::trigger(&ui, &format!("view.timeline.follow.{m}"));
                        println!("選項：即時套用 時間軸跟隨 {m}");
                    }
                    // 空白可視化（開關與樣式）、時間格式、外觀：和選單同一條路（勾選跟著）
                    if has("editor.show_whitespace") || has("editor.whitespace_style") {
                        let shown = !matches!(
                            fresh
                                .as_ref()
                                .and_then(|l| l.get(&["editor", "show_whitespace"])),
                            Some(karastella_core::settings::Value::Bool(false))
                        );
                        let style = studio_table::whitespace_style(fresh.as_ref());
                        let now_on = ui.global::<StudioTable>().get_ws_style() > 0;
                        if shown != now_on {
                            Commands::trigger(&ui, "view.whitespace");
                        } else if shown {
                            ui.global::<StudioTable>().set_ws_style(style);
                        }
                        println!("選項：即時套用 空白可視化 {shown}（樣式 {style}）");
                    }
                    if has("editor.time_format")
                        && let Some(f) = get(&["editor", "time_format"])
                            .filter(|f| matches!(f.as_str(), "mmss" | "seconds"))
                    {
                        Commands::trigger(&ui, &format!("view.timeFormat.{f}"));
                        println!("選項：即時套用 時間格式 {f}");
                    }
                    if has("general.appearance")
                        && let Some(a) = get(&["general", "appearance"])
                            .filter(|a| crate::look::index_of(a).is_some())
                    {
                        Commands::trigger(&ui, &format!("view.appearance.{a}"));
                        println!("選項：即時套用 外觀 {a}");
                    }
                    if wr.global.iter().any(|k| k.starts_with("preview."))
                        && let Some(f) = pvl.borrow().clone()
                    {
                        f("view.preview.reload");
                    }
                    ui.set_status(crate::tc("Options", "", "已套用。").into());
                    if has("general.ui_language")
                        && let Some(l) = fresh.as_ref()
                    {
                        check_language(l);
                    }
                }) as Rc<dyn Fn(&so::Written)>
            };
            let host = Host {
                config: cfg.clone(),
                ctx,
                project,
                proj_allowed,
                // 和選單同一條路（指令表的分派）
                command: {
                    let (w, lyrics) = (w.clone(), lyrics_opt.clone());
                    let (keys, calibrate) = (pad_keys.clone(), calibrate_pad.clone());
                    Rc::new(move |c: &str| {
                        match c {
                            so::PAD_KEYS => return keys(),
                            so::PAD_CALIBRATE => return calibrate(true),
                            _ => {}
                        }
                        if let Some((_, page)) = LYRICS_SETTINGS.iter().find(|x| x.0 == c) {
                            println!("選項：開桌面歌詞設定（{page:?}）");
                            lyrics(LyricsDo::Settings(*page));
                            return;
                        }
                        let ran = w
                            .upgrade()
                            .is_some_and(|ui| crate::studio_menus::Commands::trigger(&ui, c));
                        println!(
                            "選項：執行 {c}（{}）",
                            if ran {
                                "已交給主視窗"
                            } else {
                                "主視窗沒有這個指令"
                            }
                        );
                    })
                },
                set_project,
                written,
                status: {
                    let w = w.clone();
                    Rc::new(move |m: &str| {
                        if let Some(ui) = w.upgrade() {
                            ui.set_status(m.into());
                        }
                    })
                },
                workdir: {
                    let layer = layer.clone();
                    Rc::new(move || workdir_of(layer.get()).map(|p| p.display().to_string()))
                },
                quick: quick_opt.borrow().clone(),
            };
            *holder.borrow_mut() = so::open(host, page);
        })
    };
    let oopt = open_options.clone();
    // 工具 ▸ 鍵盤快捷鍵…（Qt 版 shortcuts.py）
    let shortcuts_dlg: Rc<RefCell<Option<Rc<crate::studio_shortcuts::Dialog>>>> = Rc::default();
    let open_shortcuts = {
        let (w, cfg, holder, cc) = (
            ui.as_weak(),
            cfg.clone(),
            shortcuts_dlg.clone(),
            cmds_cell.clone(),
        );
        let (sk, tips_ui, tips_layer) = (surface_keys.clone(), ui.as_weak(), layer.clone());
        let quick = quick_late.clone();
        Rc::new(move || {
            use crate::studio_shortcuts::{self as sc, Host};
            if let Some(d) = holder.borrow().as_ref()
                && crate::window_stack::is_visible(&d.dlg)
            {
                crate::raise(d.dlg.window());
                return;
            }
            let (w, cc, sk, tips_ui) = (w.clone(), cc.clone(), sk.clone(), tips_ui.clone());
            let (tips_layer, quick) = (tips_layer.clone(), quick.clone());
            let host = Host {
                config: cfg.clone(),
                applied: Rc::new(move |assign, taps, saved| {
                    if let Some(c) = cc.borrow().as_ref() {
                        apply_shortcuts(c, assign);
                    }
                    // 指令面範圍與打點鍵：歌詞表照新的指派；傳輸列的提示也是
                    *sk.borrow_mut() = sc::SurfaceKeys::new(assign, taps);
                    if let Some(ui) = tips_ui.upgrade() {
                        transport_tips(&ui, &sk.borrow(), tips_layer.get());
                    }
                    let q = quick.borrow().clone();
                    if let Some(q) = q {
                        q.hints();
                    }
                    println!(
                        "快捷鍵：確定（{} 項、打點鍵 {:?}）",
                        assign.len(),
                        taps.iter().map(|t| t.name.as_str()).collect::<Vec<_>>()
                    );
                    if let Some(ui) = w.upgrade() {
                        let t = |s: &str| crate::tc("Shortcuts", "", s);
                        ui.set_status(
                            match saved {
                                Some(Ok(())) => t("快捷鍵已更新。"),
                                Some(Err(code)) => {
                                    t("快捷鍵未能儲存（{0}）。").replace("{0}", &code)
                                }
                                None => t("找不到程式設定資料夾：快捷鍵僅在本次執行期間有效。"),
                            }
                            .into(),
                        );
                    }
                }),
            };
            *holder.borrow_mut() = sc::open(host);
        })
    };
    let osc = open_shortcuts.clone();
    // 工具 ▸ 擴充外掛…（Qt 版 pluginsdlg.py；studio_plugins）
    let plugins_dlg: Rc<RefCell<Option<Rc<crate::studio_plugins::Dialog>>>> = Rc::default();
    let open_plugins = {
        let (cfg, layer, holder) = (cfg.clone(), layer.clone(), plugins_dlg.clone());
        Rc::new(move || {
            use crate::studio_plugins::{self as sp, Host};
            if let Some(d) = holder.borrow().as_ref()
                && crate::window_stack::is_visible(&d.dlg)
            {
                crate::raise(d.dlg.window());
                return;
            }
            let host = Host {
                config: cfg.clone(),
                workdir: workdir_of(layer.get()),
                program_dir: crate::ext::program_dir(),
            };
            *holder.borrow_mut() = sp::open(host);
            println!("外掛：打開擴充外掛");
        })
    };
    let opl = open_plugins.clone();
    // 剪下、複製、貼上、刪除（Qt 版 clipboard.py；studio-ui §2.2「編輯」）：剪貼簿同時放純文字、A2 文字（text/x-lrc，PV-29）
    // 與本程式的片段（application/x-kotonoha-fragment+json）——格式名稱和 Qt 版一樣，兩個程式可以互貼。剪下＝複製成功才刪；
    // 刪除：單位用原地改字拿掉那幾個字（會丟時間先預覽），整行用「刪除行」。打點模式中剪下、貼上、刪除停用（複製照常）。
    let clip_op = {
        let (w, doc, rr, pd, rtl, tap, layer, impact, lo) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            tap.clone(),
            layer.clone(),
            impact_dlg.clone(),
            line_op.clone(),
        );
        Rc::new(move |id: &str| {
            use crate::{studio_impact, studio_lineops, studio_seg};
            const FRAGMENT: &str = "application/x-kotonoha-fragment+json";
            const LRC: &str = "text/x-lrc";
            let Some(ui) = w.upgrade() else { return };
            let tc = |s: &str| crate::tc("Clipboard", "", s);
            if id != "edit.copy" && tap.borrow().active() {
                ui.set_status(
                    crate::tc(
                        "TapTablet",
                        "",
                        "打點模式中無法變更行；請先離開打點模式（Esc）。",
                    )
                    .into(),
                );
                return;
            }
            let rules_of = |s: &karastella_core::edit::session::Session| {
                studio_seg::rules(
                    effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                )
            };
            // 複製（剪下也先複製）：成功回 true
            let copy = || -> bool {
                let clip = doc.borrow().session.as_ref().and_then(|s| s.copy_clip());
                let Some(c) = clip else {
                    ui.set_status(tc("先選一行或一段。").into());
                    return false;
                };
                let mut extra: Vec<(&str, &[u8])> = vec![(FRAGMENT, c.json.as_bytes())];
                if !c.lrc.is_empty() {
                    extra.push((LRC, c.lrc.as_bytes()));
                }
                if !crate::shell::set_clipboard(&c.text, &extra) {
                    ui.set_status(
                        tc("⚠ 剪貼簿正由其他程式使用，本次未能複製，請再試一次。")
                            .trim_start_matches(['⚠', ' '])
                            .to_string()
                            .into(),
                    );
                    return false;
                }
                ui.set_status(
                    if c.words > 0 {
                        tc("已複製 {0} 個單位").replace("{0}", &c.words.to_string())
                    } else {
                        tc("已複製 {0} 行").replace("{0}", &c.lines.to_string())
                    }
                    .into(),
                );
                println!("剪貼簿：複製（{} 行、{} 個單位）", c.lines, c.words);
                true
            };
            // 刪除：單位用原地改字拿掉那幾個字；整行用「刪除行」
            let delete = || {
                let text = doc.borrow().session.as_ref().and_then(|s| s.cut_text());
                let Some(text) = text else {
                    lo("lyric.deleteLine");
                    return;
                };
                let got = {
                    let mut d = doc.borrow_mut();
                    let Some(s) = d.session.as_mut() else { return };
                    let rules = rules_of(s);
                    match s.seg_apply(
                        karastella_core::edit::session::SegAction::EditText {
                            text,
                            drop: Vec::new(),
                        },
                        &rules,
                    ) {
                        Ok(Ok(_)) => Ok(None),
                        Ok(Err(plan)) => {
                            let (rows, jumps, losses) = studio_seg::rows(s, &plan);
                            Ok(Some((
                                plan.revision,
                                rows,
                                jumps,
                                studio_seg::summary(&plan, losses),
                                losses,
                            )))
                        }
                        Err(e) => Err(e),
                    }
                };
                match got {
                    Err(e) => ui.set_status(studio_seg::refusal_text(e).into()),
                    Ok(None) => {
                        rr();
                        pd();
                        rtl();
                    }
                    Ok(Some((rev, rows, _jumps, summary, losses))) => {
                        let commit = {
                            let (w, doc, rr, pd, rtl) =
                                (w.clone(), doc.clone(), rr.clone(), pd.clone(), rtl.clone());
                            move || {
                                let res =
                                    doc.borrow_mut().session.as_mut().map(|s| s.seg_commit(rev));
                                if let (Some(Err(e)), Some(ui)) = (&res, w.upgrade()) {
                                    ui.set_status(studio_seg::refusal_text(*e).into());
                                }
                                rr();
                                pd();
                                rtl();
                            }
                        };
                        let title = crate::tc("LineOps", "", "刪除");
                        match studio_impact::open(
                            &title,
                            &rows,
                            &summary,
                            losses,
                            None,
                            commit,
                            |_| {},
                        ) {
                            Ok(d) => *impact.borrow_mut() = Some(d),
                            Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                        }
                    }
                }
            };
            match id {
                "edit.copy" => {
                    copy();
                }
                "edit.cut" => {
                    if copy() {
                        delete();
                    }
                }
                "edit.delete" => delete(),
                "edit.paste" => {
                    let json = crate::shell::get_clipboard_bytes(FRAGMENT)
                        .and_then(|b| String::from_utf8(b).ok());
                    let text = crate::shell::get_clipboard_text().filter(|t| !t.is_empty());
                    if json.is_none() && text.is_none() {
                        ui.set_status(tc("剪貼簿中沒有可貼上的歌詞。").into());
                        return;
                    }
                    let got = {
                        let mut d = doc.borrow_mut();
                        let Some(s) = d.session.as_mut() else { return };
                        let rules = rules_of(s);
                        let text = if json.is_some() {
                            None
                        } else {
                            text.as_deref()
                        };
                        match s.paste_plan(json.as_deref(), text, &rules) {
                            Err(e) => Err(e),
                            Ok(plan) if plan.needs_review => {
                                let (rows, jumps) = studio_lineops::rows(s, &plan);
                                Ok(Some((
                                    plan.revision,
                                    rows,
                                    jumps,
                                    studio_lineops::summary(&plan, s),
                                    plan.losses(),
                                )))
                            }
                            Ok(plan) => s.line_commit(plan.revision).map(|_| None),
                        }
                    };
                    let title = crate::tc("LineOps", "", "貼上");
                    match got {
                        Err(karastella_core::edit::session::LineRefusal::BadClip) => {
                            ui.set_status(tc("無法辨識剪貼簿的內容，未貼上。").into());
                        }
                        Err(karastella_core::edit::session::LineRefusal::NegativeTime) => {
                            ui.set_status(
                                tc("依此文件的全曲偏移換算後，部分時間為負值，未貼上。").into(),
                            );
                        }
                        Err(e) => ui.set_status(studio_lineops::refusal_text(e).into()),
                        Ok(None) => {
                            println!("剪貼簿：貼上");
                            rr();
                            pd();
                            rtl();
                            ui.set_status(
                                crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title])
                                    .into(),
                            );
                        }
                        Ok(Some((rev, rows, _jumps, summary, losses))) => {
                            println!("剪貼簿：貼上先預覽");
                            let commit = {
                                let (w, doc, rr, pd, rtl, title) = (
                                    w.clone(),
                                    doc.clone(),
                                    rr.clone(),
                                    pd.clone(),
                                    rtl.clone(),
                                    title.clone(),
                                );
                                move || {
                                    let res = doc
                                        .borrow_mut()
                                        .session
                                        .as_mut()
                                        .map(|s| s.line_commit(rev));
                                    if let Some(ui) = w.upgrade() {
                                        match res {
                                            Some(Ok(_)) => ui.set_status(
                                                crate::tf(
                                                    "TapTablet",
                                                    "{0}：已套用（Ctrl+Z 復原）",
                                                    &[&title],
                                                )
                                                .into(),
                                            ),
                                            Some(Err(e)) => ui
                                                .set_status(studio_lineops::refusal_text(e).into()),
                                            None => {}
                                        }
                                    }
                                    rr();
                                    pd();
                                    rtl();
                                }
                            };
                            match studio_impact::open(
                                &title,
                                &rows,
                                &summary,
                                losses,
                                None,
                                commit,
                                |_| {},
                            ) {
                                Ok(d) => *impact.borrow_mut() = Some(d),
                                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                            }
                        }
                    }
                }
                _ => {}
            }
        })
    };
    let clp = clip_op.clone();
    // 原地改字（studio-ui §1.8；Qt 版 textedit.py）：F2／Enter、「歌詞 ▸ 編輯此行文字」在選到的那一列開編輯框（游標在行尾）；
    // 套用照核心的試算（tap-flow §6.1：沒有丟失也沒有換掉起點字就直接套用，否則先預覽；換掉起點字的預設保留時間）
    // 改字框打開時游標放在第幾個字前面（None＝行尾；「點一下、停一下」設、開了就清掉；PV-7）
    let edit_caret: Rc<std::cell::Cell<Option<usize>>> = Rc::default();
    let open_line_edit = {
        let caret = edit_caret.clone();
        let (w, doc, follow, tap, target) = (
            ui.as_weak(),
            doc.clone(),
            follow.clone(),
            tap.clone(),
            edit_target.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            if tap.borrow().active() || ui.get_line_editing() {
                return;
            }
            let got = {
                let d = doc.borrow();
                let Some(s) = d.session.as_ref() else { return };
                s.selection().line.and_then(|(t, l)| {
                    let row = s.row_of(t, l)?;
                    let v = s.row_view(row)?;
                    let text: String = v.units.iter().map(|u| u.text.as_str()).collect();
                    Some((t, l, text, row))
                })
            };
            let at = caret.take();
            let Some((t, l, text, row)) = got else {
                ui.set_status(crate::tc("Editing", "", "先選一個單位或行。").into());
                return;
            };
            // 文字框的游標用 UTF-8 位元組算
            let chars = at.unwrap_or_else(|| text.chars().count());
            let bytes = text
                .char_indices()
                .nth(chars)
                .map_or(text.len(), |(b, _)| b);
            let (top, h) = follow
                .borrow()
                .places
                .get(row)
                .map_or((0.0, 48.0), |p| (p.top, p.height));
            ui.invoke_show_row(top, h);
            *target.borrow_mut() = Some((t, l, text.clone()));
            ui.set_line_edit_text(text.into());
            ui.set_line_edit_top(top);
            ui.set_line_edit_height(h);
            ui.set_line_editing(true);
            ui.set_line_edit_caret(i32::try_from(bytes).unwrap_or(0));
            ui.invoke_focus_line_edit();
            println!("原地改字：開（第 {} 列）、游標在第 {chars} 個字前面", row);
        })
    };
    // 「點一下、停一下」（Qt 版 textedit._slow_candidate）：按的是本來就選到的那一站、而且系統的連按兩下間隔內沒再按，
    // 就在那一列開改字框，游標放在點的那個字前面（照點在單位裡的位置，以字元算；PV-6、PV-7）。打點中、已經在改時不開
    {
        let (w, doc, follow, tap, pc, caret, ole, timer) = (
            ui.as_weak(),
            doc.clone(),
            follow.clone(),
            tap.clone(),
            pre_click.clone(),
            edit_caret.clone(),
            open_line_edit.clone(),
            slow_click.clone(),
        );
        ui.global::<StudioTable>()
            .on_unit_pressed(move |row, k, frac| {
                use karastella_core::edit::selection::{Selection, Station};
                timer.stop();
                let Some(ui) = w.upgrade() else { return };
                let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                    return;
                };
                let Some(p) = follow.borrow().places.get(row).copied() else {
                    return;
                };
                let here = Selection::at(p.track, p.line, Station::Unit(k));
                if tap.borrow().active() || ui.get_line_editing() || pc.borrow().0 != Some(here) {
                    return;
                }
                // 點的那個字前面：這個單位之前的字數＋在單位裡的位置
                let Some(at) = doc.borrow().session.as_ref().and_then(|s| {
                    let v = s.row_view(s.row_of(p.track, p.line)?)?;
                    let before: usize =
                        v.units.iter().take(k).map(|u| u.text.chars().count()).sum();
                    let n = v.units.get(k)?.text.chars().count();
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        clippy::cast_precision_loss
                    )]
                    let inner = ((frac.clamp(0.0, 1.0) * n as f32).round() as usize).min(n);
                    Some(before + inner)
                }) else {
                    return;
                };
                let (w, doc, tap, caret, ole) = (
                    w.clone(),
                    doc.clone(),
                    tap.clone(),
                    caret.clone(),
                    ole.clone(),
                );
                let ms = u64::from(crate::double_click_ms());
                timer.start(
                    slint::TimerMode::SingleShot,
                    std::time::Duration::from_millis(ms),
                    move || {
                        let Some(ui) = w.upgrade() else { return };
                        let same = doc
                            .borrow()
                            .session
                            .as_ref()
                            .is_some_and(|s| s.selection() == here);
                        if !same || tap.borrow().active() || ui.get_line_editing() {
                            return;
                        }
                        caret.set(Some(at));
                        ole();
                    },
                );
            });
    }
    // 連按兩下一個單位（PV-5；Qt 版 textedit._double 與 tapping.double_click）：不開改字框；播放頭跳到那一站的時間
    // （沒有時間只選取；沒有音訊不出聲）。打點中只動播放頭，打點游標放回第一下之前的位置、不蓋章
    {
        let aud = audio.clone();
        let (doc, follow, tap, tap_do, pc, timer, pcmd) = (
            doc.clone(),
            follow.clone(),
            tap.clone(),
            tap_do.clone(),
            pre_click.clone(),
            slow_click.clone(),
            play_cmd.clone(),
        );
        ui.global::<StudioTable>()
            .on_unit_double_clicked(move |row, k| {
                use karastella_core::edit::selection::{Selection, Station};
                timer.stop();
                let (Ok(row), Ok(k)) = (usize::try_from(row), usize::try_from(k)) else {
                    return;
                };
                let Some(p) = follow.borrow().places.get(row).copied() else {
                    return;
                };
                let end = doc
                    .borrow()
                    .session
                    .as_ref()
                    .is_some_and(|s| studio_table::station_of_cell(s, row, k) == Station::End);
                let st = if end { Station::End } else { Station::Unit(k) };
                let here = Selection::at(p.track, p.line, st);
                if tap.borrow().active() {
                    // 第一下之前的位置（第二下之前的已經是這一站）
                    let first = pc.borrow().1;
                    if let Some(back) = first.filter(|b| *b != here) {
                        tap_do(&move |s| {
                            Some(match s.tap_click(back) {
                                Ok(_) => crate::tapping::hint_of(s),
                                Err(e) => crate::tapping::refusal_text(&e),
                            })
                        });
                    }
                }
                let t = doc.borrow().session.as_ref().and_then(|s| {
                    let v = s.row_view(s.row_of(p.track, p.line)?)?;
                    if end { v.end } else { v.units.get(k)?.start }
                });
                println!("歌詞表：連按兩下 第 {row} 列第 {k} 個單位、那一站的時間 {t:?}");
                if let Some(ms) = t
                    && aud.borrow().transport.is_some()
                {
                    #[allow(clippy::cast_precision_loss)]
                    pcmd("skip", ms.max(0) as f64);
                }
            });
    }
    // 編輯中每 0.25 秒把框的位置交給輸入法（日文候選視窗才會在框下面）
    let line_edit_ime = slint::Timer::default();
    {
        let w = ui.as_weak();
        line_edit_ime.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(250),
            move || {
                let Some(ui) = w.upgrade() else { return };
                if !ui.get_line_editing() {
                    return;
                }
                let k = ui.window().scale_factor();
                let (x, y) = (ui.get_line_edit_x() * k, ui.get_line_edit_y() * k);
                let (wd, ht) = (ui.get_line_edit_w() * k, ui.get_line_edit_h() * k);
                crate::shell::ime_area(ui.window(), x, y, wd, ht);
            },
        );
    }
    // 改一行的文字（原地改字與取代共用；Qt 版 textedit.commit）：照核心的 SegAction::EditText，沒有丟失也沒有換掉起點字就直接套用，
    // 否則先開影響預覽（「保留這個時間」這一欄只顯示）
    // （`cut`：刪掉被跨單位ルビ蓋到的單位、選了把那份ルビ拆開）
    type TextCut = Option<karastella_core::edit::session::ReadingCut>;
    type CommitText = Rc<dyn Fn(karastella_core::ir::Id, karastella_core::ir::Id, String, TextCut)>;
    let commit_text_as: CommitText = {
        let (w, doc, rr, pd, rtl, layer, impact) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            layer.clone(),
            impact_dlg.clone(),
        );
        Rc::new(move |t, l, text: String, cut: TextCut| {
            use crate::{studio_impact, studio_seg};
            use karastella_core::edit::selection::{Selection, Station};
            use karastella_core::edit::session::SegAction;
            let action = |text: String, drop: Vec<karastella_core::ir::Id>| match &cut {
                Some(cut) => SegAction::EditTextCut {
                    text,
                    drop,
                    cut: cut.clone(),
                },
                None => SegAction::EditText { text, drop },
            };
            let Some(ui) = w.upgrade() else { return };
            let title = crate::tc("TextEditing", "", "編輯此行文字");
            let applied = crate::tf("TapTablet", "{0}：已套用（Ctrl+Z 復原）", &[&title]);
            let got = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                // 編輯中選取被換掉了（例：復原）：照編輯時的那一行
                if s.selection().line != Some((t, l)) {
                    s.select(Selection::at(t, l, Station::Head));
                }
                let rules = studio_seg::rules(
                    effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                );
                match s.seg_apply(action(text.clone(), Vec::new()), &rules) {
                    Ok(Ok(_)) => Ok(None),
                    Ok(Err(plan)) => {
                        let (rows, _jumps, losses) = studio_seg::rows(s, &plan);
                        Ok(Some((
                            plan.revision,
                            rows,
                            studio_seg::summary(&plan, losses),
                            losses,
                            studio_seg::keep_words(&plan),
                        )))
                    }
                    Err(e) => Err(e),
                }
            };
            match got {
                Err(e) => {
                    rr();
                    ui.set_status(studio_seg::refusal_text(e).into());
                }
                Ok(None) => {
                    println!("原地改字：直接套用「{text}」");
                    rr();
                    pd();
                    rtl();
                    ui.set_status(applied.into());
                }
                Ok(Some((rev, rows, summary, losses, keys))) => {
                    println!(
                        "原地改字：先預覽（{} 列、會丟 {losses} 個時間）",
                        rows.len()
                    );
                    let commit = {
                        let (w, doc, rr, pd, rtl, applied) = (
                            w.clone(),
                            doc.clone(),
                            rr.clone(),
                            pd.clone(),
                            rtl.clone(),
                            applied.clone(),
                        );
                        move || {
                            let res = doc.borrow_mut().session.as_mut().map(|s| s.seg_commit(rev));
                            if let Some(ui) = w.upgrade() {
                                match res {
                                    Some(Ok(_)) => ui.set_status(applied.clone().into()),
                                    Some(Err(e)) => {
                                        ui.set_status(studio_seg::refusal_text(e).into())
                                    }
                                    None => {}
                                }
                            }
                            rr();
                            pd();
                            rtl();
                        }
                    };
                    match studio_impact::open(&title, &rows, &summary, losses, None, commit, |_| {})
                    {
                        Ok(d) => {
                            // 「保留這個時間」取消勾選：那個單位的時間不留，照同一行同一段文字重算
                            let (doc, layer, text) = (doc.clone(), layer.clone(), text.clone());
                            let cut = cut.clone();
                            studio_seg::wire_keep(&d, keys, None, move |drop| {
                                let mut dd = doc.borrow_mut();
                                let s = dd.session.as_mut()?;
                                if s.selection().line != Some((t, l)) {
                                    s.select(Selection::at(t, l, Station::Head));
                                }
                                let rules = studio_seg::rules(
                                    effective_value(layer.get(), s, &["editor", "segment_rules"])
                                        .as_ref(),
                                    effective_value(layer.get(), s, &["editor", "latin_split"])
                                        .as_ref(),
                                );
                                let (text, drop) = (text.clone(), drop.to_vec());
                                let again = match &cut {
                                    Some(cut) => SegAction::EditTextCut {
                                        text,
                                        drop,
                                        cut: cut.clone(),
                                    },
                                    None => SegAction::EditText { text, drop },
                                };
                                let plan = s.seg_plan(again, &rules).ok()?;
                                let (rows, _jumps, losses) = studio_seg::rows(s, &plan);
                                Some((
                                    rows,
                                    studio_seg::summary(&plan, losses),
                                    losses,
                                    studio_seg::keep_words(&plan),
                                ))
                            });
                            *impact.borrow_mut() = Some(d);
                        }
                        Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                    }
                }
            }
        })
    };
    // 刪掉被跨單位ルビ蓋到的頭或尾的單位、其他字沒變：先問這份ルビ要拆開還是取消（Qt 版 textedit.commit）
    let commit_text: Rc<dyn Fn(karastella_core::ir::Id, karastella_core::ir::Id, String)> = {
        let (doc, cross, apply) = (doc.clone(), cross_dlg.clone(), commit_text_as.clone());
        Rc::new(move |t, l, text: String| {
            use crate::studio_reading;
            use karastella_core::edit::selection::{Selection, Station};
            use karastella_core::edit::session::{CrossChoice, ReadingCut};
            let offer = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                // 編輯中選取被換掉了（例：復原）：照編輯時的那一行
                if s.selection().line != Some((t, l)) {
                    s.select(Selection::at(t, l, Station::Head));
                }
                studio_reading::deletion_at(s, &text)
            };
            let Some(offer) = offer else {
                apply(t, l, text, None);
                return;
            };
            println!("原地改字：刪掉被跨單位ルビ蓋到的單位，先問");
            let apply = apply.clone();
            let opened = studio_reading::open_cross_reading(&offer, move |choice| {
                let cut = match choice {
                    CrossChoice::Cut { at, keep } => Some(ReadingCut {
                        cuts: vec![at],
                        keep,
                    }),
                    CrossChoice::Drop => None,
                };
                apply(t, l, text.clone(), cut);
            });
            match opened {
                Ok(d) => *cross.borrow_mut() = Some(d),
                Err(e) => println!("跨單位ルビ的對話框打不開（{e}）"),
            }
        })
    };
    {
        let (w, target, ct) = (ui.as_weak(), edit_target.clone(), commit_text.clone());
        let (doc, jump) = (doc.clone(), pp_jump.clone());
        let rr = refresh_rows.clone();
        let away = ui.as_weak();
        ui.on_window_away(move || {
            away.upgrade()
                .is_some_and(|ui| !crate::window_stack::active(&ui))
        });
        ui.on_line_edit_done(move |commit, text| {
            let Some(ui) = w.upgrade() else { return };
            if !ui.get_line_editing() {
                return;
            }
            ui.set_line_editing(false);
            let Some((t, l, before)) = target.borrow_mut().take() else {
                return;
            };
            let text = text.to_string();
            if !commit || text == before {
                println!("原地改字：{}", if commit { "沒有改" } else { "放棄" });
                return;
            }
            // 打字的期間這一行被別的指令改過（分割行、合併、刪除單位）：整行蓋回去會弄壞那一次的結果
            let now = doc.borrow().session.as_ref().and_then(|s| {
                let v = s.row_view(s.row_of(t, l)?)?;
                Some(v.units.iter().map(|u| u.text.as_str()).collect::<String>())
            });
            if now.as_deref() != Some(before.as_str()) {
                println!("原地改字：那一行在打字的期間變了，不套用");
                let why = "此行在輸入期間已變更，輸入的文字未套用。";
                ui.set_status(crate::tc("TextEditing", "", why).into());
                return;
            }
            // 套用會把選取移到改的那一行。使用者已經點了別行（所以框才收掉）：放回去，不然畫面標著那一行，
            // 接著的指令（刪除行、清除時間）卻作用在剛改的這一行
            let there = doc.borrow().session.as_ref().map(|s| s.selection());
            let before = crate::window_stack::waiting(&ui);
            ct(t, l, text);
            let Some(there) = there.filter(|x| x.line != Some((t, l))) else {
                return;
            };
            if crate::window_stack::waiting(&ui) > before {
                // 要看影響預覽：預覽的是改的這一行，畫面的標示跟著它
                let jump = jump.borrow().clone();
                if let Some(jump) = jump {
                    use karastella_core::edit::selection::{Selection, Station};
                    jump(Selection::at(t, l, Station::Head));
                }
                return;
            }
            let back = doc.borrow_mut().session.as_mut().is_some_and(|s| {
                let still = there.line.is_some_and(|(t, l)| s.row_of(t, l).is_some());
                if still {
                    s.select(there);
                }
                still
            });
            if back {
                rr();
            }
        });
    }
    // 尋找、取代、移至（design/dialogs §4；Qt 版 finding.py）：尋找與取代是同一個不強制回應的視窗；接著找從上一次找到的那一處之後
    // （你自己改了選取時從選取找起）；取代走原地改字（commit_text），全部取代一律先預覽；移至時間或軌＋行號
    let find_dlg: Rc<RefCell<Option<crate::StudioFindDialog>>> = Rc::default();
    let finder: Rc<RefCell<crate::studio_find::Finder>> = Rc::default();
    // 選到找到的那一處（和點那個單位同一條路：先選那一列，再選那一站），捲到看得見
    let select_hit = go_to.clone();
    *pp_jump.borrow_mut() = Some(select_hit.clone());
    // 影響預覽按兩下一列（或按 Enter）＝跳至那一行；藏起來的軌上的行不跳
    {
        let (doc, sh) = (doc.clone(), select_hit.clone());
        crate::studio_impact::set_jump(Rc::new(move |line, unit| {
            use karastella_core::edit::selection::{Selection, Station};
            let to = doc.borrow().session.as_ref().and_then(|s| {
                let track = s
                    .document()
                    .tracks
                    .iter()
                    .find(|t| t.lines.iter().any(|l| l.id == line))?
                    .id;
                s.row_of(track, line)?;
                Some(Selection::at(
                    track,
                    line,
                    unit.map_or(Station::Head, Station::Unit),
                ))
            });
            if let Some(to) = to {
                sh(to);
            }
        }));
    }
    // 辨識結果按兩下一項＝跳至那一行（同一條路）
    {
        let sh = select_hit.clone();
        // 依慣例辨識：和開檔時同一份辨識設定（照設定檔現值；沒有設定資料夾＝預設）
        {
            let cfg = cfg.clone();
            recog.enable_convention(Rc::new(move || {
                let layer = cfg
                    .as_deref()
                    .map(|d| karastella_core::settings::store::load(d).layer);
                let settings =
                    karastella_core::settings::Settings::resolve(&layer.iter().collect::<Vec<_>>());
                let mut opts = settings.recognize_options();
                opts.budget.time_limit_ms = Some(settings.split_time_ms);
                opts
            }));
        }
        recog.enable_jump(Rc::new(move |track, line| {
            use karastella_core::edit::selection::{Selection, Station};
            sh(Selection::at(track, line, Station::Head));
        }));
    }
    // 歌詞 ▸ 讀音 ▸ 自動推測讀音…（Qt 版 auto_reading.py；藍圖 bp-auto-reading）
    let autoread: Option<Rc<crate::studio_autoread::AutoRead>> =
        {
            use crate::studio_autoread::{AutoRead, Host};
            let doc1 = doc.clone();
            let (rr, pd, rtl) = (
                refresh_rows.clone(),
                preview_doc.clone(),
                refresh_timeline.clone(),
            );
            let (w, sh) = (ui.as_weak(), select_hit.clone());
            let wcancel = ui.as_weak();
            {
                let w = ui.as_weak();
                ui.on_status_link_clicked(move |id| {
                    if id == DICTIONARY_CANCEL {
                        crate::studio_autoread::cancel_loading();
                    } else if let Some(ui) = w.upgrade() {
                        Commands::trigger(&ui, &id);
                    }
                });
            }
            AutoRead::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        // 載入中的進度一直換：旁邊的「取消」跟著同一則
                        if ui.get_status_link_id() == DICTIONARY_CANCEL {
                            ui.set_status_link_for(m.into());
                        }
                        ui.set_status(m.into());
                    }
                }),
                cancel_text: Rc::new(move |m: &str| {
                    if let Some(ui) = wcancel.upgrade() {
                        let now = ui.get_status();
                        set_status_link(
                            &ui,
                            &now,
                            m,
                            if m.is_empty() { "" } else { DICTIONARY_CANCEL },
                        );
                    }
                }),
                config: cfg.clone(),
                // 測試（--readings-confirm）時照給的答案回答、印出問的內容
                confirm: Rc::new(
                    move |title: &str, text: &str, act: &str, then: Box<dyn FnOnce(bool)>| {
                        match readings_confirm {
                            Some(yes) => {
                                println!("自動推測讀音：問：{}", text.replace('\n', "／"));
                                then(yes);
                            }
                            None => crate::shell::confirm_then(title, text, act, then),
                        }
                    },
                ),
                warn: Rc::new(move |title: &str, text: &str| {
                    if readings_confirm.is_some() {
                        println!("自動推測讀音：警告：{text}");
                    } else {
                        crate::shell::warning_box(title, text);
                    }
                }),
                jump: Rc::new(move |track, line| {
                    use karastella_core::edit::selection::{Selection, Station};
                    sh(Selection::at(track, line, Station::Head));
                }),
            })
            .map_err(|e| eprintln!("自動推測讀音開不起來：{e}"))
            .ok()
        };
    *autoread_slot.borrow_mut() = autoread.clone();
    let ard = autoread.clone();
    // 「翻譯」面板裡的編輯：空格子＝新增配對行、已有的格子＝和歌詞表原地改字同一條路、清空＝刪除那一行
    pairpanel.enable_editing(
        commit_text.clone(),
        {
            let layer = layer.clone();
            Rc::new(
                move |s: &karastella_core::edit::session::Session, path: &[&str]| {
                    effective_value(layer.get(), s, path)
                },
            )
        },
        {
            let holder = impact_dlg.clone();
            Rc::new(move |d| *holder.borrow_mut() = Some(d))
        },
    );
    let ppn = pairpanel.clone();
    let find_say = {
        let (w, holder) = (ui.as_weak(), find_dlg.clone());
        Rc::new(move |text: String| {
            println!("尋找：{text}");
            if let Some(d) = holder.borrow().as_ref() {
                d.set_status(text.clone().into());
            }
            if let Some(ui) = w.upgrade() {
                ui.set_status(text.into());
            }
        })
    };
    // 原始碼模式開著時，尋找與取代對著那一份文字（source-mode；編輯區後面才建，建好放進 `source_find`）
    let source_find: Rc<RefCell<Option<Rc<crate::studio_source::View>>>> = Rc::default();
    // 原始碼裡的每一處：（編輯區, 每一處的位元組範圍, 對話框）；不在原始碼模式、或還沒打要找的字時 None
    type SourceHits = (
        Rc<crate::studio_source::View>,
        Vec<(usize, usize)>,
        crate::StudioFindDialog,
    );
    let source_hits: Rc<dyn Fn() -> Option<SourceHits>> = {
        let (w, holder, view) = (ui.as_weak(), find_dlg.clone(), source_find.clone());
        Rc::new(move || {
            use crate::studio_find as sf;
            let ui = w.upgrade().filter(|ui| ui.get_source_mode())?;
            let (view, d) = (
                view.borrow().clone()?,
                holder
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong)?,
            );
            let o = sf::options(
                d.get_case_sensitive(),
                d.get_width_insensitive(),
                d.get_scope_index(),
            );
            let spans = sf::source_spans(&ui.get_source_text(), &d.get_query(), &o);
            Some((view, spans, d))
        })
    };
    let source_step: Rc<dyn Fn(bool) -> bool> = {
        let (w, hits, say) = (ui.as_weak(), source_hits.clone(), find_say.clone());
        Rc::new(move |forward| {
            use crate::studio_find as sf;
            let Some((view, spans, d)) = hits() else {
                return false;
            };
            match sf::source_next(&spans, view.selection(), forward) {
                None => say(sf::not_found_text(&d.get_query())),
                Some((i, wrapped)) => {
                    let (a, b) = spans[i];
                    view.select(a, b);
                    let line = w.upgrade().map_or(1, |ui| {
                        let text = ui.get_source_text();
                        text.get(..a).map_or(1, |t| t.matches('\n').count() + 1)
                    });
                    say(sf::source_hit_text(line, spans.len(), wrapped, forward));
                }
            }
            true
        })
    };
    // 開尋找／取代的視窗：要等找、取代都建好才能組，先放一個格子，其他地方經它叫
    type OpenFind = Option<Rc<dyn Fn(bool)>>;
    let open_find: Rc<RefCell<OpenFind>> = Rc::default();
    let find_step = {
        let (doc, holder, finder, sh, say, of) = (
            doc.clone(),
            find_dlg.clone(),
            finder.clone(),
            select_hit.clone(),
            find_say.clone(),
            open_find.clone(),
        );
        let in_source_text = source_step.clone();
        Rc::new(move |forward: bool| {
            use crate::studio_find as sf;
            let Some(d) = holder.borrow().as_ref().map(ComponentHandle::clone_strong) else {
                if let Some(f) = of.borrow().as_ref() {
                    f(false);
                }
                return;
            };
            let query = d.get_query().to_string();
            if query.is_empty() {
                if let Some(f) = of.borrow().as_ref() {
                    f(false);
                }
                return;
            }
            if in_source_text(forward) {
                return;
            }
            let o = sf::options(
                d.get_case_sensitive(),
                d.get_width_insensitive(),
                d.get_scope_index(),
            );
            let found = {
                let dd = doc.borrow();
                let Some(s) = dd.session.as_ref() else { return };
                let after = finder.borrow().after(s.selection());
                s.find_next(&query, &o, after, forward)
                    .map(|(h, wrapped)| (h, wrapped, s.find_all(&query, &o).len()))
            };
            let Some((hit, wrapped, total)) = found else {
                finder.borrow_mut().last = None;
                say(sf::not_found_text(&query));
                return;
            };
            sh(sf::station_of(&hit));
            let text = {
                let dd = doc.borrow();
                let Some(s) = dd.session.as_ref() else { return };
                finder.borrow_mut().last = Some((hit.clone(), s.selection()));
                sf::hit_text(s, &hit, total, wrapped, forward)
            };
            say(text);
        })
    };
    // 取代一處讀音：沒有丟時間就直接套用，會丟時間時先開影響預覽（Qt 版 Finding.replace）
    let replace_reading: Rc<dyn Fn(karastella_core::edit::session::ReadingEdit)> = {
        let (w, doc, layer, impact, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            impact_dlg.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move |edit| {
            use crate::{studio_find as sf, studio_impact, studio_seg};
            let got = {
                let mut dd = doc.borrow_mut();
                let Some(s) = dd.session.as_mut() else { return };
                let rules = studio_seg::rules(
                    effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                );
                let act = karastella_core::edit::session::SegAction::EditLines {
                    edits: Vec::new(),
                    readings: vec![edit],
                    drop: Vec::new(),
                };
                s.seg_apply(act, &rules).map(|r| {
                    r.err().map(|plan| {
                        let (rows, _jumps, losses) = studio_seg::rows(s, &plan);
                        let summary = studio_seg::summary(&plan, losses);
                        (plan.revision, rows, summary, losses)
                    })
                })
            };
            let done = {
                let (w, rr, pd, rtl) = (w.clone(), rr.clone(), pd.clone(), rtl.clone());
                move |why: Option<String>| {
                    if let (Some(ui), Some(why)) = (w.upgrade(), why) {
                        ui.set_status(why.into());
                    }
                    rr();
                    pd();
                    rtl();
                }
            };
            match got {
                Err(e) => done(Some(studio_seg::refusal_text(e))),
                Ok(None) => done(None),
                Ok(Some((rev, rows, summary, losses))) => {
                    let doc = doc.clone();
                    let commit = move || {
                        let res = doc.borrow_mut().session.as_mut().map(|s| s.seg_commit(rev));
                        done(match res {
                            Some(Err(e)) => Some(studio_seg::refusal_text(e)),
                            _ => None,
                        });
                    };
                    match studio_impact::open(
                        &sf::reading_title(),
                        &rows,
                        &summary,
                        losses,
                        None,
                        commit,
                        |_| {},
                    ) {
                        Ok(d) => *impact.borrow_mut() = Some(d),
                        Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                    }
                }
            }
        })
    };
    let find_replace = {
        let (doc, holder, finder, step, ct, tap, reading) = (
            doc.clone(),
            find_dlg.clone(),
            finder.clone(),
            find_step.clone(),
            commit_text.clone(),
            tap.clone(),
            replace_reading.clone(),
        );
        let hits = source_hits.clone();
        Rc::new(move || {
            use crate::studio_find as sf;
            if tap.borrow().active() {
                return;
            }
            // 原始碼模式：選到的正好是一處就換掉，再找下一處
            if let Some((view, spans, d)) = hits() {
                if spans.contains(&view.selection()) {
                    view.type_over(&d.get_replacement());
                }
                step(true);
                return;
            }
            let Some(d) = holder.borrow().as_ref().map(ComponentHandle::clone_strong) else {
                return;
            };
            let current = {
                let dd = doc.borrow();
                let Some(s) = dd.session.as_ref() else { return };
                finder.borrow().current(s.selection()).cloned().map(|h| {
                    let new = sf::replaced_line(s, &h, &d.get_replacement());
                    (h, new)
                })
            };
            match current {
                None => step(true),
                Some((h, None)) if h.reading => {
                    finder.borrow_mut().last = None;
                    if let Some(e) = h.reading_edit(&d.get_replacement()) {
                        println!("尋找：取代一處讀音 → 「{}」", e.with);
                        reading(e);
                    }
                    step(true);
                }
                Some((_, None)) => step(true),
                Some((h, Some(new))) => {
                    finder.borrow_mut().last = None;
                    println!("尋找：取代一處 → 「{new}」");
                    ct(h.track, h.line, new);
                    step(true);
                }
            }
        })
    };
    let find_replace_all = {
        let (w, doc, holder, finder, say, layer, impact, rr, pd, rtl, tap) = (
            ui.as_weak(),
            doc.clone(),
            find_dlg.clone(),
            finder.clone(),
            find_say.clone(),
            layer.clone(),
            impact_dlg.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            tap.clone(),
        );
        let hits = source_hits.clone();
        Rc::new(move || {
            use crate::{studio_find as sf, studio_impact, studio_seg};
            if tap.borrow().active() {
                return;
            }
            // 原始碼模式：直接換（切回歌詞表時才預覽整份的改動）
            if let Some((view, spans, d)) = hits() {
                if d.get_query().is_empty() {
                    return;
                }
                let n = view.replace_all(&spans, &d.get_replacement());
                say(if n == 0 {
                    sf::nothing_text()
                } else {
                    sf::source_replaced_text(n)
                });
                return;
            }
            let Some(d) = holder.borrow().as_ref().map(ComponentHandle::clone_strong) else {
                return;
            };
            let query = d.get_query().to_string();
            if query.is_empty() {
                return;
            }
            let o = sf::options(
                d.get_case_sensitive(),
                d.get_width_insensitive(),
                d.get_scope_index(),
            );
            let repl = d.get_replacement().to_string();
            let mut unhidden = false;
            let planned = {
                let mut dd = doc.borrow_mut();
                let Some(s) = dd.session.as_mut() else { return };
                let edits = s.replace_all_texts(&query, &repl, &o);
                let readings = s.replace_all_readings(&query, &repl, &o);
                let count = edits.iter().map(|e| e.3).sum::<usize>() + readings.len();
                let rules = studio_seg::rules(
                    effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                );
                if count == 0 {
                    None
                } else {
                    // 會改到隱藏的軌：先勾回來，看得到改了什麼（studio-ui §1.9）
                    let tracks: Vec<_> = edits
                        .iter()
                        .map(|e| e.0)
                        .chain(readings.iter().map(|r| r.track))
                        .collect();
                    unhidden = s.show_tracks(tracks);
                    let lines: Vec<_> = edits.into_iter().map(|e| (e.0, e.1, e.2)).collect();
                    // 上一次預覽取消時選過留哪一個的不帶過來
                    s.seg_forget();
                    match s.seg_plan(
                        karastella_core::edit::session::SegAction::EditLines {
                            edits: lines.clone(),
                            readings: readings.clone(),
                            drop: Vec::new(),
                        },
                        &rules,
                    ) {
                        Ok(plan) => {
                            let (rows, _jumps, losses) = studio_seg::rows(s, &plan);
                            Some(Ok((
                                count,
                                plan.revision,
                                rows,
                                studio_seg::summary(&plan, losses),
                                losses,
                                (studio_seg::keep_words(&plan), lines, readings, rules),
                            )))
                        }
                        Err(e) => Some(Err(e)),
                    }
                }
            };
            finder.borrow_mut().last = None;
            if unhidden {
                rr();
                rtl();
            }
            match planned {
                None => say(sf::nothing_text()),
                Some(Err(e)) => say(studio_seg::refusal_text(e)),
                Some(Ok((count, rev, rows, summary, losses, (keys, lines, readings, rules)))) => {
                    println!("尋找：全部取代先預覽（{count} 處、{} 列）", rows.len());
                    let commit = {
                        let (w, doc, rr, pd, rtl, say) = (
                            w.clone(),
                            doc.clone(),
                            rr.clone(),
                            pd.clone(),
                            rtl.clone(),
                            say.clone(),
                        );
                        move || {
                            let res = doc.borrow_mut().session.as_mut().map(|s| s.seg_commit(rev));
                            match res {
                                Some(Ok(_)) => say(sf::replaced_text(count)),
                                Some(Err(e)) => {
                                    if let Some(ui) = w.upgrade() {
                                        ui.set_status(studio_seg::refusal_text(e).into());
                                    }
                                }
                                None => {}
                            }
                            rr();
                            pd();
                            rtl();
                        }
                    };
                    match studio_impact::open(
                        &sf::replace_all_title(count),
                        &rows,
                        &summary,
                        losses,
                        Some(count),
                        commit,
                        |_| {},
                    ) {
                        Ok(dlg) => {
                            let doc = doc.clone();
                            studio_seg::wire_keep(&dlg, keys, Some(count), move |drop| {
                                let mut dd = doc.borrow_mut();
                                let s = dd.session.as_mut()?;
                                let plan = s
                                    .seg_plan(
                                        karastella_core::edit::session::SegAction::EditLines {
                                            edits: lines.clone(),
                                            readings: readings.clone(),
                                            drop: drop.to_vec(),
                                        },
                                        &rules,
                                    )
                                    .ok()?;
                                let (rows, _jumps, losses) = studio_seg::rows(s, &plan);
                                Some((
                                    rows,
                                    studio_seg::summary(&plan, losses),
                                    losses,
                                    studio_seg::keep_words(&plan),
                                ))
                            });
                            *impact.borrow_mut() = Some(dlg);
                        }
                        Err(e) => println!("影響預覽：畫面打不開（{e}）"),
                    }
                }
            }
        })
    };
    {
        let (w, holder, finder, step, rep, repall, tap) = (
            ui.as_weak(),
            find_dlg.clone(),
            finder.clone(),
            find_step.clone(),
            find_replace.clone(),
            find_replace_all.clone(),
            tap.clone(),
        );
        *open_find.borrow_mut() = Some(Rc::new(move |replace: bool| {
            use crate::studio_find as sf;
            let Some(main) = w.upgrade() else { return };
            let existing = holder.borrow().as_ref().map(ComponentHandle::clone_strong);
            let d = match existing {
                Some(d) => d,
                None => {
                    let Ok(d) = crate::StudioFindDialog::new() else {
                        return;
                    };
                    {
                        let f = finder.clone();
                        d.on_changed(move || f.borrow_mut().last = None);
                    }
                    {
                        let st = step.clone();
                        d.on_find_next(move || st(true));
                    }
                    {
                        let st = step.clone();
                        d.on_find_prev(move || st(false));
                    }
                    {
                        let r = rep.clone();
                        d.on_replace_one(move || r());
                    }
                    {
                        let r = repall.clone();
                        d.on_replace_all(move || r());
                    }
                    {
                        let wk = d.as_weak();
                        d.on_close_dialog(move || {
                            if let Some(d) = wk.upgrade() {
                                let _ = crate::window_stack::hide(&d);
                            }
                        });
                    }
                    *holder.borrow_mut() = Some(ComponentHandle::clone_strong(&d));
                    d
                }
            };
            sf::texts(&d, replace);
            d.set_can_replace(!tap.borrow().active());
            d.set_scope_enabled(!main.get_source_mode());
            let _ = crate::window_stack::show(&d);
            crate::raise(d.window());
            d.invoke_focus_query();
            println!("尋找：開（{}）", if replace { "取代" } else { "尋找" });
        }));
    }
    let ofd = {
        let of = open_find.clone();
        move |replace: bool| {
            if let Some(f) = of.borrow().as_ref() {
                f(replace);
            }
        }
    };
    let fnx = find_step.clone();
    // 移至…：時間 → 主歌詞裡那個時間所在的行（有音檔時播放頭也移過去）；或軌＋行號
    let goto_dlg: Rc<RefCell<Option<crate::StudioGotoDialog>>> = Rc::default();
    let open_goto = {
        let (w, doc, holder, sh, pc) = (
            ui.as_weak(),
            doc.clone(),
            goto_dlg.clone(),
            select_hit.clone(),
            play_cmd.clone(),
        );
        Rc::new(move || {
            use crate::studio_find::{self as sf, Target};
            use karastella_core::edit::selection::{Selection, Station};
            let Some(ui) = w.upgrade() else { return };
            let Some(tracks) = doc.borrow().session.as_ref().map(sf::goto_tracks) else {
                return;
            };
            let Ok(d) = crate::StudioGotoDialog::new() else {
                return;
            };
            sf::goto_texts(&d);
            let names: Vec<slint::SharedString> =
                tracks.iter().map(|(_, n)| n.clone().into()).collect();
            d.set_tracks(slint::ModelRc::from(names.as_slice()));
            let ids: Rc<Vec<karastella_core::ir::Id>> =
                Rc::new(tracks.iter().map(|(i, _)| *i).collect());
            let target = {
                let (doc, ids) = (doc.clone(), ids.clone());
                Rc::new(move |d: &crate::StudioGotoDialog| {
                    let dd = doc.borrow();
                    let s = dd.session.as_ref()?;
                    let track = usize::try_from(d.get_track_index())
                        .ok()
                        .and_then(|i| ids.get(i).copied());
                    let (t, why) = sf::goto_target(
                        s,
                        d.get_by_time(),
                        &d.get_time_text(),
                        track,
                        d.get_number(),
                    );
                    d.set_status(why.into());
                    d.set_can_go(t.is_some());
                    t
                })
            };
            target(&d);
            {
                let (wk, tg) = (d.as_weak(), target.clone());
                d.on_changed(move || {
                    if let Some(d) = wk.upgrade() {
                        tg(&d);
                    }
                });
            }
            {
                let wk = d.as_weak();
                d.on_cancel(move || {
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                });
            }
            {
                let (wk, tg, doc, sh, pc, w) = (
                    d.as_weak(),
                    target.clone(),
                    doc.clone(),
                    sh.clone(),
                    pc.clone(),
                    w.clone(),
                );
                d.on_go(move || {
                    let Some(d) = wk.upgrade() else { return };
                    let Some(t) = tg(&d) else { return };
                    let _ = crate::window_stack::hide(&d);
                    let got = match t {
                        Target::Time(ms) => {
                            if w.upgrade()
                                .is_some_and(|u| u.global::<StudioTransport>().get_has_audio())
                            {
                                pc("seek", ms as f64);
                            }
                            doc.borrow().session.as_ref().and_then(|s| s.goto_time(ms))
                        }
                        Target::Line(tr, l) => Some((tr, l)),
                    };
                    println!("移至：{t:?} → {got:?}");
                    if let Some((tr, l)) = got {
                        sh(Selection::at(tr, l, Station::Head));
                    }
                    if let Some(ui) = w.upgrade() {
                        ui.invoke_focus_table();
                    }
                });
            }
            let _ = crate::window_stack::show(&d);
            crate::raise(d.window());
            println!("移至：開");
            *holder.borrow_mut() = Some(d);
            let _ = ui;
        })
    };
    let ogt = open_goto.clone();
    // 文字面板（studio-ui §1.4、§4.5；Qt 版 textpanel.py）：整首主歌詞的純文字；套用（Ctrl+Enter）一律先開影響預覽，「你的選擇」可以
    // 取消保留時間、把刪除的行配到新增的行；沒有未套用的變更時跟著歌詞表換。預設收起（PV-32）。
    // 是主視窗右欄的上半部：畫面經 StudioTextTab，開關是 tp-shown
    struct TextPanelState {
        dirty: bool,
        base_revision: Option<u64>,
        shown_revision: Option<u64>,
        /// 顯示的是哪一份文件的字（換文件時一律重填，沒套用的字屬於上一份、不留）
        serial: u64,
    }
    let text_panel: Rc<RefCell<Option<TextPanelState>>> = Rc::default();
    {
        let g = ui.global::<crate::StudioTextTab>();
        crate::studio_textpanel::texts(&g);
        g.set_close_text(crate::tc("Document", "", "關閉").into());
        let w = ui.as_weak();
        g.on_close(move || {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, "view.panel.text");
            }
        });
        // 校對工作區時間軸下面那一條驗證清單的 ×（同 檢視 ▸ 面板 ▸ 驗證）
        let w = ui.as_weak();
        ui.on_va_close(move || {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, "view.panel.validation");
            }
        });
    }
    // 照目前的狀態寫上方的說明、按鈕能不能按；沒有未套用的變更時換成歌詞表的文字（force：不管有沒有未套用的變更都換）
    let text_refresh = {
        let (doc, holder, w) = (doc.clone(), text_panel.clone(), ui.as_weak());
        Rc::new(move |force: bool| {
            use crate::studio_textpanel as stp;
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<crate::StudioTextTab>();
            let mut h = holder.borrow_mut();
            let Some(st) = h.as_mut() else { return };
            let d = doc.borrow();
            let Some(s) = d.session.as_ref() else { return };
            let force = force || st.serial != d.serial;
            st.serial = d.serial;
            if force || !st.dirty {
                if st.shown_revision != Some(s.revision()) || force {
                    g.set_text(s.panel_text().into());
                    g.set_font(stp::main_font(s.document()).into());
                    st.shown_revision = Some(s.revision());
                }
                st.dirty = false;
                st.base_revision = None;
            }
            let changed = st.base_revision.is_some_and(|r| r != s.revision());
            let (note, warn) = stp::note(st.dirty, changed);
            g.set_note(note.into());
            g.set_warn(warn);
            g.set_dirty(st.dirty);
        })
    };
    let text_apply = {
        let (w, doc, holder, layer, impact, rr, pd, rtl, tref) = (
            ui.as_weak(),
            doc.clone(),
            text_panel.clone(),
            layer.clone(),
            impact_dlg.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            text_refresh.clone(),
        );
        Rc::new(move || {
            use crate::{studio_impact, studio_seg, studio_textpanel as stp};
            let Some(ui) = w.upgrade() else { return };
            if ui.get_source_mode() {
                ui.set_status(
                    crate::tc(
                        "TapTablet",
                        "",
                        "原始碼模式中無法使用這個指令；請先切回歌詞表（Ctrl+/）。",
                    )
                    .into(),
                );
                return;
            }
            // 剛換文件、還沒重填時先重填：不可以把上一份的字套進來
            tref(false);
            let text = {
                let h = holder.borrow();
                let Some(st) = h.as_ref() else { return };
                if !st.dirty {
                    return;
                }
                ui.global::<crate::StudioTextTab>().get_text().to_string()
            };
            let choices = Rc::new(RefCell::new(stp::Choices::default()));
            let planned = {
                let mut dd = doc.borrow_mut();
                let Some(s) = dd.session.as_mut() else { return };
                let rules = studio_seg::rules(
                    effective_value(layer.get(), s, &["editor", "segment_rules"]).as_ref(),
                    effective_value(layer.get(), s, &["editor", "latin_split"]).as_ref(),
                );
                let offset = karastella_core::time::offset_of(s.document());
                let lines = main_lines(s);
                s.text_plan(&text, &[], &[], &rules).map(|plan| {
                    let (rows, keys, losses) = stp::rows(&plan, &choices.borrow(), offset, &lines);
                    (
                        plan.revision,
                        rows,
                        keys,
                        losses,
                        stp::summary(&plan, losses),
                        stp::count(&plan),
                        rules,
                        offset,
                    )
                })
            };
            let (rev, rows, keys, losses, summary, n, rules, offset) = match planned {
                Ok(p) => p,
                Err(e) => {
                    if e == karastella_core::edit::session::TextRefusal::Unchanged {
                        if let Some(st) = holder.borrow_mut().as_mut() {
                            st.dirty = false;
                        }
                        tref(true);
                    }
                    println!("文字面板：不套用（{e:?}）");
                    ui.set_status(stp::refusal_text(e).into());
                    return;
                }
            };
            println!(
                "文字面板：先預覽（{} 列、會丟 {losses} 個時間）",
                rows.len()
            );
            let rev = Rc::new(std::cell::Cell::new(rev));
            let commit = {
                let (w, doc, holder, rr, pd, rtl, tref, rev) = (
                    w.clone(),
                    doc.clone(),
                    holder.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                    tref.clone(),
                    rev.clone(),
                );
                move || {
                    let res = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .map(|s| s.text_commit(rev.get()));
                    if let Some(ui) = w.upgrade() {
                        match res {
                            Some(Ok(_)) => {
                                println!("文字面板：已套用");
                                if let Some(st) = holder.borrow_mut().as_mut() {
                                    st.dirty = false;
                                }
                                ui.set_status(
                                    crate::tf(
                                        "TapTablet",
                                        "{0}：已套用（Ctrl+Z 復原）",
                                        &[&crate::tc("TextPanel", "", "套用文字面板的變更")],
                                    )
                                    .into(),
                                );
                            }
                            Some(Err(e)) => ui.set_status(stp::refusal_text(e).into()),
                            None => {}
                        }
                    }
                    rr();
                    pd();
                    rtl();
                    tref(true);
                }
            };
            let title = crate::tc("TextPanel", "", "套用文字面板的變更");
            match studio_impact::open(&title, &rows, &summary, losses, Some(n), commit, |_| {}) {
                Ok(d) => {
                    let keys = Rc::new(RefCell::new(keys));
                    let replan = {
                        let (doc, choices, keys, rev, text) = (
                            doc.clone(),
                            choices.clone(),
                            keys.clone(),
                            rev.clone(),
                            text.clone(),
                        );
                        move |dlg: &crate::StudioImpactDialog| {
                            let mut dd = doc.borrow_mut();
                            let Some(s) = dd.session.as_mut() else { return };
                            let c = choices.borrow().clone();
                            match s.text_plan(&text, &c.pairs(), &c.drop, &rules) {
                                Ok(plan) => {
                                    let lines = main_lines(s);
                                    let (rows, k, losses) = stp::rows(&plan, &c, offset, &lines);
                                    *keys.borrow_mut() = k;
                                    rev.set(plan.revision);
                                    studio_impact::fill(
                                        dlg,
                                        &rows,
                                        &stp::summary(&plan, losses),
                                        losses,
                                        Some(stp::count(&plan)),
                                    );
                                    println!(
                                        "文字面板：重算（配對 {}、不留 {} 個時間、會丟 {losses}）",
                                        c.pairs.len(),
                                        c.drop.len()
                                    );
                                }
                                Err(e) => println!("文字面板：重算不了（{e:?}）"),
                            }
                        }
                    };
                    let replan = Rc::new(replan);
                    let (c1, k1, r1) = (choices.clone(), keys.clone(), replan.clone());
                    let (c2, k2, r2) = (choices.clone(), keys.clone(), replan.clone());
                    studio_impact::with_choices(
                        &d,
                        move |dlg, rows, on| {
                            let keys: Vec<_> = {
                                let all = k1.borrow();
                                rows.iter().filter_map(|&i| all.get(i).cloned()).collect()
                            };
                            let mut changed = false;
                            for key in &keys {
                                changed |= c1.borrow_mut().change(key, Some(on), None);
                            }
                            if changed {
                                r1(dlg);
                            }
                        },
                        move |dlg, i, k| {
                            let key = k2.borrow().get(i).cloned();
                            if let Some(key) = key
                                && c2.borrow_mut().change(&key, None, Some(k))
                            {
                                r2(dlg);
                            }
                        },
                    );
                    *impact.borrow_mut() = Some(d);
                }
                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
            }
        })
    };
    let text_discard = {
        let (holder, tref) = (text_panel.clone(), text_refresh.clone());
        Rc::new(move || {
            if let Some(st) = holder.borrow_mut().as_mut() {
                st.dirty = false;
            }
            tref(true);
            println!("文字面板：捨棄");
        })
    };
    // 檢視 ▸ 文字：右欄上半部開或收起（第一次開時接上回呼、填文字）
    let toggle_text_panel = {
        let (doc, holder, tref, cc, w) = (
            doc.clone(),
            text_panel.clone(),
            text_refresh.clone(),
            cmds_cell.clone(),
            ui.as_weak(),
        );
        let check = move |on: bool| {
            if let Some(c) = cc.borrow().as_ref() {
                c.check("view.panel.text", on);
            }
        };
        {
            let g = ui.global::<crate::StudioTextTab>();
            let (holder, tref, doc) = (holder.clone(), tref.clone(), doc.clone());
            g.on_edited(move |_| {
                {
                    let mut h = holder.borrow_mut();
                    let Some(st) = h.as_mut() else { return };
                    if !st.dirty {
                        st.base_revision = doc.borrow().session.as_ref().map(|s| s.revision());
                    }
                    st.dirty = true;
                }
                tref(false);
            });
            let ta = text_apply.clone();
            g.on_apply(move || ta());
            let td = text_discard.clone();
            g.on_discard(move || td());
        }
        Rc::new(move || -> bool {
            if doc.borrow().session.is_none() {
                return false;
            }
            let Some(ui) = w.upgrade() else { return false };
            let first = holder.borrow().is_none();
            if first {
                *holder.borrow_mut() = Some(TextPanelState {
                    dirty: false,
                    base_revision: None,
                    shown_revision: None,
                    serial: 0,
                });
            }
            tref(first);
            let shown = ui.get_tp_shown();
            ui.set_tp_shown(!shown);
            println!("文字面板：{}", if shown { "收起" } else { "打開" });
            check(!shown);
            !shown
        })
    };
    // 每 0.25 秒：沒有未套用的變更時跟著歌詞表換文字；編輯中把框的位置交給輸入法（候選視窗放在框的左上角附近）
    let text_panel_tick = slint::Timer::default();
    {
        let (tref, w) = (text_refresh.clone(), ui.as_weak());
        text_panel_tick.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(250),
            move || {
                let Some(ui) = w.upgrade() else { return };
                let g = ui.global::<crate::StudioTextTab>();
                if !ui.get_tp_shown() {
                    // 收起來時也要看換了文件沒：上一份沒套用的字已經捨棄，「尚未套用」的記號跟著清掉
                    if g.get_dirty() {
                        tref(false);
                    }
                    return;
                }
                tref(false);
                if !g.get_editing() {
                    return;
                }
                let k = ui.window().scale_factor();
                let (x, y) = (g.get_edit_x() * k, g.get_edit_y() * k);
                let (wd, ht) = (g.get_edit_w() * k, g.get_edit_h() * k);
                crate::shell::ime_area(ui.window(), x, y, wd, ht);
            },
        );
    }
    let (ttp, tap_apply, tap_discard) = (
        toggle_text_panel.clone(),
        text_apply.clone(),
        text_discard.clone(),
    );
    // 原始碼模式（spec/source-mode.md；Qt 版 source_mode.py；studio_source.rs）：歌詞表的位置換成目前匯出格式的原文、直接改；
    // 再切一次時讀回（沒變直接回、變了先預覽：套用／繼續編輯／放棄修改）。原始碼模式中其他會改文件的指令停用
    struct SourceState {
        original: String,
        losses: Vec<(String, usize)>,
        format: String,
        last_edit: Option<std::time::Instant>,
        checked: bool,
        ask: Option<crate::StudioSourceAsk>,
    }
    let source: Rc<RefCell<Option<SourceState>>> = Rc::default();
    // 要換掉文件或結束時人在原始碼模式、文字改過：套用或放棄之後接著做的事（選「繼續編輯」就不做）
    let source_after: Rc<RefCell<Option<Then<()>>>> = Rc::default();
    let source_go_on: Rc<dyn Fn()> = {
        let after = source_after.clone();
        Rc::new(move || {
            let go = after.borrow_mut().take();
            if let Some(go) = go {
                // 對話框的處理做完再接著做
                slint::Timer::single_shot(std::time::Duration::ZERO, move || go(()));
            }
        })
    };
    let source_view = crate::studio_source::View::new(&ui);
    *source_find.borrow_mut() = Some(source_view.clone());
    // 按住 Ctrl 點時間標籤：播放頭移過去（標籤值加全曲偏移；PV-351）
    ui.global::<crate::StudioSourceView>().on_jump({
        let (w, doc, view, aud, pc) = (
            ui.as_weak(),
            doc.clone(),
            source_view.clone(),
            audio.clone(),
            play_cmd.clone(),
        );
        move |x, y| {
            let Some((at, ms)) = view.time_at(x, y) else {
                return -1;
            };
            let Some(ms) = ms else {
                return i32::try_from(at).unwrap_or(0);
            };
            let Some(ui) = w.upgrade() else { return -1 };
            let st = |s: &str| crate::tc("SourceMode", "", s);
            if aud.borrow().transport.is_none() {
                ui.set_status(st("尚未載入音訊，無法跳至此時間。").into());
                return -1;
            }
            let offset = doc
                .borrow()
                .session
                .as_ref()
                .map_or(0, |s| karastella_core::time::offset_of(s.document()));
            let to = (ms + offset).max(0);
            #[allow(clippy::cast_precision_loss)]
            pc("skip", to as f64);
            ui.set_status(
                st("播放頭移到 {0}。")
                    .replace("{0}", &studio_table::time_text(to))
                    .into(),
            );
            -1
        }
    });
    let source_back = {
        let (w, source, cc) = (ui.as_weak(), source.clone(), cmds_cell.clone());
        let view = source_view.clone();
        Rc::new(move || {
            if let Some(st) = source.borrow_mut().take()
                && let Some(d) = st.ask
            {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(ui) = w.upgrade() {
                ui.set_source_mode(false);
                ui.invoke_focus_table();
            }
            view.close();
            if let Some(c) = cc.borrow().as_ref() {
                c.check("view.sourceMode", false);
            }
            println!("原始碼模式：回到歌詞表");
        })
    };
    let source_enter = {
        let (w, doc, source, layer, tap, cc) = (
            ui.as_weak(),
            doc.clone(),
            source.clone(),
            layer.clone(),
            tap.clone(),
            cmds_cell.clone(),
        );
        let view = source_view.clone();
        Rc::new(move || {
            use crate::studio_source as ss;
            let Some(ui) = w.upgrade() else { return };
            let st = |s: &str| crate::tc("SourceMode", "", s);
            // 進不去時拿掉選單上的勾（按下去的時候已經先打上了）
            let refuse = |why: String| {
                ui.set_status(why.into());
                if let Some(c) = cc.borrow().as_ref() {
                    c.check("view.sourceMode", false);
                }
            };
            if tap.borrow().active() {
                refuse(st("打點模式中無法切換至原始碼；請先離開打點模式（Esc）。"));
                return;
            }
            let got = {
                let d = doc.borrow();
                // 空的新文件沒有東西可看（同 Qt 版）
                let Some(s) = d
                    .session
                    .as_ref()
                    .filter(|s| s.row_count() > 0 || d.path.is_some())
                else {
                    refuse(st("沒有文件。"));
                    return;
                };
                let settings = settings_for(layer.get(), s);
                crate::ext::with_host(|host| s.source_text(host, &settings))
                    .map(|t| (t, s.export_format().as_str().to_string()))
            };
            match got {
                Err(e) => {
                    println!("原始碼模式：進不去（{e:?}）");
                    refuse(ss::refusal_text(&e));
                }
                Ok((t, format)) => {
                    view.open(&t.text);
                    ui.set_source_text(t.text.clone().into());
                    ui.set_source_bar(ss::bar_text(&format, (0, 0, 0), &t.losses).into());
                    ui.set_source_mode(true);
                    *source.borrow_mut() = Some(SourceState {
                        original: t.text,
                        losses: t.losses,
                        format,
                        last_edit: None,
                        checked: true,
                        ask: None,
                    });
                    if let Some(c) = cc.borrow().as_ref() {
                        c.check("view.sourceMode", true);
                    }
                    println!("原始碼模式：進入");
                }
            }
        })
    };
    // 切回歌詞表：文字沒變直接回；變了先預覽
    let source_leave = {
        let (w, doc, source, layer, back, rr, pd, rtl) = (
            ui.as_weak(),
            doc.clone(),
            source.clone(),
            layer.clone(),
            source_back.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (after, go_on, cc) = (
            source_after.clone(),
            source_go_on.clone(),
            cmds_cell.clone(),
        );
        Rc::new(move || {
            use crate::studio_source as ss;
            use karastella_core::edit::session::SourceRefusal;
            let Some(ui) = w.upgrade() else { return };
            let text = ui.get_source_text().to_string();
            let (original, losses) = match source.borrow().as_ref() {
                Some(st) => (st.original.clone(), st.losses.clone()),
                None => return,
            };
            if text == original {
                back();
                return;
            }
            let plan = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                let settings = settings_for(layer.get(), s);
                crate::ext::with_host(|host| s.source_plan(host, &settings, &original, &text))
            };
            let (body, can_apply, rev) = match plan {
                Err(SourceRefusal::Unchanged) => {
                    back();
                    return;
                }
                Err(e) => (ss::refusal_text(&e), false, 0),
                Ok(p) => (ss::summary(&p, &losses), true, p.revision),
            };
            println!(
                "原始碼模式：讀回先預覽（{}）",
                if can_apply {
                    "可以套用"
                } else {
                    "讀不回來"
                }
            );
            // 還沒離開：按下去的時候勾已經先拿掉，選「繼續編輯」時要還在（真的離開時 `back` 會拿掉）
            if let Some(c) = cc.borrow().as_ref() {
                c.check("view.sourceMode", true);
            }
            let Ok(dlg) = crate::StudioSourceAsk::new() else {
                return;
            };
            ss::ask_texts(&dlg, &body, can_apply);
            {
                let (wk, back, doc, w, rr, pd, rtl) = (
                    dlg.as_weak(),
                    back.clone(),
                    doc.clone(),
                    w.clone(),
                    rr.clone(),
                    pd.clone(),
                    rtl.clone(),
                );
                let (after, go_on) = (after.clone(), go_on.clone());
                dlg.on_apply(move || {
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                    let res = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .map(|s| s.source_commit(rev));
                    let st = |s: &str| crate::tc("SourceMode", "", s);
                    match res {
                        Some(Ok(_)) => {
                            back();
                            rr();
                            pd();
                            rtl();
                            println!("原始碼模式：已套用");
                            if let Some(ui) = w.upgrade() {
                                ui.set_status(
                                    st("已套用原始碼的修改（Ctrl+Z 可以一次復原）。").into(),
                                );
                            }
                            go_on();
                        }
                        Some(Err(_)) => {
                            after.borrow_mut().take();
                            if let Some(ui) = w.upgrade() {
                                ui.set_status(st("文件已變更，請重新切換。").into());
                            }
                        }
                        None => {}
                    }
                });
            }
            {
                let (wk, after) = (dlg.as_weak(), after.clone());
                dlg.on_keep_editing(move || {
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                    after.borrow_mut().take();
                    println!("原始碼模式：繼續編輯");
                });
            }
            {
                // 標題列的 ✕＝繼續編輯
                let after = after.clone();
                crate::window_stack::on_close(&dlg, move || {
                    after.borrow_mut().take();
                    println!("原始碼模式：繼續編輯");
                    slint::CloseRequestResponse::HideWindow
                });
            }
            {
                let (wk, back, go_on) = (dlg.as_weak(), back.clone(), go_on.clone());
                dlg.on_discard(move || {
                    if let Some(d) = wk.upgrade() {
                        let _ = crate::window_stack::hide(&d);
                    }
                    println!("原始碼模式：放棄修改");
                    back();
                    go_on();
                });
            }
            let _ = crate::window_stack::show(&dlg);
            crate::raise(dlg.window());
            if let Some(st) = source.borrow_mut().as_mut() {
                st.ask = Some(dlg);
            }
        })
    };
    {
        let (source, view) = (source.clone(), source_view.clone());
        ui.on_source_edited(move |t| {
            view.set_text(&t);
            if let Some(st) = source.borrow_mut().as_mut() {
                st.last_edit = Some(std::time::Instant::now());
                st.checked = false;
            }
        });
    }
    // 打字停 0.3 秒讀一次（source_check）、寫說明列、標出有問題的行；播放中標出目前那一行；編輯中把框的位置交給輸入法
    let source_tick = slint::Timer::default();
    // 文字面板的空白記號（檢視 ▸ 空白可視化）
    let text_spaces = crate::studio_spaces::Spaces::new(&ui);
    {
        let (w, doc, source, layer) = (ui.as_weak(), doc.clone(), source.clone(), layer.clone());
        let (view, aud) = (source_view.clone(), audio.clone());
        let spaces = text_spaces.clone();
        source_tick.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(33),
            move || {
                use crate::studio_source as ss;
                let Some(ui) = w.upgrade() else { return };
                spaces.tick(ui.global::<StudioTable>().get_ws_style());
                if !ui.get_source_mode() {
                    return;
                }
                let k = ui.window().scale_factor();
                let (x, y) = (ui.get_source_x() * k, ui.get_source_y() * k);
                let (wd, ht) = (ui.get_source_w() * k, ui.get_source_h() * k);
                crate::shell::ime_area(ui.window(), x, y, wd, ht);
                // 原始碼裡寫的是標籤值：播放頭的時間減掉全曲偏移再比
                let offset = doc
                    .borrow()
                    .session
                    .as_ref()
                    .map_or(0, |s| karastella_core::time::offset_of(s.document()));
                #[allow(clippy::cast_precision_loss)]
                let tag = aud
                    .borrow()
                    .transport
                    .as_ref()
                    .map(|t| t.position().0 - offset as f64);
                view.follow(tag);
                let due = source.borrow().as_ref().is_some_and(|st| {
                    !st.checked
                        && st.last_edit.is_some_and(|t| {
                            t.elapsed() >= std::time::Duration::from_millis(ss::CHECK_DELAY_MS)
                        })
                });
                if !due {
                    return;
                }
                let text = ui.get_source_text().to_string();
                let found = {
                    let d = doc.borrow();
                    let Some(s) = d.session.as_ref() else { return };
                    let settings = settings_for(layer.get(), s);
                    crate::ext::with_host(|host| s.source_check(host, &settings, &text))
                };
                let counts = ss::counts(&found);
                view.set_problems(ss::problem_lines(&found));
                if let Some(st) = source.borrow_mut().as_mut() {
                    st.checked = true;
                    ui.set_source_bar(ss::bar_text(&st.format, counts, &st.losses).into());
                }
                println!(
                    "原始碼模式：檢查 錯誤 {}、警告 {}、提示 {}",
                    counts.0, counts.1, counts.2
                );
            },
        );
    }
    // 換文件、關閉、結束（`confirm_unsaved`）：先照切回歌詞表的做法讀回，再接著做；換上別的文件時一律離開
    *source_late.borrow_mut() = Some(SourceExit {
        leave: {
            let (source, leave, after) =
                (source.clone(), source_leave.clone(), source_after.clone());
            Rc::new(move |go: Then<()>| {
                if source.borrow().is_none() {
                    go(());
                    return;
                }
                *after.borrow_mut() = Some(go);
                leave();
                // 沒改過、或內容其實沒變（例：只多了空白行）：已經回到歌詞表，直接接著做
                if source.borrow().is_none() {
                    let go = after.borrow_mut().take();
                    if let Some(go) = go {
                        go(());
                    }
                }
            })
        },
        drop: {
            let (source, back) = (source.clone(), source_back.clone());
            Rc::new(move || {
                if source.borrow().is_some() {
                    back();
                }
            })
        },
    });
    // 原始碼模式中：只有播放、檢視、說明、尋找、結束照常
    let source_guard = {
        let (w, source, late) = (ui.as_weak(), source.clone(), source_late.clone());
        Rc::new(move |id: &'static str| -> bool {
            if source.borrow().is_none() || crate::studio_source::allowed(id) {
                return false;
            }
            // 存檔、匯出：先照切回歌詞表的做法讀回（選「繼續編輯」就不做），再做那件事
            if crate::studio_source::reads_back(id) {
                let leave = late.borrow().as_ref().map(|x| x.leave.clone());
                if let Some(leave) = leave {
                    println!("原始碼模式：{id} 先讀回");
                    let w = w.clone();
                    leave(Box::new(move |()| {
                        // 沒改過時當場就讀回了：等這一輪指令做完再觸發（指令的處理裡再觸發一次會被略過）
                        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                            if let Some(ui) = w.upgrade() {
                                Commands::trigger(&ui, id);
                            }
                        });
                    }));
                }
                return true;
            }
            if let Some(ui) = w.upgrade() {
                ui.set_status(source_locked_text().into());
            }
            println!("原始碼模式：{id} 停用");
            true
        })
    };
    let (srce, srcl, sg) = (
        source_enter.clone(),
        source_leave.clone(),
        source_guard.clone(),
    );
    let src_on = source.clone();
    // 時間的小動作（Qt 版 editing.py、transform.py）：微調 ±1／10／50／100 ms（tag.nudge.*）、單組平移（tag.groupShift.*：選到的那一行
    // 連同同一組的其他軌、讀音一起平移，一個復原步驟，PV-135）、設到播放頭（tag.setToPlayhead）、上下一站與一行、播放頭 ±5 秒
    let time_cmd = {
        let (w, doc, rr, pd, rtl, audio) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
            audio.clone(),
        );
        let (mv, step) = (move_by.clone(), step_play.clone());
        Rc::new(move |id: &str| {
            use karastella_core::edit::actions::TimeAction;
            use karastella_core::edit::session::Move;
            let Some(ui) = w.upgrade() else { return };
            let delta_of = |rest: &str| -> Option<i64> {
                let (sign, n) = if let Some(n) = rest.strip_prefix("plus") {
                    (1, n)
                } else {
                    (-1, rest.strip_prefix("minus")?)
                };
                n.parse::<i64>().ok().map(|v| sign * v)
            };
            let playhead = || audio.borrow().transport.as_ref().map(|t| t.position().0);
            // 上下一站與一行、倒退前進：和指令面的按鍵同一條路
            match id {
                "tag.prevUnit" => return mv(Move::Left),
                "tag.nextUnit" => return mv(Move::Right),
                "tag.prevLine" => return mv(Move::Up),
                "tag.nextLine" => return mv(Move::Down),
                "play.back" | "play.forward" => {
                    return step(id == "play.back", false, false, false);
                }
                _ => {}
            }
            // 打點模式中照常，作用在打點游標那一站（tap-flow §1.2；單鍵另外停用，見 `studio_tap::usable`）
            let msg = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                let station = s.selection().station;
                if let Some(rest) = id.strip_prefix("tag.nudge.") {
                    let Some(delta) = delta_of(rest) else { return };
                    match s.apply_time(TimeAction::Nudge { station, delta }) {
                        Ok(_) => format!("{delta:+} ms"),
                        Err(e) => studio_table::edit_refusal_text(e),
                    }
                } else if let Some(rest) = id.strip_prefix("tag.groupShift.") {
                    use karastella_core::edit::session::{
                        TransformOp, TransformParts, TransformScope,
                    };
                    let Some(delta) = delta_of(rest) else { return };
                    let audio_ms = audio
                        .borrow()
                        .transport
                        .as_ref()
                        .map(|t| i64::try_from(t.duration_ms).unwrap_or(i64::MAX));
                    match s
                        .transform_plan(
                            TransformScope::Line,
                            TransformOp::Shift(delta),
                            // 一組的時間全部一起動，連同翻譯、羅馬字、同時歌詞（glossary「單組」；PV-135）
                            TransformParts {
                                translation: true,
                                romanization: true,
                                simultaneous: true,
                                ..TransformParts::default()
                            },
                            audio_ms,
                        )
                        .and_then(|p| s.transform_commit(p.revision).map(|_| p))
                    {
                        Ok(p) => {
                            let tt = |x: &str| crate::tc("Transform", "", x);
                            let mut m = tt("單組平移 {0} ms：{1} 個時間")
                                .replace("{0}", &format!("{delta:+}"))
                                .replace("{1}", &p.times.to_string());
                            if !p.issues.is_empty() {
                                m.push_str(
                                    &tt("（有 {0} 處逆序或零間隔，請檢查）")
                                        .replace("{0}", &p.issues.len().to_string()),
                                );
                            }
                            m
                        }
                        Err(e) => crate::studio_transform::refusal_text(e),
                    }
                } else if let Some(ms) = id.strip_prefix(crate::studio_props::SET_TO) {
                    // 屬性分頁打的時間
                    let Ok(eff) = ms.parse::<i64>() else { return };
                    match s.apply_time(TimeAction::Set { station, eff }) {
                        Ok(_) => studio_table::time_text(eff),
                        Err(e) => studio_table::edit_refusal_text(e),
                    }
                } else if id == "tag.setToPlayhead" {
                    let Some(pos) = playhead() else {
                        ui.set_status(why_silent(&audio.borrow()).into());
                        return;
                    };
                    let eff = pos.round() as i64;
                    match s.apply_time(TimeAction::Set { station, eff }) {
                        Ok(_) => studio_table::time_text(eff),
                        Err(e) => studio_table::edit_refusal_text(e),
                    }
                } else {
                    return;
                }
            };
            println!("時間：{id} → {msg}");
            ui.set_status(msg.into());
            rr();
            pd();
            rtl();
        })
    };
    let tcmd = time_cmd.clone();
    let ole = open_line_edit.clone();
    // 全選（studio-ui §1.9：這條軌的全部行）
    let sall = {
        let (w, doc, rr, rtl) = (
            ui.as_weak(),
            doc.clone(),
            refresh_rows.clone(),
            refresh_timeline.clone(),
        );
        move || {
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                s.select_all_in_track();
            }
            rr();
            rtl();
            if let Some(ui) = w.upgrade() {
                ui.window().request_redraw();
            }
        }
    };
    // 檢視 ▸ 工作區（Qt 版 workspaces）：哪些面板視窗開著＋各自的位置大小（PV-371）
    // 各面板開著沒（view.panel.* 切的時候記；工作區讀這個——用指令跑時視窗還沒真的建好，is_visible 不可靠）
    let panel_flags: Rc<RefCell<std::collections::BTreeMap<&'static str, bool>>> = Rc::default();
    panel_flags.borrow_mut().insert("preview", true);
    // 檢視 ▸ 面板 ▸ 屬性（studio-ui §1.3；Qt 版 panels.py 的 PropertiesPanel）：改時間走 time_cmd、標註走 marks
    {
        use crate::studio_props::{Host, Panel, SET_TO};
        let (doc1, doc2, doc3) = (doc.clone(), doc.clone(), doc.clone());
        let (tap, audio, tcmd) = (tap.clone(), audio.clone(), time_cmd.clone());
        let (w1, w2, w3, w4) = (ui.as_weak(), ui.as_weak(), ui.as_weak(), ui.as_weak());
        let host =
            Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: Rc::new(move || tap.borrow().active()),
                source: {
                    let source = source.clone();
                    Rc::new(move || source.borrow().is_some())
                },
                epoch: {
                    let audio = audio.clone();
                    Rc::new(move || audio.borrow().epoch)
                },
                // 沒有選取時：音檔、長度、輸出裝置（狀態列那一欄同一句）
                project: Rc::new(move || {
                    let d = doc2.borrow();
                    let a = d.session.as_ref().and_then(|s| s.audio());
                    let name = a.and_then(|a| {
                        a.absolute
                            .as_deref()
                            .map(studio_audio::name_of)
                            .or_else(|| {
                                a.path
                                    .as_deref()
                                    .map(|p| studio_audio::name_of(Path::new(p)))
                            })
                    });
                    let mut lines = Vec::new();
                    match name {
                        Some(n) => lines.push(crate::tf("Panels", "音檔：{0}", &[&n])),
                        None => lines.push(crate::tc("Panels", "", "音檔：尚未載入")),
                    }
                    let ms = audio
                        .borrow()
                        .transport
                        .as_ref()
                        .and_then(|t| i64::try_from(t.duration_ms).ok())
                        .or_else(|| {
                            a.and_then(|a| a.duration_ms)
                                .and_then(|x| i64::try_from(x).ok())
                        });
                    if let Some(ms) = ms {
                        lines.push(crate::tf(
                            "Panels",
                            "長度：{0}",
                            &[&studio_table::time_text(ms)],
                        ));
                    }
                    if let Some(dev) = w1
                        .upgrade()
                        .map(|ui| ui.get_status_device())
                        .filter(|x| !x.is_empty())
                    {
                        lines.push(crate::tf("Panels", "輸出裝置：{0}", &[&dev]));
                    }
                    lines.join("\n")
                }),
                font: Rc::new(move || {
                    let d = doc3.borrow();
                    let Some(s) = d.session.as_ref() else {
                        return String::new();
                    };
                    let track = s.selection().line.map(|(t, _)| t);
                    track
                        .and_then(|t| {
                            crate::studio_table::track_families(s.document())
                                .get(&t)
                                .map(|x| (*x).to_string())
                        })
                        .unwrap_or_default()
                }),
                command: Rc::new(move |id: &str| {
                    if id.starts_with(SET_TO) {
                        tcmd(id);
                    } else if let Some(ui) = w2.upgrade() {
                        Commands::trigger(&ui, id);
                    }
                }),
                marks: marks.clone(),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w3.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                leave: Rc::new(move || {
                    if let Some(ui) = w4.upgrade() {
                        ui.invoke_focus_table();
                    }
                }),
            };
        let panel = Panel::new(host, &ui);
        panel.refresh();
        *props_late.borrow_mut() = Some(panel);
    }
    // 檢視 ▸ 面板 ▸ 讀音（studio-ui §1.4；Qt 版 panels.py 的 ReadingPanel，PV-373）：
    // 試算與套用都是軌的 studio_reading（只有一份邏輯）；三個工具按鈕和按選單同一條路
    let reading_panel = {
        use crate::studio_readingpanel::{Host, ReadingPanel};
        let (doc1, w, w2) = (doc.clone(), ui.as_weak(), ui.as_weak());
        let host =
            Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                tapping: locked.clone(),
                reading: reading.clone(),
                command: Rc::new(move |id: &str| {
                    if let Some(ui) = w.upgrade() {
                        Commands::trigger(&ui, id);
                    }
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w2.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
            };
        Some(ReadingPanel::new(host, &ui))
    };
    if let Some(p) = &reading_panel {
        *readingpanel_late.borrow_mut() = Some(p.clone());
        // 點右欄的分頁：讀音那一頁的「開著沒」與「檢視 ▸ 面板 ▸ 讀音」的勾跟著（讀音收進右欄）
        // 翻譯分頁也一樣
        let (pf, cc, rp, ppt) = (
            panel_flags.clone(),
            cmds_cell.clone(),
            p.clone(),
            pairpanel.clone(),
        );
        let wtab = ui.as_weak();
        ui.on_side_tab_picked(move |i| {
            let bottom = wtab.upgrade().is_some_and(|u| u.get_va_bottom());
            let on = i == crate::studio_readingpanel::TAB;
            if on {
                rp.refresh();
            }
            pf.borrow_mut().insert("reading", on);
            // 屬性分頁收起來：時間欄打了、沒按 Enter 的不算（欄位跟著分頁不見，不會說「焦點離開了」）
            if i != 0
                && let Some(ui) = wtab.upgrade()
            {
                ui.global::<crate::StudioProps>().invoke_time_left();
            }
            let tr = i == crate::studio_translation::TAB;
            ppt.set_open(tr);
            let va = i == crate::studio_validation::TAB;
            if !bottom {
                pf.borrow_mut().insert("validation", va);
            }
            if let Some(c) = cc.borrow().as_ref() {
                c.check("view.panel.reading", on);
                c.check("view.panel.translation", tr);
                if !bottom {
                    c.check("view.panel.validation", va);
                }
            }
        });
    }
    // 切換一個面板（工作區套用用；不能經 Commands::trigger——在指令分派裡重入同一個 Slint 回呼會被默默略過）
    let panel_toggle = {
        let (tpv, ttx, ptr, vpl, tlx, cc, pf) = (
            toggle_preview.clone(),
            toggle_text_panel.clone(),
            pairpanel.clone(),
            validation.clone(),
            timeline_cmd.clone(),
            cmds_cell.clone(),
            panel_flags.clone(),
        );
        let rpt = reading_panel.clone();
        let wtr = ui.as_weak();
        Rc::new(move |id: &str, open: bool| {
            match id {
                "preview" => {
                    tpv();
                    pf.borrow_mut().insert("preview", open);
                }
                "text" => {
                    ttx();
                    pf.borrow_mut().insert("text", open);
                }
                "translation" => ptr.toggle(),
                "reading" => {
                    if let Some(p) = &rpt {
                        if open {
                            p.show();
                        } else {
                            p.hide();
                        }
                    }
                    pf.borrow_mut().insert("reading", open);
                }
                "validation" => {
                    if let Some(v) = &vpl {
                        if open {
                            v.show();
                        } else {
                            v.hide();
                        }
                    }
                    pf.borrow_mut().insert("validation", open);
                }
                "timeline" => tlx("view.panel.timeline"),
                crate::studio_workspace::TRANSPORT => {
                    // 不是選單列的指令：只有右鍵的開關
                    if let Some(ui) = wtr.upgrade() {
                        ui.global::<StudioTransport>().set_shown(open);
                    }
                    return;
                }
                _ => return,
            }
            if let Some(c) = cc.borrow().as_ref() {
                c.check(&format!("view.panel.{id}"), open);
            }
        })
    };
    let workspaces = {
        use crate::studio_workspace::{Host, Panel, Workspaces};
        let ptg = panel_toggle.clone();
        let pf = panel_flags.clone();
        type Geom = Option<[i32; 4]>;
        fn geom_of(w: &slint::Window) -> Geom {
            let (p, s) = (w.position(), w.size());
            Some([
                p.x,
                p.y,
                i32::try_from(s.width).unwrap_or(0),
                i32::try_from(s.height).unwrap_or(0),
            ])
        }
        let (tpn, pv, vp2, pp2, cc) = (
            text_panel.clone(),
            preview.clone(),
            validation.clone(),
            pairpanel.clone(),
            cmds_cell.clone(),
        );
        let (rpw, rpw2) = (reading_panel.clone(), reading_panel.clone());
        let wr = ui.as_weak();
        // 目前的開關與位置
        let read = Rc::new(move || -> Vec<Panel> {
            let mut out = Vec::new();
            let flag = |id: &str| pf.borrow().get(id).copied().unwrap_or(false);
            // 文字是右欄的上半部：沒有自己的視窗位置
            let _ = &tpn;
            out.push(("text", flag("text"), None));
            out.push(("translation", pp2.is_open(), None));
            // 讀音是右欄的分頁：沒有自己的視窗位置
            let _ = &rpw;
            out.push(("reading", flag("reading"), None));
            let pw = pv
                .borrow()
                .as_ref()
                .and_then(|p| p.win().map(|u| geom_of(u.window())));
            out.push(("preview", flag("preview"), pw.flatten()));
            // 驗證是右欄的分頁：沒有自己的視窗位置
            let _ = &vp2;
            out.push(("validation", flag("validation"), None));
            let tl = cc
                .borrow()
                .as_ref()
                .is_some_and(|c| c.is_checked("view.panel.timeline"));
            out.push(("timeline", tl, None));
            out.push((
                crate::studio_workspace::TRANSPORT,
                wr.upgrade()
                    .is_none_or(|ui| ui.global::<StudioTransport>().get_shown()),
                None,
            ));
            // 兩條分隔線的位置（另存目前配置時一起存；studio_workspace::SPLITS）
            if let Some(ui) = wr.upgrade() {
                out.push((
                    crate::studio_workspace::SPLITS,
                    true,
                    Some([
                        ui.get_side_w().round() as i32,
                        ui.get_tl_h().round() as i32,
                        i32::from(ui.get_va_bottom()),
                        if ui.get_va_bottom() {
                            ui.get_va_h().round() as i32
                        } else {
                            0
                        },
                    ]),
                ));
            }
            out.into_iter()
                .map(|(id, open, geom)| Panel {
                    id: id.to_string(),
                    open,
                    geom: if open { geom } else { None },
                })
                .collect()
        });
        let (tpn, pv, w) = (text_panel.clone(), preview.clone(), ui.as_weak());
        let read2 = read.clone();
        let cfg4 = cfg.clone();
        let (layer, cfg1, cfg2, cfg3, w2) = (
            layer.clone(),
            cfg.clone(),
            cfg.clone(),
            cfg.clone(),
            ui.as_weak(),
        );
        let mem: Rc<RefCell<serde_json::Map<String, serde_json::Value>>> = Rc::default();
        let mem2 = mem.clone();
        let (vpa, cca, pfa) = (validation.clone(), cmds_cell.clone(), panel_flags.clone());
        Workspaces::new(Host {
            panels: read.clone(),
            // 照這些開關擺：和 view.panel.* 同一條路（開關不同才切）；有位置的先擺位置大小
            apply: Rc::new(move |want: &[Panel]| {
                let Some(ui) = w.upgrade() else { return };
                // 分隔線與驗證清單的位置先擺（換位置時先收起，下面再照工作區的開關打開）；沒有這一格＝右欄、預設寬
                let [side, tl, bottom, vh] = want
                    .iter()
                    .find(|p| p.id == crate::studio_workspace::SPLITS)
                    .and_then(|p| p.geom)
                    .unwrap_or([-1, -1, 0, 0]);
                if side > 0 {
                    ui.invoke_fit_side(side as f32);
                }
                if want.iter().any(|p| p.id == crate::studio_workspace::SPLITS) {
                    ui.set_tl_h(tl as f32);
                }
                let bottom = bottom == 1;
                if bottom != ui.get_va_bottom() {
                    if let Some(v) = &vpa {
                        v.hide();
                    }
                    pfa.borrow_mut().insert("validation", false);
                    if let Some(c) = cca.borrow().as_ref() {
                        c.check("view.panel.validation", false);
                    }
                    ui.set_va_bottom(bottom);
                }
                ui.set_va_h(if vh > 0 { vh as f32 } else { 132.0 });
                let now = read2();
                for p in want {
                    if p.id == crate::studio_workspace::SPLITS {
                        continue;
                    }
                    let cur = now.iter().find(|x| x.id == p.id).is_some_and(|x| x.open);
                    if p.open != cur {
                        ptg(&p.id, p.open);
                    }
                    if let (true, Some([x, y, wd, ht])) = (p.open, p.geom) {
                        let set = |win: &slint::Window| {
                            win.set_position(slint::PhysicalPosition::new(x, y));
                            win.set_size(slint::PhysicalSize::new(
                                u32::try_from(wd).unwrap_or(1),
                                u32::try_from(ht).unwrap_or(1),
                            ));
                        };
                        match p.id.as_str() {
                            // 文字是右欄的上半部：沒有視窗位置可還原（舊的自訂工作區存的位置略過）
                            "text" => {
                                let _ = &tpn;
                            }
                            // 讀音是右欄的分頁：沒有視窗位置可還原
                            "reading" => {
                                let _ = &rpw2;
                            }
                            "preview" => {
                                if let Some(u) = pv.borrow().as_ref().and_then(|p| p.win()) {
                                    set(u.window());
                                }
                            }
                            // 驗證是右欄的分頁：沒有視窗位置可還原
                            "validation" => {}
                            _ => {}
                        }
                    }
                }
            }),
            load_state: Rc::new(move || match cfg1.as_deref() {
                Some(d) => {
                    karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
                        .state
                }
                None => mem.borrow().clone(),
            }),
            save_state: Rc::new(
                move |st: &serde_json::Map<String, serde_json::Value>| match cfg2.as_deref() {
                    Some(d) => karastella_core::settings::files::save_ui_state(d, st)
                        .map_err(|e| e.diagnostic().code),
                    None => {
                        *mem2.borrow_mut() = st.clone();
                        Ok(())
                    }
                },
            ),
            startup: Rc::new(move || {
                let fresh = cfg4
                    .as_deref()
                    .map(|d| karastella_core::settings::store::load(d).layer);
                match fresh
                    .as_ref()
                    .or(layer.get())
                    .and_then(|l| l.get(&["general", "startup_workspace"]))
                {
                    Some(karastella_core::settings::Value::Str(s)) if !s.is_empty() => {
                        Some(s.clone())
                    }
                    _ => None,
                }
            }),
            save_startup: Rc::new(move |name: Option<&str>| {
                let Some(d) = cfg3.as_deref() else {
                    return Ok(());
                };
                let change = karastella_core::settings::edit::Change {
                    path: vec!["general".into(), "startup_workspace".into()],
                    value: name.map(|n| karastella_core::settings::Value::Str(n.to_string())),
                };
                karastella_core::settings::store::save(d, &[change])
                    .map_err(|e| e.diagnostic().code)
            }),
            status: Rc::new(move |m: &str| {
                if let Some(ui) = w2.upgrade() {
                    ui.set_status(m.into());
                }
            }),
            kept: {
                use crate::studio_workspace::Kept;
                let z = text_zoom.clone();
                Rc::new(move |k: Kept<'_>| match k {
                    Kept::SavedAs(name) => z.saved_as(name),
                    Kept::Renamed(old, new) => z.renamed(old, new),
                    Kept::Deleted(name) => z.forget(name),
                })
            },
            // 「檢視 ▸ 工作區」不是動態子選單（選單目錄和 Qt 版同源）：自訂的在「管理…」裡切。
            // 換了工作區：文字大小換成那個工作區記的
            changed: {
                let (z, me) = (text_zoom.clone(), workspaces_late.clone());
                Rc::new(move || {
                    let now = me
                        .borrow()
                        .as_ref()
                        .and_then(std::rc::Weak::upgrade)
                        .map(|w: Rc<Workspaces>| w.current());
                    if let Some(key) = now {
                        z.use_workspace(&key);
                    }
                })
            },
        })
        .map_err(|e| eprintln!("工作區開不起來：{e}"))
        .ok()
    };
    *workspaces_late.borrow_mut() = workspaces.as_ref().map(Rc::downgrade);
    // 預覽的選項（[preview] style／translation／font_scale；Qt 版 preview.py 的 _apply_look）：預覽沒開時也能改，只寫設定
    let preview_opt = {
        let (pv, layer, cfg, w, cc) = (
            preview.clone(),
            layer.clone(),
            cfg.clone(),
            ui.as_weak(),
            cmds_cell.clone(),
        );
        let opts = Rc::new(std::cell::Cell::new(
            crate::studio_preview::Opts::from_layer(layer.get()),
        ));
        // 獨立設定的外觀（[preview.custom]）：預覽還沒建、或建了之後才複製，都照這一份
        let custom = Rc::new(RefCell::new(crate::studio_preview::custom_of(layer.get())));
        // 從桌面歌詞複製外觀（Qt 版 copy_from_lyrics）：重讀設定檔（桌面歌詞可能改過），抄 [overlay] 的外觀鍵進 [preview.custom]
        let copy_look = {
            let (pv, layer, cfg, custom) =
                (preview.clone(), layer.clone(), cfg.clone(), custom.clone());
            move || -> Result<(), String> {
                let fresh = cfg
                    .as_deref()
                    .map(|d| karastella_core::settings::store::load(d).layer);
                let t = crate::studio_preview::look_of(fresh.as_ref().or(layer.get()));
                *custom.borrow_mut() = Some(t.clone());
                if let Some(p) = pv.borrow().as_ref() {
                    p.set_custom(Some(t.clone()), layer.get());
                }
                if let Some(d) = cfg.as_deref() {
                    let change = karastella_core::settings::edit::Change {
                        path: vec!["preview".into(), "custom".into()],
                        value: Some(karastella_core::settings::Value::Table(t)),
                    };
                    karastella_core::settings::store::save(d, &[change])
                        .map_err(|e| e.diagnostic().code)?;
                }
                Ok(())
            }
        };
        Rc::new(move |id: &str| {
            let mut o = pv
                .borrow()
                .as_ref()
                .map_or_else(|| opts.get(), |p| p.opts());
            let tp = |s: &str| crate::tc("Preview", "", s);
            match id {
                "view.preview.style.ktv" => o.ktv = true,
                "view.preview.style.window" => o.ktv = false,
                "view.preview.translation" => o.translation = !o.translation,
                // 外觀：跟隨桌面歌詞、獨立設定（[preview.custom]；第一次選時先從桌面歌詞抄一份當起點，同 Qt 版 set_look）、精簡條
                "view.preview.look.follow" => o.look = 0,
                "view.preview.look.compact" => o.look = 2,
                "view.preview.look.custom" => {
                    if custom.borrow().is_none()
                        && let Err(code) = copy_look()
                        && let Some(ui) = w.upgrade()
                    {
                        ui.set_status(
                            tp("預覽的設定未能儲存（{0}）。")
                                .replace("{0}", &code)
                                .into(),
                        );
                    }
                    o.look = 1;
                }
                "view.preview.look.copy" => {
                    let msg = match copy_look() {
                        Ok(()) => tp("已將桌面歌詞目前的外觀複製到預覽的獨立設定。"),
                        Err(code) => tp("預覽的設定未能儲存（{0}）。").replace("{0}", &code),
                    };
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(msg.into());
                    }
                    println!("預覽：從桌面歌詞複製外觀");
                    return;
                }
                // 照設定檔重讀（選項對話框的外觀頁寫完 [preview] 之後）：位置、外觀、大小、固定比例都照新值
                "view.preview.reload" => {
                    let fresh = cfg
                        .as_deref()
                        .map(|d| karastella_core::settings::store::load(d).layer);
                    let n = crate::studio_preview::Opts::from_layer(fresh.as_ref());
                    if n.look == 1 && custom.borrow().is_none() {
                        let _ = copy_look();
                    }
                    o = n;
                    if let Some(ui) = w.upgrade() {
                        ui.set_pv_pos(i32::from(o.pos));
                    }
                }
                id if id.starts_with("view.preview.position.") => {
                    let key = &id["view.preview.position.".len()..];
                    let Some(p) = crate::studio_preview::POSITIONS
                        .iter()
                        .position(|x| *x == key)
                        .and_then(|i| u8::try_from(i).ok())
                    else {
                        return;
                    };
                    o.pos = p;
                    if let Some(ui) = w.upgrade() {
                        ui.set_pv_pos(i32::from(p));
                    }
                }
                _ => {
                    let cur = pv
                        .borrow()
                        .as_ref()
                        .map_or(o.scale as f64, |p| p.percent(layer.get()));
                    let n = o.sized(id, cur);
                    if n == o {
                        // 按的就是現在這一種：選單的勾剛才被按掉了，放回來
                        if let Some(c) = cc.borrow().as_ref() {
                            for (id, on) in o.check_marks() {
                                c.check(&id, on);
                            }
                        }
                        return;
                    }
                    if n.size == 1
                        && id.starts_with("view.preview.fontSize.")
                        && let Some(ui) = w.upgrade()
                    {
                        let msg = tp("預覽字級 {0}%（「即時預覽 ▸ 字級 ▸ 重設」回到符合預覽框）")
                            .replace("{0}", &n.scale.to_string());
                        ui.set_status(msg.as_str().into());
                        set_status_link(
                            &ui,
                            &msg,
                            &crate::tc("Options", "", "符合預覽框"),
                            "view.preview.fontSize.reset",
                        );
                    }
                    o = n;
                }
            }
            if let Some(ui) = w.upgrade() {
                ui.set_pv_size_text(o.size_text().into());
                ui.set_pv_compact(o.look == 2);
            }
            opts.set(o);
            if let Some(p) = pv.borrow().as_ref() {
                p.set_opts(o, layer.get());
            }
            if let Some(c) = cc.borrow().as_ref() {
                for (id, on) in o.check_marks() {
                    c.check(&id, on);
                }
            }
            if let Some(d) = cfg.as_deref() {
                let changes: Vec<karastella_core::settings::edit::Change> = o
                    .values()
                    .into_iter()
                    .map(|(k, v)| karastella_core::settings::edit::Change {
                        path: vec!["preview".into(), k.into()],
                        value: Some(v),
                    })
                    .collect();
                if let Err(e) = karastella_core::settings::store::save(d, &changes)
                    && let Some(ui) = w.upgrade()
                {
                    ui.set_status(
                        tp("預覽的設定未能儲存（{0}）。")
                            .replace("{0}", &e.diagnostic().code)
                            .into(),
                    );
                }
            }
            println!(
                "預覽的選項：KTV {}、翻譯 {}、字級 {}、大小 {}、外觀 {}",
                o.ktv,
                o.translation,
                o.scale,
                crate::studio_preview::SIZES[usize::from(o.size.min(2))],
                crate::studio_preview::LOOKS[usize::from(o.look.min(2))]
            );
        })
    };
    *preview_opt_late.borrow_mut() = Some(preview_opt.clone());
    // 預覽設定…：預覽和桌面歌詞共用外觀設定，在桌面歌詞設定的字型頁改（Qt 版 preview.open_settings；dialogs §5）
    let preview_settings = {
        let go = deliver_lyrics.clone();
        Rc::new(move || go(LyricsDo::Settings(Some("fonts"))))
    };
    // 檢視 ▸ 即時預覽 ▸ 外觀 ▸ 編輯獨立外觀…（Qt 版 preview.edit_look）：
    // 外觀不是獨立設定時先切過去；同一個桌面歌詞設定視窗擺成預覽外觀的樣子、讀寫 [preview.custom]；
    // 改了即時套用到預覽（每 100 ms 看一次草稿），按「確定」才會儲存、「取消」照設定檔還原
    let look_editor: Rc<RefCell<Option<crate::SettingsUi>>> = Rc::default();
    let look_timer = Rc::new(slint::Timer::default());
    let look_edit = {
        let (pv, pvo2, le, lt, layer, cdir, w) = (
            preview.clone(),
            preview_opt.clone(),
            look_editor.clone(),
            look_timer.clone(),
            layer.clone(),
            config_dir.clone(),
            ui.as_weak(),
        );
        Rc::new(move || {
            if let Some(ed) = le.borrow().as_ref()
                && ed.is_open()
            {
                ed.show();
                return;
            }
            let Some(dir) = cdir.clone() else {
                if let Some(ui) = w.upgrade() {
                    ui.set_status(
                        crate::tc("Preview", "", "沒有設定資料夾，獨立外觀存不起來。").into(),
                    );
                }
                return;
            };
            let is_custom = pv.borrow().as_ref().is_some_and(|p| p.opts().look == 1);
            if !is_custom {
                pvo2("view.preview.look.custom");
            }
            // 平板：設定頁畫在播放器那一層，編輯器先收到一旁；存好的外觀關掉之後才套
            #[cfg(target_os = "android")]
            {
                let _ = (&dir, &lt);
                let (pv, layer) = (pv.clone(), layer.clone());
                crate::player_ui::open_look_over_studio(move |t| {
                    if let Some(p) = pv.borrow().as_ref() {
                        p.set_custom(t, layer.get());
                    }
                });
            }
            #[cfg(not(target_os = "android"))]
            match crate::SettingsUi::open_preview_look(dir) {
                Ok(ed) => {
                    *le.borrow_mut() = Some(ed);
                    println!("預覽：編輯獨立外觀");
                    let (pv, le2, layer) = (pv.clone(), le.clone(), layer.clone());
                    lt.start(
                        slint::TimerMode::Repeated,
                        std::time::Duration::from_millis(100),
                        move || {
                            let b = le2.borrow();
                            let Some(ed) = b.as_ref() else { return };
                            if ed.take_changed()
                                && let Some(p) = pv.borrow().as_ref()
                            {
                                p.set_custom(ed.look_table(), layer.get());
                            }
                        },
                    );
                }
                Err(e) => eprintln!("編輯獨立外觀開不起來：{e}"),
            }
        })
    };
    let pfs = profiles.clone();
    let (wsp, pvo, pvs) = (
        workspaces.clone(),
        preview_opt.clone(),
        preview_settings.clone(),
    );
    let lke = look_edit.clone();
    let eam = export_as_main.clone();
    let pfl = panel_flags.clone();
    let (rpn, rpc) = (reading_panel.clone(), cmds_cell.clone());
    let (tt, ur, tlo, oc, tlc) = (
        toggle_tap.clone(),
        undo_redo.clone(),
        toggle_loop.clone(),
        open_calibration.clone(),
        timeline_cmd.clone(),
    );
    let tap_is_on = tap.clone();
    let (pad_now, ccp, cfgp) = (pad_open.clone(), cmds_cell.clone(), cfg.clone());
    let g_pad = {
        let w = ui.as_weak();
        move |folded: bool| {
            if let Some(ui) = w.upgrade() {
                ui.global::<StudioTransport>().set_pad_folded(folded);
            }
        }
    };
    let lsw = loop_switch.clone();
    let rlo = range_loop.clone();
    let cxm = ctx_ms.clone();
    // 時間標籤 ▸ 照假名編輯（Qt 版 kana_edit.py；PV-168）
    let kana_edit = {
        let (w, doc, rdg2, tlc2, tl2, tt2, tap2, td2) = (
            ui.as_weak(),
            doc.clone(),
            reading.clone(),
            timeline_cmd.clone(),
            timeline.clone(),
            toggle_tap.clone(),
            tap.clone(),
            tap_do.clone(),
        );
        let kstl2 = staking_late.clone();
        Rc::new(move |id: &str| {
            let Some(ui) = w.upgrade() else { return };
            let tk = |s: &str| crate::tc("KanaEdit", "", s);
            if doc
                .borrow()
                .session
                .as_ref()
                .is_none_or(|s| s.row_count() == 0)
            {
                ui.set_status(tk("沒有可依假名編輯的歌詞。").into());
                return;
            }
            // 讀音顯示切成雙行、時間軸的讀音列打開
            rdg2.run("view.reading.twoLine");
            if !tl2.borrow().show.reading {
                tlc2("view.timeline.lanes.reading");
            }
            if id == "tag.kanaEdit.stakeFirst" {
                let st = kstl2.borrow().clone();
                if let Some(st) = st
                    && st.stake_first()
                {
                    let n = doc
                        .borrow()
                        .session
                        .as_ref()
                        .map_or(0, |s| s.kana_misaligned().len());
                    let text =
                        tk("依假名編輯（先打樁再蓋）：在假名上切好拍點，再按 4 依全假名打點。");
                    ui.set_status(with_misaligned(text, n).into());
                }
                return;
            }
            if !tap2.borrow().active() {
                tt2(true);
            }
            if !tap2.borrow().active() {
                // 進不去（例：沒有音訊）：打點模式已經在狀態列說明了
                return;
            }
            td2(&|s| {
                let target = crate::tapping::TARGETS.get(3)?;
                Some(match s.tap_set_target(*target) {
                    Ok(_) => with_misaligned(
                        tk(
                            "依假名編輯（邊打樁邊蓋）：Shift＋打點鍵＝切出此站的第一拍再蓋；打點鍵＝依目前的站蓋。",
                        ),
                        s.kana_misaligned().len(),
                    ),
                    Err(e) => crate::tapping::refusal_text(&e),
                })
            });
        })
    };
    let kne = kana_edit.clone();
    // 時間標籤 ▸ 打樁模式（tap-flow 的打樁；Qt 版 staking.py）
    let staking =
        {
            use crate::studio_staking::{Host, Seg, Staking};
            use karastella_core::edit::session::SegAction;
            let (doc1, doc2, w, w2, w3) = (
                doc.clone(),
                doc.clone(),
                ui.as_weak(),
                ui.as_weak(),
                ui.as_weak(),
            );
            let (so, sov, rr2) = (seg_op.clone(), seg_override.clone(), refresh_rows.clone());
            let (rr, rtl, pd) = (
                refresh_rows.clone(),
                refresh_timeline.clone(),
                preview_doc.clone(),
            );
            let (cc, tp1, tp2, tt1, tt2, td) = (
                cmds_cell.clone(),
                tap.clone(),
                tap.clone(),
                toggle_tap.clone(),
                toggle_tap.clone(),
                tap_do.clone(),
            );
            let doc3 = doc.clone();
            Staking::new(Host {
                with_session: Rc::new(
                    move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| {
                        match doc1.borrow_mut().session.as_mut() {
                            Some(s) => {
                                f(s);
                                true
                            }
                            None => false,
                        }
                    },
                ),
                // 先選到那個單位，再走切分（會丟時間時開影響預覽）
                seg: Rc::new(move |t, l, unit, seg: Seg| {
                    if let Some(s) = doc2.borrow_mut().session.as_mut() {
                        s.select(crate::studio_staking::selection_for(t, l, unit));
                    }
                    // 被拒、或要先看影響預覽時也一樣：標出來的列跟著選取
                    rr2();
                    match seg {
                        Seg::MergePrev => so("lyric.seg.mergePrev"),
                        Seg::Split(at) => {
                            *sov.borrow_mut() = Some(SegAction::Split {
                                at: vec![at],
                                reading: None,
                            });
                            so("lyric.seg.split");
                        }
                    }
                }),
                changed: Rc::new(move || {
                    rr();
                    pd();
                    rtl();
                }),
                status: Rc::new(move |m: &str| {
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(m.into());
                    }
                }),
                show_cursor: Rc::new(move |c| {
                    let Some(ui) = w2.upgrade() else { return };
                    let g = ui.global::<StudioTable>();
                    match c {
                        Some(c) => {
                            g.set_stake_row(i32::try_from(c.table_row).unwrap_or(-1));
                            g.set_stake_unit(i32::try_from(c.unit).unwrap_or(-1));
                            g.set_stake_reading(c.reading);
                            g.set_stake_prefix(c.prefix.into());
                        }
                        None => {
                            g.set_stake_row(-1);
                            g.set_stake_unit(-1);
                        }
                    }
                }),
                check: Rc::new(move |on| {
                    if let Some(c) = cc.borrow().as_ref() {
                        c.check("tag.stakeMode", on);
                    }
                }),
                tap_active: Rc::new(move || tp1.borrow().active()),
                exit_tap: Rc::new(move || tt1(false)),
                // 進打點模式、換對象、游標停在那一站；進不去（沒有音訊等）回 false
                enter_tap: Rc::new(move |target: &str, t, l, station| {
                    if !tp2.borrow().active() {
                        tt2(true);
                    }
                    if !tp2.borrow().active() {
                        return false;
                    }
                    let i = ["line", "word", "reading", "kana"]
                        .iter()
                        .position(|x| *x == target)
                        .unwrap_or(1);
                    td(&move |s| {
                        let tg = crate::tapping::TARGETS.get(i)?;
                        let _ = s.tap_set_target(*tg);
                        s.select(karastella_core::edit::selection::Selection::at(
                            t, l, station,
                        ));
                        Some(crate::tapping::hint_of(s))
                    });
                    if let Some(ui) = w3.upgrade() {
                        ui.invoke_focus_table();
                    }
                    true
                }),
                tap_target: Rc::new(move || {
                    let tg = doc3
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| s.tap())
                        .map(|t| t.target);
                    let i = tg
                        .and_then(|g| crate::tapping::TARGETS.iter().position(|x| *x == g))
                        .unwrap_or(1);
                    ["line", "word", "reading", "kana"][i].to_string()
                }),
            })
        };
    *staking_late.borrow_mut() = Some(staking.clone());
    let stk = staking.clone();
    let rdoc = doc.clone();
    let mkd = marks.clone();
    let (tdt, tpo) = (tap_do.clone(), tap.clone());
    // 歌詞 ▸ 標註 ▸ 間奏 ▸（Qt 版 interlude.py）：
    // 選取裡的空白行標是／不是間奏／自動判斷、這首的間奏門檻。不進復原歷史、算未存變更（PV-110）；
    // 改了就改寫這首記住的設定的間奏那兩欄、告訴桌面歌詞重讀（測試時不送）、重畫歌詞表（演唱者欄）與預覽
    let interlude_cmd = {
        let (w, doc, cfg, rr, pd, forced) = (
            ui.as_weak(),
            doc.clone(),
            cfg.clone(),
            refresh_rows.clone(),
            preview_doc.clone(),
            unsaved_answer.clone(),
        );
        Rc::new(move |id: &str| {
            use crate::studio_interlude::Action;
            let Some(ui) = w.upgrade() else { return };
            let Some(act) = crate::studio_interlude::action_of(id) else {
                return;
            };
            let changed = {
                let mut d = doc.borrow_mut();
                let Some(s) = d.session.as_mut().filter(|s| s.read_only().is_none()) else {
                    return;
                };
                let changed = match act {
                    Action::Mark(v) => {
                        if s.set_interlude_mark(v) == 0 {
                            ui.set_status(crate::studio_interlude::no_blank_text().into());
                            false
                        } else {
                            true
                        }
                    }
                    Action::Gap(ms) => s.set_interlude_gap(ms),
                };
                println!(
                    "間奏：{id} → 標記 {:?}、門檻 {:?}、改了 {changed}",
                    s.interlude_state(),
                    s.song_interlude().gap_ms
                );
                changed
            };
            if !changed {
                return;
            }
            let saved = {
                let d = doc.borrow();
                match (cfg.as_deref(), d.session.as_ref()) {
                    (Some(dir), Some(s)) => crate::studio_interlude::remember(dir, s),
                    _ => Ok(false),
                }
            };
            match saved {
                Ok(true) if forced.is_some() => println!("間奏：告訴桌面歌詞重讀（測試，不送）"),
                Ok(true) => crate::shell::notify_lyrics("records"),
                Ok(false) => {}
                Err(text) => ui.set_status(text.into()),
            }
            rr();
            pd();
        })
    };
    // 檢視 ▸ 全螢幕（Qt 版 viewprefs.toggle_full_screen）
    let full_screen = {
        let w = ui.as_weak();
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let win = ui.window();
            let on = !win.is_fullscreen();
            win.set_fullscreen(on);
            println!("全螢幕：{on}");
        })
    };
    // 檢視 ▸ 外觀 ▸ 跟隨系統／淺色／深色（Qt 版 viewprefs.set_appearance；[general] appearance）：
    // 勾選由互斥群組處理；整個行程的深淺色一起換（主視窗、開著的對話框），記在設定檔（和設定檔一樣時不寫）
    let appearance = {
        let (w, cfg) = (ui.as_weak(), cfg.clone());
        Rc::new(move |id: &str| {
            let Some(i) = crate::look::index_of(&id["view.appearance.".len()..]) else {
                return;
            };
            crate::look::set(i);
            let name = crate::look::name();
            let Some(ui) = w.upgrade() else { return };
            crate::look::apply(ui.window());
            println!(
                "外觀：{name}（{}）",
                if crate::look::is_dark(ui.window()) {
                    "深色"
                } else {
                    "淺色"
                }
            );
            if let Some(d) = cfg.as_deref() {
                let now = karastella_core::settings::store::load(d).layer;
                let same = matches!(
                    now.get(&["general", "appearance"]),
                    Some(karastella_core::settings::Value::Str(m)) if m == name
                ) || (name == "system" && now.get(&["general", "appearance"]).is_none());
                if !same
                    && let Err(e) = karastella_core::settings::store::save(
                        d,
                        &[karastella_core::settings::edit::Change::set(
                            &["general", "appearance"],
                            karastella_core::settings::Value::Str(name.into()),
                        )],
                    )
                {
                    ui.set_status(
                        crate::tc("ViewPrefs", "", "設定未能儲存（{0}）。")
                            .replace("{0}", &e.diagnostic().code)
                            .into(),
                    );
                }
            }
        })
    };
    // 檔案 ▸ 工作目錄 ▸ 變更…（Qt 版 app.py 的 change、document.confirm_workdir_change）：有未存變更先問（系統的訊息框；
    // 目前的工作目錄能用時「是＝先存到目前位置、否＝直接變更」，不能用時只問要不要直接變更；改動都留著，之後存到新位置）→
    // 選資料夾（choose_workdir）→ 記進設定檔、之後存檔與自動存檔照新的位置 → 告訴開著的桌面歌詞（沒在執行不啟動它）。
    // 測試：--pick-folder 依序給選到的資料夾，訊息只印出來、不跳框、不通知桌面歌詞。
    let change_workdir: Rc<dyn Fn()> = {
        let (w, doc, cfg, sv, forced, layer) = (
            ui.as_weak(),
            doc.clone(),
            cfg.clone(),
            save.clone(),
            unsaved_answer.clone(),
            layer.clone(),
        );
        let picks = Rc::new(RefCell::new(std::collections::VecDeque::from(
            pick_folder_answers.clone(),
        )));
        let testing = !pick_folder_answers.is_empty();
        Rc::new(move || {
            let ts = |s: &str| crate::tc("Studio", "", s);
            let Some(cd) = cfg.clone() else {
                println!("工作目錄：找不到程式設定資料夾");
                if !testing {
                    crate::shell::warning_box(
                        &ts("無法變更工作目錄"),
                        &ts("找不到程式設定資料夾，無法記住工作目錄。"),
                    );
                }
                return;
            };
            let start = workdir_of(layer.get());
            let pick: PickFolder = {
                let picks = picks.clone();
                Rc::new(move |folder, then| {
                    if testing {
                        // 空字串＝在對話框按取消（先取出來再接著做：接著做可能又來選一次）
                        let next = picks.borrow_mut().pop_front();
                        then(next.filter(|s| !s.is_empty()).map(PathBuf::from));
                        return;
                    }
                    let tw = |s: &str| crate::tc("Workdir", "", s);
                    crate::shell::pick_folder_then(
                        0,
                        &karastella_shell::Common {
                            title: Some(tw("選擇工作目錄")),
                            ok_label: Some(tw("選擇這個資料夾")),
                            folder: folder.filter(|f| f.is_dir()),
                            // 和 Qt 版 karastella_qt/workdir.py 的 PICK_GUID 同一個（作業系統記同一個上次位置）
                            client_guid: Some(0x6B6F746F_6E6F_6861_0002_000000000001),
                        },
                        then,
                    );
                })
            };
            let done: Rc<dyn Fn(PathBuf)> = {
                let w = w.clone();
                let (live, cfg) = (layer.clone(), cfg.clone());
                let moved = workdir_moved.clone();
                let doc = doc.clone();
                Rc::new(move |p: PathBuf| {
                    // 之後的儲存、匯出、自動存檔都照新的位置
                    live.set(
                        cfg.as_deref()
                            .map(|d| karastella_core::settings::store::load(d).layer),
                    );
                    if let Some(ui) = w.upgrade() {
                        ui.set_status(
                            crate::tc("Studio", "", "工作目錄：{0}")
                                .replace(
                                    "{0}",
                                    &p.file_name().map_or_else(
                                        || p.to_string_lossy().into_owned(),
                                        |n| n.to_string_lossy().into_owned(),
                                    ),
                                )
                                .into(),
                        );
                        workdir_changed(&ui, &doc, workdir_of(live.get()).as_deref());
                    }
                    // 告訴開著的桌面歌詞（Qt 版 messages.notify_lyrics("workdir")）；沒在執行就略過，不啟動它
                    if testing {
                        println!("工作目錄：告訴桌面歌詞重讀（測試，不送）");
                    } else {
                        crate::shell::notify_lyrics("workdir");
                    }
                    // 開著的匯出對話框照新的位置重算
                    let then = moved.borrow_mut().take();
                    if let Some(f) = then {
                        f();
                    }
                })
            };
            let go = {
                let (cd, start) = (cd.clone(), start.clone());
                move || choose_workdir(cd, start, pick, testing, done)
            };
            // 有未存變更先問（Qt 版 ask_unsaved_workdir）
            let name = {
                let d = doc.borrow();
                d.session.as_ref().filter(|s| s.dirty()).map(|_| {
                    d.path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map_or_else(|| tdoc("未命名"), |n| n.to_string_lossy().into_owned())
                })
            };
            let Some(name) = name else {
                go();
                return;
            };
            let head = crate::tf("Document", "{0} 有未儲存的變更", &[&name]);
            let code = start
                .as_ref()
                .map_or("unset", |p| crate::workdir_check::check_workdir(&cd, p));
            if code != "ok" {
                // 目前的位置存不進去：只問要不要直接變更（改動留著）
                let why = crate::workdir_check::reason_text(code).to_string();
                let text = format!(
                    "{head}\n{}\n{}",
                    tdoc("目前的工作目錄無法使用（{0}），無法儲存。若直接變更，修改內容將會保留，日後儲存至新位置。")
                        .replace("{0}", &why),
                    tdoc("要直接變更嗎？")
                );
                match forced.as_deref() {
                    Some("cancel") => println!("未儲存的變更（變更工作目錄）：取消"),
                    Some(_) => {
                        println!("未儲存的變更（變更工作目錄）：直接變更");
                        go();
                    }
                    None => {
                        let act = tdoc("直接變更(&K)");
                        crate::shell::confirm_then(
                            &tdoc("未儲存的變更"),
                            &text,
                            &act,
                            move |yes| {
                                if yes {
                                    go();
                                }
                            },
                        )
                    }
                }
                return;
            }
            let sv = sv.clone();
            let decide = move |answer: crate::shell::Answer| {
                use crate::shell::Answer;
                println!("未儲存的變更（變更工作目錄）：{answer:?}");
                match answer {
                    Answer::Save => sv(Box::new(move |saved| {
                        if saved {
                            go();
                        }
                    })),
                    Answer::Discard => go(),
                    Answer::Cancel => {}
                }
            };
            match forced.as_deref() {
                Some("save") => decide(crate::shell::Answer::Save),
                Some("discard") => decide(crate::shell::Answer::Discard),
                Some(_) => decide(crate::shell::Answer::Cancel),
                None => crate::shell::ask_save_then(
                    &tdoc("未儲存的變更"),
                    &format!(
                        "{head}\n{}",
                        tdoc(
                            "要先儲存至目前的工作目錄嗎？若直接變更，修改內容將會保留，日後儲存至新位置。"
                        ),
                    ),
                    &tdoc("先存到目前位置(&S)"),
                    &tdoc("直接變更(&K)"),
                    decide,
                ),
            }
        })
    };
    let cwd = change_workdir.clone();
    // 檢視 ▸ 時間格式／歌詞表欄位／空白可視化（Qt 版 viewprefs.py、textpanel._show_whitespace）：
    // 勾選由選單切好（時間格式是互斥群組），照勾選套用；時間格式記在設定檔、欄位記在介面狀態、空白可視化不寫回（同 Qt 版）
    let view_prefs = {
        let (w, cfg, cc, secs, rtr) = (
            ui.as_weak(),
            cfg.clone(),
            cmds_cell.clone(),
            time_secs.clone(),
            refresh_transport.clone(),
        );
        Rc::new(move |id: &str| {
            let Some(ui) = w.upgrade() else { return };
            let checked = |x: &str| cc.borrow().as_ref().is_some_and(|c| c.is_checked(x));
            let g = ui.global::<StudioTable>();
            let tv = |s: &str| crate::tc("ViewPrefs", "", s);
            let fail =
                |code: &str| ui.set_status(tv("設定未能儲存（{0}）。").replace("{0}", code).into());
            if let Some(fmt) = id.strip_prefix("view.timeFormat.") {
                secs.set(fmt == "seconds");
                rtr();
                println!("時間格式：{fmt}");
                if let Some(d) = cfg.as_deref() {
                    let now = karastella_core::settings::store::load(d).layer;
                    let same = matches!(
                        now.get(&["editor", "time_format"]),
                        Some(karastella_core::settings::Value::Str(m)) if m == fmt
                    ) || (fmt == "mmss"
                        && now.get(&["editor", "time_format"]).is_none());
                    if !same
                        && let Err(e) = karastella_core::settings::store::save(
                            d,
                            &[karastella_core::settings::edit::Change::set(
                                &["editor", "time_format"],
                                karastella_core::settings::Value::Str(fmt.into()),
                            )],
                        )
                    {
                        fail(&e.diagnostic().code);
                    }
                }
            } else if id.starts_with("view.sheetColumns.") {
                let on = checked(id);
                if id == "view.sheetColumns.lineTime" {
                    g.set_col_head(on);
                } else {
                    g.set_col_singer(on);
                }
                let cols = (g.get_col_head(), g.get_col_singer());
                println!("歌詞表欄位：行頭時間 {}、演唱者 {}", cols.0, cols.1);
                if let Some(d) = cfg.as_deref() {
                    let mut state = karastella_core::settings::files::load_ui_state(
                        d,
                        std::time::SystemTime::now(),
                    )
                    .state;
                    studio_table::store_sheet_columns(&mut state, cols);
                    if let Err(e) = karastella_core::settings::files::save_ui_state(d, &state) {
                        fail(&e.diagnostic().code);
                    }
                }
            } else {
                // view.whitespace：樣式照設定檔的現值（選項改過的樣式也照它）
                let on = checked(id);
                let fresh = cfg
                    .as_deref()
                    .map(|d| karastella_core::settings::store::load(d).layer);
                let style = studio_table::whitespace_style(fresh.as_ref());
                g.set_ws_style(if on { style } else { 0 });
                println!("空白可視化：{on}（樣式 {style}）");
            }
        })
    };
    let vpf = view_prefs.clone();
    // 時間標籤 ▸ 設定時間…（Qt 版 editing.set_time）：沿用名稱對話框（樣稿 bp-settime），只換字；
    // 預填選到那一站的時間（沒有時間就空白；空白時確定不能按）；看不懂的時間寫在對話框裡；打點模式中也能用（同 Qt 版）
    let set_time_dlg: Rc<RefCell<Option<crate::StudioNameDialog>>> = Rc::default();
    let set_time = {
        let (w, doc, holder) = (ui.as_weak(), doc.clone(), set_time_dlg.clone());
        let (rr, pd, rtl) = (
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let te = |s: &str| crate::tc("Editing", "", s);
            let (now, at) = {
                let d = doc.borrow();
                let Some(s) = d.session.as_ref() else { return };
                if s.selection().line.is_none() {
                    let m = te("先選一個單位或行。");
                    println!("設定時間：{m}");
                    ui.set_status(m.into());
                    return;
                }
                (crate::studio_props::station_text(s), s.selection())
            };
            let Ok(dlg) = crate::StudioNameDialog::new() else {
                return;
            };
            let p = crate::plain;
            dlg.set_window_title(te("設定時間").into());
            dlg.set_label(te("時間（例：01:23.456）：").into());
            dlg.set_value(now.into());
            dlg.set_ok_text(p(&crate::tc("Options", "", "確定")).into());
            dlg.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
            // 打字時當場提示：行頭或第一個單位會一起改、比前一個早或同值；看不懂的寫在下面、不能按確定（dialogs §7）
            {
                let (wk, doc) = (dlg.as_weak(), doc.clone());
                let check = move || {
                    let Some(d) = wk.upgrade() else { return };
                    let text = d.get_value().to_string();
                    let Some(eff) = crate::studio_transform::parse_time(&text) else {
                        d.set_ready(false);
                        d.set_note(if text.trim().is_empty() {
                            "".into()
                        } else {
                            te("不是有效的時間：{0}").replace("{0}", &text).into()
                        });
                        return;
                    };
                    d.set_ready(true);
                    let note = doc
                        .borrow()
                        .session
                        .as_ref()
                        .and_then(|s| s.set_time_note_at(at, eff));
                    d.set_note(note.map(set_time_hint).unwrap_or_default().into());
                };
                check();
                dlg.on_edited(check);
            }
            let wk = dlg.as_weak();
            dlg.on_cancel(move || {
                if let Some(d) = wk.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
                println!("設定時間：取消");
            });
            let wk = dlg.as_weak();
            let (w2, doc, rr, pd, rtl) =
                (w.clone(), doc.clone(), rr.clone(), pd.clone(), rtl.clone());
            dlg.on_ok(move || {
                let Some(d) = wk.upgrade() else { return };
                let value = d.get_value().to_string();
                if !d.get_ready() {
                    // 看不懂的時間：對話框留著，打的字不會不見
                    println!("設定時間：{}", d.get_note());
                    return;
                }
                let _ = crate::window_stack::hide(&d);
                let Some(ui) = w2.upgrade() else { return };
                let msg = match crate::studio_transform::parse_time(&value) {
                    None => te("不是有效的時間：{0}").replace("{0}", &value),
                    Some(eff) => {
                        let mut dd = doc.borrow_mut();
                        let Some(s) = dd.session.as_mut() else { return };
                        // 對話框開著時打點游標可能自己移走（循環目前行繞回）：寫在打開時選的那一站
                        if s.selection() != at {
                            s.select(at);
                        }
                        let station = s.selection().station;
                        match s.apply_time(karastella_core::edit::actions::TimeAction::Set {
                            station,
                            eff,
                        }) {
                            Ok(_) => studio_table::time_text(eff),
                            Err(e) => studio_table::edit_refusal_text(e),
                        }
                    }
                };
                println!("設定時間：{msg}");
                ui.set_status(msg.into());
                rr();
                pd();
                rtl();
            });
            let _ = crate::window_stack::show(&dlg);
            crate::raise(dlg.window());
            *holder.borrow_mut() = Some(dlg);
        })
    };
    let stm = set_time.clone();
    // 編輯 ▸ 特殊貼上（只貼時間）…（Qt 版 timeclip.py 的 paste）：
    // 只複製一站＝直接寫（PV-472）；否則選貼法與平移方式 → 試算 → 影響預覽 → 套用（一個復原步驟）；照相同的字一個都沒對上時
    // 不開預覽，問要不要照順序貼。沒有複製過時間時照 Qt 版的說法；打點中不能用（那時同一個鍵是打點貼上，PV-471）
    let paste_dlg: Rc<RefCell<Option<crate::StudioPasteTimesDialog>>> = Rc::default();
    let nomatch_dlg: Rc<RefCell<Option<crate::StudioPasteNoMatch>>> = Rc::default();
    // 試算並開影響預覽（貼法, 平移方式的編號, 播放頭）；一個都沒對上時改問照順序貼，再呼叫自己一次
    type PastePlan = Rc<dyn Fn(karastella_core::edit::session::PasteHow, usize, Option<i64>)>;
    let paste_plan: Rc<RefCell<Option<PastePlan>>> = Rc::default();
    {
        let (w, doc, holder, nmd, me) = (
            ui.as_weak(),
            doc.clone(),
            impact_dlg.clone(),
            nomatch_dlg.clone(),
            paste_plan.clone(),
        );
        let (rr, pd, rtl) = (
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let f: PastePlan = Rc::new(move |how, mode, playhead| {
            use crate::studio_timeclip as tcl;
            use karastella_core::edit::session::{PasteHow, PasteTimesMode, TimeClipRefusal};
            let Some(ui) = w.upgrade() else { return };
            let tt = |s: &str| crate::tc("TimeClip", "", s);
            let m = match mode {
                tcl::MODE_PERLINE => PasteTimesMode::PerLine,
                tcl::MODE_PLAYHEAD => match playhead {
                    Some(ms) => PasteTimesMode::Playhead(ms),
                    None => return,
                },
                tcl::MODE_ORIGINAL => PasteTimesMode::Original,
                _ => PasteTimesMode::TargetStart,
            };
            let planned = {
                let mut dd = doc.borrow_mut();
                let Some(s) = dd.session.as_mut() else { return };
                match s.paste_times_plan_how(how, m) {
                    Ok(p) => {
                        let (labels, rows) = tcl::preview_rows(s, &p);
                        Ok((
                            rows,
                            tcl::summary(&p, how, mode, &labels),
                            p.matched(),
                            p.revision,
                        ))
                    }
                    Err(TimeClipRefusal::NoMatch) if how == PasteHow::SameText => Err(Some(
                        s.time_clip()
                            .map(|c| tcl::no_match_body(s, c))
                            .unwrap_or_default(),
                    )),
                    Err(e) => {
                        let msg = tcl::refusal_text(e);
                        println!("特殊貼上：{msg}");
                        ui.set_status(msg.into());
                        Err(None)
                    }
                }
            };
            let (rows, summary, matched, rev) = match planned {
                Ok(x) => x,
                Err(None) => return,
                Err(Some(body)) => {
                    // 一個都沒對上：說明＋預設「照順序貼」
                    let Ok(d) = crate::StudioPasteNoMatch::new() else {
                        return;
                    };
                    d.set_window_title(tt("特殊貼上（只貼時間）").into());
                    d.set_body(body.into());
                    d.set_ok_text(tt("依順序貼上(&Q)").into());
                    d.set_cancel_text(crate::plain(&crate::tc("Options", "", "取消")).into());
                    let wk = d.as_weak();
                    d.on_cancel(move || {
                        if let Some(d) = wk.upgrade() {
                            let _ = crate::window_stack::hide(&d);
                        }
                        println!("特殊貼上：沒對上，取消");
                    });
                    let (wk, me) = (d.as_weak(), me.clone());
                    d.on_ok(move || {
                        if let Some(d) = wk.upgrade() {
                            let _ = crate::window_stack::hide(&d);
                        }
                        println!("特殊貼上：沒對上，改照順序貼");
                        let again = me.borrow().clone();
                        if let Some(again) = again {
                            again(PasteHow::InOrder, mode, playhead);
                        }
                    });
                    println!("特殊貼上：一個都沒對上，問要不要照順序貼");
                    let _ = crate::window_stack::show(&d);
                    crate::raise(d.window());
                    *nmd.borrow_mut() = Some(d);
                    return;
                }
            };
            println!("特殊貼上：試算 對上 {matched} 個、{} 行", rows.len());
            let commit = {
                let (w, doc, rr, pd, rtl) =
                    (w.clone(), doc.clone(), rr.clone(), pd.clone(), rtl.clone());
                move || {
                    let Some(ui) = w.upgrade() else { return };
                    let res = doc
                        .borrow_mut()
                        .session
                        .as_mut()
                        .map(|s| s.paste_times_commit(rev));
                    match res {
                        Some(Ok(_)) => {
                            println!("特殊貼上：套用 {matched} 個");
                            rr();
                            pd();
                            rtl();
                            ui.set_status(
                                tt("貼了 {0} 個")
                                    .replace("{0}", &matched.to_string())
                                    .into(),
                            );
                        }
                        Some(Err(e)) => {
                            let msg = crate::studio_timeclip::refusal_text(e);
                            println!("特殊貼上：{msg}");
                            ui.set_status(msg.into());
                        }
                        None => {}
                    }
                }
            };
            match crate::studio_impact::open(
                &tt("特殊貼上（只貼時間）"),
                &rows,
                &summary,
                0,
                Some(matched),
                commit,
                |_| {},
            ) {
                Ok(d) => *holder.borrow_mut() = Some(d),
                Err(e) => println!("影響預覽：畫面打不開（{e}）"),
            }
        });
        *paste_plan.borrow_mut() = Some(f);
    }
    let paste_times = {
        let (w, doc, audio, tap, pdh, plan) = (
            ui.as_weak(),
            doc.clone(),
            audio.clone(),
            tap.clone(),
            paste_dlg.clone(),
            paste_plan.clone(),
        );
        let (rr, pd, rtl) = (
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        Rc::new(move || {
            use crate::studio_timeclip as tcl;
            use karastella_core::edit::session::{PasteHow, PasteTimesMode, TimeClipRefusal};
            let Some(ui) = w.upgrade() else { return };
            // 晚於歌曲長度的站不寫（time-clipboard §4）：先告訴核心音檔多長
            let length = audio
                .borrow()
                .transport
                .as_ref()
                .map(|t| i64::try_from(t.duration_ms).unwrap_or(i64::MAX));
            if let Some(s) = doc.borrow_mut().session.as_mut() {
                s.set_audio_length(length);
            }
            // 打點中＝打點貼上（PV-471；Qt 版 tapping 的 pasteHeard → timeclip.tap_paste）：第一個動作讀「這一下聽到的是哪一刻」
            // （和蓋章同一個算法），當作複製來的第一個時間點；貼法照上次選的，直接寫、不開對話框
            if tap.borrow().active() {
                let heard = audio.borrow().transport.as_ref().and_then(|t| {
                    let tp = tap.borrow();
                    t.heard_ms(tp.calib_ns, tp.live_until())
                });
                let Some((ms, _live)) = heard else {
                    return;
                };
                let ms = ms.round() as i64;
                let (how, _) = tcl::last();
                let done = {
                    let mut dd = doc.borrow_mut();
                    let Some(s) = dd.session.as_mut() else { return };
                    s.paste_times_plan_how(how, PasteTimesMode::Playhead(ms))
                        .and_then(|plan| {
                            s.paste_times_commit(plan.revision).map(|_| plan.matched())
                        })
                };
                let msg = match done {
                    Ok(n) => {
                        rr();
                        pd();
                        rtl();
                        tcl::tap_paste_text(n, ms)
                    }
                    Err(e) => tcl::refusal_text(e),
                };
                println!("特殊貼上：打點貼上（{msg}）");
                ui.set_status(msg.into());
                return;
            }
            let tt = |s: &str| crate::tc("TimeClip", "", s);
            let p = crate::plain;
            let (clip, station) = {
                let d = doc.borrow();
                let Some(s) = d.session.as_ref() else { return };
                (s.time_clip().cloned(), tcl::station_text(s))
            };
            let Some(clip) = clip else {
                let m = tcl::refusal_text(TimeClipRefusal::Empty);
                println!("特殊貼上：{m}");
                ui.set_status(m.into());
                return;
            };
            // 只複製了一站：照順序直接寫到選取的那一站，不開預覽；狀態列說明（PV-472）
            if clip.is_single() {
                let done = {
                    let mut dd = doc.borrow_mut();
                    let Some(s) = dd.session.as_mut() else { return };
                    s.paste_times_plan_how(PasteHow::InOrder, PasteTimesMode::Original)
                        .and_then(|plan| s.paste_times_commit(plan.revision).map(|_| ()))
                        .map(|()| tcl::single_text(&tcl::station_text(s)))
                };
                match done {
                    Ok(msg) => {
                        println!("特殊貼上：只有一站，直接寫（{msg}）");
                        rr();
                        pd();
                        rtl();
                        ui.set_status(msg.into());
                    }
                    Err(e) => {
                        let m = tcl::refusal_text(e);
                        println!("特殊貼上：{m}");
                        ui.set_status(m.into());
                    }
                }
                return;
            }
            let Ok(dlg) = crate::StudioPasteTimesDialog::new() else {
                return;
            };
            let playhead = audio
                .borrow()
                .transport
                .as_ref()
                .map(|t| t.position().0.round() as i64);
            let split = |s: &str| tcl::split_label(&tt(s));
            let hows = [
                split("依相同的字(&W)：僅貼上相同的字，不同的字不變更"),
                split("依順序(&Q)：不比對文字，逐站對應（行頭、每個字的開始、行尾）"),
            ];
            let sv = |v: Vec<String>| {
                slint::ModelRc::new(slint::VecModel::from(
                    v.into_iter()
                        .map(slint::SharedString::from)
                        .collect::<Vec<_>>(),
                ))
            };
            dlg.set_window_title(tt("特殊貼上（只貼時間）").into());
            dlg.set_note(tcl::info_note(&clip).into());
            dlg.set_how_title(tt("貼法").into());
            dlg.set_hows(sv(hows.iter().map(|x| x.0.clone()).collect()));
            dlg.set_how_details(sv(hows.iter().map(|x| x.1.clone()).collect()));
            dlg.set_mode_title(tt("平移").into());
            dlg.set_modes(sv([
                "對齊選取的字原本的時間(&T)",
                "每一行對齊目標行原本的行頭(&L)",
                "平移到播放頭(&P)",
                "依原本的時間(&O)",
            ]
            .iter()
            .map(|x| p(&tt(x)))
            .collect()));
            dlg.set_mode_details(sv(tcl::mode_details(&station, playhead)));
            dlg.set_playhead_index(tcl::MODE_PLAYHEAD as i32);
            dlg.set_playhead_ok(playhead.is_some());
            // 預設照上次選的（PV-475）；沒有音訊時不能選播放頭，退回對齊選取的字
            let (last_how, last_mode) = tcl::last();
            let mode = if last_mode == tcl::MODE_PLAYHEAD && playhead.is_none() {
                tcl::MODE_TARGET
            } else {
                last_mode
            };
            dlg.set_current(mode as i32);
            dlg.set_how_current(i32::from(last_how == PasteHow::InOrder));
            dlg.set_ok_text(p(&tt("試算…")).into());
            dlg.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
            let wk = dlg.as_weak();
            dlg.on_cancel(move || {
                if let Some(d) = wk.upgrade() {
                    let _ = crate::window_stack::hide(&d);
                }
                println!("特殊貼上：取消");
            });
            let (wk, plan) = (dlg.as_weak(), plan.clone());
            dlg.on_ok(move || {
                let Some(d) = wk.upgrade() else { return };
                let _ = crate::window_stack::hide(&d);
                let how = if d.get_how_current() == 1 {
                    PasteHow::InOrder
                } else {
                    PasteHow::SameText
                };
                let mode = usize::try_from(d.get_current()).unwrap_or(tcl::MODE_TARGET);
                tcl::remember(how, mode);
                let f = plan.borrow().clone();
                if let Some(f) = f {
                    f(how, mode, playhead);
                }
            });
            let _ = crate::window_stack::show(&dlg);
            crate::raise(dlg.window());
            *pdh.borrow_mut() = Some(dlg);
        })
    };
    let pst = paste_times.clone();
    // 測試掛鉤（--command 與 --command-at 共用）：在開著的對話框裡填字、選、按。settime.ok:<字>＝填字再按確定、settime.cancel；
    // paste.how:<第幾個>（0 照相同的字、1 照順序）、paste.mode:<第幾個>（0 對齊選取的字、1 每一行、2 播放頭、3 照原本）、paste.ok、paste.cancel、
    // paste.nomatch.ok、paste.nomatch.cancel；impact.apply、impact.cancel（--command-at 用；--command 另有同名的）。認得回 true
    let dlg_hook: Rc<dyn Fn(&str) -> bool> = {
        let (sd, pdl, imp, nmd) = (
            set_time_dlg.clone(),
            paste_dlg.clone(),
            impact_dlg.clone(),
            nomatch_dlg.clone(),
        );
        // 平移縮放（transform.*）與時間軸上照方塊的字拉範圍（bandtext）：--command 與 --command-at 共用
        let (transform_dlg, huw) = (transform_dlg.clone(), ui.as_weak());
        let afi = autofill_intro.clone();
        Rc::new(move |x: &str| {
            // 打點時自動補完的說明：autofill.alt:<字母>＝對話框裡按 Alt＋那個字母（真的鍵盤事件）；autofill.state＝印出開著沒、選項
            if let Some(rest) = x.strip_prefix("autofill.") {
                use slint::platform::{Key, WindowEvent};
                let d = afi
                    .borrow()
                    .as_ref()
                    .map(slint::ComponentHandle::clone_strong);
                let Some(d) = d else {
                    println!("自動補完說明：沒有開過");
                    return true;
                };
                if let Some(c) = rest.strip_prefix("alt:") {
                    let win = d.window();
                    win.dispatch_event(WindowEvent::KeyPressed {
                        text: Key::Alt.into(),
                    });
                    win.dispatch_event(WindowEvent::KeyPressed { text: c.into() });
                    win.dispatch_event(WindowEvent::KeyReleased { text: c.into() });
                    win.dispatch_event(WindowEvent::KeyReleased {
                        text: Key::Alt.into(),
                    });
                } else if rest == "state" {
                    println!(
                        "自動補完說明：開著 {}、模式 {}、不再提醒 {}",
                        d.window().is_visible(),
                        d.get_mode(),
                        d.get_never()
                    );
                }
                return true;
            }
            // snap:<路徑.bmp>＝把主視窗目前的畫面存成 BMP（完成後和藍圖對照用的圖；只存測試自己開的這個視窗，
            // 不截使用者的螢幕；路徑由測試給，放在 target/ 底下）
            if let Some(path) = x.strip_prefix("snap:") {
                let Some(ui) = huw.upgrade() else { return true };
                match ui.window().take_snapshot() {
                    Ok(px) => {
                        let (w, h) = (px.width() as usize, px.height() as usize);
                        let row = (w * 3).div_ceil(4) * 4;
                        let size = 54 + row * h;
                        let mut b = Vec::with_capacity(size);
                        b.extend_from_slice(b"BM");
                        b.extend_from_slice(&(size as u32).to_le_bytes());
                        b.extend_from_slice(&0u32.to_le_bytes());
                        b.extend_from_slice(&54u32.to_le_bytes());
                        b.extend_from_slice(&40u32.to_le_bytes());
                        b.extend_from_slice(&(w as i32).to_le_bytes());
                        b.extend_from_slice(&(h as i32).to_le_bytes());
                        b.extend_from_slice(&1u16.to_le_bytes());
                        b.extend_from_slice(&24u16.to_le_bytes());
                        b.extend_from_slice(&[0u8; 24]);
                        let data = px.as_slice();
                        for y in (0..h).rev() {
                            let start = b.len();
                            for p in &data[y * w..(y + 1) * w] {
                                b.extend_from_slice(&[p.b, p.g, p.r]);
                            }
                            b.resize(start + row, 0);
                        }
                        // 經沙箱閘門寫：檔案所在的資料夾當工作目錄（測試給的 target/ 底下）
                        let p = Path::new(path);
                        let r = p
                            .parent()
                            .ok_or_else(|| "路徑沒有資料夾".to_string())
                            .and_then(|dir| {
                                karastella_core::sandbox::Sandbox::open(
                                    dir,
                                    &karastella_core::sandbox::Policy {
                                        broad_confirmed: true,
                                        ..karastella_core::sandbox::Policy::default()
                                    },
                                )
                                .map_err(|e| e.to_string())
                            })
                            .and_then(|sb| sb.write_atomic(p, &b).map_err(|e| e.to_string()));
                        match r {
                            Ok(_) => println!("測試：畫面存到 {path}（{w}×{h}）"),
                            Err(e) => println!("測試：畫面存不了：{e}"),
                        }
                    }
                    Err(e) => println!("測試：畫面存不了：{e}"),
                }
                return true;
            }
            if x.starts_with("transform.") {
                let d = transform_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match (d, x) {
                    (Some(d), "transform.apply") => d.invoke_apply(),
                    (Some(d), "transform.summary") => {
                        println!(
                            "測試：平移縮放「{}」（能套用：{}）｜說明「{}」",
                            d.get_summary(),
                            d.get_can_apply(),
                            d.get_note().replace('\n', "／")
                        );
                    }
                    (Some(d), x) if x.starts_with("transform.delta:") => {
                        if let Ok(v) = x["transform.delta:".len()..].parse::<i32>() {
                            d.invoke_delta_edited(v);
                        }
                    }
                    (Some(d), x) if x.starts_with("transform.value:") => {
                        d.set_value_text(x["transform.value:".len()..].into());
                        d.invoke_changed();
                    }
                    (Some(d), x) if x.starts_with("transform.mode:") => {
                        if let Ok(v) = x["transform.mode:".len()..].parse::<i32>() {
                            d.set_mode_index(v);
                            d.invoke_changed();
                        }
                    }
                    _ => println!("測試：沒有開著的平移縮放"),
                }
                return true;
            }
            if let Some(rest) = x.strip_prefix("bandtext:") {
                let Some(ui) = huw.upgrade() else { return true };
                use slint::Model;
                let v: Vec<&str> = rest.split(',').collect();
                let blocks = ui.global::<StudioTimeline>().get_blocks();
                let find = |t: &str| blocks.iter().find(|x| x.text.as_str() == t && !x.reading);
                if let [a, z, rest @ ..] = &v[..]
                    && let (Some(a), Some(z)) = (find(a), find(z))
                {
                    ui.global::<StudioTimeline>().invoke_band(
                        a.x + 1.0,
                        z.x + z.w - 1.0,
                        a.row,
                        rest.first() == Some(&"c"),
                    );
                } else {
                    println!("測試：時間軸上找不到 {x}");
                }
                return true;
            }
            if let Some(v) = x.strip_prefix("settime.ok:") {
                let d = sd.borrow().as_ref().map(ComponentHandle::clone_strong);
                match d {
                    Some(d) => {
                        // 和真的打字一樣：先檢查打的時間，再按確定
                        d.set_value(v.into());
                        d.invoke_edited();
                        d.invoke_ok();
                    }
                    None => println!("測試：沒有開著的設定時間"),
                }
            } else if x == "settime.cancel" {
                let d = sd.borrow().as_ref().map(ComponentHandle::clone_strong);
                if let Some(d) = d {
                    d.invoke_cancel();
                }
            } else if let Some(n) = x.strip_prefix("paste.mode:") {
                if let Some(d) = pdl.borrow().as_ref() {
                    d.set_current(n.parse().unwrap_or(0));
                    println!("測試：特殊貼上 能選播放頭 {}", d.get_playhead_ok());
                }
            } else if let Some(n) = x.strip_prefix("paste.how:") {
                if let Some(d) = pdl.borrow().as_ref() {
                    d.set_how_current(n.parse().unwrap_or(0));
                }
            } else if x == "paste.nomatch.ok" || x == "paste.nomatch.cancel" {
                let d = nmd.borrow().as_ref().map(ComponentHandle::clone_strong);
                match d {
                    Some(d) if x == "paste.nomatch.ok" => d.invoke_ok(),
                    Some(d) => d.invoke_cancel(),
                    None => println!("測試：沒有開著的「一個都沒對上」"),
                }
            } else if x == "paste.ok" || x == "paste.cancel" {
                let d = pdl.borrow().as_ref().map(ComponentHandle::clone_strong);
                match d {
                    Some(d) if x == "paste.ok" => d.invoke_ok(),
                    Some(d) => d.invoke_cancel(),
                    None => println!("測試：沒有開著的特殊貼上"),
                }
            } else if x == "impact.apply" || x == "impact.cancel" {
                let d = imp.borrow().as_ref().map(ComponentHandle::clone_strong);
                match d {
                    Some(d) if x == "impact.apply" => d.invoke_apply(),
                    Some(d) => d.invoke_cancel(),
                    None => println!("測試：沒有開著的影響預覽"),
                }
            } else if x.starts_with("impact.") {
                let d = imp.borrow().as_ref().map(ComponentHandle::clone_strong);
                // 關掉的還留著：不送給它
                let d = d.filter(crate::window_stack::is_visible);
                return d.is_none_or(|d| crate::studio_impact::test_command(&d, x));
            } else {
                return false;
            }
            true
        })
    };
    let dlg_hook_at = dlg_hook.clone();
    // 測試用（--command 與 --command-at 都認得）：
    // textpanel.open／textpanel.text:<文字，\n 是換行>／textpanel.apply／textpanel.discard／textpanel.dump；
    // 讀音分頁的 readingPanel.*、翻譯分頁的 pairpanel.*（各自的 `test_command`）
    let text_hook = {
        let (reading, pair) = (reading_panel.clone(), pairpanel.clone());
        let (w, panel, toggle, apply, discard) = (
            ui.as_weak(),
            text_panel.clone(),
            toggle_text_panel.clone(),
            text_apply.clone(),
            text_discard.clone(),
        );
        move |id: &str| -> bool {
            if id.starts_with("readingPanel.") {
                return reading.as_ref().is_some_and(|p| p.test_command(id));
            }
            if id.starts_with("pairpanel.") {
                return pair.test_command(id);
            }
            let Some(ui) = w.upgrade().filter(|_| id.starts_with("textpanel.")) else {
                return false;
            };
            let g = ui.global::<crate::StudioTextTab>();
            match id {
                "textpanel.open" if !ui.get_tp_shown() => {
                    toggle();
                }
                "textpanel.apply" => apply(),
                "textpanel.discard" => discard(),
                _ => {
                    if let Some(t) = id
                        .strip_prefix("textpanel.text:")
                        .filter(|_| panel.borrow().is_some())
                    {
                        let t = t.replace("\\n", "\n");
                        g.set_text(t.clone().into());
                        g.invoke_edited(t.into());
                    }
                }
            }
            if let Some(st) = panel.borrow().as_ref() {
                println!(
                    "測試：文字面板 未套用 {}、說明「{}」、文字 {:?}、在右欄 {}",
                    st.dirty,
                    g.get_note(),
                    g.get_text().to_string(),
                    ui.get_tp_shown()
                );
            }
            true
        }
    };
    let text_hook_at = text_hook.clone();
    // 測試用（--command 與 --command-at 都認得）：`winkey:<鍵>`、`options.<…>`、`gamepad.keys.<…>`（開著的手把按鍵）、
    // `gamepad.press:<按鍵>`／`gamepad.release:<按鍵>`（假的手把）、`quick.act:<按鈕>`、`quick.unit:<第幾行>:<第幾個單位>`、`quick.dump`
    let test_pads = {
        let (w, quick, keys, options) = (
            ui.as_weak(),
            quick_late.clone(),
            gamepad_dlg.clone(),
            options_dlg.clone(),
        );
        move |id: &str| -> bool {
            let done = if let Some(spec) = id.strip_prefix("winkey:") {
                w.upgrade().map(|ui| test_window_key(&ui, spec)).is_some()
            } else if id.starts_with("gamepad.keys.") {
                let d = keys.borrow().clone();
                d.is_some_and(|d| d.test_command(id))
            } else if id.starts_with("gamepad.") || id.starts_with("quick.") {
                let q = quick.borrow().clone();
                q.is_some_and(|q| q.test_command(id))
            } else if id.starts_with("options.") {
                let d = options.borrow().clone();
                d.is_some_and(|d| d.test_command(id))
            } else {
                return false;
            };
            if !done {
                println!("測試：看不懂 {id}，或沒有開著");
            }
            true
        }
    };
    let test_pads_at = test_pads.clone();
    let (itl, fsc) = (interlude_cmd.clone(), full_screen.clone());
    let (apr, zoomer, zwin) = (appearance.clone(), text_zoom.clone(), ui.as_weak());
    let qkl = quick_late.clone();
    let (mslk, mslw) = (msel.clone(), ui.as_weak());
    let finish = finish_typing.clone();
    let cmds = Rc::new(Commands::attach(&ui, move |id| {
        if sg(id) {
            return;
        }
        // 快速打點開著時只做打點用得到的
        if !crate::studio_quick::allowed(id) && qkl.borrow().as_ref().is_some_and(|q| q.active()) {
            println!("快速打點：不做 {id}");
            return;
        }
        // 多段時停用的指令（快捷鍵也會走到這裡）：不做、狀態列說明（Qt 版 multisel 的 hovered 說明）
        if mslk.active() && crate::studio_multisel::LOCKED.contains(&id) {
            if let Some(u) = mslw.upgrade() {
                u.set_status(crate::studio_multisel::locked_text().into());
            }
            return;
        }
        // 會存檔、換文件、改文件的指令：正在打的框先收尾。復原、剪貼、播放、畫面的不必（在框裡按的是框自己的）
        let aside = ["edit.", "play.", "view.", "help."]
            .iter()
            .any(|p| id.starts_with(p));
        let after = ["view.sourceMode", "edit.find", "edit.replace", "edit.goto"];
        if (!aside || after.iter().any(|p| id.starts_with(p))) && !finish() {
            Commands::not_done();
            return;
        }
        match id {
            "view.sourceMode" => {
                if src_on.borrow().is_some() {
                    source_after.borrow_mut().take();
                    srcl();
                } else {
                    srce();
                }
            }
            "file.open" => {
                let t = |s: &str| crate::tc("Document", "", s);
                let pats = |p: &[&str]| p.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
                let all: Vec<String> = PROJECT_PATTERNS
                    .iter()
                    .map(|p| (*p).to_string())
                    .chain(lyric_patterns())
                    .collect();
                let (op, cu) = (op.clone(), cu.clone());
                crate::shell::open_files_then(
                    0,
                    &karastella_shell::OpenOptions {
                        common: karastella_shell::Common {
                            title: Some(t("開啟")),
                            client_guid: Some(OPEN_GUID),
                            ..Default::default()
                        },
                        filters: vec![
                            karastella_shell::Filter {
                                name: t("專案與歌詞檔"),
                                patterns: all,
                            },
                            karastella_shell::Filter {
                                name: t("{app} 專案"),
                                patterns: pats(&PROJECT_PATTERNS),
                            },
                            karastella_shell::Filter {
                                name: t("歌詞檔"),
                                patterns: lyric_patterns(),
                            },
                            karastella_shell::Filter {
                                name: t("所有檔案"),
                                patterns: vec!["*.*".into()],
                            },
                        ],
                        ..Default::default()
                    },
                    move |paths| {
                        if let Some(p) = paths.into_iter().next() {
                            cu(Box::new(move |()| op(&p, Box::new(|_| {}))));
                        }
                    },
                );
            }
            "file.save" => {
                sv(Box::new(|_| {}));
            }
            "file.export" => ex(String::new()),
            "file.outputSettings" => {
                eam.set(true);
                ex(String::new());
            }
            id if id.starts_with("view.workspace.") => {
                if let Some(w) = &wsp {
                    match id {
                        "view.workspace.save" => w.ask_save(),
                        "view.workspace.manage" => w.manage(),
                        "view.workspace.reset" => w.reset(),
                        _ => w.switch(&id["view.workspace.".len()..]),
                    }
                }
            }
            "view.preview.settings" => pvs(),
            "view.preview.look.edit" => lke(),
            id if id.starts_with("view.preview.style.")
                || id.starts_with("view.preview.fontSize.")
                || id.starts_with("view.preview.position.")
                || id.starts_with("view.preview.size.")
                || id == "view.preview.look.follow"
                || id == "view.preview.look.custom"
                || id == "view.preview.look.copy"
                || id == "view.preview.look.compact"
                || id == "view.preview.translation" =>
            {
                pvo(id)
            }
            "file.quickExport" => qe(),
            "file.loadAudio" => {
                let t = |s: &str| ttr(s);
                let la = la.clone();
                crate::shell::open_files_then(
                    0,
                    &karastella_shell::OpenOptions {
                        common: karastella_shell::Common {
                            title: Some(t("載入音訊")),
                            client_guid: Some(studio_audio::AUDIO_GUID),
                            ..Default::default()
                        },
                        filters: vec![
                            karastella_shell::Filter {
                                name: t("音訊檔"),
                                patterns: studio_audio::AUDIO_PATTERNS
                                    .iter()
                                    .map(|x| (*x).to_string())
                                    .collect(),
                            },
                            karastella_shell::Filter {
                                name: t("所有檔案"),
                                patterns: vec!["*.*".into()],
                            },
                        ],
                        ..Default::default()
                    },
                    move |paths| {
                        if let Some(p) = paths.into_iter().next() {
                            la(p, None);
                        }
                    },
                );
            }
            // 重新定位音訊：專案記的音檔找不到時選另一個位置的同一個檔（照記的雜湊比對；對不上就不綁定）
            "file.relinkAudio" => {
                let t = |s: &str| ttr(s);
                let (name, sha) = match rdoc.borrow().session.as_ref().and_then(|s| s.audio()) {
                    Some(r) => (studio_export_name(r).unwrap_or_default(), r.sha256.clone()),
                    None => return,
                };
                let (la, used) = (la.clone(), relinked.clone());
                crate::shell::open_files_then(
                    0,
                    &karastella_shell::OpenOptions {
                        common: karastella_shell::Common {
                            title: Some(t("重新定位音訊：{0}").replace("{0}", &name)),
                            client_guid: Some(studio_audio::AUDIO_GUID),
                            ..Default::default()
                        },
                        filters: vec![
                            karastella_shell::Filter {
                                name: t("音訊檔"),
                                patterns: studio_audio::AUDIO_PATTERNS
                                    .iter()
                                    .map(|x| (*x).to_string())
                                    .collect(),
                            },
                            karastella_shell::Filter {
                                name: t("所有檔案"),
                                patterns: vec!["*.*".into()],
                            },
                        ],
                        ..Default::default()
                    },
                    move |paths| {
                        if let Some(p) = paths.into_iter().next() {
                            used(&p);
                            la(p, Some(sha));
                        }
                    },
                );
            }
            "play.toggle" => pc("toggle", 0.0),
            "play.stop" => pc("stop", 0.0),
            "play.home" => pc("home", 0.0),
            "view.panel.preview" => {
                tp();
                let mut f = pfl.borrow_mut();
                let now = !f.get("preview").copied().unwrap_or(false);
                f.insert("preview", now);
            }
            // 打點模式：選單上的勾已經照規則切了，這裡照它進出（進不去時取消勾）
            "tag.tapMode" => {
                // 先放開借用再切換（借用的暫存值活到整個運算式結束，切換裡要可變借用，否則從選單切換打點會 panic）
                let on = !tap_is_on.borrow().active();
                tt(on);
            }
            "tag.stakeMode" => stk.toggle(),
            crate::studio_quick::ID => {
                let q = qkl.borrow().clone();
                if let Some(q) = q {
                    q.toggle();
                }
            }
            // 打點對象（傳輸列的分段鈕、選單；Qt 版 set_target）：打點模式開著時才換，換不了照核心的說法
            id if TARGET_IDS.contains(&id) => {
                if tpo.borrow().active()
                    && let Some(i) = TARGET_IDS.iter().position(|x| *x == id)
                {
                    tdt(&move |s| {
                        let target = crate::tapping::TARGETS.get(i)?;
                        Some(match s.tap_set_target(*target) {
                            Ok(_) => target_hint(s),
                            Err(e) => crate::tapping::refusal_text(&e),
                        })
                    });
                }
            }
            // 打點對象 5「樁」（Qt 版 set_target("stake")）：打點模式開著時換到打樁模式；沒開時沒有作用（同 1～4）
            "tag.target.stake" => {
                if tpo.borrow().active() {
                    stk.enter();
                }
            }
            "play.loop.enable" => lsw("toggle"),
            "play.loop.clear" => lsw("clear"),
            "play.loop.line" => tlo(),
            "play.loop.setA" => rlo("setA", None),
            "play.loop.setB" => rlo("setB", None),
            "play.loop.selection" => rlo("selection", None),
            // 時間尺、波形的右鍵：時間是按下的那一點（studio-ui §3.2 S8；Qt 版 transport.context_ms）
            "context.playHere" => pc("from", cxm.get()),
            "context.playheadHere" => pc("seek", cxm.get()),
            "context.loopAHere" => rlo("setA", Some(cxm.get())),
            "context.loopBHere" => rlo("setB", Some(cxm.get())),
            "play.selection" => pc("selection", 0.0),
            "play.toSelection" => pc("toSelection", 0.0),
            id if crate::studio_interlude::action_of(id).is_some() => itl(id),
            "view.fullScreen" => fsc(),
            "play.calibrate" => oc(false),
            id if id.starts_with("view.timeline.") || id == "view.panel.timeline" => tlc(id),
            "edit.undo" => ur(false),
            "edit.redo" => ur(true),
            id if crate::studio_lineops::action_of(id).is_some() => lo(id),
            id if crate::studio_seg::IDS.contains(&id) => so(id),
            id if crate::studio_tidy::IDS.contains(&id) => {
                tdy.run(id);
            }
            id if crate::studio_meta::IDS.contains(&id) => {
                mta.run(id);
            }
            id if crate::studio_recog::IDS.contains(&id) => {
                rcg.run(id);
            }
            "view.panel.reading" => {
                let now = !pfl.borrow().get("reading").copied().unwrap_or(false);
                pfl.borrow_mut().insert("reading", now);
                if let Some(p) = &rpn {
                    if now {
                        p.show();
                    } else {
                        p.hide();
                    }
                }
                if let Some(c) = rpc.borrow().as_ref() {
                    c.check("view.panel.reading", now);
                }
            }
            id if crate::studio_tracks::IDS.contains(&id) => {
                trk.run(id);
            }
            id if crate::studio_reading::IDS.contains(&id) => {
                rdg.run(id);
            }
            id if crate::studio_validation::IDS.contains(&id)
                || crate::studio_validation::FILTERS.contains(&id) =>
            {
                if let Some(p) = &vp {
                    match id {
                        "view.panel.validation" => {
                            let open = p.panel_command();
                            pfl.borrow_mut().insert("validation", open);
                            if let Some(c) = vcc.borrow().as_ref() {
                                c.check(id, open);
                            }
                        }
                        "tools.validate.now" => p.refresh(),
                        "tools.validate.goto" => p.goto(),
                        "tools.validate.next" => p.step(1),
                        "tools.validate.prev" => p.step(-1),
                        "tools.validate.dontShow" => p.dont_show(),
                        "tools.validate.skip" => p.skip(),
                        _ => {
                            // 篩選（可勾選；勾已經由選單切換了）：照新的勾選重排
                            p.fill();
                        }
                    }
                }
            }
            "edit.selectAll" => sall(),
            "tag.clear" => ctm(),
            "tag.shift" => otf(false),
            "tools.options" => oopt(None),
            id if crate::studio_profiles::IDS.contains(&id) => {
                if let Some(p) = &pfs {
                    p.run(id);
                }
            }
            "tools.shortcuts" => osc(),
            "tools.plugins" => opl(),
            // 縮放（跟著焦點；Qt 版 zoomfocus.py）：歌詞表、文字面板有焦點＝文字大小；鍵盤停在預覽上＝預覽的字級；
            // 其他地方（時間軸、選單列…）＝時間軸的放大／縮小／整首符合視窗
            "view.zoom.in" | "view.zoom.out" | "view.zoom.reset" => {
                let n = ["view.zoom.in", "view.zoom.out", "view.zoom.reset"]
                    .iter()
                    .position(|x| *x == id)
                    .unwrap_or(0);
                let on_preview = zwin
                    .upgrade()
                    .filter(|ui| ui.get_pv_focused() && ui.get_pv_shown());
                if let Some(ui) = on_preview {
                    let to = [
                        "view.preview.fontSize.in",
                        "view.preview.fontSize.out",
                        "view.preview.fontSize.reset",
                    ][n];
                    println!("縮放（跟著焦點）：{to}");
                    // 直接叫預覽的處理：在指令的處理裡再觸發指令，Slint 不會叫第二次
                    drop(ui);
                    pvo(to);
                    return;
                }
                let text =
                    zwin.upgrade().is_some_and(|ui| !ui.get_tl_focused()) && zoomer.focused();
                let to = if text {
                    [
                        "view.textSize.in",
                        "view.textSize.out",
                        "view.textSize.reset",
                    ][n]
                } else {
                    ["view.timeline.in", "view.timeline.out", "view.timeline.fit"][n]
                };
                println!("縮放（跟著焦點）：{to}");
                if text { tsz(to) } else { tlc(to) }
            }
            id if id.starts_with("view.appearance.") => apr(id),
            id if id.starts_with("view.timeFormat.")
                || id.starts_with("view.sheetColumns.")
                || id == "view.whitespace" =>
            {
                vpf(id)
            }
            "view.textSize.in" | "view.textSize.out" | "view.textSize.reset" => tsz(id),
            "tools.resetReminders" => rrm(),
            "file.workdir.open" | "help.logs" => odr(id),
            "file.workdir.change" => cwd(),
            "tools.launchLyrics" => lly(),
            "tag.kanaEdit.stakeFirst" | "tag.kanaEdit.cutWhileTapping" => kne(id),
            id if crate::studio_singers::IDS.contains(&id) => {
                mkd.run(id);
            }
            "file.reopenAs.encoding" | "file.reopenAs.format" => {
                use crate::studio_reopen::Mode;
                if let Some(r) = &rop {
                    let m = if id == "file.reopenAs.encoding" {
                        Mode::Encoding
                    } else {
                        Mode::Format
                    };
                    r.open(m, None, "", false);
                }
            }
            "play.speed.custom" => {
                if let Some(s) = &spd {
                    s.show();
                }
            }
            "tools.repairShortcuts" => {
                if let Some(l) = &lnk {
                    l.open();
                }
            }
            "lyric.reading.table" => {
                if let Some(t) = &rtb {
                    t.open();
                }
            }
            "lyric.reading.auto" => {
                if let Some(a) = &ard {
                    a.start(true);
                }
            }
            id if crate::studio_help::IDS.contains(&id) => {
                if let Some(h) = &hlp {
                    h.run(id);
                }
            }
            "view.panel.translation" => ppn.toggle(),
            "tools.alignVersions" => {
                if let Some(a) = mka() {
                    a.show();
                }
            }
            "tools.batchMeta" => {
                if let Some(b) = mkb(true) {
                    b.show();
                }
            }
            "tools.batch" => {
                if let Some(b) = mkb(false) {
                    b.show();
                }
            }
            // 檢視 ▸ 面板 ▸ 打點區：記在介面狀態（觸控裝置預設開、其他預設關）
            "view.panel.tapPad" => {
                let on = !pad_now.get();
                pad_now.set(on);
                // 打開時一律是展開的：上次收起來的話，打開看到的會是一條細列
                if on {
                    g_pad(false);
                }
                if let Some(c) = ccp.borrow().as_ref() {
                    c.check(id, on);
                }
                if let Some(d) = cfgp.as_deref() {
                    let mut state = karastella_core::settings::files::load_ui_state(
                        d,
                        std::time::SystemTime::now(),
                    )
                    .state;
                    state.insert("tap_pad".into(), on.into());
                    if let Err(e) = karastella_core::settings::files::save_ui_state(d, &state) {
                        println!("打點區的開關存不了（{}）", e.diagnostic().code);
                    }
                }
            }
            // 時間標籤 ▸ 打點（蓋章）：和打點鍵同一條路；打點模式外不動作（選單停用）
            "tag.stamp" => {
                let on = tap_is_on.borrow().active();
                if on {
                    stp(false);
                }
            }
            // 「切分規則設定…」「補完設定…」開選項的那一頁（design/dialogs §9 的表；Qt 版同）
            "lyric.seg.rules" => oopt(Some("editor")),
            "tag.fill.settings" => oopt(Some("timing")),
            "edit.copy" | "edit.cut" | "edit.paste" | "edit.delete" => clp(id),
            "lyric.editLine" => ole(),
            id if id.starts_with("tag.nudge.")
                || id.starts_with("tag.groupShift.")
                || matches!(
                    id,
                    "tag.setToPlayhead"
                        | "tag.prevUnit"
                        | "tag.nextUnit"
                        | "tag.prevLine"
                        | "tag.nextLine"
                        | "play.back"
                        | "play.forward"
                ) =>
            {
                tcmd(id)
            }
            "view.panel.text" => {
                ttp();
                let mut f = pfl.borrow_mut();
                let now = !f.get("text").copied().unwrap_or(false);
                f.insert("text", now);
            }
            "lyric.applyText" => tap_apply(),
            "lyric.discardText" => tap_discard(),
            "edit.find" => ofd(false),
            "edit.replace" => ofd(true),
            "edit.findNext" => fnx(true),
            "edit.findPrev" => fnx(false),
            "edit.goto" => ogt(),
            "tag.scale" => otf(true),
            "tag.distribute" => dst(),
            "edit.selectLine" | "tag.firstLine" | "tag.lastLine" => lsel(id),
            "lyric.seg.split" => osp(),
            id if id.starts_with("play.speed.") || id.starts_with("play.volume.") => spb(id),
            "play.click" => pclk(),
            "edit.copyTimes" => cpt(),
            "edit.pasteTimes" => pst(),
            "tag.setTime" => stm(),
            "file.saveAs" => {
                sa(Box::new(|_| {}));
            }
            // 新增專案、關閉（Qt 版 document.new／close）：先問未存變更，可以繼續才換成空文件
            "file.new" | "file.close" => {
                let us = us.clone();
                cu(Box::new(move |()| {
                    use karastella_core::edit::session::Session;
                    us(Session::new_empty(), None, "");
                }));
            }
            "file.quit" => {
                // 換介面語言要開回來的：這一次才算（在「未儲存的變更」按了取消就作廢）
                #[cfg(target_os = "android")]
                let again = RESTART_ASKED.with(|r| r.borrow_mut().take());
                // 批次轉換（兩個）還在跑就先問，再問未存變更，都可以才結束
                let w = w.clone();
                let cu = cu.clone();
                let mut chain: crate::studio_batch::Then<()> = Box::new(move |()| {
                    cu(Box::new(move |()| {
                        if let Some(ui) = w.upgrade() {
                            let _ = crate::window_stack::hide(&ui);
                        }
                        println!("檔案 ▸ 結束：問完了，結束");
                        #[cfg(target_os = "android")]
                        if let Some(path) = again {
                            let args = ARGV.with(|a| reopen_args(&a.borrow(), path().as_deref()));
                            REOPEN.with(|r| *r.borrow_mut() = Some(args));
                        }
                        quit_studio();
                    }));
                });
                if let Some(al) = alq.borrow().clone() {
                    let next = chain;
                    chain = Box::new(move |()| al.after_writing(next));
                }
                for cell in [&bmq, &bq] {
                    if let Some(b) = cell.borrow().clone() {
                        let next = chain;
                        chain = Box::new(move |()| b.confirm_quit(next));
                    }
                }
                chain(());
            }
            _ => {}
        }
    }));
    for id in [
        "file.new",
        "file.close",
        "file.open",
        "file.save",
        "file.saveAs",
        "file.export",
        "file.quickExport",
        "file.loadAudio",
        "play.toggle",
        "play.stop",
        "play.home",
        "view.panel.preview",
        "play.speed.050",
        "play.speed.075",
        "play.speed.100",
        "play.speed.125",
        "play.speed.150",
        "play.volume.up",
        "play.volume.down",
        "play.volume.mute",
        "play.click",
        "view.timeline.snap.zeroCrossing",
        "edit.copyTimes",
        "edit.pasteTimes",
        "tag.setTime",
        "tag.tapMode",
        "tag.target.line",
        "tag.target.word",
        "tag.target.reading",
        "tag.target.kana",
        "tag.target.stake",
        "play.loop.line",
        "play.loop.enable",
        "play.loop.clear",
        "play.calibrate",
        "lyric.mark.interlude.auto",
        "lyric.mark.interlude.yes",
        "lyric.mark.interlude.no",
        "lyric.mark.interludeGap.default",
        "lyric.mark.interludeGap.3",
        "lyric.mark.interludeGap.5",
        "lyric.mark.interludeGap.8",
        "lyric.mark.interludeGap.10",
        "lyric.mark.interludeGap.15",
        "lyric.mark.interludeGap.20",
        "view.fullScreen",
        "play.selection",
        "play.toSelection",
        "play.loop.setA",
        "play.loop.setB",
        "play.loop.selection",
        "view.timeline.scroll.left",
        "view.timeline.scroll.right",
        "view.timeline.scroll.pageLeft",
        "view.timeline.scroll.pageRight",
        "view.timeline.scroll.start",
        "view.timeline.scroll.end",
        "view.panel.timeline",
        "view.panel.tapPad",
        "view.timeline.in",
        "view.timeline.out",
        "view.timeline.fit",
        "view.timeline.zoomSelection",
        "view.timeline.follow.page",
        "view.timeline.follow.center",
        "view.timeline.follow.off",
        "view.timeline.lanes.reading",
        "view.timeline.lanes.simultaneous",
        "view.timeline.lanes.translation",
        "edit.undo",
        "edit.redo",
        "lyric.insertLine.above",
        "lyric.insertLine.below",
        "lyric.splitLine",
        "lyric.joinLine",
        "lyric.deleteLine",
        "lyric.seg.merge",
        "lyric.seg.mergePrev",
        "lyric.seg.resegLine",
        "lyric.seg.resegAll",
        "lyric.seg.kanaMerge",
        "lyric.seg.split",
        "edit.selectAll",
        "edit.selectLine",
        "tag.clear",
        "tag.distribute",
        "tag.firstLine",
        "tag.lastLine",
        "tag.shift",
        "tag.scale",
        "edit.cut",
        "edit.copy",
        "edit.paste",
        "edit.delete",
        "lyric.editLine",
        "view.panel.text",
        "lyric.applyText",
        "lyric.discardText",
        "tools.options",
        "tools.shortcuts",
        "tools.plugins",
        "view.sourceMode",
        "tag.nudge.plus50",
        "tag.nudge.minus50",
        "tag.nudge.plus100",
        "tag.nudge.minus100",
        "tag.nudge.plus10",
        "tag.nudge.minus10",
        "tag.nudge.plus1",
        "tag.nudge.minus1",
        "tag.groupShift.plus50",
        "tag.groupShift.minus50",
        "tag.groupShift.plus10",
        "tag.groupShift.minus10",
        "tag.groupShift.plus100",
        "tag.groupShift.minus100",
        "tag.setToPlayhead",
        "tag.prevUnit",
        "tag.nextUnit",
        "tag.prevLine",
        "tag.nextLine",
        "play.back",
        "play.forward",
        "lyric.seg.rules",
        "tag.fill.settings",
        "edit.find",
        "edit.replace",
        "edit.findNext",
        "edit.findPrev",
        "edit.goto",
        "file.quit",
    ] {
        cmds.show(id, true);
    }
    for id in crate::studio_tidy::IDS {
        cmds.show(id, true);
    }
    for id in crate::studio_meta::IDS {
        cmds.show(id, true);
    }
    for id in crate::studio_recog::IDS {
        cmds.show(id, true);
    }
    cmds.show("view.panel.reading", true);
    for id in crate::studio_tracks::IDS {
        cmds.show(id, true);
    }
    for id in crate::studio_reading::IDS {
        cmds.show(id, true);
    }
    for id in crate::studio_singers::IDS {
        cmds.show(id, true);
    }
    cmds.show("menu.lyric.mark.singer", true);
    for id in crate::studio_help::IDS {
        cmds.show(id, true);
    }
    for id in [
        crate::studio_recent::MENU,
        "menu.play.device",
        "menu.view.translation",
        "menu.view.simultaneous",
        "menu.view.workspace",
        "menu.lyric.moveToTrack",
    ] {
        cmds.show(id, true);
    }
    for id in crate::studio_validation::IDS {
        cmds.show(id, true);
    }
    for id in [
        "view.textSize.in",
        "view.textSize.out",
        "view.textSize.reset",
        "view.zoom.in",
        "view.zoom.out",
        "view.zoom.reset",
        "view.appearance.system",
        "view.appearance.light",
        "view.appearance.dark",
        "view.timeFormat.mmss",
        "view.timeFormat.seconds",
        "view.sheetColumns.lineTime",
        "view.sheetColumns.singer",
        "view.whitespace",
        "tools.resetReminders",
        "tag.stamp",
        "tools.batch",
        "file.workdir.open",
        "help.logs",
        "tools.launchLyrics",
        "tag.kanaEdit.stakeFirst",
        "tag.stakeMode",
        crate::studio_quick::ID,
        "tag.kanaEdit.cutWhileTapping",
        "play.speed.custom",
        "file.reopenAs.encoding",
        "file.reopenAs.format",
        "file.outputSettings",
        "file.relinkAudio",
        "view.workspace.text",
        "view.workspace.tap",
        "view.workspace.proof",
        "view.workspace.save",
        "view.workspace.manage",
        "view.workspace.reset",
        "view.preview.style.ktv",
        "view.preview.style.window",
        "view.preview.translation",
        "view.preview.position.right",
        "view.preview.position.top",
        "view.preview.position.hidden",
        "view.preview.look.follow",
        "view.preview.look.custom",
        "view.preview.look.copy",
        "view.preview.look.compact",
        "view.preview.size.fit",
        "view.preview.size.fixed",
        "view.preview.size.overlay",
        "view.preview.fontSize.in",
        "view.preview.fontSize.out",
        "view.preview.fontSize.reset",
        "view.preview.settings",
        "tools.batchMeta",
        "tools.alignVersions",
        "view.panel.translation",
        "context.playHere",
        "context.playheadHere",
        "context.loopAHere",
        "context.loopBHere",
    ] {
        cmds.show(id, true);
    }
    // 慣例 Profile 的另存、管理：沒有設定資料夾時停用（Qt 版同）
    for id in crate::studio_profiles::IDS {
        cmds.show(id, true);
        cmds.enable(id, profiles.is_some() && cfg.is_some());
    }
    for id in crate::studio_validation::FILTERS {
        cmds.show(id, true);
        cmds.check(id, true);
    }
    *cmds_cell.borrow_mut() = Some(cmds.clone());
    // 快速打點與遊戲手把（docs/design/quick-tap.md）
    {
        use crate::studio_quick::{Host, Quick};
        let (d1, d2, a1, w1, w2) = (
            doc.clone(),
            doc.clone(),
            audio.clone(),
            ui.as_weak(),
            ui.as_weak(),
        );
        let (rr, pd, rtl) = (
            refresh_rows.clone(),
            preview_doc.clone(),
            refresh_timeline.clone(),
        );
        let (pb, lt, cfgq, sa) = (
            playback.clone(),
            tap.clone(),
            cfg.clone(),
            stamp_any.clone(),
        );
        let quick = Quick::new(Host {
            ui: ui.as_weak(),
            with_session: Rc::new(
                move |f: &mut dyn FnMut(&mut karastella_core::edit::session::Session)| match d1
                    .borrow_mut()
                    .session
                    .as_mut()
                {
                    Some(s) => {
                        f(s);
                        true
                    }
                    None => false,
                },
            ),
            tap: tap.clone(),
            toggle_tap: toggle_tap.clone(),
            command: Rc::new(move |id: &str| {
                if let Some(ui) = w1.upgrade() {
                    Commands::trigger(&ui, id);
                }
            }),
            go_to: go_to.clone(),
            stamp_at: Rc::new(move |at, extra| sa(false, Some((at, extra)))),
            position: Rc::new(move || {
                let a = a1.borrow();
                let t = a.transport.as_ref()?;
                Some((t.position().0, i64::try_from(t.duration_ms).unwrap_or(0)))
            }),
            rate: Rc::new(move || pb.get().2),
            looping: Rc::new(move || {
                let t = lt.borrow();
                t.loop_on && t.loop_line.is_some_and(|l| l.line.is_some())
            }),
            changed: Rc::new(move || {
                rr();
                pd();
                rtl();
            }),
            keys: surface_keys.clone(),
            settings: Rc::new(move || {
                cfgq.as_deref()
                    .map(|d| karastella_core::settings::store::load(d).layer)
            }),
            title: Rc::new(move || {
                let d = d2.borrow();
                let audio = d
                    .session
                    .as_ref()
                    .and_then(|s| s.audio().and_then(studio_export_name));
                let name = audio.map(PathBuf::from).or_else(|| d.path.clone());
                name.as_deref()
                    .and_then(std::path::Path::file_stem)
                    .map_or_else(
                        || crate::tc("Export", "", "未命名"),
                        |s| s.to_string_lossy().into_owned(),
                    )
            }),
            blocked: Rc::new(move || {
                w2.upgrade().is_none_or(|ui| {
                    ui.get_blocked() || crate::window_stack::popup_open(ui.window())
                })
            }),
            window: {
                let w = ui.as_weak();
                Rc::new(move || {
                    w.upgrade()
                        .and_then(|ui| crate::native_handle(ui.window()))
                        .unwrap_or(0)
                })
            },
            calibrate_pad: {
                let oc = open_calibration.clone();
                Rc::new(move || oc(true))
            },
        });
        *quick_late.borrow_mut() = Some(quick);
    }
    // 工具 ▸ 修復捷徑…：正式版的 Windows 才有（Qt 版 app.py 同）
    cmds.show("tools.repairShortcuts", links.is_some());
    // 手機與平板本來就佔滿整個畫面（狀態列也收起來了）
    if cfg!(target_os = "android") {
        cmds.show("view.fullScreen", false);
    }
    // 歌詞 ▸ 讀音 ▸ 我的讀音表…：沒有設定資料夾時停用（Qt 版同）
    cmds.show("lyric.reading.table", true);
    cmds.enable("lyric.reading.table", reading_table.is_some());
    cmds.show("lyric.reading.auto", true);
    cmds.enable("lyric.reading.auto", autoread.is_some());
    cmds.show("file.workdir.change", true);
    cmds.show("view.preview.look.edit", true);
    // 時間格式、歌詞表欄位、空白可視化的勾選照設定檔與介面狀態
    cmds.check(
        if time_secs.get() {
            "view.timeFormat.seconds"
        } else {
            "view.timeFormat.mmss"
        },
        true,
    );
    {
        let g = ui.global::<StudioTable>();
        cmds.check("view.sheetColumns.lineTime", g.get_col_head());
        cmds.check("view.sheetColumns.singer", g.get_col_singer());
        cmds.check("view.whitespace", g.get_ws_style() > 0);
    }
    // 外觀的勾選照設定檔（[general] appearance）
    cmds.check(&format!("view.appearance.{}", crate::look::name()), true);
    // 一開始的勾：右欄的預覽（預設位置是右側）、時間軸、跟隨翻頁、讀音列——要在套用工作區（apply_startup）之前，
    // 不然工作區照「沒勾」去切，時間軸一開始就被關掉
    cmds.check("view.panel.preview", true);
    cmds.check("view.panel.timeline", true);
    cmds.check("view.panel.tapPad", pad_open.get());
    cmds.check("view.timeline.follow.page", true);
    // 縮放列的這幾個字要在視窗顯示之前就有：復原清單開著時才填的話，寬度不會重算
    ui.global::<StudioTimeline>()
        .set_follow_text(follow_text(Some(&cmds)).into());
    // 軌道列的勾選照設定檔（[editor] track_lanes）
    cmds.check("view.timeline.lanes.reading", lanes_shown.reading);
    cmds.check("view.timeline.lanes.simultaneous", lanes_shown.simultaneous);
    cmds.check("view.timeline.lanes.translation", lanes_shown.translation);
    cmds.check(
        "view.timeline.snap.zeroCrossing",
        timeline.borrow().snap_zero,
    );
    // 跟隨播放頭照設定檔的 [editor] timeline_follow（Qt 版 timeline.py 的 _follow_mode；預設翻頁）
    if let Some(karastella_core::settings::Value::Str(m)) = layer
        .get()
        .and_then(|l| l.get(&["editor", "timeline_follow"]))
        && matches!(m.as_str(), "center" | "off")
    {
        Commands::trigger(&ui, &format!("view.timeline.follow.{m}"));
    }
    // 這首記住的設定：有設定資料夾時「從紀錄中移除」與「這首不自動分軌」照目前的狀態整份重寫紀錄
    if let Some(dir) = cfg.clone() {
        recog.enable_forget(Rc::new(
            move |s: &karastella_core::edit::session::Session| {
                crate::studio_recog::remember(&dir, s)?;
                // 桌面歌詞開著同一首時照新的紀錄（dialogs §9.3）
                crate::shell::notify_lyrics("records");
                Ok(())
            },
        ));
    }
    // 提示列的按鈕：照選單的指令走；「從紀錄中移除」不是選單的指令，按了之後那一顆收起來（同 Qt 版）
    {
        let (w, rc) = (ui.as_weak(), recog.clone());
        let (ard, doc1, cfg1) = (autoread.clone(), doc.clone(), cfg.clone());
        let again = open_again.clone();
        ui.on_prompt_action(move |id| {
            let Some(ui) = w.upgrade() else { return };
            if [OPEN_RETRY, OPEN_ENCODING, OPEN_FORMAT].contains(&id.as_str()) {
                ui.set_prompt("".into());
                again(id.as_str());
                return;
            }
            if id == PROMPT_AUTO_RUN {
                ui.set_prompt("".into());
                if let Some(a) = &ard {
                    a.start(false);
                }
                return;
            }
            if id == PROMPT_AUTO_SKIP {
                ui.set_prompt("".into());
                let mut d = doc1.borrow_mut();
                let Some(s) = d.session.as_mut() else { return };
                s.set_auto_reading_ask(false);
                let remembered = match (cfg1.as_deref(), s.song_record_key()) {
                    (Some(dir), Some(_)) => match crate::studio_recog::remember(dir, s) {
                        Ok(()) => true,
                        Err(msg) => {
                            ui.set_status(msg.into());
                            return;
                        }
                    },
                    _ => false,
                };
                let text = crate::studio_autoread::skip_text(remembered);
                println!("提示列：{text}");
                ui.set_status(text.into());
                return;
            }
            if id == PROMPT_FORGET {
                rc.forget_record();
                use slint::Model;
                let keep: Vec<(slint::SharedString, slint::SharedString)> = ui
                    .get_prompt_labels()
                    .iter()
                    .zip(ui.get_prompt_ids().iter())
                    .filter(|(_, i)| i != PROMPT_FORGET)
                    .collect();
                let (labels, ids): (Vec<_>, Vec<_>) = keep.into_iter().unzip();
                ui.set_prompt_labels(slint::ModelRc::new(slint::VecModel::from(labels)));
                ui.set_prompt_ids(slint::ModelRc::new(slint::VecModel::from(ids)));
                return;
            }
            Commands::trigger(&ui, &id);
        });
    }
    // 提示列按了 ✕：讀音自動推測那一則在等就換它出來（一次一則）
    {
        let (w, doc1, layer1, app) = (
            ui.as_weak(),
            doc.clone(),
            layer.clone(),
            auto_prompt_pending.clone(),
        );
        ui.on_prompt_closed(move || {
            let Some(ui) = w.upgrade() else { return };
            if !app.replace(false) {
                return;
            }
            let d = doc1.borrow();
            let Some(s) = d.session.as_ref() else { return };
            let never = auto_reading_never(layer1.get(), s);
            if let Some(text) = crate::studio_autoread::prompt_offer(s, never) {
                show_auto_prompt(&ui, &text);
            }
        });
    }
    // 右欄的分頁：讀音、翻譯、驗證目前還是另開的視窗，按鈕照選單的指令打開
    {
        let w = ui.as_weak();
        ui.on_side_open(move |i| {
            if let (Some(ui), Some(id)) = (
                w.upgrade(),
                usize::try_from(i).ok().and_then(|i| SIDE_TABS.get(i)),
            ) {
                Commands::trigger(&ui, id);
            }
        });
    }
    // 設定檔的 [shortcuts]（工具 ▸ 鍵盤快捷鍵… 存的）：全域範圍的指令照它換上選單的快捷鍵。
    // 互相衝突的改回預設（幾個，啟動時在狀態列說）
    let mut keys_back = 0;
    transport_tips(&ui, &surface_keys.borrow(), layer.get());
    if let Some(dir) = cfg.as_ref() {
        let loaded = karastella_core::settings::store::load(dir);
        let (mut assign, mut taps) = crate::studio_shortcuts::load(Some(&loaded));
        keys_back = crate::studio_shortcuts::settle(&mut assign, &mut taps);
        apply_shortcuts(&cmds, &assign);
        *surface_keys.borrow_mut() = crate::studio_shortcuts::SurfaceKeys::new(&assign, &taps);
        transport_tips(&ui, &surface_keys.borrow(), layer.get());
    }
    cmds.check("play.speed.100", true);
    {
        let o = crate::studio_preview::Opts::from_layer(layer.get());
        for (id, on) in o.check_marks() {
            cmds.check(&id, on);
        }
        ui.set_pv_pos(i32::from(o.pos));
        ui.set_pv_size_text(o.size_text().into());
        ui.set_pv_compact(o.look == 2);
    }
    // 啟動時的工作區（主視窗與面板都建好之後；測試模式不套，免得每個端對端都多開預覽）
    if let Some(w) = &workspaces
        && (unsaved_answer.is_none() || (w.host.startup)().is_some())
    {
        w.apply_startup();
    }
    {
        ui.set_output_tip(crate::studio_output::tooltip().into());
        let w = ui.as_weak();
        ui.on_output_clicked(move || {
            if let Some(ui) = w.upgrade() {
                Commands::trigger(&ui, "file.outputSettings");
            }
        });
    }
    // 一起帶進來的音檔（從播放器按「編輯」）：歌詞比較大、在背景讀的時候要等它開好才載入，換上文件時會放掉載入中的音檔
    let song_after: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    let first_open: Rc<Cell<bool>> = Rc::default();
    if let Some(p) = &file {
        // 一啟動就要接著做事的（都是測試）：等它開好
        wait_open.set(
            save_after.is_some()
                || export_after.is_some()
                || simulate_export.is_some()
                || !commands_after.is_empty(),
        );
        first_open.set(true);
        let (song, still, la) = (song_after.clone(), first_open.clone(), load_audio.clone());
        open_path(
            p,
            Box::new(move |_| {
                still.set(false);
                let song = song.borrow_mut().take();
                if let Some(song) = song {
                    la(song, None);
                }
            }),
        );
        wait_open.set(false);
    }
    if let Some(p) = &save_after {
        saver.save(p, Box::new(|_| {}));
    }
    if let Some(p) = &export_after {
        let d = doc.borrow();
        if let Some(s) = d.session.as_ref() {
            let settings = settings_for(layer.get(), s);
            let fmt = export_format
                .clone()
                .unwrap_or_else(|| s.default_export_format(&settings).as_str().to_string());
            match (
                studio_export::run(s, &settings, &fmt, &Choice::default()),
                workdir_of(layer.get()),
            ) {
                (Ok(o), Some(wd)) => {
                    match studio_export::write(&wd, config_dir.as_deref(), p, &o) {
                        Ok((paths, _)) => println!(
                            "匯出：{}（{}；{}）",
                            paths[0].display(),
                            fmt,
                            studio_export::summary(&o, s, &paths[0].to_string_lossy()).join("／")
                        ),
                        Err(e) => println!("匯出失敗：{e}"),
                    }
                }
                (Err(e), _) => println!("無法匯出：{}", studio_export::blocked_text(&e)),
                (Ok(_), None) => println!("匯出失敗：沒有工作目錄"),
            }
        }
    }
    if let Some(p) = &simulate_export {
        export_dialog(String::new());
        if let Some(dlg) = export_dlg.borrow().as_ref() {
            println!("對話框：{}", dlg.get_window_title());
            if let Some(k) = simulate_format {
                dlg.set_format_index(k);
                dlg.invoke_format_changed();
            }
            println!("預設路徑：{}", dlg.get_path());
            println!("摘要：{}", dlg.get_summary().replace('\n', "／"));
            println!("能匯出：{}", dlg.get_can_export());
            dlg.set_path(p.to_string_lossy().into_owned().into());
            dlg.invoke_changed();
        }
        let dlg = export_dlg
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        if let Some(dlg) = dlg {
            dlg.invoke_do_export();
        }
        println!("對話框關了：{}", export_dlg.borrow().is_none());
        println!("狀態列：{}", ui.get_status());
    }
    if let Some(p) = &load_audio_after {
        if first_open.get() {
            *song_after.borrow_mut() = Some(p.clone());
        } else {
            load_audio(p.clone(), None);
        }
    }
    if open_preview {
        toggle_preview();
    }
    // 測試掛鉤（--command 與 --command-at 共用）：source.text:<文字，\n 是換行>／source.dump／source.apply／source.edit／
    // source.discard（預覽的三顆按鈕）／source.click:<第幾行，從 0 起>（按住 Ctrl 點那一行開頭）／source.view（上色與標出來的行）；
    // reading.…＝輸入ルビ、輸入整行假名的對話框（studio_reading::Reading::test_command）
    let test_source: Rc<dyn Fn(&str) -> bool> = Rc::new({
        let (w, source, source_view) = (ui.as_weak(), source.clone(), source_view.clone());
        let reading = reading.clone();
        move |x: &str| {
            if x.starts_with("reading.") {
                return reading.test_command(x);
            }
            let Some(ui) = w.upgrade().filter(|_| x.starts_with("source.")) else {
                return false;
            };
            if let Some(t) = x.strip_prefix("source.text:") {
                let t = t.replace("\\n", "\n");
                ui.set_source_text(t.clone().into());
                ui.invoke_source_edited(t.into());
            }
            let ask = source
                .borrow()
                .as_ref()
                .and_then(|st| st.ask.as_ref().map(ComponentHandle::clone_strong));
            match (x, ask) {
                ("source.apply", Some(d)) => d.invoke_apply(),
                ("source.edit", Some(d)) => d.invoke_keep_editing(),
                ("source.discard", Some(d)) => d.invoke_discard(),
                _ => {}
            }
            // source.click:<第幾行，從 0 起>＝按住 Ctrl 點那一行開頭；source.view＝上色與標出來的行
            if let Some(n) = x.strip_prefix("source.click:") {
                let n = n.parse().unwrap_or(0);
                if let Some((y, h)) = source_view.span(n, n) {
                    let g = ui.global::<crate::StudioSourceView>();
                    let at = g.invoke_jump(12.0, y + h / 2.0);
                    println!("測試：點第 {n} 行 → {at}、狀態列「{}」", ui.get_status());
                }
            }
            if x == "source.view" {
                let g = ui.global::<crate::StudioSourceView>();
                let (now, problems, marks) = source_view.marked();
                println!(
                    "測試：上色 {}、目前 {now:?}、有問題 {problems:?}、底色 {marks} 段",
                    g.get_colored()
                );
            }
            println!(
                "測試：原始碼模式 {}、說明「{}」",
                ui.get_source_mode(),
                ui.get_source_bar()
            );
            true
        }
    });
    for id in &commands_after {
        match id.as_str() {
            x if x.starts_with("help.")
                && x.contains('.')
                && !crate::studio_help::IDS.contains(&x) =>
            {
                if let Some(h) = &help {
                    h.test_command(x);
                }
            }
            x if x.starts_with("staking.") => {
                staking.test_command(x);
            }
            x if x.starts_with("marks.") => {
                marks.test_command(x);
            }
            x if x.starts_with("lookEdit.") => {
                if let Some(ed) = look_editor.borrow().as_ref() {
                    match &x["lookEdit.".len()..] {
                        "ok" => ed.finish(true),
                        "cancel" => ed.finish(false),
                        v if v.starts_with("button:") => {
                            ed.simulate_button(v["button:".len()..].parse().unwrap_or(-1));
                        }
                        v if v.starts_with("set:") => {
                            // set:<頁>,<欄>,<值>
                            let n: Vec<i32> = v["set:".len()..]
                                .split(',')
                                .filter_map(|x| x.parse().ok())
                                .collect();
                            if let [pg, f, val] = n[..] {
                                ed.simulate(pg, f, val);
                            }
                        }
                        _ => {}
                    }
                    let t = ed.look_table().unwrap_or_default();
                    println!(
                        "測試：獨立外觀 {}、對齊 {:?}、開著 {}",
                        t.len(),
                        t.get("align"),
                        ed.is_open()
                    );
                } else {
                    println!("測試：獨立外觀沒開著");
                }
            }
            x if x.starts_with("recog.") || x.starts_with("roles.") => {
                recog.test_command(x);
                if x.starts_with("recog.jump:") || x == "recog.key:Return" {
                    println!(
                        "測試：跳至之後歌詞表選到第 {} 列",
                        ui.global::<StudioTable>().get_selected_row()
                    );
                }
            }
            x if x.starts_with("readingPanel.") => {
                if let Some(p) = &reading_panel {
                    p.test_command(x);
                }
            }
            x if x.starts_with("profiles.") => {
                if let Some(p) = &profiles {
                    p.test_command(x);
                }
            }
            x if x.starts_with("workspace.") => {
                if let Some(w) = &workspaces {
                    w.test_command(x);
                }
            }
            x if x.starts_with("reopen.") => {
                if let Some(r) = &reopen {
                    r.test_command(x);
                }
            }
            x if x.starts_with("speed.") => {
                if let Some(s) = &speed {
                    s.test_command(x);
                }
            }
            "links.fake" => {
                use crate::studio_links::{Links, fake_host};
                if let Ok(l) = Links::new(fake_host()) {
                    l.open();
                    *links_fake.borrow_mut() = Some(l);
                }
            }
            x if x.starts_with("readingTable.") => {
                if let Some(t) = &reading_table {
                    t.test_command(x);
                }
            }
            x if x.starts_with("autoReading.") => {
                if let Some(a) = &autoread {
                    a.test_command(x);
                }
            }
            x if x.starts_with("links.") => {
                let fake = links_fake.borrow().clone();
                if let Some(l) = fake.as_ref().or(links.as_ref()) {
                    l.test_command(x);
                }
            }
            x if x.starts_with("pairpanel.") => {
                pairpanel.test_command(x);
            }
            x if x.starts_with("align.") => {
                if let Some(a) = make_align() {
                    a.test_command(x);
                }
            }
            x if x.starts_with("batch.") || x.starts_with("batchMeta.") => {
                if let Some(b) = make_batch(x.starts_with("batchMeta.")) {
                    b.test_command(x);
                }
            }
            x if x.starts_with("dyn:") => {
                let mut it = x["dyn:".len()..].rsplitn(2, ':');
                if let (Some(j), Some(menu)) = (it.next().and_then(|j| j.parse().ok()), it.next()) {
                    Commands::trigger_dynamic(&ui, menu, j);
                    println!("測試：{x} → 狀態列「{}」", ui.get_status());
                }
            }
            x if x.starts_with("validation.") => {
                if let Some(p) = &validation {
                    p.test_command(x);
                }
            }
            x if x.starts_with("track.")
                || x.starts_with("trackDelete.")
                || x.starts_with("pair.") =>
            {
                tracks.test_command(x);
            }
            x if x.starts_with("offset.") || x == "tidy.dump" => {
                tidy.test_command(x);
            }
            // 設定時間：settime.ok:<字>＝填字再按確定、settime.cancel；特殊貼上：paste.mode:<第幾個>、paste.ok、paste.cancel
            x if x.starts_with("settime.") || x.starts_with("paste.") || x.starts_with("snap:") => {
                dlg_hook(x);
            }
            "impact.apply" | "impact.cancel" | "impact.alt" => {
                let d = impact_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match d {
                    Some(d) if id == "impact.apply" => d.invoke_apply(),
                    Some(d) if id == "impact.alt" => d.invoke_alt(),
                    Some(d) => d.invoke_cancel(),
                    None => println!("測試：沒有開著的影響預覽"),
                }
            }
            // shiftunit:<列>:<單位>＝按著 Shift 點那個單位；range＝印出選取範圍
            u if u.starts_with("shiftunit:") => {
                let mut it = u["shiftunit:".len()..]
                    .split(':')
                    .filter_map(|x| x.parse::<i32>().ok());
                if let (Some(r), Some(k)) = (it.next(), it.next()) {
                    ui.global::<StudioTable>().invoke_unit_clicked(r, k, true);
                }
            }
            "range" => {
                let r = doc.borrow().session.as_ref().and_then(|s| s.range());
                println!("測試：選取範圍 {:?}", r.map(|r| (r.start, r.end)));
            }
            // key:<right|left|up|down>[+shift]＝歌詞表的方向鍵
            kk if kk.starts_with("key:") => {
                use slint::platform::Key;
                let spec = &kk["key:".len()..];
                let shift = spec.ends_with("+shift");
                let key = match spec.trim_end_matches("+shift") {
                    "right" => Key::RightArrow,
                    "left" => Key::LeftArrow,
                    "up" => Key::UpArrow,
                    _ => Key::DownArrow,
                };
                ui.global::<StudioTable>()
                    .invoke_key(key.into(), shift, false, false, false);
            }
            c if test_click(&ui, &doc, c) => {}
            // unit:<第幾列>:<第幾個單位>＝點那個單位
            u if u.starts_with("unit:") => {
                let mut it = u["unit:".len()..]
                    .split(':')
                    .filter_map(|x| x.parse::<i32>().ok());
                if let (Some(r), Some(k)) = (it.next(), it.next()) {
                    ui.global::<StudioTable>().invoke_unit_clicked(r, k, false);
                }
            }
            // split.gap:<i>＝點分割單位的第 i 個分割點；split.apply＝按套用；split.result＝印出結果那一行
            g if g.starts_with("split.") => {
                let d = split_dlg
                    .borrow()
                    .as_ref()
                    .map(|(d, _)| ComponentHandle::clone_strong(d));
                match (d, g) {
                    (Some(d), "split.apply") => d.invoke_apply(),
                    (Some(d), "split.cancel") => d.invoke_cancel(),
                    (Some(d), "split.result") => println!("測試：分割單位 {}", d.get_result()),
                    (Some(d), x) if x.starts_with("split.gap:") => {
                        if let Ok(i) = x["split.gap:".len()..].parse::<i32>() {
                            d.invoke_gap(i);
                        }
                    }
                    _ => println!("測試：沒有開著的分割單位"),
                }
            }
            t if t.starts_with("transform.") => {
                dlg_hook(t);
            }
            // find.query:<字>／find.replacement:<字>／find.scope:<i>／find.case／find.width／find.next／find.prev／find.replace／find.replaceAll
            f if f.starts_with("find.") => {
                let d = find_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match (d, f) {
                    (Some(d), "find.next") => d.invoke_find_next(),
                    (Some(d), "find.prev") => d.invoke_find_prev(),
                    (Some(d), "find.replace") => d.invoke_replace_one(),
                    (Some(d), "find.replaceAll") => d.invoke_replace_all(),
                    (Some(d), "find.case") => {
                        d.set_case_sensitive(!d.get_case_sensitive());
                        d.invoke_changed();
                    }
                    (Some(d), "find.width") => {
                        d.set_width_insensitive(!d.get_width_insensitive());
                        d.invoke_changed();
                    }
                    (Some(d), x) if x.starts_with("find.query:") => {
                        d.set_query(x["find.query:".len()..].into());
                        d.invoke_changed();
                    }
                    (Some(d), x) if x.starts_with("find.replacement:") => {
                        d.set_replacement(x["find.replacement:".len()..].into());
                    }
                    (Some(d), x) if x.starts_with("find.scope:") => {
                        if let Ok(v) = x["find.scope:".len()..].parse::<i32>() {
                            d.set_scope_index(v);
                            d.invoke_changed();
                        }
                    }
                    _ => println!("測試：沒有開著的尋找"),
                }
                let sel = doc.borrow().session.as_ref().map(|s| s.selection());
                println!("測試：尋找 選取 {sel:?}");
            }
            // goto.time:<字>／goto.line:<軌序>:<行號>／goto.go
            g if g.starts_with("goto.") => {
                let d = goto_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match (d, g) {
                    (Some(d), "goto.go") => d.invoke_go(),
                    (Some(d), x) if x.starts_with("goto.time:") => {
                        d.set_by_time(true);
                        d.set_time_text(x["goto.time:".len()..].into());
                        d.invoke_changed();
                    }
                    (Some(d), x) if x.starts_with("goto.line:") => {
                        let mut it = x["goto.line:".len()..]
                            .split(':')
                            .filter_map(|v| v.parse::<i32>().ok());
                        if let (Some(t), Some(n)) = (it.next(), it.next()) {
                            d.set_by_time(false);
                            d.set_track_index(t);
                            d.set_number(n);
                            d.invoke_changed();
                        }
                    }
                    _ => println!("測試：沒有開著的移至"),
                }
                if let Some(d) = goto_dlg.borrow().as_ref() {
                    println!(
                        "測試：移至 可以按 {}、說明「{}」",
                        d.get_can_go(),
                        d.get_status()
                    );
                }
                let sel = doc.borrow().session.as_ref().map(|s| s.selection());
                println!("測試：移至 選取 {sel:?}");
            }
            // options.page:<頁>、options.value:<鍵>=<值>、options.scope:<鍵>、options.button:<…>、options.ok／cancel／apply／dump
            s if s.starts_with("shortcuts.") => {
                let d = shortcuts_dlg.borrow().clone();
                match d {
                    Some(d) => {
                        if !d.test_command(s) {
                            println!("測試：快捷鍵看不懂 {s}");
                        }
                    }
                    None => println!("測試：沒有開著的鍵盤快捷鍵"),
                }
            }
            g if test_pads(g) => {}
            tp if text_hook(tp) => {}
            // impact.option:<第幾列>:<第幾個選項>＝影響預覽「你的選擇」的下拉
            x if [
                "impact.key:",
                "impact.all:",
                "impact.copyText:",
                "impact.dump",
            ]
            .iter()
            .any(|p| x.starts_with(p)) =>
            {
                let d = impact_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match d {
                    Some(d) => {
                        crate::studio_impact::test_command(&d, x);
                    }
                    None => println!("測試：沒有開著的影響預覽"),
                }
            }
            x if test_surfaces(&ui, x) => {}
            x if x.starts_with("impact.pick:") => {
                let mut it = x["impact.pick:".len()..]
                    .split(':')
                    .filter_map(|v| v.parse::<i32>().ok());
                let d = impact_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match (d, it.next(), it.next()) {
                    (Some(d), Some(n), Some(k)) => {
                        d.invoke_row_option(n, k);
                        println!(
                            "測試：影響預覽 套用按鈕「{}」",
                            crate::plain(&d.get_apply_text())
                        );
                    }
                    _ => println!("測試：沒有開著的影響預覽"),
                }
            }
            x if x.starts_with("source.") || x.starts_with("reading.") => {
                test_source(x);
            }
            le if le.starts_with("lineedit.") => {
                if let Some(t) = le.strip_prefix("lineedit.text:") {
                    ui.set_line_edit_text(t.into());
                } else if le == "lineedit.enter" {
                    let t = ui.get_line_edit_text();
                    ui.invoke_focus_table();
                    ui.invoke_line_edit_done(true, t);
                } else if le == "lineedit.esc" {
                    let t = ui.get_line_edit_text();
                    ui.invoke_focus_table();
                    ui.invoke_line_edit_done(false, t);
                }
                println!(
                    "測試：原地改字 編輯中 {}、框裡「{}」",
                    ui.get_line_editing(),
                    ui.get_line_edit_text()
                );
            }
            // impact.uncheck:<第幾列>／impact.check:<第幾列>＝影響預覽「你的選擇」的勾選；印出套用按鈕的字
            x if x.starts_with("impact.uncheck:") || x.starts_with("impact.check:") => {
                let on = x.starts_with("impact.check:");
                let n = x.split(':').nth(1).and_then(|v| v.parse::<i32>().ok());
                let d = impact_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match (d, n) {
                    (Some(d), Some(n)) => {
                        d.invoke_row_checked(n, on);
                        println!(
                            "測試：影響預覽 套用按鈕「{}」",
                            crate::plain(&d.get_apply_text())
                        );
                    }
                    _ => println!("測試：沒有開著的影響預覽"),
                }
            }
            // impact.option＝勾影響預覽上方的選項
            "impact.option" => {
                let d = impact_dlg
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                if let Some(d) = d {
                    d.set_option_checked(true);
                    d.invoke_option_toggled(true);
                }
            }
            // tablekey:<字>[:c][:s]＝在歌詞表按一組鍵
            k if k.starts_with("tablekey:") => test_table_key(&ui, &doc, &k["tablekey:".len()..]),
            // statusbar＝印出狀態列右邊的固定欄位
            "statusbar" => print_statusbar(&ui),
            // record.key＝印出這首記住的設定的鍵（JSON）；prompt＝印出提示列的字與按鈕；prompt:<id>＝按提示列那一顆按鈕
            "record.key" => {
                let key = doc
                    .borrow()
                    .session
                    .as_ref()
                    .and_then(|s| s.song_record_key());
                println!(
                    "測試：紀錄的鍵 {}",
                    key.map_or_else(String::new, |k| serde_json::Value::Object(k).to_string())
                );
            }
            "prompt" => print_prompt(&ui),
            p if p.starts_with("prompt:") => ui.invoke_prompt_action(p["prompt:".len()..].into()),
            // 測試：按提示列的 ✕
            "promptClose" => {
                ui.set_prompt("".into());
                ui.invoke_prompt_closed();
            }
            // layout[:<右欄寬>,<時間軸高>]＝設兩條分隔線的位置（給了才設）並印出目前的值；
            // 後面接驗證清單在哪（右欄／下面）、下面那一條開著沒與高、右欄目前第幾頁
            l if l == "layout" || l.starts_with("layout:") => {
                if let Some((a, b)) = l.strip_prefix("layout:").and_then(|v| v.split_once(','))
                    && let (Ok(a), Ok(b)) = (a.parse::<f32>(), b.parse::<f32>())
                {
                    ui.set_side_w(a);
                    ui.set_tl_h(b);
                }
                println!(
                    "測試：版面 右欄 {} 時間軸 {} 驗證 {} {} {} 分頁 {}",
                    ui.get_side_w(),
                    ui.get_tl_h(),
                    if ui.get_va_bottom() {
                        "下面"
                    } else {
                        "右欄"
                    },
                    if ui.get_va_shown() { "開" } else { "關" },
                    ui.get_va_h(),
                    ui.get_side_tab()
                );
            }
            // keyctx＝歌詞表取得焦點後按 Shift+F10（真的送按鍵事件）；印出鍵盤目標與實際要顯示的區
            "keyctx" => {
                use slint::platform::{Key, WindowEvent};
                ui.invoke_focus_table();
                let t = ui.global::<StudioContext>().invoke_key_target();
                println!("測試：鍵盤目標 {} 列 {} 單位 {}", t.area, t.row, t.unit);
                let w = ui.window();
                for ev in [
                    WindowEvent::KeyPressed {
                        text: Key::Shift.into(),
                    },
                    WindowEvent::KeyPressed {
                        text: Key::F10.into(),
                    },
                    WindowEvent::KeyReleased {
                        text: Key::F10.into(),
                    },
                    WindowEvent::KeyReleased {
                        text: Key::Shift.into(),
                    },
                ] {
                    w.dispatch_event(ev);
                }
                // 關掉打開的選單
                w.dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Escape.into(),
                });
                w.dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Escape.into(),
                });
            }
            // tlkey:<left|right|esc|ctx>＝時間軸取得焦點後按那個鍵（ctx＝Shift+F10 再 Esc；真的送按鍵事件）
            k if k.starts_with("tlkey:") => {
                refresh_rows();
                refresh_timeline();
                test_tl_key(&ui, &doc, &k["tlkey:".len()..]);
            }
            // ctxlocal:<第幾項>、ctxsub:<第幾項>＝按 S14 快速修正 ▸ 的那一項、快速修正 ▸ 移到軌 ▸ 的那一項（先 ctx:S14,… 準備）
            c if c.starts_with("ctxlocal:") || c.starts_with("ctxsub:") => {
                let (sub, n) = c
                    .split_once(':')
                    .map_or((false, ""), |(k, n)| (k == "ctxsub", n));
                let i: i32 = n.parse().unwrap_or(-1);
                if sub {
                    ui.global::<StudioContext>()
                        .invoke_local_sub_item("validation.quickFix".into(), i);
                } else {
                    ui.global::<StudioContext>()
                        .invoke_local_item("validation.quickFix".into(), i);
                }
            }
            // ctx:<區>,<列或塊>,<單位>[,<時間軸上的 x>]＝按右鍵前的準備（和按右鍵同一條路）；印出實際要顯示的區、選到的列與條件
            c if c.starts_with("ctx:") => {
                let v: Vec<&str> = c["ctx:".len()..].split(',').collect();
                let x: f32 = v.get(3).and_then(|x| x.parse().ok()).unwrap_or(0.0);
                if let [area, a, b, ..] = v[..] {
                    // 時間軸的列是計時器裡排的：測試指令在第一次排之前跑，先排一次（S24 照列找軌）
                    if area == "S24" {
                        refresh_rows();
                        refresh_timeline();
                    }
                    let shown = ui.global::<StudioContext>().invoke_prepare(
                        area.into(),
                        a.parse().unwrap_or(-1),
                        b.parse().unwrap_or(-1),
                        x,
                    );
                    use slint::Model;
                    let cond: Vec<bool> = ui.global::<StudioContext>().get_cond().iter().collect();
                    println!(
                        "測試：右鍵 {area} → 顯示 {shown}、選到列 {}、條件 {:?}",
                        ui.global::<StudioTable>().get_selected_row(),
                        cond.iter()
                            .enumerate()
                            .filter(|(_, x)| **x)
                            .map(|(i, _)| i)
                            .collect::<Vec<_>>()
                    );
                    let local: Vec<String> = ui
                        .global::<StudioContext>()
                        .get_local_items()
                        .iter()
                        .map(|d| {
                            if d.enabled {
                                d.title.to_string()
                            } else {
                                format!("{}（停用）", d.title)
                            }
                        })
                        .collect();
                    if !local.is_empty() {
                        println!("測試：右鍵 {area} 的本區子選單 {local:?}");
                    }
                    let sub: Vec<String> = ui
                        .global::<StudioContext>()
                        .get_local_sub_items()
                        .iter()
                        .map(|d| d.title.to_string())
                        .collect();
                    if !sub.is_empty() {
                        println!(
                            "測試：右鍵 {area} 的本區子選單裡的「{}」{sub:?}",
                            ui.global::<StudioContext>().get_local_sub_title()
                        );
                    }
                    if area == "S24" {
                        println!(
                            "測試：時間軸的列 {:?}",
                            timeline
                                .borrow()
                                .lanes
                                .iter()
                                .map(|l| l.map(|(r, _)| format!("{r:?}")))
                                .collect::<Vec<_>>()
                        );
                    }
                }
            }
            // bandtext:<第一塊的字>,<最後一塊的字>[,c]（在 dlg_hook）
            b if b.starts_with("bandtext:") => {
                dlg_hook(b);
            }
            // band:<起點 x>,<終點 x>,<列〔-1＝時間尺〕>[,c]＝在時間軸上拉選取範圍（和拖曳放開同一條路；c＝按著 Ctrl）；
            // 印出範圍裡每一行的單位
            b if b.starts_with("band:") => {
                let ctrl = b.ends_with(",c");
                let v: Vec<f32> = b["band:".len()..]
                    .split(',')
                    .filter_map(|x| x.trim().parse().ok())
                    .collect();
                if let [x0, x1, row] = v[..] {
                    ui.global::<StudioTimeline>()
                        .invoke_band(x0, x1, row as i32, ctrl);
                }
                let lines = doc.borrow().session.as_ref().and_then(|s| {
                    s.range_lines().map(|(_, ls)| {
                        ls.iter()
                            .filter_map(|(l, u)| Some((s.row_of_line(*l)?, (*u)?)))
                            .collect::<Vec<_>>()
                    })
                });
                println!("測試：範圍（列, 單位起訖）{lines:?}");
            }
            // row:<第幾列>＝點那一列（和點歌詞表同一條路）
            r if r.starts_with("row:") => {
                if let Ok(n) = r["row:".len()..].parse::<i32>() {
                    ui.global::<StudioTable>().invoke_row_clicked(n);
                }
            }
            _ => {
                if !Commands::trigger(&ui, id) {
                    println!("測試：沒有這個指令 {id}");
                }
            }
        }
        let n = doc.borrow().session.as_ref().map_or(0, |s| s.row_count());
        println!("測試：{id} → 狀態列「{}」、{n} 列", ui.get_status());
    }
    for id in &set_after {
        if id == "tag.tapMode" {
            toggle_tap(true);
        } else {
            set_playback(id);
        }
    }
    let _check = play_check.then(|| {
        let stop_check = stop_check;
        let (audio, step, uw, pv) = (
            audio.clone(),
            Rc::new(std::cell::Cell::new(0u8)),
            ui.as_weak(),
            preview.clone(),
        );
        let t0 = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
        let devs = Rc::new(RefCell::new(Vec::<f64>::new()));
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(50),
            move || {
                let a = audio.borrow();
                let Some(tr) = a.transport.as_ref() else {
                    return;
                };
                match step.get() {
                    0 => {
                        tr.play();
                        t0.set(Some(std::time::Instant::now()));
                        step.set(1);
                    }
                    // 播放中每一次都比：預覽顯示的歌詞時間和播放器差多少（開始的半秒不算）
                    1 if t0
                        .get()
                        .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1500)) =>
                    {
                        if t0
                            .get()
                            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(500))
                            && let Some(p) = pv.borrow().as_ref()
                        {
                            let shown = p.lyric_time();
                            devs.borrow_mut().push((shown - tr.position().0).abs());
                        }
                    }
                    1 => {
                        {
                            let d = devs.borrow();
                            println!(
                                "預覽對時：{} 次、速率 {}、最大差 {:.1} ms",
                                d.len(),
                                tr.speed(),
                                d.iter().copied().fold(0.0, f64::max)
                            );
                        }
                        let (pos, playing) = tr.position();
                        println!("播放 1.5 秒後：位置 {pos:.0} ms、在播 {playing}");
                        if let Some(ui) = uw.upgrade() {
                            println!("目前列：{}", ui.global::<StudioTable>().get_current_row());
                        }
                        if let Some(p) = pv.borrow().as_ref() {
                            println!(
                                "預覽的歌詞時間：{:.0} ms（播放器 {pos:.0} ms）",
                                p.lyric_time()
                            );
                        }
                        if stop_check {
                            tr.simulate_external_stop();
                            println!("測試：當作輸出裝置被拔掉（位置 {pos:.0} ms）");
                            step.set(5);
                            t0.set(Some(std::time::Instant::now()));
                            return;
                        }
                        tr.stop();
                        step.set(2);
                        t0.set(Some(std::time::Instant::now()));
                    }
                    2 if t0
                        .get()
                        .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(300)) =>
                    {
                        let (pos, playing) = tr.position();
                        println!("停止後：位置 {pos:.0} ms、在播 {playing}");
                        step.set(3);
                    }
                    5 if t0
                        .get()
                        .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(600)) =>
                    {
                        let (pos, playing) = tr.position();
                        println!("外部停止後：位置 {pos:.0} ms、在播 {playing}");
                        step.set(3);
                    }
                    _ => {}
                }
            },
        );
        t
    });
    // --command-at：音訊載好之後照時間依序執行（選單指令走 Commands::trigger；tablekey: 同 --command）；
    // --at-start：從視窗出現起算（沒有音訊的測試）。電腦忙得整個停頓過時，後面的跟著往後延，指令之間的間隔不變
    // （不然過期的會擠在一起一次做完，畫面來不及更新）；`commands_left`＝開始做了、還沒做完
    let commands_left = Rc::new(std::cell::Cell::new(false));
    let _commands_at = (!commands_at.is_empty()).then(|| {
        let left = commands_left.clone();
        let late = std::cell::Cell::new(0u64);
        let mut list = commands_at.clone();
        list.sort_by_key(|(ms, _)| *ms);
        let (audio, uw, doc) = (audio.clone(), ui.as_weak(), doc.clone());
        let acc = cmds_cell.clone();
        let saver = saver.clone();
        let next = Rc::new(std::cell::Cell::new(0usize));
        let t0 = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
        // 前 `done` 個指令做完了：標出來的要和選取相同（不同的話，接著的指令會改到沒標的那一行）
        let same_mark = {
            let (doc, list, seen) = (doc.clone(), list.clone(), std::cell::Cell::new(usize::MAX));
            move |ui: &crate::StudioWindow, done: usize| {
                if seen.replace(done) == done {
                    return;
                }
                let d = doc.borrow();
                let Some(s) = d.session.as_ref() else { return };
                if let Some(why) = studio_table::mark_differs(s, &ui.global::<StudioTable>()) {
                    let last = done.checked_sub(1).map_or("開檔", |i| list[i].1.as_str());
                    println!("標示不同：「{last}」之後{why}");
                }
            }
        };
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(10),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                if !at_start && audio.borrow().transport.is_none() {
                    return;
                }
                let start = *t0.get().get_or_insert_with(std::time::Instant::now);
                t0.set(Some(start));
                if next.get() == list.len() {
                    // 最後一個指令之後也比一次
                    same_mark(&ui, next.get());
                }
                while let Some((ms, id)) = list.get(next.get()) {
                    let now = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let due = ms + late.get();
                    if now < due {
                        break;
                    }
                    if now - due > 150 {
                        late.set(late.get() + (now - due));
                    }
                    same_mark(&ui, next.get());
                    next.set(next.get() + 1);
                    left.set(next.get() < list.len());
                    if let Some(spec) = id.strip_prefix("tablekey:") {
                        test_table_key(&ui, &doc, spec);
                    } else if let Some(spec) = id.strip_prefix("tlkey:") {
                        test_tl_key(&ui, &doc, spec);
                    } else if test_validation_key(&ui, id) || test_source(id) {
                    } else if id == "pos" {
                        // 音訊本身的位置（暫停中跳過去時，畫面上的位置要等下一次刷新）
                        let pos = audio.borrow().transport.as_ref().map_or(-1.0, |t| t.position().0);
                        let sel = doc.borrow().session.as_ref().map(|s| s.selection().station);
                        println!("測試：播放頭 {pos:.0} ms、選取 {sel:?}");
                    } else if test_surfaces(&ui, id) || test_click(&ui, &doc, id) {
                    } else if let Some(n) = id.strip_prefix("row:") {
                        if let Ok(n) = n.parse::<i32>() {
                            ui.global::<StudioTable>().invoke_row_clicked(n);
                        }
                    } else if let Some(n) = id.strip_prefix("tablerow:") {
                        use slint::Model;
                        let row = n
                            .parse::<usize>()
                            .ok()
                            .and_then(|n| ui.global::<StudioTable>().get_rows().row_data(n));
                        if let Some(r) = row {
                            println!("測試：@{ms} 歌詞表第 {n} 列 行號「{}」、演唱者「{}」", r.number, r.singer);
                        }
                    } else if let Some(rest) = id.strip_prefix("drag:") {
                        // 拖時間軸第 K 塊的邊緣（0＝開始、2＝結束）DX 像素再放開（照滑鼠同一條路）
                        let v: Vec<f32> = rest.split(':').filter_map(|x| x.parse().ok()).collect();
                        if let [k, edge, dx] = v[..] {
                            let g = ui.global::<StudioTimeline>();
                            g.invoke_drag_start(k as i32, edge as i32);
                            g.invoke_drag_move(dx);
                            g.invoke_drag_end(dx);
                        }
                    } else if dlg_hook_at(id) || test_pads_at(id) || text_hook_at(id) {
                    } else if let Some(name) = id.strip_prefix("states:") {
                        // 全部指令現在的狀態（JSON）：和 Qt 版逐項比對用
                        if let Some(c) = acc.borrow().as_ref() {
                            println!("測試：指令狀態 {name} {}", c.states());
                        }
                    } else if let Some(cid) = id.strip_prefix("checked:") {
                        let (on, en) = acc
                            .borrow()
                            .as_ref()
                            .map_or((false, false), |c| (c.is_checked(cid), c.is_enabled(cid)));
                        println!("測試：@{ms} 勾選 {cid} → 勾著 {on}、能按 {en}");
                    } else if let Some((how, path)) = id
                        .strip_prefix("saveTo:")
                        .and_then(|r| r.split_once(':'))
                    {
                        // 另存專案選好位置之後的那一段：embed＝勾了嵌入音訊、plain＝沒勾
                        if let Some(s) = doc.borrow_mut().session.as_mut() {
                            s.set_embed_wanted(how == "embed");
                        }
                        saver.save(
                            Path::new(path),
                            Box::new(|ok| println!("另存：{ok}")),
                        );
                    } else if id == "statusbar" {
                        print_statusbar(&ui);
                    } else if id == "prompt" {
                        print_prompt(&ui);
                    } else if let Some(rest) = id.strip_prefix("ctx:") {
                        // ctx:<區>,<列>,<單位>,<x>（同 --command 的 ctx:；這裡是音訊載好之後，循環區畫得出來）
                        let v: Vec<&str> = rest.split(',').collect();
                        if let [area, a, b, x] = v[..] {
                            let shown = ui.global::<StudioContext>().invoke_prepare(
                                area.into(),
                                a.parse().unwrap_or(-1),
                                b.parse().unwrap_or(-1),
                                x.parse().unwrap_or(0.0),
                            );
                            let g = ui.global::<StudioTimeline>();
                            println!(
                                "測試：@{ms} 右鍵 {area}（x {x}）→ 顯示 {shown}；循環區 x {} 寬 {} 開著 {}",
                                g.get_loop_x(),
                                g.get_loop_w(),
                                g.get_loop_active()
                            );
                        }
                    } else {
                        if !Commands::trigger(&ui, id) {
                            println!("測試：沒有這個指令 {id}");
                        }
                        let n = doc.borrow().session.as_ref().map_or(0, |s| s.row_count());
                        println!("測試：@{ms} {id} → 狀態列「{}」、{n} 列", ui.get_status());
                    }
                }
            },
        );
        t
    });
    let _tap_check = tap_check.then(|| {
        let cu = confirm_unsaved.clone();
        let (audio, uw, tt, ur, step) = (
            audio.clone(),
            ui.as_weak(),
            toggle_tap.clone(),
            undo_redo.clone(),
            Rc::new(std::cell::Cell::new(0u8)),
        );
        let t0 = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                if audio.borrow().transport.is_none() {
                    return;
                }
                let at = |ms: u64| {
                    t0.get()
                        .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(ms))
                };
                let key = |k: &str| {
                    ui.global::<StudioTable>()
                        .invoke_key(k.into(), false, false, false, false)
                };
                match step.get() {
                    0 => {
                        tt(true);
                        println!("狀態列：{}", ui.get_status());
                        key(" ");
                        t0.set(Some(std::time::Instant::now()));
                        step.set(1);
                    }
                    1 if at(600) => {
                        key("f");
                        step.set(2);
                    }
                    2 if at(1300) => {
                        key("j");
                        step.set(3);
                    }
                    3 if at(1500) => {
                        // 按住 F 的自動重複：不蓋章（狀態列不變）
                        println!("打點狀態（播放中）：{}", ui.get_tap_state());
                        let before = ui.get_status();
                        ui.global::<StudioTable>().invoke_key(
                            "f".into(),
                            false,
                            false,
                            false,
                            true,
                        );
                        println!(
                            "按住 F 的重複：{}",
                            if ui.get_status() == before {
                                "沒有蓋"
                            } else {
                                "蓋了"
                            }
                        );
                        key(" ");
                        ur(false);
                        println!("復原後：{}", ui.get_status());
                        println!("標題：{}", ui.get_window_title());
                        ui.global::<StudioTable>()
                            .invoke_focus_changed(false, false);
                        let ok = Rc::new(Cell::new(false));
                        let ok2 = ok.clone();
                        cu(Box::new(move |()| ok2.set(true)));
                        println!(
                            "結束前詢問：{}",
                            if ok.get() {
                                "可以結束"
                            } else {
                                "不結束"
                            }
                        );
                        step.set(4);
                    }
                    4 if at(1700) => {
                        println!("焦點離開：{}", ui.get_tap_state());
                        ui.global::<StudioTable>().invoke_focus_changed(true, true);
                        let pos = |a: &RefCell<Audio>| {
                            a.borrow()
                                .transport
                                .as_ref()
                                .map_or(0.0, |t| t.position().0)
                        };
                        println!("按．之前：{:.0}", pos(&audio));
                        key(".");
                        let right: slint::SharedString = slint::platform::Key::RightArrow.into();
                        ui.global::<StudioTable>()
                            .invoke_key(right, false, false, false, false);
                        println!("→：{}", ui.get_status());
                        step.set(5);
                    }
                    5 if at(2000) => {
                        let p = audio
                            .borrow()
                            .transport
                            .as_ref()
                            .map_or(0.0, |t| t.position().0);
                        println!("按．之後：{p:.0}");
                        step.set(6);
                    }
                    _ => {}
                }
            },
        );
        t
    });
    let _exitfill_check = exitfill_check.then(|| {
        let (audio, uw, tt, step, dlg) = (
            audio.clone(),
            ui.as_weak(),
            toggle_tap.clone(),
            Rc::new(std::cell::Cell::new(0u8)),
            impact_dlg.clone(),
        );
        let t0 = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                if audio.borrow().transport.is_none() {
                    return;
                }
                let at = |ms: u64| {
                    t0.get()
                        .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(ms))
                };
                let key = |k: &str| {
                    ui.global::<StudioTable>()
                        .invoke_key(k.into(), false, false, false, false)
                };
                match step.get() {
                    0 => {
                        tt(true);
                        key(" ");
                        t0.set(Some(std::time::Instant::now()));
                        step.set(1);
                    }
                    1 if at(600) => {
                        key("f");
                        println!("蓋章：{}", ui.get_status());
                        step.set(2);
                    }
                    2 if at(800) => {
                        key(" ");
                        tt(false);
                        step.set(3);
                    }
                    3 if at(1300) => {
                        let open = dlg
                            .borrow()
                            .as_ref()
                            .is_some_and(crate::window_stack::is_visible);
                        println!("離開後的預覽：{}", if open { "開著" } else { "沒開" });
                        step.set(4);
                    }
                    _ => {}
                }
            },
        );
        t
    });
    let _loop_check = loop_check.then(|| {
        let (audio, uw, ms, step) = (
            audio.clone(),
            ui.as_weak(),
            move_by.clone(),
            Rc::new(std::cell::Cell::new(0u8)),
        );
        let (tt, doc) = (toggle_tap.clone(), doc.clone());
        let last = Rc::new(std::cell::Cell::new(0.0f64));
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                let Some((pos, _)) = audio.borrow().transport.as_ref().map(|t| t.position()) else {
                    return;
                };
                let key = |k: &str| {
                    ui.global::<StudioTable>()
                        .invoke_key(k.into(), false, false, false, false)
                };
                match step.get() {
                    0 => {
                        key("l");
                        println!("沒選行：{}", ui.get_status());
                        ms(karastella_core::edit::session::Move::Down);
                        key("l");
                        println!("狀態列：{}", ui.get_status());
                        key(" ");
                        step.set(1);
                    }
                    1 if pos + 100.0 < last.get() => step.set(2),
                    2 if pos > 600.0 => {
                        key("\\");
                        println!("關掉：{}", ui.get_status());
                        // 打點模式：進去、循環、在 0.7 秒之後蓋一下（游標往後），繞回過了寬限看游標
                        tt(true);
                        key("l");
                        println!("打點中循環：{}", ui.get_status());
                        step.set(3);
                    }
                    3 if pos > 700.0 => {
                        key("f");
                        println!("蓋章：{}", ui.get_status());
                        step.set(4);
                    }
                    4 if pos + 100.0 < last.get() => step.set(5),
                    5 if pos > 500.0 => {
                        let d = doc.borrow();
                        if let Some(s) = d.session.as_ref() {
                            println!("繞回後：{}", crate::tapping::hint_of(s));
                        }
                        step.set(6);
                    }
                    _ => {}
                }
                last.set(pos);
            },
        );
        t
    });
    let _calibrate_check = calibrate_check.map(|pad: bool| {
        let (dlg, oc, quick) = (
            calib_dlg.clone(),
            open_calibration.clone(),
            quick_late.clone(),
        );
        let press = move |cmd: &str| {
            let q = quick.borrow().clone();
            if let Some(q) = q {
                q.test_command(cmd);
            }
        };
        let left = std::cell::Cell::new(false);
        let (step, last) = (
            Rc::new(std::cell::Cell::new(0u8)),
            Rc::new(RefCell::new(String::new())),
        );
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(5),
            move || match step.get() {
                0 => {
                    if pad {
                        // 換成假的手把（還沒有按任何一顆）
                        press("gamepad.release:LB");
                    }
                    oc(pad);
                    if let Some(d) = dlg.borrow().as_ref() {
                        d.invoke_start();
                    }
                    step.set(1);
                }
                1 => {
                    // 拿一份自己的把手（按套用會關掉對話框、清掉 holder）
                    let Some(d) = dlg.borrow().as_ref().map(ComponentHandle::clone_strong) else {
                        return;
                    };
                    let p = d.get_progress().to_string();
                    if p != *last.borrow() {
                        *last.borrow_mut() = p.clone();
                        // 預備拍 0 是還沒響
                        if !p.contains(" 0／") && !pad {
                            d.invoke_key("f".into());
                        } else if !p.contains(" 0／") {
                            // 左右輪流
                            let (a, b) = if left.replace(!left.get()) {
                                ("LB", "RB")
                            } else {
                                ("RB", "LB")
                            };
                            press(&format!("gamepad.release:{b}"));
                            press(&format!("gamepad.press:{a}"));
                        }
                    }
                    if d.get_can_apply() {
                        println!("結果：{}", d.get_result());
                        d.invoke_apply();
                        step.set(2);
                    }
                }
                _ => {}
            },
        );
        t
    });
    let _timeline_check = timeline_check.then(|| {
        let (audio, uw, tl, tlc, pc) = (
            audio.clone(),
            ui.as_weak(),
            timeline.clone(),
            timeline_cmd.clone(),
            play_cmd.clone(),
        );
        let (tt, ur) = (toggle_tap.clone(), undo_redo.clone());
        let (step, t0) = (
            Rc::new(std::cell::Cell::new(0u8)),
            Rc::new(std::cell::Cell::new(None::<std::time::Instant>)),
        );
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                if audio.borrow().transport.is_none() {
                    return;
                }
                use slint::Model;
                let g = ui.global::<StudioTimeline>();
                let say = |what: &str| {
                    let v = tl.borrow().view;
                    println!(
                        "時間軸（{what}）：寬 {:.0}、左緣 {:.0} ms、每像素 {:.3} ms、方塊 {}、列 {}、刻度 {}（第一個 {}）、播放頭 {:.0}",
                        ui.get_timeline_width(),
                        v.start_ms,
                        v.mpp,
                        g.get_blocks().row_count(),
                        g.get_rows(),
                        g.get_ticks().row_count(),
                        g.get_ticks().row_data(0).map(|t| t.label.to_string()).unwrap_or_default(),
                        g.get_playhead(),
                    );
                };
                let at = |ms: u64| {
                    t0.get()
                        .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(ms))
                };
                match step.get() {
                    0 => {
                        say("載入後");
                        pc("toggle", 0.0);
                        t0.set(Some(std::time::Instant::now()));
                        step.set(1);
                    }
                    1 if at(1500) => {
                        say("播 1.5 秒");
                        tlc("view.timeline.in");
                        say("放大");
                        tlc("view.timeline.fit");
                        say("整首符合視窗");
                        pc("toggle", 0.0);
                        g.invoke_block_clicked(1);
                        println!(
                            "點第 2 塊：選到列 {}、框 {}",
                            ui.global::<StudioTable>().get_selected_row(),
                            (0..g.get_blocks().row_count())
                                .filter(|&k| g.get_blocks().row_data(k).is_some_and(|b| b.focus))
                                .map(|k| k.to_string())
                                .collect::<Vec<_>>()
                                .join(",")
                        );
                        tt(true);
                        g.invoke_block_clicked(2);
                        println!("打點中點第 3 塊：{}", ui.get_status());
                        tt(false);
                        let before = tl.borrow().spans.get(1).copied();
                        g.invoke_drag_start(1, 1);
                        g.invoke_drag_move(25.0);
                        println!("拖曳中：參考線 {:.0}、{}", g.get_drag_x(), g.get_drag_label());
                        g.invoke_drag_end(50.0);
                        let after = tl.borrow().spans.get(1).copied();
                        println!("拖曳前後：{before:?} → {after:?}（狀態列 {}）", ui.get_status());
                        ur(false);
                        // 時間軸在下一格才重畫：這裡先叫一次
                        tlc("");
                        println!("復原後：{:?}", tl.borrow().spans.get(1).copied());
                        step.set(2);
                    }
                    _ => {}
                }
            },
        );
        t
    });
    // 設定在別的地方改了（桌面歌詞；Android 是播放器裡的設定頁）：不信任送來的值，照設定檔重讀
    #[cfg(any(windows, target_os = "android"))]
    let reread: Rc<dyn Fn()> = {
        let (w, doc, cfg, live, pv) = (
            ui.as_weak(),
            doc.clone(),
            cfg.clone(),
            layer.clone(),
            preview.clone(),
        );
        let check_language = check_language.clone();
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let Some(now) = cfg
                .as_deref()
                .map(|d| karastella_core::settings::store::load(d).layer)
            else {
                return;
            };
            live.set(Some(now.clone()));
            workdir_changed(&ui, &doc, workdir_of(Some(&now)).as_deref());
            crate::fontlibrary::choose(Some(&now), {
                let (pv, now) = (pv.clone(), now.clone());
                move || {
                    if let Some(p) = pv.borrow().as_ref() {
                        p.settings_changed(now);
                    }
                }
            });
            check_language(&now);
            if let Some(p) = pv.borrow().as_ref() {
                p.settings_changed(now);
            }
        })
    };
    #[cfg(target_os = "android")]
    let settings_changed = reread;
    // 另一個程式送來的要求（Qt 版 messages.py）：切到前景、開檔、匯入內嵌歌詞、開選項、設定改了
    #[cfg(windows)]
    let _messages = {
        use karastella_shell::instance::Message;
        let on_message = {
            let (w, doc, cfg, audio) = (ui.as_weak(), doc.clone(), cfg.clone(), audio.clone());
            let (cu, op, la, us, oopt) = (
                confirm_unsaved.clone(),
                open_path.clone(),
                load_audio.clone(),
                use_session.clone(),
                open_options.clone(),
            );
            let layer = layer.clone();
            // 專案還沒有音檔時一併載入（lyrics-ui §8）
            let attach = {
                let doc = doc.clone();
                Rc::new(move |a: Option<String>| {
                    let has = doc
                        .borrow()
                        .session
                        .as_ref()
                        .is_none_or(|s| s.audio().is_some());
                    if let Some(a) = a.map(PathBuf::from)
                        && !has
                        && a.is_file()
                    {
                        la(a, None);
                    }
                })
            };
            // 開著對話框時送來的開檔、匯入：先把對話框帶到前面，關掉之後再做（對話框正在改的是現在這份文件）
            let waiting: Rc<RefCell<Vec<Message>>> = Rc::default();
            type Run = Rc<dyn Fn(Message)>;
            let again: Rc<RefCell<Option<Run>>> = Rc::default();
            let later = Rc::new(slint::Timer::default());
            let late = again.clone();
            let run: Run = Rc::new(move |m: Message| {
                let Some(ui) = w.upgrade() else { return };
                println!("收到要求：{m:?}");
                let ts = |s: &str| crate::tc("Studio", "", s);
                if matches!(m, Message::Open { .. } | Message::ImportEmbedded(_))
                    && crate::window_stack::refused(&ui)
                {
                    waiting.borrow_mut().push(m);
                    let (w, waiting, late) = (w.clone(), waiting.clone(), late.clone());
                    let timer = Rc::downgrade(&later);
                    later.start(
                        slint::TimerMode::Repeated,
                        std::time::Duration::from_millis(300),
                        move || {
                            if w.upgrade()
                                .is_some_and(|ui| crate::window_stack::blocked(&ui))
                            {
                                return;
                            }
                            if let Some(t) = timer.upgrade() {
                                t.stop();
                            }
                            // 幾個程式接連送來時只有最後一個要開（前面的本來就會被它換掉）
                            let last = waiting.borrow_mut().drain(..).next_back();
                            let run = late.borrow().clone();
                            if let (Some(m), Some(run)) = (last, run) {
                                run(m);
                            }
                        },
                    );
                    return;
                }
                if !matches!(m, Message::SettingsChanged(_) | Message::OpenSettings(_)) {
                    crate::raise(ui.window());
                }
                match m {
                    Message::Activate | Message::OpenSettings(_) => {}
                    Message::Open { path, audio: a } => {
                        let p = PathBuf::from(&path);
                        let same = doc.borrow().path.as_deref().is_some_and(|x| {
                            std::path::absolute(x).is_ok_and(|x| {
                                x.to_string_lossy().to_lowercase() == path.to_lowercase()
                            })
                        });
                        let attach = attach.clone();
                        if same {
                            // 已經開著同一個檔：只切到前景
                            attach(a);
                            return;
                        }
                        let op = op.clone();
                        cu(Box::new(move |()| {
                            let then = move |opened| {
                                if opened {
                                    attach(a);
                                }
                            };
                            op(&p, Box::new(then));
                        }));
                    }
                    Message::ImportEmbedded(a) => {
                        let Some(wd) = workdir_of(layer.get()).filter(|d| d.is_dir()) else {
                            ui.set_status(
                                ts("沒有可寫入的工作目錄：請先選擇工作目錄，才能匯入內嵌歌詞。")
                                    .into(),
                            );
                            return;
                        };
                        let from = PathBuf::from(&a);
                        if !from.is_file() {
                            ui.set_status(ts("找不到音檔：{0}").replace("{0}", &a).into());
                            return;
                        }
                        let Some(bytes) = crate::song::embedded_bytes(&from) else {
                            println!("這個音檔中沒有可讀取的歌詞：{a}");
                            ui.set_status(ts("這個音檔中沒有可讀取的歌詞。").into());
                            return;
                        };
                        // 名稱是工作目錄裡還沒有的檔；歌詞檔的「儲存」一律先問存成哪個專案，不會蓋掉任何檔
                        let stem = from
                            .file_stem()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let name = (1..1000)
                            .map(|n| match n {
                                1 => wd.join(format!("{stem}.lrc")),
                                _ => wd.join(format!("{stem} ({n}).lrc")),
                            })
                            .find(|p| !p.exists())
                            .unwrap_or_else(|| wd.join("embedded.lrc"));
                        let fresh = cfg
                            .as_deref()
                            .map(|d| karastella_core::settings::store::load(d).layer);
                        let settings = karastella_core::settings::Settings::resolve(
                            &fresh
                                .as_ref()
                                .or(layer.get())
                                .into_iter()
                                .collect::<Vec<_>>(),
                        );
                        let (us, w, cfg, attach) =
                            (us.clone(), w.clone(), cfg.clone(), attach.clone());
                        cu(Box::new(move |()| {
                            match crate::studio_reopen::open_bytes(
                                &name,
                                bytes,
                                &settings,
                                cfg.as_deref(),
                                None,
                                None,
                            ) {
                                Ok((s, _)) => {
                                    let shown = name
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    us(
                                        s,
                                        Some(&name),
                                        &crate::tf("Document", "已開啟：{0}", &[&shown]),
                                    );
                                    attach(Some(a));
                                }
                                Err(e) => {
                                    if let Some(ui) = w.upgrade() {
                                        ui.set_status(e.text.into());
                                    }
                                }
                            }
                        }));
                    }
                    Message::OpenOptions(page) if page == "workdir" => {
                        Commands::trigger(&ui, "file.workdir.change");
                    }
                    Message::OpenOptions(page) => oopt(Some(&page)),
                    Message::SettingsChanged(_) => reread(),
                }
                let _ = &audio;
            });
            *again.borrow_mut() = Some(run.clone());
            run
        };
        // 命令列帶來的要求（檔案照原本的流程開；音檔、內嵌歌詞、選項在這裡做）
        let asked = request != crate::single::Request::default();
        for m in request
            .messages(file.as_deref())
            .into_iter()
            .filter(|_| asked)
        {
            let on_message = on_message.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
                on_message(m);
            });
        }
        server.map(|s| {
            let t = slint::Timer::default();
            t.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(150),
                move || s.take().into_iter().for_each(|m| on_message(m)),
            );
            t
        })
    };
    #[cfg(not(windows))]
    let _messages: Option<slint::Timer> = None;
    // 外觀選「跟隨系統」時，系統換了深淺色就跟著換（look::follow）
    #[cfg(windows)]
    let _look_watch = {
        let w = ui.as_weak();
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(2),
            move || {
                if let Some(ui) = w.upgrade()
                    && crate::look::follow(ui.window())
                {
                    println!("外觀：跟著系統換");
                }
            },
        );
        t
    };
    let _quit = seconds.map(|s| {
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_secs_f64(s),
            move || quit_after(commands_left.clone(), 0),
        );
        t
    });
    // 「執行中」記號（dialogs §3.2）：啟動時寫、正常結束時清；已經在＝上次沒有正常結束（顯示之後開復原清單 D13）
    let mut crashed = false;
    // 啟動時要在狀態列說的事（Qt 版 app.py；後面的比較重要）
    let mut notes: Vec<String> = Vec::new();
    let tn = |s: &str| crate::tc("Studio", "", s);
    if let Some(why) = &no_plugins {
        notes.push(crate::tf(
            "Studio",
            "擴充外掛無法使用，僅可開啟內建的格式：{0}",
            &[why],
        ));
    }
    notes.extend(moved.as_ref().and_then(crate::home::moved_text));
    // 記不了「執行中」：設定資料夾不在、不能寫（自動化測試沒指定設定資料夾時不說）
    let mut undetectable = cfg.is_none() && (normal || config_dir.is_some());
    if let Some(d) = cfg.as_deref() {
        match karastella_core::settings::files::mark_running(
            d,
            karastella_core::settings::files::App::Studio,
            env!("CARGO_PKG_VERSION"),
            std::time::SystemTime::now(),
        ) {
            Ok(karastella_core::settings::files::PreviousRun::Unclean(_)) => {
                crashed = true;
                println!("上次沒有正常結束（自動存檔在工作目錄的 autosave/）");
                notes.push(tn("上次未正常結束。"));
            }
            Ok(karastella_core::settings::files::PreviousRun::Clean) => {}
            Err(e) => {
                eprintln!("寫不進執行中記號：{}", e.diagnostic().code);
                undetectable = true;
            }
        }
        // 暫時的進階開關（settings §8.16）：要在開任何專案檔之前
        use karastella_core::settings::temporary::{Outcome, at_start};
        let out = at_start(d, crashed, std::time::SystemTime::now());
        if out != Outcome::Off {
            println!("暫時的進階開關：{}", out.as_str());
        }
        if matches!(out, Outcome::ExpiredByTime | Outcome::ExpiredByCrashes) {
            notes.push(tn(
                "「不檢查原始歌詞檔的合計大小」已自動關閉，專案檔的大小上限恢復正常。",
            ));
        }
    }
    if undetectable {
        notes.push(tn("無法寫入程式設定資料夾：本次無法偵測當機。"));
    }
    if keys_back > 0 {
        notes.push(crate::tf(
            "Shortcuts",
            "設定中有 {0} 個快捷鍵互相衝突，已還原為預設值。",
            &[&keys_back.to_string()],
        ));
    }
    if !notes.is_empty() {
        println!("啟動時的提醒：{}", notes.join("／"));
        ui.set_status(notes.join("　").into());
    }
    // 自動存檔：每秒看一次——背景寫完了沒、到時間了沒、離開打點了沒（Qt 版 Autosaver.tick）
    type Written = AutosaveWritten;
    // 正在背景寫的那一份：（結果, 第幾代, 文件版本, 寫的時候的工作目錄）
    type Pending = Rc<RefCell<Option<(Written, u64, u64, PathBuf)>>>;
    let autosave_pending: Pending = Rc::default();
    let _autosave_timer = {
        // 間隔照選項現在的值（改了不用重開）
        let every = {
            let layer = layer.clone();
            move || {
                std::time::Duration::from_secs(autosave_secs.unwrap_or_else(|| {
                    u64::from(studio_autosave::interval_minutes(layer.get())) * 60
                }))
            }
        };
        let (w, doc, tap, asv, asd) = (
            ui.as_weak(),
            doc.clone(),
            tap.clone(),
            autosaver.clone(),
            autosave_drop.clone(),
        );
        let (layer, cd) = (layer.clone(), config_dir.clone());
        let pending = autosave_pending.clone();
        let last = std::cell::Cell::new(std::time::Instant::now());
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || {
                let done = pending
                    .borrow()
                    .as_ref()
                    .and_then(|(slot, ..)| slot.lock().ok().and_then(|mut x| x.take()));
                if let Some(r) = done
                    && let Some((_, generation, revision, wd)) = pending.borrow_mut().take()
                {
                    match r {
                        Ok(path) => {
                            println!("自動存檔：{}", path.display());
                            let gone = asv.borrow_mut().written(generation, revision, path, wd);
                            asd(gone);
                        }
                        Err((code, m)) => {
                            asv.borrow_mut().failed();
                            eprintln!("自動存檔失敗（{code}）：{m}");
                            if let Some(ui) = w.upgrade() {
                                ui.set_status(
                                    crate::tf("Autosave", "自動存檔失敗：{0}", &[&code]).into(),
                                );
                            }
                        }
                    }
                }
                // 打點中（含停止後的寬限時間）不寫，停下來再補
                let live = tap.borrow().busy();
                let now = std::time::Instant::now();
                let time_up = now.duration_since(last.get()) >= every();
                if time_up {
                    last.set(now);
                }
                let settled = !live && asv.borrow_mut().settled();
                if !time_up && !settled {
                    return;
                }
                let wd = workdir_of(layer.get());
                let step = {
                    let d = doc.borrow();
                    asv.borrow_mut().plan(
                        d.session.as_ref(),
                        d.path.as_deref(),
                        live,
                        wd.as_deref(),
                    )
                };
                match step {
                    studio_autosave::Step::Remove(p, w) => asd(Some((p, w))),
                    studio_autosave::Step::Write(job) => {
                        let slot: Written = std::sync::Arc::default();
                        *pending.borrow_mut() = Some((
                            slot.clone(),
                            job.generation,
                            job.revision,
                            job.workdir.clone(),
                        ));
                        let cd = cd.clone();
                        std::thread::spawn(move || {
                            let r = studio_autosave::write_snapshot(&job, cd.as_deref());
                            if let Ok(mut x) = slot.lock() {
                                *x = Some(r);
                            }
                        });
                    }
                    studio_autosave::Step::Nothing | studio_autosave::Step::Deferred => {}
                }
            },
        );
        t
    };
    crate::window_stack::show(&ui)?;
    // 上次寫到一半就中斷留下的暫存檔（sandbox-paths §3.2）：在背景清
    {
        let (wd, cd) = (workdir_of(layer.get()), config_dir.clone());
        let dirs = recent.folders();
        std::thread::spawn(move || {
            studio_autosave::sweep_temps(wd.as_deref(), cd.as_deref(), &dirs)
        });
    }
    // 崩潰後復原（dialogs §3.2）：工作目錄 autosave/ 裡有的、或之前選了
    // 「稍後再決定」的，就列出來。命令列直接開了檔時不列（那時要的是那個檔）；Android 都是帶著播放器那一首打開，另外判斷（PV-566）
    let _recovery = if file.is_none() || cfg!(target_os = "android") {
        let (w, doc, asv, op) = (
            ui.as_weak(),
            doc.clone(),
            autosaver.clone(),
            open_job.clone(),
        );
        let wd = workdir_of(layer.get());
        let wd2 = wd.clone();
        crate::studio_recovery::offer(crate::studio_recovery::Offer {
            crashed,
            workdir: wd,
            config: cfg.clone(),
            config_path: config_dir.clone(),
            opened: file.clone(),
            on_recover: Box::new(move |e| {
                let (w, doc, asv, wd2) = (w.clone(), doc.clone(), asv.clone(), wd2.clone());
                let what = ToOpen::Recover(Box::new(e.clone()));
                let done = move |opened: bool| {
                    // 開不起來時畫面上已經寫了原因
                    let Some(ui) = w.upgrade().filter(|_| opened) else {
                        return;
                    };
                    if e.in_workdir
                        && let Some(wd) = wd2
                    {
                        asv.borrow_mut()
                            .adopt(e.session_id.clone(), e.path.clone(), wd);
                    }
                    println!("從自動存檔復原：{}", e.path.display());
                    ui.set_window_title(title_of(&doc.borrow()).into());
                    let text = recovered_text(&e);
                    ui.set_prompt(text.as_str().into());
                    ui.set_prompt_labels(slint::ModelRc::default());
                    ui.set_prompt_ids(slint::ModelRc::default());
                    ui.set_status(text.into());
                };
                op(what, Box::new(done));
            }),
        })
    } else {
        None
    };
    if let (Some(d), Some(ans)) = (_recovery.as_ref(), recovery_answer.as_deref()) {
        let (wd, ans) = (Rc::downgrade(d), ans.to_string());
        println!("復原清單：{} 份", d.count());
        slint::Timer::single_shot(std::time::Duration::from_millis(500), move || {
            let Some(d) = wd.upgrade() else { return };
            match ans.as_str() {
                "recover" => d.dlg.invoke_recover(),
                "discard" => {
                    d.dlg.invoke_discard();
                    d.dlg.invoke_ask_answer(true);
                    println!("復原清單：捨棄後剩 {} 份", d.count());
                }
                _ => d.dlg.invoke_later(),
            }
        });
    }
    // 要活到 Studio 關掉的：主視窗、指令表、沒包 Rc 的計時器與只為了活著才存在的守衛（離開這個函式就會被放掉的）
    let keep: Box<dyn std::any::Any> = Box::new((
        (ui.clone_strong(), cmds.clone(), source_guard.clone()),
        (
            tick,
            tap_watch,
            dyn_timer,
            line_edit_ime,
            text_panel_tick,
            source_tick,
        ),
        (
            _check,
            _commands_at,
            _tap_check,
            _exitfill_check,
            _loop_check,
            _calibrate_check,
            _timeline_check,
            _quit,
            _messages,
        ),
        (_autosave_timer, _recovery),
    ));
    // 第一次啟動、還沒有工作目錄：說明之後問要不要現在選（dialogs §3；Qt 版 workdir.py 的 first_run）。
    // 「稍後」的話要寫檔的功能先停用，之後從「檔案 ▸ 工作目錄 ▸ 變更…」設定
    if normal && cfg.is_some() && workdir_of(layer.get()).is_none() {
        let choose = change_workdir.clone();
        slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
            ask_first_workdir(choose);
        });
    }
    let (to_play, window) = (ui.as_weak(), ui.as_weak());
    #[cfg(target_os = "android")]
    let audio_end = audio.clone();
    let finish = move || {
        // 正常結束：正在背景寫的那一份最多等 5 秒寫完（寫完就刪；Qt 版 shutdown 同），
        // 這個工作階段的那一份自動存檔不需要了，清掉執行中記號
        finish_studio(
            &ui,
            &autosave_pending,
            &autosaver,
            &*autosave_drop,
            cfg.as_deref(),
        );
        // Android：App 還開著，畫面與回呼互相抓著的不會全部放掉；
        // 音檔的取樣很大（一分鐘約 23 MB）、輸出裝置也佔一條執行緒，在這裡放掉
        #[cfg(target_os = "android")]
        drop(audio_end.take());
    };
    Ok(Running {
        play: Box::new(move || {
            if let Some(ui) = to_play.upgrade() {
                Commands::trigger(&ui, "play.toggle");
            }
        }),
        #[cfg(target_os = "android")]
        settings_changed,
        window,
        finish: Box::new(finish),
        keep,
    })
}

/// 結束清理（[`Running::finish`]）：等背景寫的那一份、清掉這個工作階段的自動存檔與執行中記號、存介面狀態。
fn finish_studio(
    ui: &StudioWindow,
    autosave_pending: &RefCell<Option<(AutosaveWritten, u64, u64, PathBuf)>>,
    autosaver: &RefCell<studio_autosave::Autosaver>,
    autosave_drop: &dyn Fn(Option<(PathBuf, PathBuf)>),
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
) {
    let wait_until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let Some((slot, _, _, wd)) = autosave_pending.borrow().clone() else {
            break;
        };
        if let Some(r) = slot.lock().ok().and_then(|mut x| x.take()) {
            if let Ok(p) = r {
                autosave_drop(Some((p, wd)));
            }
            break;
        }
        if std::time::Instant::now() > wait_until {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    {
        let gone = autosaver.borrow_mut().discard_own();
        autosave_drop(gone);
    }
    if let Some(d) = cfg
        && let Err(e) = karastella_core::settings::files::clear_running(
            d,
            karastella_core::settings::files::App::Studio,
        )
    {
        eprintln!("清不掉執行中記號：{}", e.diagnostic().code);
    }
    crate::window_stack::note_place("StudioWindow", ui.window());
    if let Some(d) = cfg {
        let mut st =
            karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now()).state;
        karastella_core::settings::files::merge_into(
            &mut st,
            MAIN_KEY,
            serde_json::json!({ "side_w": ui.get_side_w(), "tl_h": ui.get_tl_h(), "pv_h": ui.get_pv_h(), "side_h": ui.get_side_h() }),
        );
        if let Err(e) = karastella_core::settings::files::save_ui_state(d, &st) {
            eprintln!("介面狀態存不進去：{}", e.diagnostic().code);
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    #[test]
    fn restarting_keeps_the_place_of_the_settings_and_the_open_file() {
        let given = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>().into_iter();
        let got = super::restart_args(
            given(&[
                "old.lrc",
                "--config-dir",
                "C:/c",
                "--audio=x.wav",
                "--seconds",
                "5",
                "--dev",
            ]),
            Some(Path::new("new.kstproj")),
        );
        assert_eq!(got, ["new.kstproj", "--config-dir", "C:/c", "--dev"]);
        assert!(super::restart_args(given(&["old.lrc"]), None).is_empty());
    }

    #[test]
    fn reopening_on_the_tablet_brings_the_song_only_for_the_same_file() {
        let argv: Vec<String> = [
            "--config-dir",
            "/c",
            "--with-audio",
            "/m/a.flac",
            "/m/a.lrc",
        ]
        .iter()
        .map(|a| (*a).to_string())
        .collect();
        assert_eq!(super::reopen_args(&argv, Some(Path::new("/m/a.lrc"))), argv);
        assert_eq!(
            super::reopen_args(&argv, Some(Path::new("/m/b.lrc"))),
            ["--config-dir", "/c", "/m/b.lrc"]
        );
        assert_eq!(super::reopen_args(&argv, None), ["--config-dir", "/c"]);
    }
}
