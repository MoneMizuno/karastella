//! 格式外掛（`docs/spec/extension-and-abi.md` §1、§2）。
//!
//! 這裡是不執行外掛程式碼的部分：掃搜尋路徑、讀描述檔（[`descriptor`]）、處理重複與停用。
//! 編譯與呼叫外掛（Wasm 模組）在 `karastella-plugin-runtime` 裡做（§2.3、§2.6；在本程式的行程裡執行，§2.7 W-1）。

pub mod descriptor;
pub mod host;
pub mod input;
pub mod output;
pub mod write_output;

use std::path::{Path, PathBuf};

use crate::diag::{Diagnostic, Severity};
use crate::sandbox::{ReadFailure, is_file_any, is_link_any, list_any, read_nofollow_any};
use descriptor::{Descriptor, DescriptorError};

/// Wasm 模組檔的大小上限（§2.1）。
pub const MAX_MODULE_BYTES: u64 = 64 * 1024 * 1024;

/// 掃到的一個外掛資料夾。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// 外掛資料夾（搜尋路徑底下的一層）。
    pub folder: PathBuf,
    pub state: State,
}

/// 外掛的狀態（design/dialogs §9 的清單）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// 描述檔合格、沒有停用：用到時才讀模組檔並編譯。
    Ready(Descriptor),
    /// 你停用的（`[plugins] disabled`）：不載入。
    Disabled(Descriptor),
    /// 描述檔不合：拒載。
    Rejected(DescriptorError),
    /// 同一個 id 已經在排前面的搜尋路徑出現過：略過。
    Duplicate { id: String, kept: PathBuf },
}

/// 掃描的結果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub found: Vec<Found>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Scan {
    /// 可以用的外掛（合格、沒停用）。
    pub fn ready(&self) -> impl Iterator<Item = &Descriptor> {
        self.found.iter().filter_map(|f| match &f.state {
            State::Ready(d) => Some(d),
            _ => None,
        })
    }
}

/// 掃外掛的搜尋路徑（§2.1）：每個路徑底下的每個資料夾是一個外掛。
/// `search_paths` 照順序（排前面的優先）；`disabled` 是停用的外掛 id。
pub fn scan(search_paths: &[PathBuf], disabled: &[String]) -> Scan {
    let mut out = Scan::default();
    let mut seen: Vec<(String, PathBuf)> = Vec::new();
    for root in search_paths {
        let Ok(entries) = list_any(root) else {
            continue; // 搜尋路徑不存在或讀不到：沒有外掛
        };
        for e in entries {
            if !e.is_dir && !e.is_link {
                continue;
            }
            let folder = root.join(&e.name);
            let state = match read_one(&folder, &e.name, e.is_link) {
                Err(err) => {
                    out.diagnostics.push(
                        Diagnostic::new(
                            Severity::Warning,
                            "plugin.bad_descriptor",
                            format!("plugin descriptor rejected: {}", err.detail),
                        )
                        .arg("path", folder.to_string_lossy().into_owned())
                        .arg("rule", err.rule),
                    );
                    State::Rejected(err)
                }
                Ok(d) => {
                    if let Some((_, kept)) = seen.iter().find(|(id, _)| *id == d.id) {
                        out.diagnostics.push(
                            Diagnostic::new(
                                Severity::Info,
                                "plugin.duplicate",
                                format!("plugin `{}` appears twice; the first one is used", d.id),
                            )
                            .arg("plugin", d.id.as_str())
                            .arg("path", folder.to_string_lossy().into_owned()),
                        );
                        State::Duplicate {
                            id: d.id.clone(),
                            kept: kept.clone(),
                        }
                    } else {
                        seen.push((d.id.clone(), folder.clone()));
                        if disabled.contains(&d.id) {
                            State::Disabled(d)
                        } else {
                            State::Ready(d)
                        }
                    }
                }
            };
            out.found.push(Found { folder, state });
        }
    }
    out
}

fn read_one(
    folder: &Path,
    name: &str,
    folder_is_link: bool,
) -> Result<Descriptor, DescriptorError> {
    let err = |rule: &'static str, detail: &str| DescriptorError {
        rule,
        detail: detail.to_string(),
    };
    if folder_is_link {
        return Err(err("link", "the plugin folder is a link"));
    }
    let file = folder.join(descriptor::FILE_NAME);
    let bytes = match read_nofollow_any(&file, descriptor::MAX_BYTES) {
        Ok(b) => b,
        Err(ReadFailure::TooLarge { .. }) => {
            return Err(err("size", "the descriptor is larger than 65536 bytes"));
        }
        Err(ReadFailure::Io(e)) if e.code == "io.link" => {
            return Err(err("link", "the descriptor is a link"));
        }
        Err(ReadFailure::Io(_)) => return Err(err("missing", "karastella-plugin.toml is missing")),
    };
    let d = descriptor::parse(&bytes, name)?;
    // Wasm 模組也不能是連結（§2.1）
    if is_link_any(&folder.join(&d.module)) {
        return Err(err("link", "the module is a link"));
    }
    if !is_file_any(&folder.join(&d.module)) {
        return Err(err("module", "the module file is missing"));
    }
    Ok(d)
}
