//! Karastella 核心的 Python 綁定：`karastella` 模組（tech-stack §1、§3）。
//!
//! - 正式的部分：程式設定資料夾（[`config`]）、記錄檔（[`logs`]）、作業系統的檔案對話框與單一執行個體（[`shell`]）、編輯模型（[`session`]）、音訊（[`audio`]）。
//! - 量測用的（cargo 功能 `spike`，發行版不含）：SP4 的 [`spike_sp4`]、SP2 的 [`spike_sp2`]、
//!   打點量測讀逐字歌詞的時間（[`lyrics`]）。
//! - 測試用的（功能 `testing`，發行版不含）：自動按掉檔案對話框的探針。

pub mod audio;
pub mod autoread;
#[cfg(any(windows, target_os = "linux"))]
pub mod bridge;
pub mod config;
pub mod gamepad;
pub mod logs;
#[cfg(feature = "spike")]
pub mod lyrics;
pub mod overlay;
pub mod plugins;
pub mod session;
pub mod shell;
pub mod skins;
#[cfg(feature = "spike")]
pub mod spike_sp2;
#[cfg(feature = "spike")]
pub mod spike_sp4;
#[cfg(feature = "testing")]
pub mod testing_keys;

use pyo3::prelude::*;

/// 單調時鐘的毫秒（Windows：`QueryPerformanceCounter`；Linux、macOS：`CLOCK_MONOTONIC`）；和播放器外掛的
/// `mono_clock_ms` 同一個時鐘，桌面歌詞的插值每一格都用。
#[cfg(any(windows, unix))]
#[pyfunction]
fn mono_ms() -> f64 {
    karastella_shell::mono_ms()
}

/// 程式資料夾：正式版的 `run_*.py` 照啟動程式交來的 `--program-dir` 設一次。只收存在的絕對路徑；
/// 設過了就不再改。回傳有沒有設上。
#[pyfunction]
fn set_program_dir(path: std::path::PathBuf) -> bool {
    karastella_core::settings::location::set_program_dir(&path)
}

/// 產品名稱（docs/design/branding.md；核心 `brand`）：`app`＝"product"／"studio"／"lyrics"（看不懂的照 product）。
fn brand_app(app: &str) -> karastella_core::brand::App {
    match app {
        "studio" => karastella_core::brand::App::Studio,
        "lyrics" => karastella_core::brand::App::Lyrics,
        _ => karastella_core::brand::App::Product,
    }
}

/// 這一份是不是官方建置（發行流程帶 `KARASTELLA_OFFICIAL_BRAND=1` 建的）。
#[pyfunction]
fn brand_official() -> bool {
    karastella_core::brand::official()
}

/// 標題用的名稱（視窗標題、關於、系統匣）：官方建置 zh-TW 是「英文｜中文」，非官方建置是中性名稱加標示。
#[pyfunction]
fn brand_title(app: &str, ui_language: &str) -> String {
    karastella_core::brand::title(brand_app(app), ui_language)
}

/// 英文名稱（程式名稱、工作列這種各語言相同的地方；非官方建置不帶標示）。
#[pyfunction]
fn brand_english(app: &str) -> &'static str {
    karastella_core::brand::english(brand_app(app))
}

/// 發行資料夾裡啟動程式的檔名（官方與非官方建置不同）。
#[pyfunction]
fn brand_executable(app: &str) -> &'static str {
    karastella_core::brand::executable(brand_app(app))
}

/// Linux 桌面環境認程式的識別名稱（`.desktop` 的檔名、圖示名稱、視窗的 `WM_CLASS`）。
#[pyfunction]
fn brand_desktop_id(app: &str) -> &'static str {
    karastella_core::brand::desktop_id(brand_app(app))
}

/// 這個建置用哪一套圖示（圖示資料夾裡的子資料夾；官方建置是空字串）。
#[pyfunction]
fn brand_icon_set() -> &'static str {
    karastella_core::brand::icon_set()
}

/// 關於對話框的中文那一行（只有官方建置的 zh-TW 有）。
#[pyfunction]
fn brand_chinese_line(app: &str, ui_language: &str) -> Option<&'static str> {
    karastella_core::brand::chinese_line(brand_app(app), ui_language)
}

/// 句子裡 `{app}` 代入的名稱。
#[pyfunction]
fn brand_in_sentence() -> &'static str {
    karastella_core::brand::in_sentence()
}

/// 版本標示（關於對話框）：（標示, 是不是發行版）。發行版是 `0.1.0-alpha.<序號>`，開發版只有套件版本。
#[pyfunction]
fn brand_version() -> (String, bool) {
    karastella_core::brand::version_label()
}

/// 句子裡的品牌佔位與代入的名稱：[(佔位, 名稱)]（`{app}`、`{studio}`、`{lyrics}`）。
#[pyfunction]
fn brand_placeholders() -> Vec<(&'static str, &'static str)> {
    karastella_core::brand::placeholders().to_vec()
}

