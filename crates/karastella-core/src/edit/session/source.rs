//! 原始碼模式（spec/source-mode.md；暫定 PV-140）。
//!
//! - **原始碼**＝照目前的文件寫出目前的匯出格式（和快速匯出同一套寫法；沒改過的檔照原樣），一律 UTF-8、LF、不加 BOM。
//! - **讀回**＝照同一種格式、目前的辨識設定把改過的文字讀成新的文件（和開檔同一個流程），比對後先給試算（行數、
//!   改了幾行、時間標籤的數量、讀的時候的診斷、這個格式放不下的東西），套用時整份換上，一個復原步驟。
//! - **識別碼**：新文件的識別碼全部往上挪（不和目前的撞），文字與時間都相同的行（每條軌照順序找最長共同子序列）
//!   沿用原本的行、單位識別碼；同名的演唱者沿用原本的識別碼與讀音、顏色；同種類同順序的軌沿用原本的軌識別碼。
//! - 原檔的來源資訊（編碼、換行、格式）留目前的，存檔與匯出照原本的寫法。辨識結果的還原在換上之後不能用
//!   （原本的辨識結果對不上新的文件）。

use std::collections::BTreeMap;

use super::Session;
use crate::diag::{Diagnostic, Severity};
use crate::edit::history::{Step, StepLabel};
use crate::edit::open::{OpenFailure, OpenRequest, open_lyrics};
use crate::formats::FormatId;
use crate::formats::write::LineEnding;
use crate::ir::{Document, Id, Line, LineKind, Track};
use crate::plugins::host::{Found, Host};
use crate::settings::Settings;

use super::export::ExportChoice;

/// 原始碼（給畫面顯示與編輯）。
#[derive(Clone, Debug)]
pub struct SourceText {
    pub text: String,
    /// 這個格式放不下的東西：（`loss.*` 代碼, 處數）
    pub losses: Vec<(String, usize)>,
}

/// 讀回的試算。
#[derive(Clone, Debug)]
pub struct SourcePlan {
    pub revision: u64,
    /// 行數（全部軌、不含原樣行）：目前、讀回之後
    pub lines_before: usize,
    pub lines_after: usize,
    /// 讀回之後和目前不同的行（沒配上的行）
    pub changed: usize,
    /// 時間標籤的數量（行頭、單位的開始與結束、行尾、讀音的段）：目前、讀回之後
    pub times_before: usize,
    pub times_after: usize,
    /// 讀檔的診斷（照嚴重度：錯誤、警告的數目另外給）
    pub diagnostics: Vec<Diagnostic>,
    pub errors: usize,
    pub warnings: usize,
    doc: Document,
}

/// 做不了的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRefusal {
    ReadOnly,
    /// 寫不出原始碼（寫出錯誤的代碼）
    Write(String),
    /// 讀不回來（讀檔錯誤或認不出格式的代碼）
    Read(String),
    /// 文字和原始碼一樣
    Unchanged,
    Stale,
}

impl Session {
    /// 原始碼：目前的匯出格式、UTF-8、LF、不加 BOM。
    pub fn source_text(
        &self,
        host: &Host,
        settings: &Settings,
    ) -> Result<SourceText, SourceRefusal> {
        let to = self.export_format();
        let choice = ExportChoice {
            offset: None,
            encoding: Some(encoding_rs::UTF_8),
            bom: Some(false),
            newline: Some(LineEnding::Lf),
            stake_tags: false,
            ..ExportChoice::default()
        };
        let (out, _) = self
            .export(host, settings, &to, &choice)
            .map_err(|e| SourceRefusal::Write(e.code))?;
        let bytes = out
            .files
            .first()
            .map(|f| f.bytes.clone())
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let losses = out
            .losses
            .iter()
            .map(|l| (l.code.clone(), l.count))
            .collect();
        Ok(SourceText { text, losses })
    }

