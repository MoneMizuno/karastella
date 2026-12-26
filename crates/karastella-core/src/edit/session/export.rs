//! 匯出（design/dialogs §3.1）：「沒編輯過」的判斷與寫出。
//!
//! - **沒編輯過**（unedited）：判斷錯了的後果很嚴重——誤判成「沒編輯過」時，匯出會直接輸出原檔的位元組，
//!   畫面上的編輯全部不見。所以用保守的比對：目前的文件和讀入時 reader 的輸出（辨識前）序列化後逐欄位相同
//!   （不比 `next_id`、專案存檔時才補的 `stored_as`／`sha256`、`unedited` 旗標本身）才算沒編輯過；有任何疑問
//!   （辨識改了東西、重排了行、沒有基準）一律當作編輯過。復原回到讀入時的樣子就又算沒編輯過。
//! - 寫出照 ir-reference §9 的優先順序：畫面上選的 ＞ 原檔的寫法 ＞ 設定 ＞ 內建預設；外掛格式經 [`Host::write`]。
//!   原檔位元組捷徑只在沒編輯過、格式與選項都和原檔一樣時走（由寫出的那一層判斷）。

use std::collections::BTreeMap;

use serde_json::Value;

use super::Session;
use crate::formats::FormatId;
use crate::formats::write::{
    AssKaraoke, AssStyles, Decimals, LineEnding, OffsetOutput, PrefixOutput, ReadingOutput,
    SimultaneousOutput, SubtitleLayout, TrackSelect, TrailingSpace, TranslationOutput, WriteError,
    WriteOptions, WriteOutput,
};
use crate::ir::Document;
use crate::plugins::host::{Found, Host};
use crate::settings::Settings;

/// 匯出時畫面上改的選項（沒給的照原檔的寫法與設定）。
#[derive(Clone, Debug, Default)]
pub struct ExportChoice {
    pub offset: Option<OffsetOutput>,
    pub encoding: Option<&'static encoding_rs::Encoding>,
    pub bom: Option<bool>,
    pub newline: Option<LineEnding>,
    /// 把樁寫成暫存標籤（暫定，PV-141）：只在逐字的 LRC（A2、點、規格書）有作用
    pub stake_tags: bool,
    /// 讀音、翻譯、要輸出的軌、小數位數、演唱者前綴、行尾守護空格（design/dialogs §3.1）
    pub reading: Option<ReadingOutput>,
    pub translation: Option<TranslationOutput>,
    pub tracks: Option<TrackSelect>,
    pub decimals: Option<Decimals>,
    pub prefix: Option<PrefixOutput>,
    pub guard_space: Option<bool>,
    /// 字幕、ASS、LRC 系列的其餘選項（design/dialogs §3.1；欄位名和 [`WriteOptions`] 相同）
    pub reading_bracket: Option<bool>,
    pub dual_fold: Option<bool>,
    pub simultaneous: Option<SimultaneousOutput>,
    pub subtitle_layout: Option<SubtitleLayout>,
    pub emphasis_bold: Option<bool>,
    pub fix_player: Option<bool>,
    pub lang_tags: Option<bool>,
    pub trailing_space: Option<TrailingSpace>,
    pub ass_styles: Option<AssStyles>,
    pub ass_karaoke: Option<AssKaraoke>,
    /// 外掛格式的寫選項（鍵, 文字）；沒給的照讀入時記下的、設定與描述檔（extension-and-abi §2.2）
    pub plugin: Vec<(String, String)>,
}

fn normalized(d: &Document) -> Option<Value> {
    let mut v = serde_json::to_value(d).ok()?;
    let o = v.as_object_mut()?;
    o.remove("next_id");
    if let Some(src) = o.get_mut("source").and_then(Value::as_object_mut) {
        for k in ["unedited", "stored_as", "sha256"] {
            src.remove(k);
        }
    }
    Some(v)
}

