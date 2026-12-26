//! 記錄檔（diagnostics §1.6；settings §8.10）：`karastella.LogFile`。寫在工作目錄的 `logs/`，經沙箱閘門。

use std::path::PathBuf;
use std::time::SystemTime;

use karastella_core::diag::Diagnostic;
use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;

fn os(e: &karastella_core::sandbox::IoError) -> PyErr {
    PyOSError::new_err(("log.write_failed".to_string(), e.to_string()))
}

/// 一個程式的記錄檔。只在主執行緒用。
#[pyclass(module = "karastella")]
pub struct LogFile {
    inner: karastella_core::log::LogFile,
}

#[pymethods]
impl LogFile {
    /// `app` 是 studio 或 lyrics；`max_mb`、`keep_files` 照設定（`[logging]`）。
    #[new]
    #[pyo3(signature = (workdir, app, max_mb=10, keep_files=5))]
    pub fn new(workdir: PathBuf, app: &str, max_mb: u64, keep_files: u32) -> PyResult<Self> {
        karastella_core::log::LogFile::open(&workdir, app, max_mb, keep_files)
            .map(|inner| Self { inner })
            .map_err(|e| os(&e))
    }

    /// 記一則：診斷的 JSON（`severity`、`code`、`message`、`args`；和 ConfigStore 回的同一個格式）。
    pub fn write(&mut self, diagnostic: &str) -> PyResult<()> {
        let d: Diagnostic =
            serde_json::from_str(diagnostic).map_err(|e| PyValueError::new_err(e.to_string()))?;
        self.inner.write(&d, SystemTime::now()).map_err(|e| os(&e))
    }

    /// 把累積的重複寫出去（結束時）。
    pub fn flush(&mut self) -> PyResult<()> {
        self.inner.flush(SystemTime::now()).map_err(|e| os(&e))
    }

    /// 記錄檔的資料夾（「開啟記錄檔位置」用）。
    #[getter]
    pub fn folder(&self) -> PathBuf {
        self.inner.folder()
    }
}
