//! 外掛格式的接線（`docs/spec/extension-and-abi.md` §2.4～§2.6；formats/README §7、§8.4、§8.5）：
//! 偵測、讀、寫，以及寫出後的偵測。
//!
//! 編譯與呼叫外掛（Wasm）不在核心：執行環境（`karastella-plugin-runtime`）實作 [`Calls`]。
//! 這裡做的是和格式無關、全程式要一致的部分——組輸入、驗收輸出、編碼與換行、偏移、檔名、
//! 選項的預設值與檢查——所以內建格式與外掛格式的行為相同。

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::{Map, Value as Json, json};

use super::descriptor::{Descriptor, Direction, FormatDesc, OptionType, OutputKind};
use super::input::{OptValue, read_input};
use super::output::{Context, Rejection, accept_read_output};
use super::write_output::{
    Content, IrLocation, Role, RowRole, RowSource, WriteAccepted, WriteContext, accept_write_output,
};
use crate::compare::{CompareOptions, compare};
use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::encoding::{self, Decision, Method, Options};
use crate::formats::read::{LineOrigins, ReadError, ReadOptions, ReadOutput};
use crate::formats::readback::{Layout, Sim};
use crate::formats::sniff::{self, SAMPLE_BYTES};
use crate::formats::sublayout::{selected_tracks, separate_suffixes};
use crate::formats::write::{
    Encoder, FileRole, LineEnding, Loss, Losses, OffsetOutput, OutFile, PosKey, PrefixOutput,
    ReadingOutput, SimultaneousOutput, TranslationOutput, WriteError, WriteOptions, WriteOutput,
};
use crate::formats::{FormatId, read_as, reopen, write_as};
use crate::ir::{Attrs, Document, Id, LineKind, Ms};
use crate::settings::Value;

/// 一次外掛呼叫失敗的原因（`plugin.read_failed`／`write.plugin_failed` 的 `reason`，§2.6）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// 外掛自己回了錯誤；附上它的說明（只放在詳細資訊，不當指令）。
    Error(String),
    /// 外掛執行出錯。
    Crashed(String),
    /// 用完計算量，或超過牆鐘保險。
    Timeout,
    OutOfMemory,
    /// 輸出的位置或大小不合理：照輸出不合規處理（`rule`）。
    Output {
        rule: &'static str,
        detail: String,
    },
    /// 斷路器已暫停這個外掛。
    Suspended,
    /// 外掛載不進來（`plugin.load_failed`／`plugin.api_mismatch` 由執行環境記下）。
    Unavailable,
}

impl Failure {
    /// `reason` 的值。
    pub fn reason(&self) -> &'static str {
        match self {
            Failure::Error(_) => "error",
            Failure::Crashed(_) => "crashed",
            Failure::Timeout => "timeout",
            Failure::OutOfMemory => "out_of_memory",
            Failure::Output { .. } => "invalid_output",
            Failure::Suspended => "suspended",
            Failure::Unavailable => "unavailable",
        }
    }

    fn detail(&self) -> String {
        match self {
            Failure::Error(s) | Failure::Crashed(s) => s.clone(),
            Failure::Output { detail, .. } => detail.clone(),
            Failure::Timeout => "the plugin ran out of its budget or time".into(),
            Failure::OutOfMemory => "the plugin needed more memory than allowed".into(),
            Failure::Suspended => "the plugin is suspended for this run".into(),
            Failure::Unavailable => "the plugin could not be loaded".into(),
        }
    }
}

/// 呼叫外掛：執行環境實作（第一次用到時才編譯，§2.1）。`plugin` 是外掛 id，`format` 是格式 id
/// （不含 `ext:<外掛 id>:`）。
pub trait Calls {
    fn sniff(&self, plugin: &str, format: &str, head: &[u8], ext: &str) -> Result<u16, Failure>;
    fn read(
        &self,
        plugin: &str,
        format: &str,
        data: &[u8],
        input: &str,
    ) -> Result<Vec<u8>, Failure>;
    fn write(&self, plugin: &str, format: &str, input: &str) -> Result<Vec<u8>, Failure>;
    /// 這次執行裡這個外掛第一次 sniff 失敗時回 true（`plugin.sniff_failed` 每個外掛只記一次）。
    fn first_sniff_failure(&self, plugin: &str) -> bool;
    /// 斷路器剛暫停這個外掛、還沒通知過時回 true（只回一次）。
    fn take_suspended(&self, plugin: &str) -> bool;
}

/// 外掛都不載入時的呼叫：一律「載不進來」。
pub struct NoCalls;

impl Calls for NoCalls {
    fn sniff(&self, _: &str, _: &str, _: &[u8], _: &str) -> Result<u16, Failure> {
        Err(Failure::Unavailable)
    }
    fn read(&self, _: &str, _: &str, _: &[u8], _: &str) -> Result<Vec<u8>, Failure> {
        Err(Failure::Unavailable)
    }
    fn write(&self, _: &str, _: &str, _: &str) -> Result<Vec<u8>, Failure> {
        Err(Failure::Unavailable)
    }
    fn first_sniff_failure(&self, _: &str) -> bool {
        false
    }
    fn take_suspended(&self, _: &str) -> bool {
        false
    }
}

/// 一種外掛格式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtFormat {
    /// `ext:<外掛 id>:<格式 id>`。
    pub id: String,
    /// 外掛 id。
    pub plugin: String,
    pub desc: FormatDesc,
}

/// 讀或寫的格式：內建或外掛。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Builtin(FormatId),
    /// FormatId（`ext:<外掛 id>:<格式 id>`）。
    Ext(String),
}

impl Found {
    /// 格式代號（CLI 的 `--from`／`--to`、Studio 的「指定格式」）：內建的代號，或 `ext:<外掛 id>:<格式 id>`。
    pub fn parse(v: &str) -> Option<Found> {
        let b = |f| Some(Found::Builtin(f));
        match v {
            "a2" => b(FormatId::A2),
            "simple" => b(FormatId::Simple),
            "spec" => b(FormatId::Spec),
            "dot" => b(FormatId::Dot),
            "srt" => b(FormatId::Srt),
            "vtt" => b(FormatId::Vtt),
            "ass" | "ssa" => b(FormatId::Ass),
            _ if v.starts_with("ext:") && crate::settings::schema::is_format(v) => {
                Some(Found::Ext(v.to_string()))
            }
            _ => None,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Found::Builtin(f) => f.as_str(),
            Found::Ext(s) => s,
        }
    }
}

