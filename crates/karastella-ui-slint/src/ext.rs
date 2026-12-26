//! 擴充外掛的執行環境（extension-and-abi §2；Qt 版 `apps/karastella_qt/plugins.py` 與 `karastella.Plugins`）。
//!
//! 啟動時照設定的搜尋路徑掃一次、建一個，整個執行期間共用：編譯好的模組（第一次用到才編）與斷路器都在裡面。
//! 停用、搜尋路徑改了，重新啟動後生效（同 Qt 版）。沒有外掛、或還沒安裝時，[`with_host`] 只認內建格式。
//! 32 位元的 Android 不帶外掛的執行環境（它不支援；`kt_plugins` 沒開）：一律只認內建格式。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use karastella_core::diag::Diagnostic;
#[cfg(kt_plugins)]
use karastella_core::plugins::State;
use karastella_core::plugins::descriptor::Descriptor;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::plugins::{Found, scan};
use karastella_core::settings::{Layer, Settings, Value};

#[cfg(kt_plugins)]
use karastella_plugin_runtime::registry::{Registry, RunState};

/// 掃到的外掛與執行環境。
pub struct Plugins {
    pub found: Vec<Found>,
    diagnostics: Vec<Diagnostic>,
    #[cfg(kt_plugins)]
    registry: Option<Arc<Registry>>,
    /// 掃到的東西與上限長什麼樣子（[`stamp`]）：再裝一次而沒有變時沿用
    #[cfg(kt_plugins)]
    stamp: String,
}

/// 掃到哪些外掛、描述檔與模組檔的大小與時間、停用與上限。一樣就不必重建執行環境（重編要好幾百毫秒）。
#[cfg(kt_plugins)]
fn stamp(found: &[Found], settings: &Settings) -> String {
    let mut out = format!("{:?}{:?}", limits_of(settings), settings.plugins.disabled);
    for f in found {
        let of = |name: &str| {
            let m = std::fs::metadata(f.folder.join(name)).ok()?;
            Some((m.len(), m.modified().ok()))
        };
        let module = match &f.state {
            State::Ready(d) | State::Disabled(d) => of(&d.module),
            State::Rejected(_) | State::Duplicate { .. } => None,
        };
        let descriptor = of(karastella_core::plugins::descriptor::FILE_NAME);
        out.push_str(&format!("{:?}{descriptor:?}{module:?}", f.folder));
    }
    out
}

static CURRENT: RwLock<Option<Arc<Plugins>>> = RwLock::new(None);

/// 畫面的執行緒（裝外掛的那一條）
static UI_THREAD: RwLock<Option<std::thread::ThreadId>> = RwLock::new(None);

