//! 開歌詞檔（design/studio-ui §1.7）：偵測（內建與外掛格式一起比）→ 讀檔 →
//! 讀完之後的辨識。和 CLI 同一套流程（`karastella convert` 的 load），給 Studio 與之後的
//! 桌面歌詞用。
//!
//! - 讀不到檔案（`io.*`）在取得位元組那一層，由呼叫端處理；這裡處理拿到位元組之後的事。
//! - 失敗分三種（studio-ui §1.7）：認不出格式、讀檔失敗（ReadError：資源上限、外掛輸出不合規…）、
//!   指定的外掛格式不能用。
//! - 辨識的上限：Studio 用時間上限（`[limits] split_time_ms`；authoring-conventions §6.1）。

use encoding_rs::Encoding;

use crate::diag::Diagnostic;
use crate::edit::songrecord::{Lookup, Ran, SongRecord, key_of};
use crate::encoding::{Method, Options as EncOptions};
use crate::formats::read::{ReadError, ReadOptions, ReadOutput};
use crate::ir::Document;
use crate::plugins::descriptor::Direction;
use crate::plugins::host::{Found, Host, resolve_options};
use crate::recognize::{self, Outcome};
use crate::settings::Settings;

/// 開檔要的東西（位元組已經讀好）。
#[derive(Clone, Debug, Default)]
pub struct OpenRequest {
    pub bytes: Vec<u8>,
    /// 檔名（外掛的 read 與顯示用）
    pub file_name: Option<String>,
    /// 副檔名（小寫、不含點；偵測加分用）
    pub ext: String,
    /// 「以指定方式重新開啟 ▸ 指定格式」
    pub format: Option<Found>,
    /// 「以指定方式重新開啟 ▸ 指定編碼」
    pub encoding: Option<&'static Encoding>,
    /// `encoding` 是這個檔記住的編碼（encoding-detection §7.3；決定的方式記成 `remembered`）
    pub remembered: bool,
    /// 這次給外掛格式的讀選項（鍵, 文字）；沒給的照設定與描述檔（extension-and-abi §2.2）
    pub plugin_options: Vec<(String, String)>,
}

/// 開好的結果。
#[derive(Clone, Debug)]
pub struct Opened {
    pub format: Found,
    /// 讀檔與辨識之後的文件、讀檔的診斷、行來源
    pub read: ReadOutput,
    /// 讀入的基準：reader 的輸出（辨識前）
    pub baseline: Document,
    /// 辨識的結果（開檔後的提示列、辨識結果的檢視）
    pub recognition: Outcome,
    /// 偵測與外掛的事件（`format.*`、`plugin.sniff_failed`、`plugin.suspended`）
    pub notes: Vec<Diagnostic>,
    /// 這首記住的設定（有查、有找到時）
    pub record: Option<SongRecord>,
    /// 這次跑了哪幾種辨識
    pub ran: Ran,
}

/// 開檔失敗。
#[derive(Clone, Debug)]
pub enum OpenFailure {
    /// 認不出格式（`format.unknown`，需要外掛時另有 `format.plugin_required`）
    Unknown(Vec<Diagnostic>),
    /// 讀檔失敗（ReadError）
    Read(ReadError),
    /// 指定的外掛格式沒有、不能讀，或外掛選項不合（訊息是英文，給記錄檔）
    Unavailable { format: String, message: String },
}

fn enc_options(req: &OpenRequest) -> EncOptions {
    EncOptions {
        specified: req.encoding.map(|e| {
            (
                e,
                if req.remembered {
                    Method::Remembered
                } else {
                    Method::Specified
                },
            )
        }),
        format_requires_utf8: false,
    }
}

/// 開歌詞檔。
pub fn open_lyrics(
    host: &Host<'_>,
    settings: &Settings,
    req: &OpenRequest,
) -> Result<Opened, OpenFailure> {
    open_lyrics_with(host, settings, req, &|_| None)
}