/// 偵測結果（README §7.3；分數是千分比，內建格式的百分點乘 10）。
#[derive(Clone, Debug)]
pub struct Detected {
    /// 認不出時 None。
    pub format: Option<Found>,
    pub score: u32,
    /// 前三名與分數。
    pub candidates: Vec<(Found, u32)>,
    /// 全部格式與分數（分數高的在前；「以指定方式重新開啟 ▸ 指定格式」的清單，design/dialogs §3）。
    pub ranked: Vec<(Found, u32)>,
    pub encoding: Decision,
    /// 偵測的診斷（`format.unknown`、`format.plugin_required`）；編碼的在 `encoding.diagnostics`。
    pub diagnostics: Vec<Diagnostic>,
}

/// 可以用的外掛格式與呼叫外掛的方法。
pub struct Host<'a> {
    formats: Vec<ExtFormat>,
    calls: &'a dyn Calls,
    /// 這次執行的外掛事件（`plugin.sniff_failed`、`plugin.suspended`），由呼叫端取走顯示。
    notes: RefCell<Vec<Diagnostic>>,
}

impl<'a> Host<'a> {
    /// `descriptors` 是可以用的外掛（合格、沒停用；§2.1）。格式照 FormatId 排序（同分時的順序，README §7.3）。
    pub fn new<'d>(
        descriptors: impl IntoIterator<Item = &'d Descriptor>,
        calls: &'a dyn Calls,
    ) -> Host<'a> {
        let mut formats: Vec<ExtFormat> = descriptors
            .into_iter()
            .flat_map(|d| {
                d.formats.iter().map(move |f| ExtFormat {
                    id: d.format_id(f),
                    plugin: d.id.clone(),
                    desc: f.clone(),
                })
            })
            .collect();
        formats.sort_by(|a, b| a.id.cmp(&b.id));
        Host {
            formats,
            calls,
            notes: RefCell::new(Vec::new()),
        }
    }

    pub fn formats(&self) -> &[ExtFormat] {
        &self.formats
    }

    pub fn find(&self, id: &str) -> Option<&ExtFormat> {
        self.formats.iter().find(|f| f.id == id)
    }

    /// 取走這次累積的外掛事件。
    pub fn take_notes(&self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.notes.borrow_mut())
    }

    fn note_suspended(&self, plugin: &str) {
        if self.calls.take_suspended(plugin) {
            self.notes.borrow_mut().push(
                Diagnostic::new(
                    Severity::Warning,
                    "plugin.suspended",
                    format!("plugin `{plugin}` failed 3 times in a row; it is not used for the rest of this run"),
                )
                .arg("plugin", plugin),
            );
        }
    }

    // ---------------------------------------------------------------- 偵測

    /// 偵測（README §7）：內建格式的分數與每一種能讀的外掛格式的 sniff 一起比。
    /// 同分時內建優先；外掛之間照 FormatId（README §7.3）。外掛的 sniff 失敗算 0 分（§2.6）。
    pub fn detect(&self, bytes: &[u8], ext: &str, opts: Options) -> Detected {
        let d = sniff::detect_with(bytes, ext, opts);
        let ext = ext.to_ascii_lowercase();
        let head = &bytes[..bytes.len().min(SAMPLE_BYTES)];
        let mut all: Vec<(Found, u32)> = d
            .candidates
            .iter()
            .map(|(f, s)| (Found::Builtin(*f), s * 10))
            .collect();
        for f in self.formats.iter().filter(|f| f.desc.read) {
            let score = match self.calls.sniff(&f.plugin, &f.desc.id, head, &ext) {
                Ok(s) => u32::from(s),
                Err(e) => {
                    if !matches!(e, Failure::Unavailable | Failure::Suspended)
                        && self.calls.first_sniff_failure(&f.plugin)
                    {
                        self.notes.borrow_mut().push(
                            Diagnostic::new(
                                Severity::Info,
                                "plugin.sniff_failed",
                                format!(
                                    "plugin `{}` failed while detecting the format ({}); it scored 0",
                                    f.plugin,
                                    e.reason()
                                ),
                            )
                            .arg("plugin", f.plugin.as_str()),
                        );
                    }
                    self.note_suspended(&f.plugin);
                    0
                }
            };
            all.push((Found::Ext(f.id.clone()), score));
        }
        // 分數高的在前；同分照放進去的順序（內建在前，外掛照 FormatId；sort_by 是穩定排序）
        all.sort_by_key(|x| std::cmp::Reverse(x.1));
        let (best, best_score) = all[0].clone();
        let candidates: Vec<(Found, u32)> = all.iter().take(3).cloned().collect();
        let ranked = all;
        match best {
            Found::Ext(id) if best_score >= 500 => {
                // 外掛格式沒有編碼的規定：不套用內建格式的規定，重新決定一次
                let encoding = encoding::decide(bytes, opts);
                Detected {
                    format: Some(Found::Ext(id)),
                    score: best_score,
                    candidates,
                    ranked,
                    encoding,
                    diagnostics: Vec::new(),
                }
            }
            _ => {
                let mut diagnostics = d.diagnostics;
                if d.format.is_none() {
                    // 認不出：最高分改成連同外掛一起比的那一個
                    for x in &mut diagnostics {
                        if x.code == "format.unknown" {
                            *x = Diagnostic::new(
                                Severity::Error,
                                "format.unknown",
                                "could not recognize the lyrics format",
                            )
                            .arg("best", best.as_str())
                            .arg("score", i64::from(best_score / 10));
                        }
                    }
                }
                Detected {
                    format: d.format.map(Found::Builtin),
                    score: best_score,
                    candidates,
                    ranked,
                    encoding: d.encoding,
                    diagnostics,
                }
            }
        }
    }

    // ---------------------------------------------------------------- 讀

    /// 用外掛讀（§2.4）。`plugin_opts` 是這個格式的讀選項（[`resolve_options`] 補齊過）。
    pub fn read(
        &self,
        f: &ExtFormat,
        bytes: &[u8],
        opts: &ReadOptions,
        plugin_opts: &BTreeMap<String, OptValue>,
        file_name: Option<&str>,
    ) -> Result<ReadOutput, ReadError> {
        let size = bytes.len() as u64;
        let limit = opts.limits.file_bytes;
        if size > limit {
            return Err(read_error(
                "limit.file_size",
                &[("limit", int(limit)), ("actual", int(size))],
                format!("{size} bytes exceeds the limit of {limit} bytes"),
            ));
        }
        let mut decision = encoding::decide(
            bytes,
            Options {
                specified: opts.encoding,
                format_requires_utf8: false,
            },
        );
        let enc_diags = std::mem::take(&mut decision.diagnostics);
        let input = read_input(
            &decision,
            opts.lang.as_deref(),
            &opts.artist_separators,
            plugin_opts,
        );
        let json = self
            .calls
            .read(&f.plugin, &f.desc.id, bytes, &input)
            .map_err(|e| {
                self.note_suspended(&f.plugin);
                read_failure(f, &e)
            })?;
        let recorded: BTreeMap<String, String> = plugin_opts
            .iter()
            .map(|(k, v)| (k.clone(), opt_string(v)))
            .collect();
        let ctx = Context {
            format_id: &f.id,
            source_bytes: bytes,
            file_name,
            read_options: &recorded,
            limits: &opts.limits,
        };
        let accepted = accept_read_output(&json, &ctx).map_err(|r| match r {
            Rejection::Invalid { rule, detail } => read_error(
                "plugin.invalid_output",
                &[
                    ("plugin", ArgValue::Str(f.plugin.clone())),
                    ("rule", ArgValue::Str(rule.into())),
                ],
                format!(
                    "plugin `{}` returned an invalid document: {detail}",
                    f.plugin
                ),
            ),
            Rejection::Limit { code, limit } => read_error(
                code,
                &[("limit", int(limit))],
                format!("the plugin's document exceeds a limit ({code})"),
            ),
        })?;
        let mut doc = accepted.document;
        let mut diagnostics = Vec::new();
        // 外掛照用本程式的編碼決定時，編碼的診斷由本程式給、編碼的紀錄照本程式的決定（§2.4）
        if let Some(src) = doc.source.as_mut() {
            let follows_host = src
                .encoding
                .as_deref()
                .is_none_or(|l| encoding::parse_label(l) == Some(decision.encoding));
            if follows_host {
                src.encoding = Some(decision.label());
                src.encoding_confidence = decision.level.map(|l| l.value());
                if src.bom.is_none() {
                    src.bom = Some(decision.bom());
                }
                diagnostics.extend(enc_diags);
            }
        }
        diagnostics.extend(accepted.diagnostics);
        Ok(ReadOutput {
            document: doc,
            diagnostics,
            // 外掛沒有原檔行號：辨識照 IR 的順序
            origins: LineOrigins::default(),
        })
    }

    // ---------------------------------------------------------------- 寫

    /// 用外掛寫（§2.5）。`o` 是和格式無關的寫檔選項（`o.format` 不看）；`plugin_opts` 是這個格式的寫選項
    /// （[`resolve_options`] 補齊過）。`original` 只在文件讀進來之後沒有改過（包括沒有跑辨識）時給：
    /// 符合原檔位元組捷徑（ir-reference §9）就直接寫原檔。
    pub fn write(
        &self,
        f: &ExtFormat,
        doc: &Document,
        o: &WriteOptions,
        plugin_opts: &BTreeMap<String, OptValue>,
        limits: &crate::formats::read::Limits,
        original: Option<&[u8]>,
    ) -> Result<WriteOutput, WriteError> {
        let ext = f.desc.extensions.first().cloned().unwrap_or_default();
        // 原檔位元組捷徑
        if let (Some(bytes), Some(src)) = (original, &doc.source)
            && src.format == f.id
            && src.unedited
            && host_view(o) == host_view(&WriteOptions::from_source(doc, FormatId::A2))
            && resolve_options(&f.desc, Direction::Write, None, Some(&src.options), &[])
                .is_ok_and(|d| d == *plugin_opts)
        {
            return Ok(WriteOutput {
                files: vec![OutFile {
                    role: FileRole::Main,
                    ext,
                    suffix: None,
                    bytes: bytes.to_vec(),
                }],
                losses: Vec::new(),
                notices: Vec::new(),
            });
        }

        // 偏移：選了換算進時間，或這個格式沒有偏移標籤（§2.5）
        let bake = o.offset == OffsetOutput::Apply || !f.desc.offset_tag;
        let sent = if bake && doc.meta.offset.is_some() {
            bake_offset(doc)?
        } else {
            doc.clone()
        };

        let picks = selected_tracks(&sent, o);
        let pick_ids: Vec<u32> = picks.iter().map(|&i| sent.tracks[i].id.get()).collect();
        let input = write_input(&sent, o, bake, &pick_ids, f.desc.output, plugin_opts)
            .map_err(|e| write_error("write.plugin_failed", &f.plugin, "invalid_output", e))?;
        let json = self
            .calls
            .write(&f.plugin, &f.desc.id, &input)
            .map_err(|e| {
                self.note_suspended(&f.plugin);
                match &e {
                    Failure::Output { rule, detail } => {
                        let mut w = write_error(
                            "write.plugin_failed",
                            &f.plugin,
                            "invalid_output",
                            detail.clone(),
                        );
                        w.args.insert("rule".into(), ArgValue::Str((*rule).into()));
                        w
                    }
                    Failure::Unavailable => {
                        let mut w = write_error("plugin.load_failed", &f.plugin, "", e.detail());
                        w.args.remove("reason");
                        w
                    }
                    _ => write_error("write.plugin_failed", &f.plugin, e.reason(), e.detail()),
                }
            })?;
        let ctx = WriteContext {
            document: &sent,
            output: f.desc.output,
            separate_translation: o.translation == TranslationOutput::Separate,
            translation_tracks: &pick_ids,
            file_bytes: limits.file_bytes,
            max_positions: limits.unit_count,
        };
        let accepted = accept_write_output(&json, &ctx).map_err(|r| {
            let (rule, detail) = match r {
                Rejection::Invalid { rule, detail } => (rule, detail),
                Rejection::Limit { code, .. } => ("size", code.to_string()),
            };
            let mut w = write_error("write.plugin_failed", &f.plugin, "invalid_output", detail);
            w.args.insert("rule".into(), ArgValue::Str(rule.into()));
            w
        })?;
        let (files, plugin_losses, plugin_notices, rows) = match accepted {
            WriteAccepted::OutOfRange { positions } => {
                let positions: Vec<Location> = positions.iter().map(to_location).collect();
                return Err(WriteError {
                    code: "write.out_of_range".into(),
                    args: BTreeMap::from([("count".to_string(), int(positions.len()))]),
                    message: "some times are outside the range this format can write".into(),
                    positions,
                });
            }
            WriteAccepted::Written {
                files,
                losses,
                notices,
                lines,
            } => (files, losses, notices, lines),
        };

        // 檔案：文字由本程式編碼、加 BOM、換行（§2.5）；另存的翻譯檔照 lrc-family §7.5 命名
        let suffixes = separate_suffixes(&sent, &picks);
        let suffix_of = |t: u32| -> Option<String> {
            picks
                .iter()
                .position(|&i| sent.tracks[i].id.get() == t)
                .and_then(|k| suffixes.get(k).cloned())
        };
        let mut enc = Encoder::new(o.encoding);
        let mut unwritable = 0usize;
        let mut out_files = Vec::new();
        for (role, content) in files {
            let bytes = match content {
                Content::Text(t) => {
                    let (clean, n) = enc.sanitize(&t);
                    unwritable += n;
                    let text = match o.newline {
                        LineEnding::Lf => clean,
                        nl => clean.replace('\n', nl.as_str()),
                    };
                    enc.encode(&text, o.bom)
                }
                Content::Bytes(b) => b,
            };
            let (role, suffix) = match role {
                Role::Main => (FileRole::Main, None),
                Role::Translation(t) => match Id::new(t) {
                    Some(id) => (FileRole::Translation(id), suffix_of(t)),
                    None => continue,
                },
            };
            out_files.push(OutFile {
                role,
                ext: ext.clone(),
                suffix,
                bytes,
            });
        }
        // 主檔排第一個（呼叫端照這個順序寫）
        out_files.sort_by_key(|x| !matches!(x.role, FileRole::Main));

        let mut losses: Vec<Loss> = plugin_losses
            .into_iter()
            .map(|l| Loss {
                code: l.code,
                count: l.count,
                positions: l.positions.iter().map(to_location).collect(),
            })
            .collect();
        if unwritable > 0 {
            // 外掛的文字沒有 IR 位置：只算字數（寫不出的字換成 `?`，README §8.1）
            match losses.iter_mut().find(|l| l.code == "loss.encoding") {
                Some(l) => l.count += unwritable,
                None => losses.push(Loss {
                    code: "loss.encoding".into(),
                    count: unwritable,
                    positions: Vec::new(),
                }),
            }
            losses.sort_by(|a, b| a.code.cmp(&b.code));
        }
        let mut notices: Vec<Diagnostic> = plugin_notices
            .into_iter()
            .map(|n| {
                if n.args.contains_key("file") {
                    n
                } else {
                    n.arg("file", 0i64)
                }
            })
            .collect();
        // 模擬讀回（README §8.4）：外掛給了每一行寫出的來源才做；沒給時照實說沒有核對
        let needs_readback = f.desc.read
            && ((o.reading.dual() && has_readings(&sent))
                || (o.translation == TranslationOutput::Inline && !picks.is_empty()));
        if needs_readback {
            match (&rows, out_files.first()) {
                (Some(rows), Some(main)) => {
                    let check = Readback {
                        f,
                        doc: &sent,
                        o,
                        plugin_opts,
                        limits,
                        bytes: &main.bytes,
                        rows,
                    };
                    self.plugin_readback(&check, &mut losses, &mut notices);
                }
                _ => notices.push(
                    Diagnostic::new(
                        Severity::Info,
                        "export.readback_unchecked",
                        "how this file splits into tracks when read back was not checked",
                    )
                    .arg("stage", "incomplete"),
                ),
            }
        }
        let mut out = WriteOutput {
            files: out_files,
            losses,
            notices,
        };
        // 寫出後的偵測（README §8.5）：所有格式都打分，外掛格式也一樣
        self.reopen(&mut out, &Found::Ext(f.id.clone()), o.encoding, true);
        Ok(out)
    }

    /// 外掛格式的模擬讀回（README §8.4）：外掛的 `lines` 排成每個實體行的
    /// 位置鍵，用外掛的 read 讀回（同名的讀選項照寫出的解讀），讀回來的主軌歌詞行照順序對到 `lines`
    /// （第 1 句對最小的行號……）。句數不同時不猜，提示沒有核對（`stage`＝`unmatched`）；外掛讀不回來時
    /// `stage`＝`incomplete`。辨識找出的會失去和外掛列的同一類、同一個位置只算一次。
    fn plugin_readback(
        &self,
        c: &Readback<'_>,
        losses: &mut Vec<Loss>,
        notices: &mut Vec<Diagnostic>,
    ) {
        let doc = c.doc;
        // IR 行 → （軌的位置, 行的位置）
        let mut at: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
        for (ti, t) in doc.tracks.iter().enumerate() {
            for (li, l) in t.lines.iter().enumerate() {
                at.insert(l.id.get(), (ti, li));
            }
        }
        // 實體行 → 位置鍵；沒列的行（檔頭、空行）是 (0, 0, 0, 0)，不比
        let n = c.rows.last().map_or(0, |r| r.row as usize);
        let mut keys: Vec<PosKey> = vec![(0, 0, 0, 0); n];
        for r in c.rows {
            if let (Some(&(ti, li)), Some(slot)) =
                (at.get(&r.line), keys.get_mut(r.row as usize - 1))
            {
                *slot = (ti + 1, li + 1, 0, usize::from(r.role == RowRole::Reading));
            }
        }
        // 外掛已經列的、辨識也會列的那幾類：先放進去，同一個位置不重複
        const SIM_CODES: [&str; 5] = [
            "loss.track",
            "loss.reading",
            "loss.reading_span",
            "loss.reading_time",
            "loss.reading_unaligned",
        ];
        let mut sim_losses = Losses::default();
        for l in losses.iter() {
            let Some(code) = SIM_CODES.iter().find(|c| **c == l.code) else {
                continue;
            };
            for p in &l.positions {
                sim_losses.add(code, pos_key(doc, p), p.clone());
            }
        }
        let mut ropts =
            resolve_options(&c.f.desc, Direction::Read, None, None, &[]).unwrap_or_default();
        for (k, v) in c.plugin_opts {
            if let Some(slot) = ropts.get_mut(k) {
                *slot = v.clone();
            }
        }
        let read_opts = ReadOptions {
            encoding: Some((c.o.encoding, Method::Specified)),
            limits: *c.limits,
            ..ReadOptions::default()
        };
        let read = || {
            let mut back = self
                .read(c.f, c.bytes, &read_opts, &ropts, None)
                .map_err(|_| "incomplete")?;
            let ids: Vec<Id> = back
                .document
                .main_track()
                .map(|t| {
                    t.lines
                        .iter()
                        .filter(|l| l.kind == LineKind::Lyric)
                        .map(|l| l.id)
                        .collect()
                })
                .unwrap_or_default();
            if ids.len() != c.rows.len() {
                return Err("unmatched");
            }
            back.origins.order = ids
                .into_iter()
                .zip(c.rows)
                .map(|(id, r)| (id, (r.row, 0)))
                .collect();
            Ok(back)
        };
        // 寫出的就是 doc 的時間（偏移已換算；外掛自己的捨入由外掛列 loss.rounding）
        let conv = |m: Ms| m.get();
        Sim {
            doc,
            losses: &mut sim_losses,
            notices,
        }
        .readback_with(&Layout::Lines(keys), &conv, false, read);
        // 這幾類換成合併後的結果（外掛的位置都在裡面）
        losses.retain(|l| !SIM_CODES.contains(&l.code.as_str()));
        losses.extend(sim_losses.finish());
        losses.sort_by(|a, b| a.code.cmp(&b.code));
    }

    /// 寫內建格式（`write_as`），再用連同外掛的完整偵測重做寫出後的格式檢查（README §8.5）。
    pub fn write_builtin(
        &self,
        doc: &Document,
        opts: &WriteOptions,
        original: Option<&[u8]>,
    ) -> Option<Result<WriteOutput, WriteError>> {
        let r = write_as(doc, opts, original)?;
        Some(r.map(|mut out| {
            let shortcut =
                original.is_some_and(|b| out.files.len() == 1 && out.files[0].bytes == b);
            if !shortcut && self.formats.iter().any(|f| f.desc.read) {
                out.notices.retain(|n| {
                    n.code != "export.reopen_unknown" && n.code != "export.reopen_other_format"
                });
                self.reopen(&mut out, &Found::Builtin(opts.format), opts.encoding, false);
            }
            out
        }))
    }

    /// 寫出後的偵測。`with_encoding`：也做編碼的檢查（內建格式的 writer 已經做過）。
    fn reopen(
        &self,
        out: &mut WriteOutput,
        written: &Found,
        encoding: &'static encoding_rs::Encoding,
        with_encoding: bool,
    ) {
        let mut notices = Vec::new();
        for (i, f) in out.files.iter().enumerate() {
            let file = i64::try_from(i).unwrap_or(i64::MAX);
            let specified = Some((encoding, Method::Specified));
            let det = self.detect(
                &f.bytes,
                &f.ext,
                Options {
                    specified,
                    format_requires_utf8: false,
                },
            );
            match det.format {
                None => notices.push(
                    Diagnostic::new(
                        Severity::Info,
                        "export.reopen_unknown",
                        "this output file will not be recognized when reopened; the format must be specified",
                    )
                    .arg("file", file),
                ),
                Some(found) if found != *written => {
                    let opts = ReadOptions {
                        encoding: specified,
                        ..ReadOptions::default()
                    };
                    // 讀不出來的那一邊沒辦法比：不提示
                    if let (Some(a), Some(b)) = (
                        self.read_found(written, &f.bytes, &opts),
                        self.read_found(&found, &f.bytes, &opts),
                    ) && !compare(&a, &b, &CompareOptions::default()).is_empty()
                    {
                        notices.push(
                            Diagnostic::new(
                                Severity::Info,
                                "export.reopen_other_format",
                                "this output file will be recognized as another format when reopened, with different content",
                            )
                            .arg("file", file)
                            .arg("format", found.as_str()),
                        );
                    }
                }
                Some(_) => {}
            }
            if with_encoding
                && let Some(n) = reopen::check_encoding(&f.bytes, false, encoding, file)
            {
                notices.push(n);
            }
        }
        out.notices.extend(notices);
    }

    /// 照指定的格式讀（寫出後的偵測用；外掛用預設的讀選項）。讀不出來時 None。
    fn read_found(&self, f: &Found, bytes: &[u8], opts: &ReadOptions) -> Option<Document> {
        match f {
            Found::Builtin(b) => read_as(*b, bytes, opts)?.ok().map(|r| r.document),
            Found::Ext(id) => {
                let ef = self.find(id)?;
                let defaults = resolve_options(&ef.desc, Direction::Read, None, None, &[]).ok()?;
                self.read(ef, bytes, opts, &defaults, None)
                    .ok()
                    .map(|r| r.document)
            }
        }
    }
}