thread_local! {
    /// 這條執行緒上一次 [`with_host`] 有外掛還沒編好、沒有一起比（[`missed`]）
    static MISSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 上一次等背景編譯等不到是什麼時候
    #[cfg(kt_plugins)]
    static GAVE_UP: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// 目前的外掛；還沒安裝時 None。
#[must_use]
pub fn current() -> Option<Arc<Plugins>> {
    CURRENT.read().ok().and_then(|g| g.clone())
}

/// 搜尋路徑（`[plugins] search_paths`，沒寫時 `extensions`；相對路徑以程式資料夾為準，和 CLI、Qt 版相同），後面接 `extra`。
#[must_use]
pub fn search_dirs(
    layer: Option<&Layer>,
    program_dir: Option<&Path>,
    extra: &[PathBuf],
) -> Vec<PathBuf> {
    let written: Vec<String> = match layer.and_then(|l| l.get(&["plugins", "search_paths"])) {
        Some(Value::List(v)) => v
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => vec!["extensions".to_string()],
    };
    written
        .into_iter()
        .filter_map(|s| {
            let p = PathBuf::from(s);
            if p.is_absolute() {
                Some(p)
            } else {
                program_dir.map(|d| d.join(p))
            }
        })
        .chain(extra.iter().cloned())
        .collect()
}

/// 掃 `dirs`、照設定的停用清單與上限建執行環境，換成目前的那一份。執行環境建不起來時照常執行、只認內建格式，
/// 回失敗的說明（英文，給記錄檔）。
pub fn install(dirs: &[PathBuf], settings: &Settings) -> Result<(), String> {
    if let Ok(mut g) = UI_THREAD.write() {
        *g = Some(std::thread::current().id());
    }
    let found = scan(dirs, &settings.plugins.disabled);
    #[cfg(kt_plugins)]
    let stamp = stamp(&found.found, settings);
    #[cfg(kt_plugins)]
    if current().is_some_and(|p| p.stamp == stamp && p.registry.is_some()) {
        return Ok(());
    }
    #[cfg(kt_plugins)]
    let (registry, problem) = {
        let ready: Vec<_> = found
            .found
            .iter()
            .filter_map(|f| match &f.state {
                State::Ready(d) => Some((f.folder.clone(), d.clone())),
                _ => None,
            })
            .collect();
        if ready.is_empty() {
            (None, None)
        } else {
            match Registry::new(limits_of(settings), ready) {
                Ok(r) => (Some(Arc::new(r)), None),
                Err(e) => (None, Some(e)),
            }
        }
    };
    #[cfg(not(kt_plugins))]
    let problem: Option<String> = None;
    let plugins = Plugins {
        found: found.found,
        diagnostics: found.diagnostics,
        #[cfg(kt_plugins)]
        registry,
        #[cfg(kt_plugins)]
        stamp,
    };
    if let Ok(mut g) = CURRENT.write() {
        *g = Some(Arc::new(plugins));
    }
    problem.map_or(Ok(()), Err)
}

/// 外掛搜尋路徑的「程式資料夾」。Android 沒有執行檔的資料夾：用 App 的資料夾（啟動時就設成目前的資料夾）。
#[must_use]
pub fn program_dir() -> Option<PathBuf> {
    if cfg!(target_os = "android") {
        std::env::current_dir().ok()
    } else {
        karastella_core::settings::location::program_dir()
    }
}

/// 啟動時照設定裝一次（Studio、桌面歌詞共用）。開發版的程式資料夾當作 `target/studio`，另外加上工作區裡建好的
/// 範例與本機的外掛（和 Qt 版 `apps/run_studio.py` 同一組）。建不起來時印出原因、照常執行（只能用內建格式），回傳原因。
pub fn install_for(layer: Option<&Layer>, dev: bool) -> Option<String> {
    let here = std::env::current_dir().ok().filter(|_| dev);
    let program_dir = match &here {
        Some(w) => Some(w.join("target").join("studio")),
        None => program_dir(),
    };
    let extra: Vec<PathBuf> = here
        .iter()
        .flat_map(|w| {
            [
                w.join("target").join("examples").join("extensions"),
                w.join("target").join("local-extensions"),
            ]
        })
        .filter(|d| d.is_dir())
        .collect();
    install_in(layer, program_dir.as_deref(), &extra)
}

/// 同 [`install_for`]，程式資料夾由呼叫的人給（Android：App 的資料夾，外掛放它的 `extensions/`）。
pub fn install_in(
    layer: Option<&Layer>,
    program_dir: Option<&Path>,
    extra: &[PathBuf],
) -> Option<String> {
    let settings = Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    let dirs = search_dirs(layer, program_dir, extra);
    let problem = install(&dirs, &settings).err();
    if let Some(e) = &problem {
        println!("外掛的執行環境建不起來，只能用內建格式：{e}");
    }
    #[cfg(kt_plugins)]
    if let Some(r) = current().as_ref().and_then(|p| p.registry.as_ref()) {
        r.warm_up();
    }
    let n = write_formats().len();
    let exts = read_extensions();
    if n > 0 || !exts.is_empty() {
        println!("外掛：可寫 {n} 種格式、可讀的副檔名 {}", exts.join("、"));
    }
    problem
}

#[cfg(kt_plugins)]
fn limits_of(settings: &Settings) -> karastella_plugin_runtime::Limits {
    let million = |n: i64| u64::try_from(n).unwrap_or(0).saturating_mul(1_000_000);
    karastella_plugin_runtime::Limits {
        fuel: million(settings.plugins.call_budget),
        sniff_fuel: million(settings.plugins.sniff_budget),
        memory_bytes: usize::try_from(settings.plugins.memory_limit_mb)
            .unwrap_or(256)
            .saturating_mul(1024 * 1024),
        ..karastella_plugin_runtime::Limits::default()
    }
}

/// 畫面執行緒等背景編譯外掛最多多久（Android；久了系統會說 App 沒有回應）。一般在啟動時就編好了，這是外掛很大、
/// 又一啟動就開檔時的保險。背景執行緒要等到編好：不然會把那種格式的檔當成認不得
#[cfg(kt_plugins)]
const WAIT: std::time::Duration = std::time::Duration::from_millis(600);
/// 等不到之後多久內不再等：同一次開檔會用到外掛好幾次，不要每一次都等滿。
#[cfg(kt_plugins)]
const WAIT_AGAIN: std::time::Duration = std::time::Duration::from_secs(10);

/// 用目前的外掛（沒有時只認內建格式）做一件要用到外掛宿主的事。
pub fn with_host<R>(f: impl FnOnce(&Host<'_>) -> R) -> R {
    MISSED.set(false);
    #[cfg(kt_plugins)]
    {
        let now = current();
        if let Some(r) = now.as_ref().and_then(|p| p.registry.as_deref()) {
            let on_ui = UI_THREAD
                .read()
                .is_ok_and(|g| *g == Some(std::thread::current().id()));
            if cfg!(target_os = "android") && on_ui && !r.is_warm() {
                let t = std::time::Instant::now();
                let tired = GAVE_UP.get().is_some_and(|at| at.elapsed() < WAIT_AGAIN);
                while !tired && t.elapsed() < WAIT && !r.is_warm() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                if !tired && !r.is_warm() {
                    GAVE_UP.set(Some(std::time::Instant::now()));
                }
                println!("外掛：畫面等編譯 {} ms", t.elapsed().as_millis());
                let done = |d: &&Descriptor| r.run_state(&d.id) != Some(RunState::NotLoaded);
                MISSED.set(!r.descriptors().all(|d| done(&d)));
                return f(&Host::new(r.descriptors().filter(done), r));
            }
            return f(&Host::new(r.descriptors(), r));
        }
    }
    f(&Host::new(std::iter::empty(), &NoCalls))
}

/// 這條執行緒上一次 [`with_host`] 有外掛還沒編好、沒有一起比：檔案認不得時要說的是「還在準備」。
#[must_use]
pub fn missed() -> bool {
    MISSED.get()
}

/// 外掛都編好了（沒有外掛也算）。
#[must_use]
pub fn is_ready() -> bool {
    #[cfg(kt_plugins)]
    {
        current().is_none_or(|p| p.registry.as_ref().is_none_or(|r| r.is_warm()))
    }
    #[cfg(not(kt_plugins))]
    true
}

/// 背景編譯做完時叫一次 `f`（在畫面執行緒；每 0.25 秒看一次）。
#[cfg_attr(not(all(windows, kt_studio)), allow(dead_code))]
pub fn when_ready(f: impl Fn() + 'static) {
    let timer = std::rc::Rc::new(slint::Timer::default());
    let own = timer.clone();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(250),
        move || {
            if is_ready() {
                own.stop();
                f();
            }
        },
    );
}

fn descriptors(p: &Plugins) -> Vec<&Descriptor> {
    #[cfg(kt_plugins)]
    {
        p.registry.iter().flat_map(|r| r.descriptors()).collect()
    }
    #[cfg(not(kt_plugins))]
    {
        let _ = p;
        Vec::new()
    }
}

/// 一種外掛格式的讀選項或寫選項（extension-and-abi §2.2），照描述檔的順序；不是外掛格式、沒有選項時是空的。
/// `recorded`：讀入時記下的讀選項（寫的時候同名的沿用）。
#[must_use]
pub fn options_of(
    format: &str,
    dir: karastella_core::plugins::descriptor::Direction,
    layer: Option<&karastella_core::settings::Layer>,
    recorded: Option<&karastella_core::ir::Attrs>,
) -> Vec<karastella_core::plugins::host::OptionView> {
    let Some(p) = current() else {
        return Vec::new();
    };
    let settings =
        karastella_core::settings::Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    descriptors(&p)
        .iter()
        .flat_map(|d| d.formats.iter().map(|f| (d.format_id(f), f)))
        .find(|(id, _)| id == format)
        .map(|(id, f)| {
            karastella_core::plugins::host::option_views(
                f,
                dir,
                settings.plugins.options.get(&id),
                recorded,
                crate::codes::language(),
            )
        })
        .unwrap_or_default()
}

/// 有選項的外掛格式：（FormatId, 格式名稱）。
#[must_use]
pub fn formats_with_options() -> Vec<(String, String)> {
    let Some(p) = current() else {
        return Vec::new();
    };
    descriptors(&p)
        .iter()
        .flat_map(|d| {
            d.formats.iter().filter(|f| !f.options.is_empty()).map(|f| {
                let id = d.format_id(f);
                let name = if f.name.is_empty() {
                    id.clone()
                } else {
                    f.name.clone()
                };
                (id, name)
            })
        })
        .collect()
}

/// 可以寫的外掛格式：（`ext:<外掛>:<格式>`、顯示名稱、副檔名）。
#[must_use]
pub fn write_formats() -> Vec<(String, String, String)> {
    let Some(p) = current() else {
        return Vec::new();
    };
    descriptors(&p)
        .iter()
        .flat_map(|d| {
            d.formats.iter().filter(|f| f.write).map(|f| {
                let id = d.format_id(f);
                let name = if f.name.is_empty() {
                    id.clone()
                } else {
                    f.name.clone()
                };
                let ext = f
                    .extensions
                    .first()
                    .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| "txt".to_string());
                (id, name, ext)
            })
        })
        .collect()
}