impl Session {
    /// 讀入之後有沒有改過會影響輸出的東西（保守：有疑問就是改過）。
    pub fn unedited(&self) -> bool {
        let Some(b) = &self.baseline else {
            return false;
        };
        match (normalized(&self.doc), normalized(&b.read)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// 要寫出的文件：`source.unedited` 照目前的判斷。
    pub fn export_document(&self) -> Document {
        let mut d = self.doc.clone();
        let unedited = self.unedited();
        if let Some(src) = d.source.as_mut() {
            src.unedited = src.unedited && unedited;
        }
        d
    }

    /// 匯出的預設格式：讀入時的格式；新文件是 A2。
    pub fn export_format(&self) -> Found {
        self.baseline
            .as_ref()
            .map(|b| b.format.clone())
            .unwrap_or(Found::Builtin(FormatId::A2))
    }

    /// 匯出的預設格式：讀入時的格式；新文件照設定的 `output.format`（認不得時 A2；dialogs §9.2「新文件的預設格式」）。
    pub fn default_export_format(&self, settings: &Settings) -> Found {
        match &self.baseline {
            Some(b) => b.format.clone(),
            None => Found::parse(&settings.output.format).unwrap_or(Found::Builtin(FormatId::A2)),
        }
    }

    /// 這個格式的寫檔選項（畫面上選的 ＞ 原檔的寫法 ＞ 設定 ＞ 內建預設）。
    pub fn export_options(
        &self,
        settings: &Settings,
        to: &Found,
        choice: &ExportChoice,
    ) -> WriteOptions {
        export_options(&self.doc, settings, to, choice)
    }

    /// 寫出（不寫檔；檔案由呼叫端經沙箱寫）。回傳輸出與實際用的選項。
    pub fn export(
        &self,
        host: &Host,
        settings: &Settings,
        to: &Found,
        choice: &ExportChoice,
    ) -> Result<(WriteOutput, WriteOptions), WriteError> {
        self.export_snapshot().write(host, settings, to, choice)
    }

    /// 匯出要用的東西（文件與原檔位元組的副本）：在背景執行緒寫出時不必拿著 Session 的鎖，也不複製復原歷史。
    pub fn export_snapshot(&self) -> ExportSnapshot {
        let doc = self.export_document();
        let unedited = doc.source.as_ref().is_some_and(|s| s.unedited);
        ExportSnapshot {
            original: self
                .baseline
                .as_ref()
                .filter(|_| unedited)
                .map(|b| b.bytes.clone()),
            baseline: self.baseline.as_ref().map(|b| b.bytes.clone()),
            doc,
            stakes: self.stakes_for_project(),
        }
    }
}

/// 外掛格式只用和格式無關的部分，照 A2 算（extension-and-abi §2.5）。
fn export_options(
    doc: &Document,
    settings: &Settings,
    to: &Found,
    choice: &ExportChoice,
) -> WriteOptions {
    let carrier = match to {
        Found::Builtin(f) => *f,
        Found::Ext(_) => FormatId::A2,
    };
    let mut o = settings.write_options(doc, carrier);
    if let Some(v) = choice.offset {
        o.offset = v;
    }
    if let Some(v) = choice.encoding {
        o.encoding = v;
    }
    if let Some(v) = choice.bom {
        o.bom = v;
    }
    if let Some(v) = choice.newline {
        o.newline = v;
    }
    if let Some(v) = choice.reading {
        o.reading = v;
    }
    if let Some(v) = choice.translation {
        o.translation = v;
    }
    if let Some(v) = choice.tracks {
        o.tracks = v;
    }
    if let Some(v) = choice.decimals {
        o.decimals = v;
    }
    if let Some(v) = choice.prefix {
        o.prefix = v;
    }
    if let Some(v) = choice.guard_space {
        o.guard_space = v;
    }
    if let Some(v) = choice.reading_bracket {
        o.reading_bracket = v;
    }
    if let Some(v) = choice.dual_fold {
        o.dual_fold = v;
    }
    if let Some(v) = choice.simultaneous {
        o.simultaneous = v;
    }
    if let Some(v) = choice.subtitle_layout {
        o.subtitle_layout = v;
    }
    if let Some(v) = choice.emphasis_bold {
        o.emphasis_bold = v;
    }
    if let Some(v) = choice.fix_player {
        o.fix_player = v;
    }
    if let Some(v) = choice.lang_tags {
        o.lang_tags = v;
    }
    if let Some(v) = choice.trailing_space {
        o.trailing_space = v;
    }
    if let Some(v) = choice.ass_styles {
        o.ass_styles = v;
    }
    if let Some(v) = choice.ass_karaoke {
        o.ass_karaoke = v;
    }
    o
}

/// 匯出用的快照（[`Session::export_snapshot`]）。
#[derive(Clone, Debug)]
pub struct ExportSnapshot {
    pub doc: Document,
    /// 沒編輯過時的原檔位元組（原檔位元組捷徑用）
    pub original: Option<Vec<u8>>,
    /// 讀入時的原檔位元組（不論有沒有編輯；判斷「寫出的和原檔一樣」用）
    pub baseline: Option<Vec<u8>>,
    /// 讀音的樁（「把樁寫成暫存標籤」用）
    pub stakes: crate::project::ReadingStakes,
}

impl ExportSnapshot {
    /// 往返的比對（formats/README §6；ir-reference §10 的語意相等）：寫成 `via`（一律不走原檔位元組捷徑）→
    /// 用寫出的編碼讀回來、照開檔的預設辨識 → 比。列在會失去的資訊裡的位置不比。
    ///
    /// # Errors
    /// 寫出失敗、讀回來失敗，或這個格式不能讀寫。
    pub fn roundtrip(
        &self,
        host: &Host,
        settings: &Settings,
        via: &Found,
    ) -> Result<crate::compare::Roundtrip, crate::compare::RoundtripError> {
        use crate::compare::{RoundtripError, Steps, roundtrip_with};
        use crate::plugins::descriptor::Direction;
        use crate::plugins::host::resolve_options;
        let doc = &self.doc;
        // 讀回來照 Studio 開檔的預設辨識
        let mut ropts_back = settings.recognize_options();
        ropts_back.budget.time_limit_ms = Some(settings.split_time_ms);
        let from = doc
            .source
            .as_ref()
            .and_then(|s| Found::parse(&s.format))
            .unwrap_or(Found::Builtin(FormatId::A2));
        match via {
            Found::Builtin(f) => {
                let f = *f;
                let write = |o: &WriteOptions| host.write_builtin(doc, o, None);
                let read = |b: &[u8], o: &crate::formats::read::ReadOptions| {
                    crate::formats::read_as(f, b, o)
                };
                let steps = Steps {
                    write: &write,
                    offset_baked: matches!(f, FormatId::Srt | FormatId::Vtt | FormatId::Ass),
                    read: &read,
                };
                roundtrip_with(doc, &from, via, &steps, Some(&ropts_back))
            }
            Found::Ext(id) => {
                let f = host
                    .find(id)
                    .filter(|f| f.desc.read && f.desc.write)
                    .ok_or(RoundtripError::NotImplemented)?;
                let configured = settings.plugins.options.get(id);
                let wopts = resolve_options(
                    &f.desc,
                    Direction::Write,
                    configured,
                    doc.source.as_ref().map(|s| &s.options),
                    &[],
                )
                .map_err(|_| RoundtripError::NotImplemented)?;
                let mut ropts = resolve_options(&f.desc, Direction::Read, configured, None, &[])
                    .map_err(|_| RoundtripError::NotImplemented)?;
                for (k, v) in &wopts {
                    if let Some(slot) = ropts.get_mut(k) {
                        *slot = v.clone();
                    }
                }
                let limits = settings.limits;
                let write = |o: &WriteOptions| Some(host.write(f, doc, o, &wopts, &limits, None));
                let read = |b: &[u8], o: &crate::formats::read::ReadOptions| {
                    Some(host.read(f, b, o, &ropts, None))
                };
                let steps = Steps {
                    write: &write,
                    offset_baked: !f.desc.offset_tag,
                    read: &read,
                };
                roundtrip_with(doc, &from, via, &steps, Some(&ropts_back))
            }
        }
    }

    pub fn write(
        &self,
        host: &Host,
        settings: &Settings,
        to: &Found,
        choice: &ExportChoice,
    ) -> Result<(WriteOutput, WriteOptions), WriteError> {
        // 把樁寫成暫存標籤：只在逐字的 LRC；寫進一份副本（原檔位元組捷徑不用）
        let staked = (choice.stake_tags
            && matches!(
                to,
                Found::Builtin(FormatId::A2 | FormatId::Dot | FormatId::Spec)
            ))
        .then(|| super::stakes::with_stake_tags(&self.doc, &self.stakes));
        let doc = staked.as_ref().unwrap_or(&self.doc);
        let opts = export_options(doc, settings, to, choice);
        let original = if staked.is_some() {
            None
        } else {
            self.original.as_deref()
        };
        let unsupported = |id: &str| WriteError {
            code: "write.unsupported".into(),
            args: BTreeMap::new(),
            positions: Vec::new(),
            message: format!("format `{id}` cannot be written"),
        };
        let out = match to {
            Found::Builtin(f) => host
                .write_builtin(doc, &opts, original)
                .ok_or_else(|| unsupported(f.as_str()))??,
            Found::Ext(id) => {
                let f = host
                    .find(id)
                    .filter(|f| f.desc.write)
                    .ok_or_else(|| unsupported(id))?;
                let popts = crate::plugins::host::resolve_options(
                    &f.desc,
                    crate::plugins::descriptor::Direction::Write,
                    settings.plugins.options.get(id),
                    doc.source.as_ref().map(|s| &s.options),
                    &choice.plugin,
                )
                .map_err(|e| WriteError {
                    code: "write.plugin_failed".into(),
                    args: BTreeMap::new(),
                    positions: Vec::new(),
                    message: e.to_string(),
                })?;
                host.write(f, doc, &opts, &popts, &settings.limits, original)?
            }
        };
        Ok((out, opts))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::actions::TimeAction;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::{Selection, Station};
    use crate::plugins::host::NoCalls;

    const TEXT: &str =
        "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\r\n[00:03.00]<00:03.00>う<00:03.50>え\r\n";

    fn session() -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: TEXT.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, TEXT.as_bytes().to_vec())
    }

    fn write(s: &Session, to: Found, choice: ExportChoice) -> Vec<u8> {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let (out, _) = s.export(&host, &Settings::default(), &to, &choice).unwrap();
        out.files[0].bytes.clone()
    }

    #[test]
    fn unedited_export_is_the_original_and_edits_are_kept() {
        let mut s = session();
        assert!(s.unedited());
        assert_eq!(
            write(&s, s.export_format(), ExportChoice::default()),
            TEXT.as_bytes()
        );
        // 改一個時間：不再是原檔，寫出的有那個時間；換行照原檔（CRLF）
        let main = s.document().main_track().unwrap();
        let (t, l) = (main.id, main.lines[0].id);
        s.select(Selection::at(t, l, Station::Unit(1)));
        s.apply_time(TimeAction::Set {
            station: Station::Unit(1),
            eff: 1600,
        })
        .unwrap();
        assert!(!s.unedited());
        let out = String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
        assert!(
            out.contains("<00:01.60>い") && out.contains("\r\n"),
            "{out}"
        );
        // 復原回到讀入時的樣子：又算沒編輯過
        s.undo().unwrap();
        assert!(s.unedited());
        // 畫面上選的換行優先
        let lf = write(
            &s,
            s.export_format(),
            ExportChoice {
                newline: Some(LineEnding::Lf),
                ..ExportChoice::default()
            },
        );
        assert!(!String::from_utf8(lf).unwrap().contains('\r'));
    }

    #[test]
    fn other_formats_and_no_baseline() {
        let s = session();
        let srt = String::from_utf8(write(
            &s,
            Found::Builtin(FormatId::Srt),
            ExportChoice::default(),
        ))
        .unwrap();
        assert!(srt.contains("00:00:01,000 --> "), "{srt}");
        let empty = Session::new_empty();
        assert!(!empty.unedited());
        assert_eq!(empty.export_format(), Found::Builtin(FormatId::A2));
    }

    #[test]
    fn dual_line_prefix_reading_survives_an_edit_and_a_round_trip() {
        // 前綴辨識開著、雙行假名的檔改過再匯出，假名行的前綴少了片假名（「やまだ：」），
        // 讀回時假名行對不上原文、被當成同時歌詞。合成的歌詞（不是任何歌）
        use crate::edit::actions::TimeAction;
        use crate::edit::selection::{Selection, Station};
        let text = "[00:05.000]山田ハナ：[00:05.540]歌[00:06.080]う[00:07.700] \n\
                    [00:05.000]やまだハナ：[00:05.540]うた[00:06.080]う[00:07.700] \n\
                    [00:08.000]山田ハナ：[00:08.180]空[00:08.900]へ[00:09.500] \n\
                    [00:08.000]やまだハナ：[00:08.180]そら[00:08.900]へ[00:09.500] \n";
        let layer =
            crate::settings::parse_global(b"[conventions]\nrecognize_prefix = true\n").layer;
        let settings = Settings::resolve(&[&layer]);
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let open = |bytes: &[u8]| {
            let opened = open_lyrics(
                &host,
                &settings,
                &OpenRequest {
                    bytes: bytes.to_vec(),
                    ext: "lrc".into(),
                    ..OpenRequest::default()
                },
            )
            .unwrap();
            Session::from_opened(opened, bytes.to_vec())
        };
        let mut s = open(text.as_bytes());
        let d = s.document();
        assert_eq!(d.singers.len(), 1);
        assert_eq!(d.singers[0].reading.as_deref(), Some("やまだハナ"));
        // 改一下（不然照原樣寫回原文）
        let t = d.main_track().unwrap();
        let (tid, lid) = (t.id, t.lines[1].id);
        s.select(Selection::at(tid, lid, Station::Unit(1)));
        s.apply_time(TimeAction::Nudge {
            station: Station::Unit(1),
            delta: 10,
        })
        .unwrap();
        let to = s.export_format();
        let (out, _) = s
            .export(&host, &settings, &to, &ExportChoice::default())
            .unwrap();
        let written = String::from_utf8(out.files[0].bytes.clone()).unwrap();
        assert!(written.contains("]やまだハナ："), "{written}");
        // 讀回：假名行還是讀音，沒有多出同時歌詞
        let back = open(written.as_bytes());
        assert_eq!(back.document().tracks.len(), 1, "{written}");
        assert_eq!(back.document().main_track().unwrap().lines.len(), 2);
    }

    /// 匯出 ASS 的提示：樣板的來源行改過（fx 行沒有跟著更新）、疊層當歌詞的那一層改過（其他層沒有跟著改）、
    /// ルビ寫成振假名語法、讀音以全形「＜」開頭（formats/ass §12 ASS-1、2、4、5）。合成的歌詞。
    #[test]
    fn exporting_ass_says_what_did_not_follow() {
        use crate::edit::actions::TimeAction;
        use crate::edit::selection::{Selection, Station};
        use crate::formats::write::ReadingOutput;
        let head = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, \
                    Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let text = format!(
            "{head}Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{{\\k50}}あ{{\\k50}}い\n\
             Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,fx,{{\\an5}}あ\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{{\\k50}}う{{\\k50}}え\n\
             Dialogue: 1,0:00:03.00,0:00:04.00,Default,,0,0,0,,{{\\bord3}}うえ\n"
        );
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let open = |bytes: &[u8], ext: &str| {
            let opened = open_lyrics(
                &host,
                &Settings::default(),
                &OpenRequest {
                    bytes: bytes.to_vec(),
                    ext: ext.into(),
                    ..OpenRequest::default()
                },
            )
            .unwrap();
            Session::from_opened(opened, bytes.to_vec())
        };
        let notices = |s: &Session, reading: Option<ReadingOutput>| {
            let choice = ExportChoice {
                reading,
                ..ExportChoice::default()
            };
            let to = Found::Builtin(FormatId::Ass);
            let (out, _) = s.export(&host, &Settings::default(), &to, &choice).unwrap();
            out.notices
                .iter()
                .filter(|d| d.code.starts_with("export.ass_") && d.code != "export.ass_no_bom")
                .map(|d| (d.code.clone(), d.args.get("count").cloned()))
                .collect::<Vec<_>>()
        };
        let count = |n: i64| Some(crate::diag::ArgValue::Int(n));
        let mut s = open(text.as_bytes(), "ass");
        assert_eq!(notices(&s, None), []);
        // 微調第 `text` 行的第二個單位
        let nudge = |s: &mut Session, text: &str| {
            let t = s.document().main_track().unwrap();
            let line = t
                .lines
                .iter()
                .find(|l| l.words.iter().map(|w| w.text.as_str()).collect::<String>() == text)
                .unwrap();
            let sel = Selection::at(t.id, line.id, Station::Unit(1));
            s.select(sel);
            s.apply_time(TimeAction::Nudge {
                station: Station::Unit(1),
                delta: 100,
            })
            .unwrap();
        };
        nudge(&mut s, "うえ");
        assert_eq!(
            notices(&s, None),
            [("export.ass_layers_stale".to_string(), count(1))]
        );
        nudge(&mut s, "あい");
        assert_eq!(
            notices(&s, None),
            [
                ("export.ass_fx_stale".to_string(), None),
                ("export.ass_layers_stale".to_string(), count(1))
            ]
        );
        // ルビ寫成振假名語法；讀音以全形「＜」開頭
        let ruby = "[00:01.00]<00:01.00>字<00:02.00>\n@Ruby1=字,＜じ\n";
        let s = open(ruby.as_bytes(), "lrc");
        assert_eq!(
            notices(&s, Some(ReadingOutput::Ruby)),
            [
                ("export.ass_furigana_visible".to_string(), None),
                ("export.ass_fullwidth_flag".to_string(), count(1))
            ]
        );
        assert_eq!(notices(&s, Some(ReadingOutput::None)), []);
    }

    #[test]
    fn one_translation_track_can_be_exported() {
        // 兩條翻譯軌：全部＝兩條、指定＝只有那一條
        use crate::ir::{Id, Line, Track, TrackRole, Word};
        let text = "[00:01.00]あい\n[00:03.00]うえ\n";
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
        let mut s = Session::from_opened(opened, text.as_bytes().to_vec());
        let main = s.document().main_track().unwrap().lines[0].id;
        let id = |n: u32| Id::new(n).unwrap();
        for (n, words) in [(90, "你好"), (93, "Hello")] {
            let mut tr = Track::new(id(n), TrackRole::Translation);
            let mut l = Line::new(id(n + 1));
            l.pair = Some(main);
            l.words = vec![Word::new(id(n + 2), words)];
            tr.lines.push(l);
            s.doc.tracks.push(tr);
        }
        s.doc.next_id = id(100);
        s.rebuild_rows();
        let tr = [id(90), id(93)];
        let export = |tracks: TrackSelect| {
            let choice = ExportChoice {
                tracks: Some(tracks),
                ..ExportChoice::default()
            };
            let to = Found::Builtin(FormatId::Srt);
            let (out, opts) = s.export(&host, &Settings::default(), &to, &choice).unwrap();
            assert_eq!(TrackSelect::parse(&opts.tracks.key()), Some(tracks));
            let t = String::from_utf8(out.files[0].bytes.clone()).unwrap();
            (t.contains("你好"), t.contains("Hello"))
        };
        assert_eq!(export(TrackSelect::All), (true, true));
        assert_eq!(export(TrackSelect::One(tr[0])), (true, false));
        assert_eq!(export(TrackSelect::One(tr[1])), (false, true));
        assert_eq!(TrackSelect::parse("track:0"), None);
        assert_eq!(TrackSelect::parse("first"), None);
    }

    #[test]
    fn credit_lines_are_not_read_back_as_singer_prefixes() {
        // 資訊區塊的「作詞:…」不是演唱者前綴：寫回 LRC、SRT 都不報 loss.singer（開檔時的前綴辨識也不當前綴）
        // 前綴辨識關著（預設）時「A：…」照原文留著、沒有演唱者：寫出的和讀入的一樣，也不報
        let text = "[ti:t]
[00:00.50]作詞:山田
[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>
[00:03.00]A：うえ
[00:04.00]おか
";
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
        let s = Session::from_opened(opened, text.as_bytes().to_vec());
        for to in [s.export_format(), Found::Builtin(FormatId::Srt)] {
            let (out, _) = s
                .export(&host, &Settings::default(), &to, &ExportChoice::default())
                .unwrap();
            assert!(
                out.losses.iter().all(|l| l.code != "loss.singer"),
                "{to:?} {:?}",
                out.losses
            );
        }
    }
}