// -------------------------------------------------------------------- 選項

/// 補齊外掛選項（§2.2、§2.5）：描述檔的預設 ＜ 設定（`[plugins.options."<FormatId>"]`）＜
/// 讀入時記下的同名讀選項（只有寫，`plugin.<鍵>`）＜ 這次給的（CLI 的 `--plugin-option`）。
/// `configured` 的鍵是 `read.<鍵>`／`write.<鍵>`；`given` 是（鍵, 文字）。不認得的鍵與不合的值回錯誤。
pub fn resolve_options(
    desc: &FormatDesc,
    dir: Direction,
    configured: Option<&BTreeMap<String, Value>>,
    recorded: Option<&Attrs>,
    given: &[(String, String)],
) -> Result<BTreeMap<String, OptValue>, String> {
    let prefix = match dir {
        Direction::Read => "read.",
        Direction::Write => "write.",
    };
    let declared: Vec<_> = desc.options.iter().filter(|o| o.direction == dir).collect();
    let find = |key: &str| declared.iter().find(|o| o.key == key);
    let mut out = BTreeMap::new();
    for o in &declared {
        let v = match &o.kind {
            OptionType::Bool { default } => OptValue::Bool(*default),
            OptionType::Int { default, .. } => OptValue::Int(*default),
            OptionType::Enum { default, .. } => OptValue::Str(default.clone()),
        };
        out.insert(o.key.clone(), v);
    }
    for (k, v) in configured.into_iter().flatten() {
        let Some(key) = k.strip_prefix(prefix) else {
            continue;
        };
        let o = find(key).ok_or_else(|| format!("`{k}` is not an option of this format"))?;
        let text = match v {
            Value::Bool(b) => b.to_string(),
            Value::Int(n) => n.to_string(),
            Value::Str(s) => s.clone(),
            _ => return Err(format!("`{k}` has a value of the wrong type")),
        };
        out.insert(
            key.to_string(),
            parse_value(&o.kind, &text).map_err(|e| format!("`{k}`: {e}"))?,
        );
    }
    if dir == Direction::Write
        && let Some(attrs) = recorded
    {
        for o in &declared {
            let same_read = desc
                .options
                .iter()
                .any(|r| r.direction == Direction::Read && r.key == o.key);
            if let (true, Some(text)) = (same_read, attrs.get(&format!("plugin.{}", o.key)))
                && let Ok(v) = parse_value(&o.kind, text)
            {
                out.insert(o.key.clone(), v);
            }
        }
    }
    for (key, text) in given {
        let o =
            find(key).ok_or_else(|| format!("`{prefix}{key}` is not an option of this format"))?;
        out.insert(
            key.clone(),
            parse_value(&o.kind, text).map_err(|e| format!("`{prefix}{key}`: {e}"))?,
        );
    }
    Ok(out)
}

