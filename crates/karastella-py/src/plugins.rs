//! 擴充外掛（extension-and-abi §2）：`karastella.Plugins`。
//!
//! Studio 啟動時建一個、整個執行期間共用：掃描的結果、編譯好的模組（第一次用到才編）與斷路器（連續失敗就暫停，
//! `plugin.suspended`）都在裡面。開檔時交給 `Session.open`，偵測與讀檔就會把外掛格式一起算進去。
//! 搜尋路徑由呼叫端照設定解析（相對路徑以程式資料夾為準，和 CLI 相同）；停用清單與計算量、記憶體上限照設定。

use std::path::PathBuf;
use std::sync::Arc;

use karastella_core::diag::Diagnostic;
use karastella_core::plugins::{Found, State, scan};
use karastella_plugin_runtime::Limits as PluginLimits;
use karastella_plugin_runtime::registry::{Registry, RunState};
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::session::settings_of;

/// 外掛清單與執行環境。
#[pyclass(module = "karastella", frozen)]
pub struct Plugins {
    pub(crate) registry: Option<Arc<Registry>>,
    scan_diagnostics: Vec<Diagnostic>,
    /// (外掛 id, 名稱, 狀態)：狀態是 ready、disabled、rejected、duplicate
    listed: Vec<(String, String, &'static str)>,
    /// 掃到的每一個外掛資料夾（擴充外掛對話框用）
    found: Vec<Found>,
}

/// 一個外掛選項：（鍵, 標籤, 種類, 清單, 最小, 最大, 現在的值）。
pub(crate) type OptionRow = (String, String, &'static str, Vec<String>, i64, i64, String);

impl Plugins {
    /// `recorded`：讀入時記下的讀選項（寫的時候同名的沿用）。
    pub(crate) fn options_of(
        &self,
        format: &str,
        direction: &str,
        lang: &str,
        config_dir: Option<&std::path::Path>,
        recorded: Option<&karastella_core::ir::Attrs>,
    ) -> Vec<OptionRow> {
        use karastella_core::plugins::descriptor::{Direction, OptionType};
        let dir = if direction == "write" {
            Direction::Write
        } else {
            Direction::Read
        };
        let settings = crate::session::settings_of(config_dir);
        let Some(f) = self
            .registry
            .as_deref()
            .into_iter()
            .flat_map(Registry::descriptors)
            .flat_map(|d| d.formats.iter().map(move |f| (d.format_id(f), f)))
            .find(|(id, _)| id == format)
            .map(|x| x.1)
        else {
            return Vec::new();
        };
        let configured = settings.plugins.options.get(format);
        karastella_core::plugins::host::option_views(f, dir, configured, recorded, lang)
            .into_iter()
            .map(|o| {
                let (kind, items, min, max) = match o.kind {
                    OptionType::Bool { .. } => ("bool", Vec::new(), 0, 0),
                    OptionType::Enum { values, .. } => ("enum", values, 0, 0),
                    OptionType::Int { min, max, .. } => ("int", Vec::new(), min, max),
                };
                (o.key, o.label, kind, items, min, max, o.value)
            })
            .collect()
    }
}

#[pymethods]
impl Plugins {
    /// 掃 `dirs`（已解析成絕對路徑的搜尋路徑），照 `config_dir` 的設定建執行環境。
    /// 執行環境建不起來時丟 RuntimeError（訊息給記錄檔）。
    #[new]
    #[pyo3(signature = (dirs, config_dir=None))]
    pub fn new(py: Python<'_>, dirs: Vec<PathBuf>, config_dir: Option<PathBuf>) -> PyResult<Self> {
        py.detach(|| {
            let settings = settings_of(config_dir.as_deref());
            let found = scan(&dirs, &settings.plugins.disabled);
            let mut listed = Vec::new();
            let mut ready = Vec::new();
            for f in &found.found {
                match &f.state {
                    State::Ready(d) => {
                        listed.push((d.id.clone(), d.name.clone(), "ready"));
                        ready.push((f.folder.clone(), d.clone()));
                    }
                    State::Disabled(d) => listed.push((d.id.clone(), d.name.clone(), "disabled")),
                    State::Duplicate { id, .. } => {
                        listed.push((id.clone(), String::new(), "duplicate"))
                    }
                    State::Rejected(_) => listed.push((
                        f.folder
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        String::new(),
                        "rejected",
                    )),
                }
            }
            let mb = |n: i64| u64::try_from(n).unwrap_or(0).saturating_mul(1_000_000);
            let limits = PluginLimits {
                fuel: mb(settings.plugins.call_budget),
                sniff_fuel: mb(settings.plugins.sniff_budget),
                memory_bytes: usize::try_from(settings.plugins.memory_limit_mb)
                    .unwrap_or(256)
                    .saturating_mul(1024 * 1024),
                ..PluginLimits::default()
            };
            let registry = if ready.is_empty() {
                None
            } else {
                let r = Registry::new(limits, ready)
                    .map_err(pyo3::exceptions::PyRuntimeError::new_err)?;
                Some(Arc::new(r))
            };
            Ok(Plugins {
                registry,
                scan_diagnostics: found.diagnostics,
                listed,
                found: found.found,
            })
        })
    }

    /// `[(外掛 id, 名稱, 狀態)]`；狀態是 ready、disabled、rejected、duplicate（同一個 id 在排前面的路徑已經有）。
    pub fn listed(&self) -> Vec<(String, String, &'static str)> {
        self.listed.clone()
    }

    /// 擴充外掛對話框的清單（design/dialogs §9）：每個掃到的外掛資料夾一個 dict——`id`、`name`、`version`、`license`、
    /// `formats`（[(FormatId, 名稱, 能讀, 能寫)]）、`folder`、`state`：`not_loaded`（還沒用到）、`loaded`、`suspended`
    /// （這次暫停，可以重試）、`load_failed`（`reason`：api_mismatch、invalid、imports、exports）、`disabled`、
    /// `rejected`（描述檔不合；`reason`＝規則、`detail`）、`duplicate`（`kept`＝排前面、被用的那一個資料夾）。
    pub fn details<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let mut out = Vec::new();
        for f in &self.found {
            let d = PyDict::new(py);
            d.set_item("folder", f.folder.clone())?;
            let desc = match &f.state {
                State::Ready(x) | State::Disabled(x) => Some(x),
                _ => None,
            };
            if let Some(x) = desc {
                d.set_item("id", &x.id)?;
                d.set_item("name", &x.name)?;
                d.set_item("version", &x.version)?;
                d.set_item("license", x.license.clone())?;
                let formats: Vec<(String, String, bool, bool)> = x
                    .formats
                    .iter()
                    .map(|fm| (x.format_id(fm), fm.name.clone(), fm.read, fm.write))
                    .collect();
                d.set_item("formats", formats)?;
            } else {
                d.set_item("formats", Vec::<(String, String, bool, bool)>::new())?;
            }
            match &f.state {
                State::Ready(x) => {
                    let st = self.registry.as_ref().and_then(|r| r.run_state(&x.id));
                    match st {
                        Some(RunState::Loaded) => d.set_item("state", "loaded")?,
                        Some(RunState::Suspended) => d.set_item("state", "suspended")?,
                        Some(RunState::Failed(why)) => {
                            d.set_item("state", "load_failed")?;
                            d.set_item("reason", why)?;
                        }
                        Some(RunState::NotLoaded) | None => d.set_item("state", "not_loaded")?,
                    }
                }
                State::Disabled(_) => d.set_item("state", "disabled")?,
                State::Rejected(e) => {
                    d.set_item("state", "rejected")?;
                    d.set_item("reason", e.rule)?;
                    d.set_item("detail", &e.detail)?;
                    d.set_item(
                        "id",
                        f.folder
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )?;
                }
                State::Duplicate { id, kept } => {
                    d.set_item("state", "duplicate")?;
                    d.set_item("id", id)?;
                    d.set_item("kept", kept.clone())?;
                }
            }
            out.push(d);
        }
        Ok(out)
    }

    /// 在背景先把外掛編譯好，馬上回來。認格式時每個外掛都要看一眼：等到開第一個檔才編，畫面會停住幾百毫秒。
    pub fn warm_up(&self) {
        if let Some(r) = &self.registry {
            r.warm_up();
        }
    }

    /// 「重試」這次暫停的外掛；沒有暫停時回 False。
    pub fn resume(&self, id: &str) -> bool {
        self.registry.as_ref().is_some_and(|r| r.resume(id))
    }

    /// 可以讀的外掛格式（`ext:<外掛 id>:<格式 id>`）。
    pub fn read_formats(&self) -> Vec<String> {
        self.registry
            .as_deref()
            .into_iter()
            .flat_map(Registry::descriptors)
            .flat_map(|d| {
                d.formats
                    .iter()
                    .filter(|f| f.read)
                    .map(move |f| d.format_id(f))
            })
            .collect()
    }

    /// 能讀的外掛格式宣告的副檔名（小寫、不含點、不重複；歌詞探索用）。
    pub fn read_extensions(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .registry
            .as_deref()
            .into_iter()
            .flat_map(Registry::descriptors)
            .flat_map(|d| d.formats.iter().filter(|f| f.read))
            .flat_map(|f| f.extensions.iter())
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// 可以寫的外掛格式：[(id, 顯示名稱, 副檔名)]（副檔名小寫、不含點；沒宣告時是空字串）。
    pub fn write_formats(&self) -> Vec<(String, String, String)> {
        self.registry
            .as_deref()
            .into_iter()
            .flat_map(Registry::descriptors)
            .flat_map(|d| {
                d.formats.iter().filter(|f| f.write).map(move |f| {
                    let ext = f
                        .extensions
                        .first()
                        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                        .unwrap_or_default();
                    (d.format_id(f), f.name.clone(), ext)
                })
            })
            .collect()
    }

    /// 一種外掛格式的選項（`direction`：`read`｜`write`；extension-and-abi §2.2），照描述檔的順序：
    /// [(鍵, 標籤, 種類 `bool`｜`enum`｜`int`, 清單, 最小, 最大, 現在的值)]。值照設定（`[plugins.options]`），沒有時是描述檔的預設。
    #[pyo3(signature = (format, direction, lang, config_dir=None))]
    pub fn format_options(
        &self,
        format: &str,
        direction: &str,
        lang: &str,
        config_dir: Option<PathBuf>,
    ) -> Vec<OptionRow> {
        self.options_of(format, direction, lang, config_dir.as_deref(), None)
    }

    /// 有選項的外掛格式：[(FormatId, 名稱)]。
    pub fn formats_with_options(&self) -> Vec<(String, String)> {
        self.registry
            .as_deref()
            .into_iter()
            .flat_map(Registry::descriptors)
            .flat_map(|d| {
                d.formats
                    .iter()
                    .filter(|f| !f.options.is_empty())
                    .map(move |f| {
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

    /// 掃描的診斷與執行環境累積的事件（載入失敗、暫停…；JSON 清單，給記錄檔）。取走之後清空執行環境那一份。
    pub fn take_diagnostics_json(&self) -> String {
        let mut all = self.scan_diagnostics.clone();
        if let Some(r) = &self.registry {
            all.extend(r.take_diagnostics());
        }
        serde_json::to_string(&all).unwrap_or_else(|_| "[]".into())
    }
}