/// 這個行程的工作列身分（Windows 的 AppUserModelID；其他平台什麼都不做、回 False）。
#[pyfunction]
fn set_app_id(id: &str) -> bool {
    karastella_shell::set_app_id(id)
}

/// 目前認定的程式資料夾（沒設過時是目前執行檔的上一層）。
#[pyfunction]
fn program_dir() -> Option<std::path::PathBuf> {
    karastella_core::settings::location::program_dir()
}

/// 掃描字型資料夾（design/font-library §2）：`dirs`＝[(來源, 路徑)]，照順序算合計的上限。回 JSON 字串（陣列，每個資料夾：
/// `source`、`path`、`status`〔ok／missing〕、`files`〔`path`、`size`、`mtime`、`status`〔ok／unreadable／too_large／
/// unsupported／over_limit〕、`faces`〔`family`、`local`、`weight`〔最小, 最大〕、`italic`、`scripts`〕〕）。放開 GIL。
#[pyfunction]
fn font_scan(py: Python<'_>, dirs: Vec<(String, std::path::PathBuf)>) -> String {
    py.detach(|| {
        serde_json::to_string(&karastella_core::fontlib::scan(&dirs))
            .unwrap_or_else(|_| "[]".into())
    })
}

/// 讀一個字型檔給 `QFontDatabase.addApplicationFontFromData`（經沙箱、≤ 64 MiB、要是合格的字型）。放開 GIL；失敗丟 OSError。
#[pyfunction]
fn font_bytes<'py>(
    py: Python<'py>,
    path: std::path::PathBuf,
) -> PyResult<Bound<'py, pyo3::types::PyBytes>> {
    let r = py.detach(|| karastella_core::fontlib::font_bytes(&path));
    match r {
        Ok(b) => Ok(pyo3::types::PyBytes::new(py, &b)),
        Err(e) => Err(pyo3::exceptions::PyOSError::new_err(e)),
    }
}