/// 一個外掛選項在畫面上的樣子（extension-and-abi §2.2）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionView {
    pub key: String,
    /// 描述檔寫的標籤：照介面語言，沒有時用英文、再沒有用鍵
    pub label: String,
    pub kind: OptionType,
    /// 現在的值（文字；勾選是 `true`／`false`）
    pub value: String,
}

/// 一種外掛格式的讀選項或寫選項，照描述檔的順序。值照 [`resolve_options`]；設定裡的值不合時照描述檔的預設。
#[must_use]
pub fn option_views(
    desc: &FormatDesc,
    dir: Direction,
    configured: Option<&BTreeMap<String, Value>>,
    recorded: Option<&Attrs>,
    lang: &str,
) -> Vec<OptionView> {
    let values = resolve_options(desc, dir, configured, recorded, &[])
        .or_else(|_| resolve_options(desc, dir, None, recorded, &[]))
        .unwrap_or_default();
    desc.options
        .iter()
        .filter(|o| o.direction == dir)
        .map(|o| OptionView {
            key: o.key.clone(),
            label: o
                .label
                .get(lang)
                .or_else(|| o.label.get("en"))
                .unwrap_or(&o.key)
                .clone(),
            kind: o.kind.clone(),
            value: values.get(&o.key).map(opt_string).unwrap_or_default(),
        })
        .collect()
}