    /// 讀回的試算：照同一種格式、目前的辨識設定讀 `text`。`original` 是進入原始碼模式時的原始碼（一樣時不必讀回）。
    pub fn source_plan(
        &mut self,
        host: &Host,
        settings: &Settings,
        original: &str,
        text: &str,
    ) -> Result<SourcePlan, SourceRefusal> {
        self.source_pending = None;
        if self.read_only().is_some() {
            return Err(SourceRefusal::ReadOnly);
        }
        if text == original {
            return Err(SourceRefusal::Unchanged);
        }
        let (mut doc, diagnostics) = read_source(host, settings, &self.export_format(), text)?;
        let changed = keep_ids(&self.doc, &mut doc);
        doc.source.clone_from(&self.doc.source);
        if let Some(s) = doc.source.as_mut() {
            s.unedited = false;
        }
        let errors = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        let warnings = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count();
        let plan = SourcePlan {
            revision: self.revision,
            lines_before: count_lines(&self.doc),
            lines_after: count_lines(&doc),
            changed,
            times_before: count_times(&self.doc),
            times_after: count_times(&doc),
            diagnostics,
            errors,
            warnings,
            doc,
        };
        self.source_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用讀回：整份換上，一個復原步驟。
    pub fn source_commit(&mut self, revision: u64) -> Result<super::ChangeSet, SourceRefusal> {
        let plan = self.source_pending.take().ok_or(SourceRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(SourceRefusal::Stale);
        }
        let before_tracks = self.doc.tracks.clone();
        let before_meta = self.doc.meta.clone();
        let before_singers = self.doc.singers.clone();
        let next = plan.doc.next_id.max(self.doc.next_id);
        let new = plan.doc;
        self.doc.tracks = new.tracks;
        self.doc.meta = new.meta;
        self.doc.singers = new.singers;
        self.doc.next_id = next;
        // 原本的辨識結果對不上新的文件：還原不能用
        self.recognized = None;
        self.clear_segments();
        let sel = self.selection_after_revert();
        self.history.push(Step {
            label: StepLabel {
                kind: "source_apply",
                at: None,
                value: None,
                count: plan.changed,
            },
            patches: Vec::new(),
            meta: (before_meta != self.doc.meta)
                .then(|| Box::new((before_meta, self.doc.meta.clone()))),
            singers: (before_singers != self.doc.singers)
                .then(|| Box::new((before_singers, self.doc.singers.clone()))),
            tracks: Some(Box::new((before_tracks, self.doc.tracks.clone()))),
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: sel,
        });
        self.selection = sel;
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), true))
    }

    /// 打字時的即時檢查：照同一種格式讀一次，回傳診斷（讀不回來時是那一個錯誤）。不改任何東西。
    pub fn source_check(&self, host: &Host, settings: &Settings, text: &str) -> Vec<Diagnostic> {
        match read_source(host, settings, &self.export_format(), text) {
            Ok((_, d)) => d,
            Err(SourceRefusal::Read(code)) => vec![Diagnostic::new(
                Severity::Error,
                &code,
                "the source cannot be read back",
            )],
            Err(_) => Vec::new(),
        }
    }
}

/// 照格式讀文字（和開檔同一個流程：讀檔＋辨識）。
fn read_source(
    host: &Host,
    settings: &Settings,
    format: &Found,
    text: &str,
) -> Result<(Document, Vec<Diagnostic>), SourceRefusal> {
    let ext = match format {
        Found::Builtin(FormatId::Srt) => "srt",
        Found::Builtin(FormatId::Vtt) => "vtt",
        Found::Builtin(FormatId::Ass) => "ass",
        Found::Builtin(_) => "lrc",
        Found::Ext(_) => "txt",
    };
    let req = OpenRequest {
        bytes: text.as_bytes().to_vec(),
        ext: ext.into(),
        format: Some(format.clone()),
        encoding: Some(encoding_rs::UTF_8),
        ..OpenRequest::default()
    };
    match open_lyrics(host, settings, &req) {
        Ok(o) => Ok((o.read.document, o.read.diagnostics)),
        Err(OpenFailure::Read(e)) => Err(SourceRefusal::Read(e.code)),
        Err(OpenFailure::Unknown(_)) => Err(SourceRefusal::Read("format.unknown".into())),
        Err(OpenFailure::Unavailable { .. }) => {
            Err(SourceRefusal::Read("format.plugin_required".into()))
        }
    }
}