/// 開歌詞檔，並照這首記住的設定（`lookup`；design/dialogs §9.3）：記著不自動分軌就不跑自動分軌。記著還原了哪幾項，
/// 由 `Session::from_opened` 辨識完再還原。
pub fn open_lyrics_with(
    host: &Host<'_>,
    settings: &Settings,
    req: &OpenRequest,
    lookup: Lookup<'_>,
) -> Result<Opened, OpenFailure> {
    let mut notes = Vec::new();
    let format = match &req.format {
        Some(f) => f.clone(),
        None => {
            let d = host.detect(&req.bytes, &req.ext, enc_options(req));
            notes.extend(host.take_notes());
            match d.format {
                Some(f) => {
                    notes.extend(d.diagnostics);
                    f
                }
                None => return Err(OpenFailure::Unknown(d.diagnostics)),
            }
        }
    };
    let read_opts = ReadOptions {
        encoding: enc_options(req).specified,
        ..settings.read_options()
    };
    let read = match &format {
        Found::Builtin(f) => crate::formats::read_as(*f, &req.bytes, &read_opts)
            .unwrap_or_else(|| {
                Err(ReadError {
                    code: "format.unknown".into(),
                    args: Default::default(),
                    at: None,
                    message: format!("no reader for `{f}`"),
                })
            })
            .map_err(OpenFailure::Read)?,
        Found::Ext(id) => {
            let unavailable = |message: String| OpenFailure::Unavailable {
                format: id.clone(),
                message,
            };
            let f = host
                .find(id)
                .ok_or_else(|| unavailable("no installed plugin provides it".into()))?;
            if !f.desc.read {
                return Err(unavailable("the plugin cannot read files".into()));
            }
            let opts = resolve_options(
                &f.desc,
                Direction::Read,
                settings.plugins.options.get(id),
                None,
                &req.plugin_options,
            )
            .map_err(unavailable)?;
            let r = host.read(f, &req.bytes, &read_opts, &opts, req.file_name.as_deref());
            notes.extend(host.take_notes());
            r.map_err(OpenFailure::Read)?
        }
    };
    let baseline = read.document.clone();
    let mut read = read;
    let record = key_of(&req.bytes, &baseline).and_then(|k| lookup(&k));
    let mut ropts = settings.recognize_options();
    ropts.budget.time_limit_ms = Some(settings.split_time_ms);
    if record.as_ref().is_some_and(|r| r.no_split) {
        ropts.split = false;
    }
    let recognition = recognize::run(&mut read.document, &read.origins, &ropts);
    // 匯出時寫成暫存標籤的樁（99:59.99）：時間拿掉、邊界留著
    if matches!(
        format,
        Found::Builtin(
            crate::formats::FormatId::A2
                | crate::formats::FormatId::Dot
                | crate::formats::FormatId::Spec
        )
    ) {
        crate::edit::session::clear_stake_tags(&mut read.document);
    }
    Ok(Opened {
        format,
        read,
        baseline,
        recognition,
        notes,
        record,
        ran: Ran::of(&ropts),
    })
}

/// 開好的專案：專案本身，與從 `source/` 的原檔重讀出來的基準（reader 的輸出，辨識前）。
/// 原檔沒有、格式不認得或重讀失敗時基準是 None（之後一律當作編輯過）。
#[derive(Clone, Debug)]
pub struct OpenedProject {
    pub project: crate::project::Project,
    pub baseline: Option<Document>,
    pub notes: Vec<Diagnostic>,
    /// 用同一組辨識設定重跑的辨識（辨識完的文件、結果）；原檔重讀不了時 None
    pub rederived: Option<(Document, Outcome)>,
    /// 這首記住的設定（有查、有找到時；專案只用它的「不自動分軌」）
    pub record: Option<SongRecord>,
}

/// 開專案檔（`.kstproj`，改名前的 `.ktnproj` 也一樣）。
pub fn open_project(
    host: &Host<'_>,
    settings: &Settings,
    bytes: &[u8],
) -> Result<OpenedProject, OpenFailure> {
    open_project_with(host, settings, bytes, &|_| None)
}