fn parse_value(kind: &OptionType, text: &str) -> Result<OptValue, String> {
    match kind {
        OptionType::Bool { .. } => match text {
            "true" => Ok(OptValue::Bool(true)),
            "false" => Ok(OptValue::Bool(false)),
            _ => Err("must be true or false".into()),
        },
        OptionType::Int { min, max, .. } => match text.parse::<i64>() {
            Ok(n) if (*min..=*max).contains(&n) => Ok(OptValue::Int(n)),
            _ => Err(format!("must be an integer from {min} to {max}")),
        },
        OptionType::Enum { values, .. } => {
            if values.iter().any(|v| v == text) {
                Ok(OptValue::Str(text.to_string()))
            } else {
                Err(format!("must be one of {}", values.join(", ")))
            }
        }
    }
}

fn opt_string(v: &OptValue) -> String {
    match v {
        OptValue::Bool(b) => b.to_string(),
        OptValue::Int(n) => n.to_string(),
        OptValue::Str(s) => s.clone(),
    }
}

// -------------------------------------------------------------------- 寫的輔助

/// 和格式無關、會交給外掛的寫檔選項（§2.5 的 `host`）與編碼、BOM、換行：比較原檔位元組捷徑用。
#[allow(clippy::type_complexity)]
fn host_view(
    o: &WriteOptions,
) -> (
    ReadingOutput,
    bool,
    bool,
    TranslationOutput,
    SimultaneousOutput,
    PrefixOutput,
    bool,
    OffsetOutput,
    i64,
    &'static encoding_rs::Encoding,
    bool,
    LineEnding,
) {
    (
        o.reading,
        o.reading_bracket,
        // 不輸出雙行時摺不摺沒有作用：不比（設定的預設不摺、內建的預設摺）
        o.dual_fold && o.reading.dual(),
        o.translation,
        o.simultaneous,
        o.prefix,
        o.emphasis_bold,
        o.offset,
        o.last_word_cap_ms,
        o.encoding,
        o.bom,
        o.newline,
    )
}