fn count_lines(d: &Document) -> usize {
    d.tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .filter(|l| l.kind != LineKind::Passthrough)
        .count()
}

fn count_times(d: &Document) -> usize {
    let mut n = 0;
    for l in d.tracks.iter().flat_map(|t| t.lines.iter()) {
        n += usize::from(l.start.is_some())
            + usize::from(l.end.is_some())
            + usize::from(l.reading_end.is_some());
        for w in &l.words {
            n += usize::from(w.start.is_some()) + usize::from(w.end.is_some());
            for r in &w.readings {
                n += r.segments.iter().filter(|s| s.start.is_some()).count();
            }
        }
        if let Some(u) = &l.reading_unaligned {
            n += u.segments.iter().filter(|s| s.start.is_some()).count();
        }
    }
    n
}

/// 一行的比對鍵：種類、單位的文字與時間、行頭、行尾、讀音（序列化後比，識別碼不算）。
fn line_key(l: &Line) -> String {
    let mut c = l.clone();
    let one = Id::new(1).unwrap_or(l.id);
    c.id = one;
    c.pair = None;
    c.singers.clear();
    // 原檔的原文與格式專屬的屬性不算（改過的行沒有原文、讀回的行有）
    c.raw = None;
    c.format_attrs = Default::default();
    for w in &mut c.words {
        w.id = one;
        w.format_attrs = Default::default();
    }
    serde_json::to_string(&c).unwrap_or_default()
}