/// 安裝著的外掛：（代號, 名稱, 版本）。
#[cfg(all(target_os = "android", kt_studio_ui))]
pub(crate) fn installed() -> Vec<(String, String, String)> {
    let Some(p) = current() else {
        return Vec::new();
    };
    descriptors(&p)
        .iter()
        .map(|d| (d.id.clone(), d.name.clone(), d.version.clone()))
        .collect()
}

/// 外掛的名稱（描述檔裡寫的）；沒載入、沒寫名稱時 None。
#[must_use]
pub fn plugin_name(id: &str) -> Option<String> {
    let p = current()?;
    descriptors(&p)
        .iter()
        .find(|d| d.id == id && !d.name.is_empty())
        .map(|d| d.name.clone())
}

/// 外掛格式的名稱（`ext:<外掛>:<格式>`，能讀、能寫的都算）；沒載入、沒寫名稱時 None。
#[must_use]
pub fn format_name(id: &str) -> Option<String> {
    let p = current()?;
    descriptors(&p)
        .iter()
        .flat_map(|d| d.formats.iter().map(|f| (d.format_id(f), &f.name)))
        .find(|(f, n)| f == id && !n.is_empty())
        .map(|(_, n)| n.clone())
}

/// 能讀的外掛格式宣告的副檔名（小寫、不含點、不重複；開檔的篩選、歌詞探索用）。
#[must_use]
pub fn read_extensions() -> Vec<String> {
    let Some(p) = current() else {
        return Vec::new();
    };
    let mut out: Vec<String> = descriptors(&p)
        .iter()
        .flat_map(|d| d.formats.iter().filter(|f| f.read))
        .flat_map(|f| f.extensions.iter())
        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 這個外掛在這次執行的狀態：（`not_loaded`、`loaded`、`suspended`、`load_failed`, 載不進來的原因）；
/// 不在執行環境裡（停用、剛加的搜尋路徑）時 None。
#[must_use]
pub fn run_state(id: &str) -> Option<(&'static str, &'static str)> {
    #[cfg(kt_plugins)]
    {
        let p = current()?;
        Some(match p.registry.as_ref()?.run_state(id)? {
            RunState::NotLoaded => ("not_loaded", ""),
            RunState::Loaded => ("loaded", ""),
            RunState::Suspended => ("suspended", ""),
            RunState::Failed(why) => ("load_failed", why),
        })
    }
    #[cfg(not(kt_plugins))]
    {
        let _ = id;
        None
    }
}

/// 「重試」這次暫停的外掛；沒有暫停時回 false。
#[must_use]
pub fn resume(id: &str) -> bool {
    #[cfg(kt_plugins)]
    {
        current().is_some_and(|p| p.registry.as_ref().is_some_and(|r| r.resume(id)))
    }
    #[cfg(not(kt_plugins))]
    {
        let _ = id;
        false
    }
}

/// 掃描時的診斷（一次）加上執行環境累積的事件（載入失敗、暫停…；取走就清空）。
#[must_use]
pub fn take_diagnostics(with_scan: bool) -> Vec<Diagnostic> {
    let Some(p) = current() else {
        return Vec::new();
    };
    #[cfg_attr(not(kt_plugins), allow(unused_mut))]
    let mut all = if with_scan {
        p.diagnostics.clone()
    } else {
        Vec::new()
    };
    #[cfg(kt_plugins)]
    if let Some(r) = &p.registry {
        all.extend(r.take_diagnostics());
    }
    all
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_follow_the_program_folder() {
        let base = if cfg!(windows) { "C:/p" } else { "/p" };
        let l = karastella_core::settings::parse_global(
            format!("[plugins]\nsearch_paths = [\"a\", \"{base}/abs\"]\n").as_bytes(),
        );
        let dirs = search_dirs(Some(&l.layer), Some(Path::new(base)), &["x".into()]);
        assert_eq!(
            dirs,
            [
                Path::new(base).join("a"),
                Path::new(base).join("abs"),
                PathBuf::from("x")
            ]
        );
        // 不知道程式資料夾時相對的略過；沒寫時是 extensions
        assert_eq!(search_dirs(Some(&l.layer), None, &[]).len(), 1);
        assert_eq!(
            search_dirs(None, Some(Path::new(base)), &[]),
            [Path::new(base).join("extensions")]
        );
    }
}