/// 桌面歌詞的行程調成「高於標準」（Windows；karastella-shell 的 priority）：編譯、測試在跑時也先輪到它畫。
/// 其他平台不做事、回傳 False。
#[pyfunction]
fn raise_priority() -> bool {
    #[cfg(windows)]
    {
        karastella_shell::priority::raise_for_display()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 開發版給程式附的字型的位置（`KARASTELLA_PROGRAM_FONTS`，`cargo xtask studio` 設；正式版沒有這個變數，用程式資料夾的
/// `fonts/`）。沒設、或不是資料夾時是 None。
#[pyfunction]
fn program_fonts_dir() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("KARASTELLA_PROGRAM_FONTS").map(std::path::PathBuf::from) {
        return p.is_dir().then_some(p);
    }
    let p = karastella_core::settings::location::program_dir()?.join("fonts");
    p.is_dir().then_some(p)
}

#[pymodule]
fn karastella(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[cfg(windows)]
    karastella_core::scan::set_stamp_of(|dir| {
        karastella_shell::volume::stamp(dir)
            .map(|(changed_ns, id)| karastella_core::scan::Stamp { changed_ns, id })
    });
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    // 專案檔的副檔名（存檔用前者；改名前的後者照樣能開，docs/design/branding.md §3）
    m.add(
        "PROJECT_EXTENSIONS",
        (
            karastella_core::project::EXTENSION,
            karastella_core::project::LEGACY_EXTENSION,
        ),
    )?;
    m.add_function(wrap_pyfunction!(set_program_dir, m)?)?;
    m.add_function(wrap_pyfunction!(program_dir, m)?)?;
    m.add_function(wrap_pyfunction!(set_app_id, m)?)?;
    m.add_function(wrap_pyfunction!(brand_official, m)?)?;
    m.add_function(wrap_pyfunction!(brand_title, m)?)?;
    m.add_function(wrap_pyfunction!(brand_english, m)?)?;
    m.add_function(wrap_pyfunction!(brand_desktop_id, m)?)?;
    m.add_function(wrap_pyfunction!(brand_executable, m)?)?;
    m.add_function(wrap_pyfunction!(brand_icon_set, m)?)?;
    m.add_function(wrap_pyfunction!(brand_chinese_line, m)?)?;
    m.add_function(wrap_pyfunction!(brand_in_sentence, m)?)?;
    m.add_function(wrap_pyfunction!(brand_placeholders, m)?)?;
    m.add_function(wrap_pyfunction!(brand_version, m)?)?;
    m.add_function(wrap_pyfunction!(font_scan, m)?)?;
    m.add_function(wrap_pyfunction!(font_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(program_fonts_dir, m)?)?;
    m.add_function(wrap_pyfunction!(raise_priority, m)?)?;
    m.add_class::<config::ConfigStore>()?;
    m.add_class::<autoread::ReadingEngine>()?;
    m.add_class::<autoread::ReadingEngineLoad>()?;
    m.add(
        "DictionaryFailed",
        m.py().get_type::<autoread::DictionaryFailed>(),
    )?;
    m.add_class::<logs::LogFile>()?;
    m.add_class::<session::Session>()?;
    m.add_class::<session::SaveSnapshot>()?;
    m.add_class::<overlay::Display>()?;
    m.add_class::<overlay::LyricsIndex>()?;
    m.add_function(wrap_pyfunction!(overlay::discover, m)?)?;
    m.add_function(wrap_pyfunction!(overlay::local_path, m)?)?;
    m.add_function(wrap_pyfunction!(overlay::discovery_match, m)?)?;
    m.add_function(wrap_pyfunction!(overlay::embedded_lyrics, m)?)?;
    m.add_class::<session::AutosaveSnapshot>()?;
    m.add_class::<plugins::Plugins>()?;
    m.add_class::<audio::AudioLoad>()?;
    m.add_class::<audio::AudioData>()?;
    m.add_class::<audio::Player>()?;
    m.add_function(wrap_pyfunction!(audio::audio_devices, m)?)?;
    m.add_function(wrap_pyfunction!(audio::calibrate, m)?)?;
    m.add("AudioFailed", m.py().get_type::<audio::AudioFailed>())?;
    m.add("OpenFailed", m.py().get_type::<session::OpenFailed>())?;
    m.add("SaveFailed", m.py().get_type::<session::SaveFailed>())?;
    m.add("SkinRejected", m.py().get_type::<skins::SkinRejected>())?;
    m.add_class::<skins::Skin>()?;
    m.add_function(wrap_pyfunction!(skins::skin_load, m)?)?;
    m.add_function(wrap_pyfunction!(skins::skin_remove, m)?)?;
    m.add_function(wrap_pyfunction!(skins::skin_clean, m)?)?;
    m.add_function(wrap_pyfunction!(skins::skin_ranges, m)?)?;
    m.add("EditRefused", m.py().get_type::<session::EditRefused>())?;
    m.add("ExportBlocked", m.py().get_type::<session::ExportBlocked>())?;
    m.add_function(wrap_pyfunction!(session::detect_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(session::detect_path, m)?)?;
    m.add_function(wrap_pyfunction!(session::reopen_report, m)?)?;
    m.add_function(wrap_pyfunction!(session::reopen_preview, m)?)?;
    m.add_function(wrap_pyfunction!(session::list_files, m)?)?;
    m.add_function(wrap_pyfunction!(session::write_files, m)?)?;
    m.add_function(wrap_pyfunction!(session::autosave_peek, m)?)?;
    m.add_function(wrap_pyfunction!(session::autosave_remove, m)?)?;
    m.add(
        "SettingsNotSaved",
        m.py().get_type::<config::SettingsNotSaved>(),
    )?;
    m.add_function(wrap_pyfunction!(shell::file_open, m)?)?;
    m.add_function(wrap_pyfunction!(shell::file_save, m)?)?;
    m.add_function(wrap_pyfunction!(shell::folder_pick, m)?)?;
    #[cfg(windows)]
    {
        m.add_class::<shell::InstanceServer>()?;
        m.add_class::<shell::HotkeyServer>()?;
        m.add_function(wrap_pyfunction!(shell::instance_send, m)?)?;
        m.add_function(wrap_pyfunction!(shell::shortcut_state, m)?)?;
        m.add_function(wrap_pyfunction!(shell::shortcut_apply, m)?)?;
    }
    m.add_class::<gamepad::Gamepad>()?;
    m.add_function(wrap_pyfunction!(gamepad::gamepad_buttons, m)?)?;
    m.add_function(wrap_pyfunction!(gamepad::gamepad_map, m)?)?;
    m.add_function(wrap_pyfunction!(session::quick_clock, m)?)?;
    m.add_function(wrap_pyfunction!(gamepad::gamepad_changes, m)?)?;
    #[cfg(any(windows, target_os = "linux"))]
    {
        m.add_class::<bridge::BridgeServer>()?;
        m.add_function(wrap_pyfunction!(bridge::bridge_pipe_name, m)?)?;
    }
    // 單調時鐘每個平台都有（桌面歌詞的插值每一格都用；Linux 測試環境上缺它）
    #[cfg(any(windows, unix))]
    m.add_function(wrap_pyfunction!(mono_ms, m)?)?;
    #[cfg(all(windows, feature = "testing"))]
    m.add_class::<shell::DialogDismisser>()?;
    #[cfg(feature = "testing")]
    m.add_class::<testing_keys::KeyPoster>()?;
    #[cfg(feature = "spike")]
    {
        m.add_class::<spike_sp4::SpikeDoc>()?;
        m.add_class::<spike_sp4::Peaks>()?;
        m.add_class::<spike_sp2::AudioPlayer>()?;
        m.add_class::<spike_sp2::KeyInjector>()?;
        m.add_class::<spike_sp2::BatchLoad>()?;
        m.add_function(wrap_pyfunction!(lyrics::lyric_starts, m)?)?;
    }
    Ok(())
}
