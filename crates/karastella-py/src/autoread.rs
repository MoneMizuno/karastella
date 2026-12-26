//! 讀音自動推測的辭典（design/auto-reading §2.6）：`karastella.ReadingEngineLoad`（背景載入：核對雜湊、組辭典，
//! 有進度、可以取消）與載好的 `karastella.ReadingEngine`（交給 `Session.auto_reading_preview`）。
//!
//! - 辭典資料夾是程式資料夾的 `dictionary/`（開發時 `target/dictionary/`，`cargo xtask dict` 建）；由呼叫端決定。
//! - 載入經核心的沙箱閘門（`read_any`：唯讀），照 `SHA256SUMS` 核對過的位元組才用；不合時丟
//!   `karastella.DictionaryFailed(代碼, 細節)`：代碼是 `missing`（少檔、讀不到）、`broken`（雜湊不符、清單壞了、
//!   組不起來）、`cancelled`（取消）。畫面上一律說「辭典檔損壞或不完整，請重新安裝 {app}」，細節進記錄檔。
//! - 一個行程載一次就好（約 60 MB）；`ReadingEngine` 可以在執行緒之間共用。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use karastella_core::autoread::engine::{self, Engine, LoadError};
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

pyo3::create_exception!(karastella, DictionaryFailed, PyException);

fn failed(e: LoadError) -> PyErr {
    let (code, detail) = match e {
        LoadError::Missing(s) => ("missing", s),
        LoadError::Broken(s) => ("broken", s),
        LoadError::Cancelled => ("cancelled", String::new()),
    };
    DictionaryFailed::new_err((code, detail))
}

/// 載好的斷詞引擎＋逐字讀音資料。
#[pyclass(module = "karastella", frozen)]
pub struct ReadingEngine {
    pub(crate) engine: Arc<Engine>,
}

#[pymethods]
impl ReadingEngine {
    /// 逐字讀音資料不能用的原因（讀音照整個漢字塊寫、不拆到每個字）；可以用時 None。
    #[getter]
    fn furigana_problem(&self) -> Option<String> {
        self.engine.furigana_problem().map(str::to_owned)
    }
}

/// 載入辭典。`run()` 會阻塞（放開 GIL），在背景執行緒呼叫；`progress()`、`cancel()` 可以從主執行緒呼叫。
#[pyclass(module = "karastella", frozen)]
pub struct ReadingEngineLoad {
    dir: PathBuf,
    /// f64 的位元
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

#[pymethods]
impl ReadingEngineLoad {
    #[new]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            progress: Arc::new(AtomicU64::new(0f64.to_bits())),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 完成的比例（0～1）。
    pub fn progress(&self) -> f64 {
        f64::from_bits(self.progress.load(Ordering::Relaxed))
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn run(&self, py: Python<'_>) -> PyResult<ReadingEngine> {
        let dir = self.dir.clone();
        let progress = Arc::clone(&self.progress);
        let cancel = Arc::clone(&self.cancel);
        py.detach(move || {
            engine::load_with(&dir, &mut |p| {
                progress.store(p.to_bits(), Ordering::Relaxed);
                !cancel.load(Ordering::Relaxed)
            })
        })
        .map(|engine| ReadingEngine { engine })
        .map_err(failed)
    }
}
