//! 掃描到的外掛：第一次用到時才讀模組、編譯、檢查（extension-and-abi §2.1、§2.3），
//! 並實作核心的 [`Calls`]，讓核心照同一套規則讀寫外掛格式。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use karastella_core::diag::{Diagnostic, Severity};
use karastella_core::plugins::MAX_MODULE_BYTES;
use karastella_core::plugins::descriptor::{self, Descriptor};
use karastella_core::plugins::host::{Calls, Failure};
use karastella_core::sandbox::{ReadFailure, is_link_any, read_nofollow_any};

use crate::{API_VERSION, CallError, Limits, LoadError, Plugin, Runtime};

/// 可以用的外掛（合格、沒停用）與它們的執行環境。
pub struct Registry {
    runtime: Runtime,
    entries: Vec<Entry>,
    diagnostics: Mutex<Vec<Diagnostic>>,
    /// 背景編譯開始過了（[`Registry::warm_up`]）
    warming: AtomicBool,
}

struct Entry {
    folder: PathBuf,
    descriptor: Descriptor,
    /// 載入的結果；載不進來時是 None（診斷已記下）。
    loaded: OnceLock<Option<Plugin>>,
    /// 載不進來的原因（`api_mismatch`、`invalid`、`imports`、`exports`）
    reason: Mutex<Option<&'static str>>,
}

/// 外掛在這次執行裡的狀態（design/dialogs §9 的清單）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// 還沒用到（還沒讀模組）
    NotLoaded,
    Loaded,
    /// 連續當掉或逾時，這次暫停（`plugin.suspended`；可以重試）
    Suspended,
    /// 模組載不進來：原因
    Failed(&'static str),
}

impl Registry {
    /// `plugins` 是（外掛資料夾, 描述檔），例如 `plugins::scan` 的 `Ready`。這時還不讀模組。
    pub fn new(limits: Limits, plugins: Vec<(PathBuf, Descriptor)>) -> Result<Registry, String> {
        Ok(Registry {
            runtime: Runtime::new(limits)?,
            entries: plugins
                .into_iter()
                .map(|(folder, descriptor)| Entry {
                    folder,
                    descriptor,
                    loaded: OnceLock::new(),
                    reason: Mutex::new(None),
                })
                .collect(),
            diagnostics: Mutex::new(Vec::new()),
            warming: AtomicBool::new(false),
        })
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &Descriptor> {
        self.entries.iter().map(|e| &e.descriptor)
    }

    /// 這個外掛在這次執行裡的狀態；不是這個執行環境裡的外掛時 None。
    pub fn run_state(&self, id: &str) -> Option<RunState> {
        let e = self.entries.iter().find(|e| e.descriptor.id == id)?;
        Some(match e.loaded.get() {
            None => RunState::NotLoaded,
            Some(Some(p)) if p.is_suspended() => RunState::Suspended,
            Some(Some(_)) => RunState::Loaded,
            Some(None) => {
                RunState::Failed(e.reason.lock().ok().and_then(|r| *r).unwrap_or("invalid"))
            }
        })
    }

    /// 「重試」：解除這次的暫停（extension-and-abi §2.6）。沒有暫停時回 false。
    pub fn resume(&self, id: &str) -> bool {
        match self
            .entries
            .iter()
            .find(|e| e.descriptor.id == id)
            .and_then(|e| e.loaded.get())
        {
            Some(Some(p)) if p.is_suspended() => {
                p.resume();
                true
            }
            _ => false,
        }
    }

    /// 載入這個外掛（已載入就不再做）。載不進來時回 false，診斷用 [`Registry::take_diagnostics`] 取。
    pub fn ensure_loaded(&self, id: &str) -> bool {
        self.plugin(id).is_ok()
    }

    /// 在背景把還沒載入的外掛依序編好（一條執行緒）。認格式時每個外掛都要看一眼，所以裝了外掛之後開任何歌詞都會用到；
    /// 等到開檔時才編，那條執行緒（多半是畫面）會停住幾百毫秒。這時剛好要用到正在編的那一個，就等它編完。
    /// 開不了執行緒時不做：第一次用到時照舊現場編。已經在編的時候再叫不做事。
    pub fn warm_up(self: &Arc<Self>) {
        if self.is_warm() || self.warming.swap(true, Ordering::Relaxed) {
            return;
        }
        let me = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("plugin-warm-up".into())
            .spawn(move || {
                for e in &me.entries {
                    let _ = e.loaded.get_or_init(|| me.load(e));
                }
            });
        if started.is_err() {
            self.warming.store(false, Ordering::Relaxed);
        }
    }

    /// 每個外掛都載入過了（載不進來的也算）：現在用不必等。
    pub fn is_warm(&self) -> bool {
        self.entries.iter().all(|e| e.loaded.get().is_some())
    }

    /// 取走載入時的診斷（`plugin.load_failed`、`plugin.api_mismatch`）。
    pub fn take_diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }

    fn note(&self, d: Diagnostic) {
        if let Ok(mut v) = self.diagnostics.lock() {
            v.push(d);
        }
    }

    fn plugin(&self, id: &str) -> Result<&Plugin, Failure> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.descriptor.id == id)
            .ok_or(Failure::Unavailable)?;
        entry
            .loaded
            .get_or_init(|| self.load(entry))
            .as_ref()
            .ok_or(Failure::Unavailable)
    }

    fn load(&self, e: &Entry) -> Option<Plugin> {
        let id = e.descriptor.id.as_str();
        let failed = |reason: &str, detail: String| {
            Diagnostic::new(
                Severity::Error,
                "plugin.load_failed",
                format!("plugin `{id}` could not be loaded: {detail}"),
            )
            .arg("plugin", id)
            .arg("reason", reason)
        };
        let mismatch = |source: &str, actual: i64| {
            Diagnostic::new(
                Severity::Warning,
                "plugin.api_mismatch",
                format!("plugin `{id}` uses plugin API version {actual}; this program uses {API_VERSION}"),
            )
            .arg("plugin", id)
            .arg("source", source)
            .arg("expected", i64::from(API_VERSION))
            .arg("actual", actual)
        };
        let mark = |r: &'static str| {
            if let Ok(mut g) = e.reason.lock() {
                *g = Some(r);
            }
        };
        if e.descriptor.api_version != descriptor::API_VERSION {
            mark("api_mismatch");
            self.note(mismatch("descriptor", e.descriptor.api_version));
            return None;
        }
        // 掃描時查過連結，但模組到第一次用到才讀，中間可能隔很久：資料夾再查一次，模組用不跟隨連結的讀法（§2.1）
        if is_link_any(&e.folder) {
            mark("invalid");
            self.note(failed("invalid", "the plugin folder is a link".into()));
            return None;
        }
        let path = e.folder.join(&e.descriptor.module);
        let wasm = match read_nofollow_any(&path, MAX_MODULE_BYTES) {
            Ok(b) => b,
            Err(ReadFailure::TooLarge { .. }) => {
                mark("invalid");
                self.note(failed(
                    "invalid",
                    format!("the module is larger than {MAX_MODULE_BYTES} bytes"),
                ));
                return None;
            }
            Err(ReadFailure::Io(err)) => {
                mark("invalid");
                self.note(failed("invalid", format!("{}: {}", err.code, err.detail)));
                return None;
            }
        };
        match self.runtime.load(&wasm) {
            Ok(p) => Some(p),
            Err(LoadError::Invalid(why)) => {
                mark("invalid");
                self.note(failed(
                    "invalid",
                    format!("not a valid WebAssembly module ({why})"),
                ));
                None
            }
            Err(LoadError::Imports(names)) => {
                mark("imports");
                self.note(failed(
                    "imports",
                    format!("the module imports {}", names.join(", ")),
                ));
                None
            }
            Err(LoadError::Exports(name)) => {
                mark("exports");
                self.note(failed(
                    "exports",
                    format!("export `{name}` is missing or has the wrong type"),
                ));
                None
            }
            Err(LoadError::ApiVersion(v)) => {
                mark("api_mismatch");
                self.note(mismatch("export", i64::from(v)));
                None
            }
        }
    }
}

fn failure(e: CallError) -> Failure {
    match e {
        CallError::Error(s) => Failure::Error(s),
        CallError::Crashed(s) => Failure::Crashed(s),
        CallError::Timeout => Failure::Timeout,
        CallError::OutOfMemory => Failure::OutOfMemory,
        CallError::BadOutput(s) => Failure::Output {
            rule: if s.contains("too large") {
                "size"
            } else {
                "schema"
            },
            detail: s,
        },
        CallError::Suspended => Failure::Suspended,
    }
}

impl Calls for Registry {
    fn sniff(&self, plugin: &str, format: &str, head: &[u8], ext: &str) -> Result<u16, Failure> {
        let p = self.plugin(plugin)?;
        self.runtime.sniff(p, format, head, ext).map_err(failure)
    }

    fn read(
        &self,
        plugin: &str,
        format: &str,
        data: &[u8],
        input: &str,
    ) -> Result<Vec<u8>, Failure> {
        let p = self.plugin(plugin)?;
        self.runtime.read(p, format, data, input).map_err(failure)
    }

    fn write(&self, plugin: &str, format: &str, input: &str) -> Result<Vec<u8>, Failure> {
        let p = self.plugin(plugin)?;
        self.runtime.write(p, format, input).map_err(failure)
    }

    fn first_sniff_failure(&self, plugin: &str) -> bool {
        self.plugin(plugin).is_ok_and(Plugin::first_sniff_failure)
    }

    fn take_suspended(&self, plugin: &str) -> bool {
        self.plugin(plugin).is_ok_and(Plugin::take_suspended_notice)
    }
}