/// 最長共同子序列：回傳配上的（舊的索引, 新的索引）。
fn lcs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    // 太大時只比頭尾相同的部分（避免 n×m 太大）
    if n.saturating_mul(m) > 4_000_000 {
        let mut out = Vec::new();
        let mut i = 0;
        while i < n.min(m) && a[i] == b[i] {
            out.push((i, i));
            i += 1;
        }
        return out;
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// 新文件的識別碼：全部往上挪到目前的 `next_id` 之上，再把配得上的軌、行、單位、演唱者換回原本的識別碼
/// （參照跟著換）。回傳沒配上的行數（改過的行）。
fn keep_ids(old: &Document, new: &mut Document) -> usize {
    let shift = old.next_id.get();
    let up = |id: Id| Id::new(id.get().saturating_add(shift)).unwrap_or(id);
    // 1. 全部往上挪
    let mut remap: BTreeMap<Id, Id> = BTreeMap::new();
    for s in &mut new.singers {
        s.id = up(s.id);
    }
    for t in &mut new.tracks {
        t.id = up(t.id);
        for l in &mut t.lines {
            l.id = up(l.id);
            l.pair = l.pair.map(up);
            for s in &mut l.singers {
                *s = up(*s);
            }
            for w in &mut l.words {
                w.id = up(w.id);
            }
        }
    }
    for tag in &mut new.meta.tags {
        tag.after_line = tag.after_line.map(up);
    }
    new.next_id = up(new.next_id);
    // 2. 演唱者：同名的沿用原本的識別碼；新的沒有讀音、顏色時沿用原本的
    for s in &mut new.singers {
        if let Some(o) = old.singers.iter().find(|o| o.name == s.name) {
            remap.insert(s.id, o.id);
            s.id = o.id;
            if s.reading.is_none() {
                s.reading.clone_from(&o.reading);
            }
            if s.color.is_none() {
                s.color.clone_from(&o.color);
            }
        }
    }
    // 3. 軌：同種類、同順序的配對；行照最長共同子序列
    let mut unmatched = 0;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for t in &mut new.tracks {
        let role = format!("{:?}", t.role);
        let k = seen.entry(role.clone()).or_insert(0);
        let old_t: Option<&Track> = old
            .tracks
            .iter()
            .filter(|o| format!("{:?}", o.role) == role)
            .nth(*k);
        *k += 1;
        let Some(ot) = old_t else {
            unmatched += t
                .lines
                .iter()
                .filter(|l| l.kind != LineKind::Passthrough)
                .count();
            continue;
        };
        remap.insert(t.id, ot.id);
        t.id = ot.id;
        let a: Vec<String> = ot.lines.iter().map(line_key).collect();
        let b: Vec<String> = t.lines.iter().map(line_key).collect();
        let pairs = lcs(&a, &b);
        let matched: BTreeMap<usize, usize> = pairs.iter().map(|&(i, j)| (j, i)).collect();
        for (j, l) in t.lines.iter_mut().enumerate() {
            match matched.get(&j) {
                Some(&i) => {
                    let ol = &ot.lines[i];
                    remap.insert(l.id, ol.id);
                    l.id = ol.id;
                    for (w, ow) in l.words.iter_mut().zip(&ol.words) {
                        w.id = ow.id;
                    }
                }
                None => {
                    if l.kind != LineKind::Passthrough {
                        unmatched += 1;
                    }
                }
            }
        }
    }
    // 4. 參照照換過的識別碼
    let fix = |id: Id| remap.get(&id).copied().unwrap_or(id);
    for t in &mut new.tracks {
        for l in &mut t.lines {
            l.pair = l.pair.map(fix);
            for s in &mut l.singers {
                *s = fix(*s);
            }
        }
    }
    for tag in &mut new.meta.tags {
        tag.after_line = tag.after_line.map(fix);
    }
    unmatched
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::plugins::host::NoCalls;

    // 合成的歌詞（不是任何歌）
    const TEXT: &str = "[ti:t]\r\n[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\r\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\r\n";

    fn open(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    #[test]
    fn source_round_trip_changes_only_the_edited_line() {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let settings = Settings::default();
        let mut s = open(TEXT);
        let src = s.source_text(&host, &settings).unwrap();
        // 沒改過的檔照原樣，只換成 LF
        assert_eq!(src.text, TEXT.replace("\r\n", "\n"));
        assert!(src.losses.is_empty());
        // 一樣的文字：不必讀回
        assert_eq!(
            s.source_plan(&host, &settings, &src.text, &src.text)
                .unwrap_err(),
            SourceRefusal::Unchanged
        );
        let ids: Vec<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let edited = src.text.replace("<00:01.50>い", "<00:01.60>い");
        let plan = s.source_plan(&host, &settings, &src.text, &edited).unwrap();
        assert_eq!(
            (plan.lines_before, plan.lines_after, plan.changed),
            (2, 2, 1)
        );
        assert_eq!(plan.times_before, plan.times_after);
        assert_eq!(plan.errors, 0);
        s.source_commit(plan.revision).unwrap();
        let t = s.document().main_track().unwrap();
        assert_eq!(
            t.lines[0].words[1].start.map(crate::ir::Ms::get),
            Some(1600)
        );
        // 沒改的那一行沿用原本的識別碼；改過的換新的
        assert_eq!(t.lines[1].id, ids[1]);
        assert_ne!(t.lines[0].id, ids[0]);
        assert!(crate::validate::check_structure(s.document()).is_empty());
        // 存檔照原本的寫法（CRLF）
        let (out, _) = s
            .export(
                &host,
                &settings,
                &s.export_format(),
                &ExportChoice::default(),
            )
            .unwrap();
        let written = String::from_utf8(out.files[0].bytes.clone()).unwrap();
        assert!(written.contains("<00:01.60>い") && written.contains("\r\n"));
        // 一次復原回到原本的樣子
        s.undo().unwrap();
        let t = s.document().main_track().unwrap();
        assert_eq!(
            t.lines[0].words[1].start.map(crate::ir::Ms::get),
            Some(1500)
        );
        assert_eq!(t.lines[0].id, ids[0]);
    }

    #[test]
    fn added_and_removed_lines_are_counted_and_stale_plans_are_refused() {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let settings = Settings::default();
        let mut s = open(TEXT);
        let src = s.source_text(&host, &settings).unwrap().text;
        let edited = format!("{src}[00:05.00]<00:05.00>お<00:06.00>\n");
        let plan = s.source_plan(&host, &settings, &src, &edited).unwrap();
        assert_eq!(
            (plan.lines_before, plan.lines_after, plan.changed),
            (2, 3, 1)
        );
        assert!(plan.times_after > plan.times_before);
        // 試算之後文件又改了：舊的試算不能用
        s.revision += 1;
        assert_eq!(
            s.source_commit(plan.revision).unwrap_err(),
            SourceRefusal::Stale
        );
    }
}