/// 開專案，並照這首記住的設定（`lookup`）：記著不自動分軌時，重跑的辨識也不跑自動分軌（和開歌詞檔時同一組設定）。
pub fn open_project_with(
    host: &Host<'_>,
    settings: &Settings,
    bytes: &[u8],
    lookup: Lookup<'_>,
) -> Result<OpenedProject, OpenFailure> {
    let project = crate::project::read(bytes, &crate::project::Limits::current())
        .map_err(OpenFailure::Read)?;
    let mut notes = Vec::new();
    let baseline = match (
        project.source.as_ref(),
        project
            .doc
            .source
            .as_ref()
            .and_then(|s| Found::parse(&s.format)),
    ) {
        (Some(src), Some(format)) => {
            let read_opts = ReadOptions {
                encoding: project
                    .doc
                    .source
                    .as_ref()
                    .and_then(|s| s.encoding.as_deref())
                    .and_then(crate::encoding::parse_label)
                    .map(|e| (e, Method::Specified)),
                ..settings.read_options()
            };
            let r = match &format {
                Found::Builtin(f) => {
                    crate::formats::read_as(*f, src, &read_opts).and_then(Result::ok)
                }
                Found::Ext(id) => host.find(id).and_then(|f| {
                    let opts = resolve_options(
                        &f.desc,
                        Direction::Read,
                        settings.plugins.options.get(id),
                        None,
                        &[],
                    )
                    .ok()?;
                    let file_name = project
                        .doc
                        .source
                        .as_ref()
                        .and_then(|s| s.file_name.clone());
                    host.read(f, src, &read_opts, &opts, file_name.as_deref())
                        .ok()
                }),
            };
            notes.extend(host.take_notes());
            r
        }
        _ => None,
    };
    // 辨識結果的還原要用的「辨識剛做完的文件」：用同一組辨識設定重跑一次（不設時間上限，結果只由輸入決定；
    // 和專案存的辨識結果相同才用，Session::from_project 比對）
    let record = match (project.source.as_ref(), baseline.as_ref()) {
        (Some(src), Some(out)) => key_of(src, &out.document).and_then(|k| lookup(&k)),
        _ => None,
    };
    let rederived = baseline.as_ref().map(|out| {
        let mut doc = out.document.clone();
        let mut ropts = settings.recognize_options();
        ropts.budget.time_limit_ms = None;
        if record.as_ref().is_some_and(|r| r.no_split) {
            ropts.split = false;
        }
        let outcome = recognize::run(&mut doc, &out.origins, &ropts);
        (doc, outcome)
    });
    Ok(OpenedProject {
        project,
        baseline: baseline.map(|o| o.document),
        rederived,
        notes,
        record,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::formats::FormatId;
    use crate::plugins::host::NoCalls;

    fn open(bytes: &[u8], ext: &str) -> Result<Opened, OpenFailure> {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: bytes.to_vec(),
                ext: ext.into(),
                ..OpenRequest::default()
            },
        )
    }

    #[test]
    fn detects_reads_and_keeps_the_baseline() {
        // 合成樣本（不是歌詞）：同時間的第二行是翻譯，自動分軌分到翻譯軌
        let text =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let o = open(text, "lrc").unwrap();
        assert_eq!(o.format, Found::Builtin(FormatId::Simple));
        assert_eq!(o.baseline.tracks.len(), 1, "基準是辨識前");
        assert_eq!(o.read.document.tracks.len(), 2, "辨識之後分出翻譯軌");
    }

    #[test]
    fn unknown_format_is_reported() {
        match open(b"\x00\x01\x02 not lyrics", "bin") {
            Err(OpenFailure::Unknown(d)) => assert!(d.iter().any(|x| x.code == "format.unknown")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn missing_plugin_format_is_unavailable() {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let r = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: b"x".to_vec(),
                format: Some(Found::Ext("ext:none:fmt".into())),
                ..OpenRequest::default()
            },
        );
        assert!(matches!(r, Err(OpenFailure::Unavailable { .. })));
    }
}