/// 偏移換算進時間（§2.5）：每一個時間欄位加上偏移；出現負值時 `write.negative_time`，不呼叫外掛。
fn bake_offset(doc: &Document) -> Result<Document, WriteError> {
    let mut d = doc.clone();
    let off = d.meta.offset.take().map_or(0, |o| i64::from(o.ms.get()));
    let mut bad = Vec::new();
    crate::time::for_each_time(&mut d, |m, at| {
        if let Some(v) = m {
            let t = i64::from(v.get()) + off;
            if t < 0 {
                bad.push(at);
            } else {
                *m = Ms::new(u32::try_from(t).unwrap_or(Ms::MAX).min(Ms::MAX));
            }
        }
    });
    if bad.is_empty() {
        Ok(d)
    } else {
        Err(WriteError {
            code: "write.negative_time".into(),
            args: BTreeMap::from([("count".to_string(), int(bad.len()))]),
            positions: bad,
            message: "some times become negative after applying the offset".into(),
        })
    }
}

/// 組 `write_input`（ir.schema.json 的 `write_input`）。
fn write_input(
    doc: &Document,
    o: &WriteOptions,
    baked: bool,
    tracks: &[u32],
    output: OutputKind,
    plugin: &BTreeMap<String, OptValue>,
) -> Result<String, String> {
    let mut host = Map::new();
    let s = |v: &str| Json::String(v.to_string());
    host.insert(
        "reading_output".into(),
        s(match o.reading {
            ReadingOutput::Ruby => "ruby",
            ReadingOutput::DualLine => "dual_line",
            ReadingOutput::Both => "both",
            ReadingOutput::None => "none",
        }),
    );
    host.insert("reading_bracket".into(), Json::Bool(o.reading_bracket));
    host.insert("dual_fold".into(), Json::Bool(o.dual_fold));
    host.insert(
        "translation".into(),
        s(match o.translation {
            TranslationOutput::Inline => "inline",
            TranslationOutput::Separate => "separate",
            TranslationOutput::None => "none",
        }),
    );
    if !tracks.is_empty() {
        host.insert("translation_tracks".into(), json!(tracks));
    }
    host.insert(
        "simultaneous".into(),
        s(match o.simultaneous {
            SimultaneousOutput::Insert => "insert",
            SimultaneousOutput::None => "none",
        }),
    );
    host.insert(
        "singer_prefix".into(),
        s(match o.prefix {
            PrefixOutput::Keep => "keep",
            PrefixOutput::Rebuild => "rebuild",
            PrefixOutput::None => "none",
        }),
    );
    host.insert("emphasis_bold".into(), Json::Bool(o.emphasis_bold));
    host.insert(
        "offset".into(),
        s(if baked || o.offset == OffsetOutput::Apply {
            "apply"
        } else {
            "keep_tag"
        }),
    );
    host.insert("last_word_cap_ms".into(), json!(o.last_word_cap_ms));
    if output == OutputKind::Bytes {
        host.insert("encoding".into(), s(&encoding::label(o.encoding)));
        host.insert("bom".into(), Json::Bool(o.bom));
        host.insert(
            "newline".into(),
            s(match o.newline {
                LineEnding::Lf => "lf",
                LineEnding::Crlf => "crlf",
                LineEnding::Cr => "cr",
            }),
        );
    }
    let document = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    let plugin: Map<String, Json> = plugin
        .iter()
        .map(|(k, v)| {
            let v = match v {
                OptValue::Bool(b) => Json::Bool(*b),
                OptValue::Int(n) => json!(n),
                OptValue::Str(t) => Json::String(t.clone()),
            };
            (k.clone(), v)
        })
        .collect();
    Ok(json!({ "document": document, "host": host, "plugin": plugin }).to_string())
}

