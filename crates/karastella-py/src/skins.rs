//! 樣式包：驗證與讀取在核心（[`karastella_core::skin`]）；安裝、刪除、清暫存經沙箱的具名操作。
//!
//! - [`skin_load`]：讀一個樣式包資料夾（唯讀、不跟隨連結、每個檔僅讀取一次），回 [`Skin`]；不合格丟 `SkinRejected`
//!   （args：`(reason, detail)`，reason 是 diagnostics §6.2 的 `skin.rejected` 的值）。
//! - [`Skin`]：驗證過的那一份位元組。`view()` 給畫面（JSON 字串）、`font_bytes()` 給 `addApplicationFontFromData`
//!   （不從路徑重讀，§6.2）、`install()` 把同一份位元組寫進 `skins/`（§6.3）。
//! - [`skin_remove`]、[`skin_clean`]：刪一個樣式包（不要求驗證通過）、清掉上次沒做完的暫存資料夾。
//!
//! 沙箱的錯誤丟 `SaveFailed`（args：`(code, path, detail)`，和存檔一樣）。重活都釋放 GIL。

use std::path::PathBuf;

use karastella_core::sandbox::{Policy, RemoveOp, Sandbox};
use karastella_core::skin as core;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::session::SaveFailed;

pyo3::create_exception!(karastella, SkinRejected, PyException);

fn sandbox(workdir: &std::path::Path, config_dir: Option<PathBuf>) -> PyResult<Sandbox> {
    let policy = Policy {
        config_dir,
        broad_confirmed: true,
        ..Policy::default()
    };
    Sandbox::open(workdir, &policy).map_err(|e| {
        SaveFailed::new_err((e.code.to_string(), workdir.to_path_buf(), e.to_string()))
    })
}

/// 驗證過的樣式包。
#[pyclass(module = "karastella", frozen)]
pub struct Skin {
    inner: core::Skin,
}

#[pymethods]
impl Skin {
    /// 顯示名稱、作者、說明、`overlay`（照設定檔的樹）、字型、提示（JSON 字串；`skin::to_view`）。
    fn view(&self) -> String {
        core::to_view(&self.inner).to_string()
    }

    /// 樣式包附的字型的位元組（`[skin] fonts` 列的相對路徑）；沒有這個字型回 None。
    fn font_bytes<'py>(&self, py: Python<'py>, file: &str) -> Option<Bound<'py, PyBytes>> {
        self.inner
            .fonts
            .iter()
            .any(|f| f.file == file)
            .then(|| self.inner.files.get(file))
            .flatten()
            .map(|b| PyBytes::new(py, b))
    }

    /// 寫進 `workdir/skins/<folder>`（暫存資料夾寫完再改名；`replace` 時取代同名的）。
    #[pyo3(signature = (workdir, folder, replace=false, config_dir=None))]
    fn install(
        &self,
        py: Python<'_>,
        workdir: PathBuf,
        folder: String,
        replace: bool,
        config_dir: Option<PathBuf>,
    ) -> PyResult<()> {
        py.detach(|| {
            let sb = sandbox(&workdir, config_dir)?;
            sb.install_skin(&folder, &self.inner.files, replace)
                .map_err(|e| {
                    SaveFailed::new_err((
                        e.code.to_string(),
                        workdir.join("skins").join(&folder),
                        e.to_string(),
                    ))
                })
        })
    }
}

/// 讀一個樣式包資料夾並驗證（`installed`：已安裝的字型家族名，只用來提示撞名）。
#[pyfunction]
#[pyo3(signature = (path, installed=Vec::new()))]
pub fn skin_load(py: Python<'_>, path: PathBuf, installed: Vec<String>) -> PyResult<Skin> {
    py.detach(|| core::load_dir(&path, &installed))
        .map(|inner| Skin { inner })
        .map_err(|r| SkinRejected::new_err((r.reason, r.detail)))
}

/// 刪掉 `workdir/skins/<folder>`（整個資料夾；資料夾本身是連結時只刪連結）。
#[pyfunction]
#[pyo3(signature = (workdir, folder, config_dir=None))]
pub fn skin_remove(
    py: Python<'_>,
    workdir: PathBuf,
    folder: String,
    config_dir: Option<PathBuf>,
) -> PyResult<()> {
    py.detach(|| {
        let sb = sandbox(&workdir, config_dir)?;
        sb.remove(&RemoveOp::Skin(folder.clone())).map_err(|e| {
            SaveFailed::new_err((
                e.code.to_string(),
                workdir.join("skins").join(&folder),
                e.to_string(),
            ))
        })
    })
}

/// 清掉 `workdir/skins/` 底下上次沒做完的暫存資料夾；回清掉的個數。
#[pyfunction]
#[pyo3(signature = (workdir, config_dir=None))]
pub fn skin_clean(
    py: Python<'_>,
    workdir: PathBuf,
    config_dir: Option<PathBuf>,
) -> PyResult<usize> {
    py.detach(|| Ok(sandbox(&workdir, config_dir)?.clean_skin_temps()))
}

/// 數值欄位的值域（`{"fonts.size": (8, 400), ...}`；核心的 `skin::RANGES`，畫面與設定都讀這一份）。
#[pyfunction]
pub fn skin_ranges() -> std::collections::BTreeMap<String, (i64, i64)> {
    core::RANGES
        .iter()
        .map(|&(k, lo, hi)| (k.to_owned(), (lo, hi)))
        .collect()
}