fn has_readings(doc: &Document) -> bool {
    doc.tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .any(|l| l.reading_unaligned.is_some() || l.words.iter().any(|w| !w.readings.is_empty()))
}

/// 外掛格式模擬讀回要用的東西（[`Host::plugin_readback`]）。
struct Readback<'a> {
    f: &'a ExtFormat,
    doc: &'a Document,
    o: &'a WriteOptions,
    plugin_opts: &'a BTreeMap<String, OptValue>,
    limits: &'a crate::formats::read::Limits,
    /// 編碼後的主檔。
    bytes: &'a [u8],
    rows: &'a [RowSource],
}

/// IR 位置 → 模擬讀回的位置鍵（軌、行、單位的順序，從 1 起；tags 的索引）。
fn pos_key(doc: &Document, p: &Location) -> PosKey {
    if let Some(i) = p.tag {
        return (0, 0, 0, i as usize + 1);
    }
    for (ti, t) in doc.tracks.iter().enumerate() {
        if p.track.is_some_and(|id| id != t.id) {
            continue;
        }
        if let Some((li, l)) = t
            .lines
            .iter()
            .enumerate()
            .find(|(_, l)| Some(l.id) == p.line)
        {
            let wi = p
                .word
                .and_then(|w| l.words.iter().position(|x| x.id == w))
                .map_or(0, |i| i + 1);
            return (ti + 1, li + 1, wi, 0);
        }
    }
    (0, 0, 0, 0)
}

fn to_location(p: &IrLocation) -> Location {
    Location {
        track: p.track.and_then(Id::new),
        line: p.line.and_then(Id::new),
        word: p.word.and_then(Id::new),
        reading: p.reading,
        segment: p.segment,
        tag: p.tag,
        ..Location::default()
    }
}

fn int(n: impl TryInto<i64>) -> ArgValue {
    ArgValue::Int(n.try_into().unwrap_or(i64::MAX))
}

fn read_error(code: &str, args: &[(&str, ArgValue)], message: String) -> ReadError {
    ReadError {
        code: code.to_string(),
        args: args
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
        at: None,
        message,
    }
}

fn read_failure(f: &ExtFormat, e: &Failure) -> ReadError {
    let plugin = ArgValue::Str(f.plugin.clone());
    match e {
        Failure::Output { rule, detail } => read_error(
            "plugin.invalid_output",
            &[("plugin", plugin), ("rule", ArgValue::Str((*rule).into()))],
            format!("plugin `{}` returned an invalid output: {detail}", f.plugin),
        ),
        Failure::Unavailable => read_error(
            "plugin.load_failed",
            &[("plugin", plugin)],
            format!("plugin `{}` could not be loaded", f.plugin),
        ),
        _ => read_error(
            "plugin.read_failed",
            &[
                ("plugin", plugin),
                ("reason", ArgValue::Str(e.reason().into())),
            ],
            format!("plugin `{}` failed to read: {}", f.plugin, e.detail()),
        ),
    }
}

fn write_error(code: &str, plugin: &str, reason: &str, detail: String) -> WriteError {
    WriteError {
        code: code.to_string(),
        args: BTreeMap::from([
            ("plugin".to_string(), ArgValue::Str(plugin.to_string())),
            ("reason".to_string(), ArgValue::Str(reason.to_string())),
        ]),
        positions: Vec::new(),
        message: format!("plugin `{plugin}` failed to write: {detail}"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 寫出與讀回都照給好的 JSON 回答的外掛（模擬讀回的測試用）。
    struct Canned {
        write: String,
        read: String,
    }

    impl Calls for Canned {
        fn sniff(&self, _: &str, _: &str, _: &[u8], _: &str) -> Result<u16, Failure> {
            Ok(0)
        }
        fn read(&self, _: &str, _: &str, _: &[u8], _: &str) -> Result<Vec<u8>, Failure> {
            Ok(self.read.clone().into_bytes())
        }
        fn write(&self, _: &str, _: &str, _: &str) -> Result<Vec<u8>, Failure> {
            Ok(self.write.clone().into_bytes())
        }
        fn first_sniff_failure(&self, _: &str) -> bool {
            false
        }
        fn take_suspended(&self, _: &str) -> bool {
            false
        }
    }

    const DESC: &str = r#"descriptor_version = 1
id = "demo"
name = "Demo"
version = "0.1.0"
api_version = 1
license = "MIT-0"
module = "demo.wasm"

[[formats]]
id = "one"
name = "One"
extensions = ["one"]
read = true
write = true
roundtrip = "lossy"
"#;

    /// 合成樣本 tests/fixtures/recognize/simple/001：主軌四行，前三行各配一行翻譯（同一個開始）。
    const LINES: [(u32, &str); 7] = [
        (1000, "海を見る"),
        (1000, "看見大海"),
        (4000, "山に登る"),
        (4000, "攀登高山"),
        (7000, "空が青い"),
        (7000, "天空很藍"),
        (10000, "風が吹く"),
    ];

    fn doc() -> Document {
        let lrc: String = LINES
            .iter()
            .map(|(t, x)| format!("[00:{:02}.00]{x}\n", t / 1000))
            .collect();
        let r = read_as(FormatId::Simple, lrc.as_bytes(), &ReadOptions::default())
            .unwrap()
            .unwrap();
        let mut d = r.document;
        let rec = crate::recognize::Options {
            split: true,
            ..crate::recognize::Options::default()
        };
        crate::recognize::run(&mut d, &r.origins, &rec);
        assert_eq!(d.tracks.len(), 2, "前提：辨識分出翻譯軌");
        d
    }

    /// 讀回來的文件：主軌的歌詞行，每一行（開始, 文字）。
    fn read_json(lines: &[(u32, &str)]) -> String {
        let mut id = 2u32;
        let mut v = Vec::new();
        for (start, text) in lines {
            v.push(format!(
                r#"{{"id":{},"start":{start},"words":[{{"id":{},"text":"{text}"}}]}}"#,
                id,
                id + 1
            ));
            id += 2;
        }
        format!(
            r#"{{"document":{{"ir_version":1,"meta":{{}},"tracks":[{{"id":1,"role":"main","lines":[{}]}}],"next_id":{id}}}}}"#,
            v.join(",")
        )
    }

    fn write_with(d: &Document, write: String, read: String) -> WriteOutput {
        let desc = super::super::descriptor::parse(DESC.as_bytes(), "demo").unwrap();
        let calls = Canned { write, read };
        let host = Host::new([&desc], &calls);
        let f = host.find("ext:demo:one").unwrap().clone();
        let opts = resolve_options(&f.desc, Direction::Write, None, None, &[]).unwrap();
        let o = WriteOptions::new(FormatId::A2);
        host.write(
            &f,
            d,
            &o,
            &opts,
            &crate::formats::read::Limits::default(),
            None,
        )
        .unwrap()
    }

    fn stage(out: &WriteOutput) -> Option<String> {
        out.notices
            .iter()
            .find(|n| n.code == "export.readback_unchecked")
            .map(|n| match n.args.get("stage") {
                Some(ArgValue::Str(s)) => s.clone(),
                other => format!("{other:?}"),
            })
    }

    fn track_losses(out: &WriteOutput) -> usize {
        out.losses
            .iter()
            .find(|l| l.code == "loss.track")
            .map_or(0, |l| l.count)
    }

    #[test]
    fn plugin_readback_matches_rows_in_order() {
        let d = doc();
        // 寫出的順序：主、譯、主、譯、主、譯、主
        let order = [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2), (0, 3)];
        let rows: Vec<String> = order
            .iter()
            .enumerate()
            .map(|(i, &(t, l))| {
                let role = if t == 0 { "main" } else { "translation" };
                format!(
                    r#"{{"row":{},"line":{},"role":"{role}"}}"#,
                    i + 1,
                    d.tracks[t].lines[l].id.get()
                )
            })
            .collect();
        // JSON 字串裡的換行（跳脫過的 `\n`）
        let text = r"a\n".repeat(order.len());
        let written = format!(
            r#"{{"files":[{{"role":"main","text":"{text}"}}],"lines":[{}]}}"#,
            rows.join(",")
        );
        // 讀回來和寫出前一樣：自動分軌把翻譯分回翻譯軌、配對也對 → 沒有失去、有核對
        let out = write_with(&d, written.clone(), read_json(&LINES));
        assert_eq!(stage(&out), None, "{:?}", out.notices);
        assert_eq!(track_losses(&out), 0, "{:?}", out.losses);
        // 最後一組翻譯的開始不同：剩兩組不夠自動分軌，三行翻譯都留在主軌、回不到原本的軌 → loss.track
        let mut moved = LINES;
        moved[5].0 = 8000;
        let out = write_with(&d, written.clone(), read_json(&moved));
        assert_eq!(stage(&out), None, "{:?}", out.notices);
        assert_eq!(track_losses(&out), 3, "{:?}", out.losses);
        // 句數不同：不猜，提示沒有核對
        let out = write_with(&d, written, read_json(&LINES[..6]));
        assert_eq!(stage(&out).as_deref(), Some("unmatched"));
        assert_eq!(track_losses(&out), 0);
        // 外掛沒給 lines：照舊提示沒有核對
        let plain = format!(r#"{{"files":[{{"role":"main","text":"{text}"}}]}}"#);
        let out = write_with(&d, plain, read_json(&LINES));
        assert_eq!(stage(&out).as_deref(), Some("incomplete"));
    }
}
