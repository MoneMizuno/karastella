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
use crate::ir::{Document, TrackRole};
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
    /// 讀入的是只有文字、或只有逐行時間的 LRC，後來打了逐字時間：原本的格式記不住，改用設定的格式
    /// （設定的也記不住時用 A2），直接按匯出就不會失去。
    pub fn default_export_format(&self, settings: &Settings) -> Found {
        let wanted =
            || Found::parse(&settings.output.format).unwrap_or(Found::Builtin(FormatId::A2));
        match &self.baseline {
            Some(b) if b.format == Found::Builtin(FormatId::Simple) && self.has_word_times() => {
                match wanted() {
                    Found::Builtin(FormatId::Simple | FormatId::Srt) => {
                        Found::Builtin(FormatId::A2)
                    }
                    f => f,
                }
            }
            Some(b) => b.format.clone(),
            None => wanted(),
        }
    }

    /// 主歌詞或同時歌詞裡有沒有逐字時間（第一個以外的單位有開始）。
    fn has_word_times(&self) -> bool {
        self.doc
            .tracks
            .iter()
            .filter(|t| matches!(t.role, TrackRole::Main | TrackRole::Simultaneous))
            .flat_map(|t| &t.lines)
            .any(|l| l.words.iter().skip(1).any(|w| w.start.is_some()))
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
    use crate::ir::LineKind;
    use crate::plugins::host::NoCalls;
    use crate::segment::Rules;

    use super::super::seg::SegAction;
    use super::super::transform::{TransformOp, TransformParts, TransformScope};

    const TEXT: &str =
        "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\r\n[00:03.00]<00:03.00>う<00:03.50>え\r\n";

    fn open_text(text: &str, ext: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let request = OpenRequest {
            bytes: text.as_bytes().to_vec(),
            ext: ext.into(),
            ..OpenRequest::default()
        };
        let opened = open_lyrics(&host, &Settings::default(), &request).unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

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

    /// 設定的預設（雙行冗餘摺疊是關）：沒有讀音的歌匯出成 ASS，一句只寫一個事件；自己選雙行也一樣。
    /// 有讀音的照樣寫假名行。
    #[test]
    fn ass_without_readings_writes_each_line_once() {
        let ass = Found::Builtin(FormatId::Ass);
        let events = |s: &Session, reading| {
            let choice = ExportChoice {
                reading,
                ..ExportChoice::default()
            };
            let out = String::from_utf8(write(s, ass.clone(), choice)).unwrap();
            out.lines().filter(|l| l.starts_with("Dialogue:")).count()
        };
        let s = session();
        assert_eq!(events(&s, None), 2);
        assert_eq!(events(&s, Some(ReadingOutput::DualLine)), 2);
        let ruby = open_text("[00:01.00]星空\n[00:03.00]\n@Ruby1=星空,ほしぞら\n", "lrc");
        assert_eq!(events(&ruby, None), 2);
        assert_eq!(events(&ruby, Some(ReadingOutput::None)), 1);
    }

    /// 開一個沒有假名行的 ASS、只改一句的時間再存回：只有那一句不同，其他行不多也不少。
    #[test]
    fn editing_one_time_in_an_ass_file_changes_one_line() {
        let text = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,星空\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k50}こ{\\k50}え\nDialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,hello\n";
        let mut s = open_text(text, "ass");
        let main = s.document().main_track().unwrap();
        let line = main
            .lines
            .iter()
            .find(|l| l.words.iter().any(|w| w.text == "星空"))
            .unwrap();
        let (t, l) = (main.id, line.id);
        s.select(Selection::at(t, l, Station::Head));
        s.apply_time(TimeAction::Set {
            station: Station::Head,
            eff: 1200,
        })
        .unwrap();
        assert!(!s.unedited());
        let out = String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
        // 時間存在行頭，也存在第一個單位：這不是逐字時間，不加上 `\kf`
        assert_eq!(out, text.replace("0:00:01.00", "0:00:01.20"));
        // 打了第二個單位的時間才寫
        let cut = s
            .seg_plan(
                SegAction::Reseg {
                    all: true,
                    include_manual: true,
                },
                &Rules::default(),
            )
            .unwrap();
        s.seg_commit(cut.revision).unwrap();
        s.select(Selection::at(t, l, Station::Unit(1)));
        s.apply_time(TimeAction::Set {
            station: Station::Unit(1),
            eff: 1600,
        })
        .unwrap();
        let out = String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
        assert!(out.contains("{\\kf40}星{\\kf40}空"), "{out}");
    }

    /// 雙行的字幕改了讀音再寫回同一種格式：寫出新的讀音，樣式照原本那一行；沒改到的行不變。
    #[test]
    fn an_edited_reading_is_written_back_to_a_two_line_file() {
        let lines = [
            ("海を見る", "うみをみる"),
            ("山に登る", "やまにのぼる"),
            ("空が青い", "そらがあおい"),
        ];
        let mut ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\nStyle: Kana,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n".to_string();
        let mut srt = String::new();
        let mut vtt = "WEBVTT\n\n".to_string();
        let mut lrc = String::new();
        for (i, (a, b)) in lines.iter().enumerate() {
            let (s, e) = (i * 3 + 1, i * 3 + 3);
            for (j, (style, x)) in [("Default", a), ("Kana", b)].into_iter().enumerate() {
                ass += &format!("Dialogue: 0,0:00:0{s}.00,0:00:0{e}.00,{style},,0,0,0,,{x}\n");
                srt += &format!(
                    "{}\n00:00:0{s},000 --> 00:00:0{e},000\n{x}\n\n",
                    i * 2 + j + 1
                );
                vtt += &format!("00:0{s}.000 --> 00:0{e}.000\n{x}\n\n");
                lrc += &format!("[00:0{s}.00]{x}\n");
            }
        }
        for (ext, text) in [("ass", &ass), ("srt", &srt), ("vtt", &vtt), ("lrc", &lrc)] {
            let mut s = open_text(text, ext);
            let main = s.document().main_track().unwrap();
            let line = main
                .lines
                .iter()
                .find(|l| l.words.iter().any(|w| !w.readings.is_empty()))
                .unwrap();
            let (t, l) = (main.id, line.id);
            s.select(Selection::at(t, l, Station::Unit(0)));
            let plan = s.kana_line_plan("うみをみつる").unwrap();
            s.reading_commit(plan.revision).unwrap();
            let out =
                String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
            assert_eq!(out.matches("うみをみつる").count(), 1, "{ext}\n{out}");
            assert!(!out.contains("うみをみる"), "{ext}\n{out}");
            for (a, b) in &lines[1..] {
                assert_eq!(
                    (out.matches(a).count(), out.matches(b).count()),
                    (1, 1),
                    "{ext}"
                );
            }
            if ext == "ass" {
                let kana = out.lines().find(|x| x.contains("うみをみつる")).unwrap();
                assert!(
                    kana.starts_with("Dialogue: 0,0:00:01.00,0:00:03.00,Kana,"),
                    "{kana}"
                );
            }
        }
    }

    /// 雙行的檔清空一句的讀音：那一句的讀音行不寫，其他句不動。有演唱者前綴的：讀音行的前綴照舊。
    #[test]
    fn a_cleared_reading_drops_its_line_and_the_singer_prefix_stays() {
        let lines = [
            ("小明：", "海を見る", "うみをみる"),
            ("小華：", "山に登る", "やまにのぼる"),
            ("小明：", "空が青い", "そらがあおい"),
            ("小華：", "星が光る", "ほしがひかる"),
        ];
        let source = |ext: &str, with_prefix: bool| {
            let mut out = if ext == "ass" {
                "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\nStyle: Kana,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n".to_string()
            } else {
                String::new()
            };
            for (i, (who, a, b)) in lines.iter().enumerate() {
                let (from, to) = (i * 3 + 1, i * 3 + 3);
                let who = if with_prefix { *who } else { "" };
                for (style, x) in [("Default", a), ("Kana", b)] {
                    out += &match ext {
                        "ass" => format!(
                            "Dialogue: 0,0:00:{from:02}.00,0:00:{to:02}.00,{style},,0,0,0,,{who}{x}\n"
                        ),
                        "srt" => {
                            format!("1\n00:00:{from:02},000 --> 00:00:{to:02},000\n{who}{x}\n\n")
                        }
                        _ => format!("[00:{from:02}.00]{who}{x}\n"),
                    };
                }
            }
            out
        };
        let edit = |ext: &str, with_prefix: bool, kana: &str| {
            let mut s = open_text(&source(ext, with_prefix), ext);
            let main = s.document().main_track().unwrap();
            let line = main
                .lines
                .iter()
                .find(|l| l.words.iter().any(|w| !w.readings.is_empty()))
                .unwrap();
            s.select(Selection::at(main.id, line.id, Station::Unit(0)));
            let plan = s.kana_line_plan(kana).unwrap();
            s.reading_commit(plan.revision).unwrap();
            String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap()
        };
        for ext in ["ass", "srt", "lrc"] {
            let out = edit(ext, false, "");
            assert!(!out.contains("うみをみる"), "{ext}\n{out}");
            assert_eq!(out.matches("海を見る").count(), 1, "{ext}\n{out}");
            for (_, a, b) in &lines[1..] {
                assert!(out.contains(a) && out.contains(b), "{ext}\n{out}");
            }
        }
        for ext in ["srt", "lrc"] {
            let out = edit(ext, true, "うみをみつる");
            assert!(out.contains("小明：うみをみつる"), "{ext}\n{out}");
            assert!(!out.contains("うみをみる"), "{ext}\n{out}");
            assert!(out.contains("小華：やまにのぼる"), "{ext}\n{out}");
        }
    }

    /// 雙行的檔改了主歌詞的時間或文字再寫回同一種格式：讀音那一行跟著改，位置、樣式與沒改到的行不變。
    #[test]
    fn the_reading_line_follows_the_edited_main_line() {
        let two = |sep: &str| {
            [("海を見る", "うみをみる"), ("山に登る", "やまにのぼる")]
                .map(|(a, b)| format!("{a}{sep}{b}"))
        };
        // 各自一個 cue
        let [a, b] = two("|").map(|x| {
            let (m, k) = x.split_once('|').unwrap();
            (m.to_string(), k.to_string())
        });
        let srt = format!(
            "1\n00:00:01,000 --> 00:00:03,000\n{}\n\n2\n00:00:01,000 --> 00:00:03,000 X1:1 X2:2 Y1:3 Y2:4\n<i>{}</i>\n\n3\n00:00:04,000 --> 00:00:06,000\n{}\n\n4\n00:00:04,000 --> 00:00:06,000\n{}\n",
            a.0, a.1, b.0, b.1
        );
        let vtt = format!(
            "WEBVTT\n\n00:01.000 --> 00:03.000\n{}\n\n00:01.000 --> 00:03.000 line:80% align:center\n<i>{}</i>\n\n00:04.000 --> 00:06.000\n{}\n\n00:04.000 --> 00:06.000\n{}\n",
            a.0, a.1, b.0, b.1
        );
        let edit = |text: &str, ext: &str, shift: bool| {
            let mut s = open_text(text, ext);
            let main = s.document().main_track().unwrap();
            let line = main
                .lines
                .iter()
                .find(|l| l.words.iter().any(|w| !w.readings.is_empty()))
                .unwrap();
            s.select(Selection::at(main.id, line.id, Station::Unit(0)));
            if shift {
                let plan = s
                    .transform_plan(
                        TransformScope::All,
                        TransformOp::Shift(500),
                        TransformParts::default(),
                        None,
                    )
                    .unwrap();
                s.transform_commit(plan.revision).unwrap();
            } else {
                let plan = s
                    .seg_plan(
                        SegAction::EditText {
                            text: "海を見た".into(),
                            drop: Vec::new(),
                        },
                        &Rules::default(),
                    )
                    .unwrap();
                s.seg_commit(plan.revision).unwrap();
            }
            String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap()
        };
        // 整段平移：讀音跟著移，標記與位置留著（檔尾的空行不比：SRT 每一個 cue 後面都寫）
        assert_eq!(
            edit(&srt, "srt", true).trim_end(),
            srt.replace(":01,000", ":01,500")
                .replace(":03,000", ":03,500")
                .replace(":04,000", ":04,500")
                .replace(":06,000", ":06,500")
                .trim_end()
        );
        assert_eq!(
            edit(&vtt, "vtt", true).trim_end(),
            vtt.replace(":01.000", ":01.500")
                .replace(":03.000", ":03.500")
                .replace(":04.000", ":04.500")
                .replace(":06.000", ":06.500")
                .trim_end()
        );
        // 改了字：讀音那一行照新的字，其他句不動。讀音在同一個 cue（事件）裡時要三句以上才認得出來
        let mut same = [
            ("srt", String::new()),
            ("vtt", "WEBVTT\n\n".to_string()),
            (
                "ass",
                "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n".to_string(),
            ),
        ];
        for (i, (a, b)) in [
            ("海を見る", "うみをみる"),
            ("山に登る", "やまにのぼる"),
            ("空が青い", "そらがあおい"),
        ]
        .into_iter()
        .enumerate()
        {
            let (s, e) = (i * 3 + 1, i * 3 + 3);
            same[0].1 += &format!("{}\n00:00:0{s},000 --> 00:00:0{e},000\n{a}\n{b}\n\n", i + 1);
            same[1].1 += &format!("00:0{s}.000 --> 00:0{e}.000\n{a}\n{b}\n\n");
            same[2].1 +=
                &format!("Dialogue: 0,0:00:0{s}.00,0:00:0{e}.00,Default,,0,0,0,,{a}\\N{b}\n");
        }
        for (ext, text) in [("srt", &srt), ("vtt", &vtt)]
            .into_iter()
            .chain(same.iter().map(|(e, t)| (*e, t)))
        {
            let out = edit(text, ext, false);
            assert!(out.contains("海を見た"), "{ext}\n{out}");
            assert!(out.contains("うみをみた"), "{ext}\n{out}");
            assert!(!out.contains("うみをみる"), "{ext}\n{out}");
            assert_eq!(out.matches("やまにのぼる").count(), 1, "{ext}\n{out}");
        }
    }

    /// ASS 的讀音照來源的寫法：來源沒有振假名語法（`親文字|讀音`）時，分行、自己加讀音之後也不會變成那種寫法
    /// （一般的播放器會照字面顯示）；來源真的有時照用。
    #[test]
    fn edited_ass_does_not_turn_into_the_furigana_syntax() {
        use super::super::lines::LineAction;
        let head = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\nStyle: Kana,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let k = |t: &str| {
            t.chars()
                .map(|c| format!("{{\\k30}}{c}"))
                .collect::<String>()
        };
        let lines = [
            ("海を見る", "うみをみる"),
            ("山に登る", "やまにのぼる"),
            ("空が青い", "そらがあおい"),
        ];
        let (mut dual, mut plain) = (head.to_string(), head.to_string());
        for (i, (a, b)) in lines.iter().enumerate() {
            let at = format!("0:00:0{}.00,0:00:0{}.00", i * 3 + 1, i * 3 + 3);
            dual += &format!("Dialogue: 0,{at},Default,,0,0,0,,{}\n", k(a));
            dual += &format!("Dialogue: 0,{at},Kana,,0,0,0,,{}\n", k(b));
            plain += &format!("Dialogue: 0,{at},Default,,0,0,0,,{}\n", k(a));
        }
        let export = |s: &Session| {
            String::from_utf8(write(s, s.export_format(), ExportChoice::default())).unwrap()
        };
        let events = |out: &str| out.lines().filter(|x| x.starts_with("Dialogue:")).count();
        let second = |s: &Session| {
            let main = s.document().main_track().unwrap();
            let mut lyrics = main.lines.iter().filter(|l| l.kind == LineKind::Lyric);
            (main.id, lyrics.nth(1).unwrap().id)
        };
        // 雙行：分行之後每一句仍是兩個事件
        let mut s = open_text(&dual, "ass");
        let (t, l) = second(&s);
        s.select(Selection::at(t, l, Station::Unit(1)));
        let plan = s.line_plan(LineAction::Split).unwrap();
        s.line_commit(plan.revision).unwrap();
        let out = export(&s);
        assert!(!out.contains('|'), "{out}");
        assert_eq!(events(&out), 8, "{out}");
        // 沒有讀音的：加了一句的讀音，只多那一個事件
        let mut s = open_text(&plain, "ass");
        let (t, l) = second(&s);
        s.select(Selection::at(t, l, Station::Unit(0)));
        let plan = s.kana_line_plan("やまにのぼる").unwrap();
        s.reading_commit(plan.revision).unwrap();
        let out = export(&s);
        assert!(!out.contains('|'), "{out}");
        assert_eq!(events(&out), 4, "{out}");
        // 來源有振假名語法：照用，加了讀音的那一句也是
        let furigana = plain.replacen("{\\k30}海", "{\\k30}海|うみ", 1);
        let mut s = open_text(&furigana, "ass");
        let (t, l) = second(&s);
        s.select(Selection::at(t, l, Station::Unit(0)));
        let plan = s.kana_line_plan("やまにのぼる").unwrap();
        s.reading_commit(plan.revision).unwrap();
        let out = export(&s);
        assert!(out.contains("海|うみ") && out.contains("山|やま"), "{out}");
        assert_eq!(events(&out), 3, "{out}");
    }

    /// 還原辨識、自己指定每組的角色之後存回同一種格式：假名行與翻譯行都還在，沒有改過的和原檔相同。
    #[test]
    fn roles_assigned_by_hand_are_written_back_like_the_source() {
        use crate::edit::songrecord::GroupRole;
        let rows = [
            ("海を見る", "うみをみる", "看著大海"),
            ("山に登る", "やまにのぼる", "爬上高山"),
            ("ひかり", "ひかり", "亮光"),
            ("空が青い", "そらがあおい", "天空很藍"),
        ];
        let mut ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n".to_string();
        let (mut srt, mut vtt, mut lrc) = (String::new(), "WEBVTT\n\n".to_string(), String::new());
        let mut n = 0;
        for (i, (a, b, c)) in rows.iter().enumerate() {
            let (s, e) = (i * 2 + 1, i * 2 + 2);
            for x in [a, b, c] {
                n += 1;
                ass += &format!("Dialogue: 0,0:00:0{s}.00,0:00:0{e}.00,Default,,0,0,0,,{x}\n");
                srt += &format!("{n}\n00:00:0{s},000 --> 00:00:0{e},000\n{x}\n\n");
                vtt += &format!("00:0{s}.000 --> 00:0{e}.000\n{x}\n\n");
                lrc += &format!("[00:0{s}.00]{x}\n");
            }
        }
        // 逐字：假名行也有自己的時間
        let (mut a2, mut k_ass) = (
            String::new(),
            ass[..ass.find("Dialogue:").unwrap()].to_string(),
        );
        for (i, (a, b, c)) in rows.iter().enumerate() {
            let (s, e) = (i * 2 + 1, i * 2 + 2);
            for (n, x) in [a, b, c].into_iter().enumerate() {
                let (mut word, mut syl) = (format!("[00:0{s}.00]"), String::new());
                for (j, ch) in x.chars().enumerate() {
                    if n < 2 {
                        word += &format!("<00:0{s}.{}0>{ch}", j + 1);
                        syl += &format!("{{\\k10}}{ch}");
                    } else {
                        word.push(ch);
                        syl.push(ch);
                    }
                }
                a2 += &format!("{word}\n");
                k_ass += &format!("Dialogue: 0,0:00:0{s}.00,0:00:0{e}.00,Default,,0,0,0,,{syl}\n");
            }
        }
        for (ext, text) in [
            ("ass", &ass),
            ("srt", &srt),
            ("vtt", &vtt),
            ("lrc", &lrc),
            ("lrc", &a2),
            ("ass", &k_ass),
        ] {
            let mut s = open_text(text, ext);
            if let Ok(plan) = s.revert_all_plan() {
                s.revert_commit(plan.revision).unwrap();
            }
            let roles = [GroupRole::Main, GroupRole::Kana, GroupRole::Translation];
            let plan = s.roles_plan(&roles).unwrap();
            s.convention_commit(plan.revision).unwrap();
            let out =
                String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
            assert_eq!(out.trim_end(), text.trim_end(), "{ext}");
        }
    }

    /// 選「假名行」的那一行本來就有翻譯配對到它：配對改到它掛上的那一行，文件合乎結構規則。
    #[test]
    fn pairs_follow_a_line_that_becomes_the_reading_line() {
        use crate::edit::songrecord::GroupRole;
        let text = "[00:01.00]海を見る\n[00:01.00]看見大海\n[00:05.00]山に登る\n[00:05.00]攀登高山\n[00:09.00]空が青い\n[00:09.00]天空很藍\n[00:13.00]風が吹く\n[00:13.00]風在吹\n";
        let mut s = open_text(text, "lrc");
        let main = s.document().main_track().unwrap();
        s.select(Selection::at(main.id, main.lines[1].id, Station::Head));
        let plan = s
            .paste_plan(None, Some("[00:09.00]そらがあおい"), &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        for roles in [
            [GroupRole::Main, GroupRole::Kana],
            [GroupRole::Main, GroupRole::Translation],
        ] {
            let plan = s.roles_plan(&roles).unwrap();
            s.convention_commit(plan.revision).unwrap();
            assert_eq!(crate::validate::check_structure(s.document()), Vec::new());
            s.undo().unwrap();
        }
    }

    /// 標籤寫在最後一行後面：刪掉那一行，標籤接到前一行後面（還在檔尾）；復原後和原檔相同；存成專案檔再開可以編輯。
    #[test]
    fn tags_after_a_deleted_line_move_to_the_line_before() {
        let text = "[00:01:00]海[00:02:00]\n[00:03:00]山[00:04:00]\n@Ruby1=海,うみ\n";
        let mut s = open_text(text, "lrc");
        let main = s.document().main_track().unwrap();
        let (t, first, last) = (main.id, main.lines[0].id, main.lines[1].id);
        assert_eq!(s.document().meta.tags[0].after_line, Some(last));
        s.select(Selection::at(t, last, Station::Unit(0)));
        let plan = s.line_plan(super::super::LineAction::Delete).unwrap();
        s.line_commit(plan.revision).unwrap();
        assert_eq!(s.document().meta.tags[0].after_line, Some(first));
        let project = s
            .project_snapshot(None)
            .write(&crate::project::Limits::default())
            .unwrap();
        let back = crate::project::read(&project, &crate::project::Limits::default()).unwrap();
        assert_eq!(back.read_only(), None);
        assert_eq!(back.doc.meta.tags[0].after_line, Some(first));
        s.undo().unwrap();
        assert_eq!(s.document().meta.tags[0].after_line, Some(last));
        let out = String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
        assert_eq!(out, text);
        s.redo().unwrap();
        assert_eq!(s.document().meta.tags[0].after_line, Some(first));
    }

    /// 全部還原之後手動指定「原文、假名」：假名行自己的時間、對不上的整行假名都要合結構規則，存成專案檔再開可以編輯。
    #[test]
    fn kana_lines_assigned_by_hand_keep_the_project_editable() {
        use crate::edit::songrecord::GroupRole;
        let timed = "[00:01.00]<00:01.00>海<00:01.30>を<00:01.60>見<00:01.90>る<00:02.20>\n[00:01.00]<00:01.00>う<00:01.20>み<00:01.40>を<00:01.60>み<00:01.80>る<00:02.00>\n[00:04.00]<00:04.00>山<00:04.30>に<00:04.60>登<00:04.90>る<00:05.20>\n[00:04.00]<00:04.00>や<00:04.20>ま<00:04.40>に<00:04.60>の<00:04.80>ぼ<00:05.00>る<00:05.20>\n";
        let unlike = "[00:01.00]海を見る\n[00:01.00]看海\n[00:04.00]山に登る\n[00:04.00]爬山\n[00:07.00]空が青い\n[00:07.00]天空很藍\n";
        for text in [timed, unlike] {
            let mut s = open_text(text, "lrc");
            if let Ok(plan) = s.revert_all_plan() {
                s.revert_commit(plan.revision).unwrap();
            }
            let plan = s.roles_plan(&[GroupRole::Main, GroupRole::Kana]).unwrap();
            s.convention_commit(plan.revision).unwrap();
            let bad = crate::validate::check_structure(s.document());
            assert!(bad.is_empty(), "{bad:?}");
            let limits = crate::project::Limits::default();
            let file = s.project_snapshot(None).write(&limits).unwrap();
            assert_eq!(
                crate::project::read(&file, &limits).unwrap().read_only(),
                None
            );
        }
    }

    /// 振假名語法的 ASS：有讀音的字後面加的字、一個單位裡的第二份讀音，存回之後都還在。
    #[test]
    fn furigana_ass_keeps_added_text_and_every_reading() {
        let text = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\\k50}海|うみ{\\k50}を{\\k100}見|み{\\k50}る\n";
        let kana = |s: &Session| -> (String, Vec<String>) {
            let l = &s.document().main_track().unwrap().lines;
            let l = l.iter().find(|l| !l.words.is_empty()).unwrap();
            (
                l.words.iter().map(|w| w.text.as_str()).collect(),
                l.words
                    .iter()
                    .flat_map(|w| w.readings.iter().map(|r| r.text.clone()))
                    .collect(),
            )
        };
        let start = || {
            let mut s = open_text(text, "ass");
            let main = s.document().main_track().unwrap();
            let line = main.lines.iter().find(|l| !l.words.is_empty()).unwrap();
            let at = (main.id, line.id);
            s.select(Selection::at(at.0, at.1, Station::Unit(0)));
            s
        };
        let back = |s: &Session| {
            let out = write(s, s.export_format(), ExportChoice::default());
            let out = String::from_utf8(out).unwrap();
            (kana(&open_text(&out, "ass")), out)
        };
        let mut s = start();
        let plan = s
            .seg_plan(
                SegAction::EditText {
                    text: "海辺を見る".into(),
                    drop: Vec::new(),
                },
                &Rules::default(),
            )
            .unwrap();
        s.seg_commit(plan.revision).unwrap();
        let (got, out) = back(&s);
        assert_eq!(got.0, "海辺を見る", "{out}");
        assert_eq!(got.1, ["うみ", "み"], "{out}");
        // 全部併成一個單位：兩份讀音都在
        let mut s = start();
        for _ in 0..3 {
            let line = s.selection().line.unwrap();
            s.select(Selection::at(line.0, line.1, Station::Unit(1)));
            let plan = s.seg_plan(SegAction::MergePrev, &Rules::default()).unwrap();
            s.seg_commit(plan.revision).unwrap();
        }
        assert_eq!(kana(&s).1, ["うみ", "み"]);
        let (got, out) = back(&s);
        assert_eq!(got.0, "海を見る", "{out}");
        assert_eq!(got.1, ["うみ", "み"], "{out}");
    }

    /// 假名行有自己的時間時，輸入對起來會跨好幾個字的整行假名：文件照樣合結構規則，蓋掉的時間算在會丟的裡面。
    #[test]
    fn typed_kana_that_spans_units_leaves_no_reading_underneath() {
        let text = "[00:01.00]<00:01.00>海<00:01.30>を<00:01.60>見<00:01.90>る<00:02.20>\n[00:01.00]<00:01.00>う<00:01.20>み<00:01.40>を<00:01.60>み<00:01.80>る<00:02.00>\n[00:04.00]<00:04.00>山<00:04.30>に<00:04.60>登<00:04.90>る<00:05.20>\n[00:04.00]<00:04.00>や<00:04.20>ま<00:04.40>に<00:04.60>の<00:04.80>ぼ<00:05.00>る<00:05.20>\n";
        let mut s = open_text(text, "lrc");
        let main = s.document().main_track().unwrap();
        let line = main
            .lines
            .iter()
            .find(|l| l.words.first().is_some_and(|w| w.text == "山"))
            .unwrap();
        s.select(Selection::at(main.id, line.id, Station::Unit(0)));
        let plan = s.kana_line_plan("やまににのぼる").unwrap();
        assert!(plan.lost > 0, "蓋掉的時間要說");
        s.reading_commit(plan.revision).unwrap();
        let bad = crate::validate::check_structure(s.document());
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// 依慣例辨識把一行併進讀音、搬到翻譯軌、當成圖層之後，配對到它的別軌的行改配，文件合結構規則。
    #[test]
    fn recognizing_again_keeps_pairs_and_every_line() {
        use super::super::tracks::TrackSpec;
        use crate::ir::TrackRole;
        let ok = |s: &Session| {
            let bad = crate::validate::check_structure(s.document());
            assert!(bad.is_empty(), "{bad:?}");
        };
        let find = |s: &Session, text: &str| {
            let main = s.document().main_track().unwrap();
            let is = |l: &&crate::ir::Line| {
                l.words.iter().map(|w| w.text.as_str()).collect::<String>() == text
            };
            (main.id, main.lines.iter().find(is).unwrap().id)
        };
        let revert = |s: &mut Session| {
            let plan = s.revert_all_plan().unwrap();
            s.revert_commit(plan.revision).unwrap();
        };
        let recognize = |s: &mut Session| {
            let opts = crate::settings::Settings::default().recognize_options();
            s.convention_run(&opts).unwrap();
            let plan = s.convention_plan(&[]).unwrap();
            s.convention_commit(plan.revision).unwrap();
        };
        let add = |s: &mut Session, role: TrackRole, under: &str, text: &str| {
            let spec = TrackSpec {
                role,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                order: None,
            };
            let track = s.add_track(&spec).unwrap().0;
            let main = find(s, under).1;
            s.add_pair_line(track, main, text, &Rules::default())
                .unwrap()
                .0
        };
        let pair = |s: &Session, line: crate::ir::Id| {
            let mut all = s.document().tracks.iter().flat_map(|t| &t.lines);
            all.find(|l| l.id == line).unwrap().pair
        };
        // 假名行有翻譯：改配到原文
        let text = "[00:01.00]海を見る\n[00:05.00]山に登る\n[00:05.00]やまにのぼる\n[00:09.00]空が青い\n[00:09.00]そらがあおい\n[00:13.00]風が吹く\n";
        let mut s = open_text(text, "lrc");
        revert(&mut s);
        let line = add(&mut s, TrackRole::Translation, "やまにのぼる", "攀登高山");
        recognize(&mut s);
        ok(&s);
        assert_eq!(pair(&s, line), Some(find(&s, "山に登る").1));
        // 認成翻譯搬走的那一行有同時歌詞：改配到它的原文
        let text = "[00:01.00]海を見る\n[00:01.00]看見大海\n[00:05.00]山に登る\n[00:05.00]攀登高山\n[00:09.00]空が青い\n[00:09.00]天空很藍\n";
        let mut s = open_text(text, "lrc");
        revert(&mut s);
        let line = add(&mut s, TrackRole::Simultaneous, "攀登高山", "あああ");
        recognize(&mut s);
        ok(&s);
        assert_eq!(pair(&s, line), Some(find(&s, "山に登る").1));
        // 貼上一模一樣的一句：兩句都留著
        let text = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,海を見る\nDialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,山に登る\n";
        let mut s = open_text(text, "ass");
        let (track, line) = find(&s, "山に登る");
        s.select(Selection::at(track, line, Station::Head));
        let clip = s.copy_clip().unwrap();
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        let opts = crate::settings::Settings::default().recognize_options();
        if s.convention_run(&opts).is_ok()
            && let Ok(plan) = s.convention_plan(&[])
        {
            s.convention_commit(plan.revision).unwrap();
        }
        ok(&s);
        let out = String::from_utf8(write(&s, s.export_format(), ExportChoice::default())).unwrap();
        assert_eq!(out.matches("山に登る").count(), 2, "{out}");
    }

    /// 同一組的第二行是空的、指定成假名行：拿掉那一行，不留空的假名。
    #[test]
    fn an_empty_line_assigned_as_kana_is_just_removed() {
        use crate::edit::songrecord::GroupRole;
        let text = "[00:01.00]海を見る\n[00:01.00]うみをみる\n[00:05.00]山に登る\n[00:05.00]<00:05.00>\n[00:09.00]空が青い\n[00:09.00]そらがあおい\n";
        let mut s = open_text(text, "lrc");
        if let Ok(plan) = s.revert_all_plan() {
            s.revert_commit(plan.revision).unwrap();
        }
        let plan = s.roles_plan(&[GroupRole::Main, GroupRole::Kana]).unwrap();
        s.convention_commit(plan.revision).unwrap();
        let bad = crate::validate::check_structure(s.document());
        assert!(bad.is_empty(), "{bad:?}");
        let main = s.document().main_track().unwrap();
        assert!(main.lines.iter().all(|l| l.reading_unaligned.is_none()));
    }

    /// 沒有讀音的歌：不管讀音選什麼（ASS 的預設就是雙行，換格式時也會帶過來），每一種格式都是一句寫一次。
    #[test]
    fn without_readings_no_format_writes_a_line_twice() {
        use crate::formats::write::{ReadingOutput, SubtitleLayout};
        let s = open_text(
            "[00:01.00]alpha\n[00:03.00]bravo\n[00:05.00]charlie\n",
            "lrc",
        );
        for to in FormatId::ORDER {
            for reading in [
                ReadingOutput::DualLine,
                ReadingOutput::Both,
                ReadingOutput::Ruby,
                ReadingOutput::None,
            ] {
                for layout in [SubtitleLayout::Same, SubtitleLayout::Separate] {
                    let choice = ExportChoice {
                        reading: Some(reading),
                        subtitle_layout: Some(layout),
                        ..ExportChoice::default()
                    };
                    let out = String::from_utf8(write(&s, Found::Builtin(to), choice)).unwrap();
                    for w in ["alpha", "bravo", "charlie"] {
                        assert_eq!(
                            out.matches(w).count(),
                            1,
                            "{} {reading:?} {layout:?}\n{out}",
                            to.as_str()
                        );
                    }
                }
            }
        }
    }

    /// 雙行的檔寫成別種格式：讀音那一行不能帶著原格式的寫法（SRT 的時間行、WebVTT 的行內時間、LRC 的標籤、ASS 的 `\\k`）。
    #[test]
    fn readings_do_not_carry_the_notation_of_the_source_format() {
        use crate::formats::write::{ReadingOutput, SubtitleLayout};
        const LINES: [(&str, &str); 3] = [
            ("海を見る", "うみをみる"),
            ("山に登る", "やまにのぼる"),
            ("空が青い", "そらがあおい"),
        ];
        // 一個字一個時間：`f(秒, 第幾個字, 字)`
        let timed = |t: usize, text: &str, f: &dyn Fn(usize, usize, char) -> String| -> String {
            text.chars().enumerate().map(|(k, c)| f(t, k, c)).collect()
        };
        let lrc = |t: usize, k: usize, c: char| format!("<00:{t:02}.{:02}>{c}", k * 10);
        let vtt = |t: usize, k: usize, c: char| format!("<00:{t:02}.{:03}>{c}", k * 100);
        let ass = |_: usize, _: usize, c: char| format!("{{\\k10}}{c}");
        let each = |f: &dyn Fn(usize, &str) -> String| -> String {
            LINES
                .iter()
                .enumerate()
                .flat_map(|(i, (a, b))| [f(3 * i + 1, a), f(3 * i + 1, b)])
                .collect()
        };
        let head = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let sources = [
            ("lrc", each(&|t, x| format!("[00:{t:02}.00]{x}\n"))),
            (
                "lrc",
                each(&|t, x| format!("[00:{t:02}.00]{}\n", timed(t, x, &lrc))),
            ),
            (
                "srt",
                each(&|t, x| format!("{t}\n00:00:{t:02},000 --> 00:00:{:02},000\n{x}\n\n", t + 2)),
            ),
            (
                "vtt",
                format!(
                    "WEBVTT\n\n{}",
                    each(&|t, x| format!(
                        "00:{t:02}.000 --> 00:{:02}.000\n{}\n\n",
                        t + 2,
                        timed(t, x, &vtt)
                    ))
                ),
            ),
            (
                "vtt",
                format!(
                    "WEBVTT\n\n{}",
                    LINES
                        .iter()
                        .enumerate()
                        .map(|(i, (a, b))| {
                            let t = 3 * i + 1;
                            format!(
                                "00:{t:02}.000 --> 00:{:02}.000\n{}\n{}\n\n",
                                t + 2,
                                timed(t, a, &vtt),
                                timed(t, b, &vtt)
                            )
                        })
                        .collect::<String>()
                ),
            ),
            (
                "ass",
                format!(
                    "{head}{}",
                    each(&|t, x| format!(
                        "Dialogue: 0,0:00:{t:02}.00,0:00:{:02}.00,Default,,0,0,0,,{}\n",
                        t + 2,
                        timed(t, x, &ass)
                    ))
                ),
            ),
        ];
        let mut tried = 0;
        for (ext, text) in &sources {
            let s = open_text(text, ext);
            let main = s.document().main_track().unwrap();
            let sung = main.lines.iter().filter(|l| !l.words.is_empty()).count();
            assert_eq!(sung, 3, "{ext}：認出雙行");
            for to in [FormatId::Srt, FormatId::Vtt, FormatId::Ass] {
                for reading in [
                    None,
                    Some(ReadingOutput::DualLine),
                    Some(ReadingOutput::Both),
                ] {
                    for layout in [
                        None,
                        Some(SubtitleLayout::Same),
                        Some(SubtitleLayout::Separate),
                    ] {
                        let choice = ExportChoice {
                            reading,
                            subtitle_layout: layout,
                            ..ExportChoice::default()
                        };
                        let out = String::from_utf8(write(&s, Found::Builtin(to), choice)).unwrap();
                        let what = format!("{ext} → {} {reading:?} {layout:?}\n{out}", to.as_str());
                        // 各格式自己的寫法以外的，一個都不能有
                        let (time, tag, cue) = match to {
                            FormatId::Srt => (".000 -->", "<0", "{\\"),
                            FormatId::Vtt => (",000 -->", "[0", "{\\"),
                            _ => ("-->", "<0", "[0"),
                        };
                        for wrong in [time, tag, cue, "[00:"] {
                            assert!(!out.contains(wrong), "多了 {wrong}：{what}");
                        }
                        if reading.is_some() {
                            // 逐字的 WebVTT、ASS 一個字一個標籤：拿掉標籤再找
                            let mut plain = String::new();
                            let mut depth = 0;
                            for c in out.chars() {
                                match c {
                                    '<' | '{' => depth += 1,
                                    '>' | '}' if depth > 0 => depth -= 1,
                                    _ if depth == 0 => plain.push(c),
                                    _ => {}
                                }
                            }
                            assert!(plain.contains("うみをみる"), "{what}");
                        }
                        tried += 1;
                    }
                }
            }
        }
        assert_eq!(tried, 6 * 3 * 3 * 3);
    }

    /// 沒編輯過的檔用設定的預設寫回原格式：每一種格式都照原檔輸出（照重新產生的話，編號、空行會不同）。
    #[test]
    fn unedited_files_of_every_format_are_written_back_as_they_were() {
        for (ext, text) in [
            ("lrc", "[00:03.00][00:01.00]あい\n[00:05.00]うえ\n"),
            (
                "srt",
                "7\n00:00:01,000 --> 00:00:02,000\nhello\n\n\n9\n00:00:03,000 --> 00:00:04,000\nworld\n",
            ),
            (
                "vtt",
                "WEBVTT\n\n\n00:01.000 --> 00:02.000\nhello\n\n00:03.000 --> 00:04.000\nworld",
            ),
            (
                "ass",
                "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,world\n",
            ),
        ] {
            let s = open_text(text, ext);
            assert!(s.unedited(), "{ext}");
            // 設定的預設和讀入時的寫法只差雙行冗餘摺疊（多一欄不同，照原檔輸出的條件就永遠不成立）
            let Found::Builtin(f) = s.export_format() else {
                unreachable!()
            };
            let mut mine = Settings::default().write_options(s.document(), f);
            let source = WriteOptions::from_source(s.document(), f);
            mine.dual_fold = source.dual_fold;
            assert_eq!(mine, source, "{ext}");
            let out = write(&s, s.export_format(), ExportChoice::default());
            assert_eq!(String::from_utf8(out).unwrap(), text, "{ext}");
        }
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

    /// 只有文字的歌詞打了逐字時間之後，預設改成記得住的格式；沒有逐字時間、或開的本來就是別的格式時照原檔。
    #[test]
    fn text_with_new_word_times_defaults_to_a_format_that_keeps_them() {
        let open = |text: &str| {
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
        };
        let tap = |s: &mut Session| {
            let main = s.document().main_track().unwrap();
            let (t, l) = (main.id, main.lines[0].id);
            s.select(Selection::at(t, l, Station::Unit(1)));
            s.apply_time(TimeAction::Set {
                station: Station::Unit(1),
                eff: 1600,
            })
            .unwrap();
        };
        let a2 = Found::Builtin(FormatId::A2);
        let mut plain = open("[00:01.00]あい\n[00:03.00]うえ\n");
        let simple = plain.default_export_format(&Settings::default());
        assert_eq!(simple, Found::Builtin(FormatId::Simple));
        let all = SegAction::Reseg {
            all: true,
            include_manual: true,
        };
        let cut = plain.seg_plan(all, &Rules::default()).unwrap();
        plain.seg_commit(cut.revision).unwrap();
        // 只切開、還沒打時間：沒有東西會失去，照原檔
        assert_eq!(plain.default_export_format(&Settings::default()), simple);
        tap(&mut plain);
        assert_eq!(plain.default_export_format(&Settings::default()), a2);
        // 設定的格式記得住就用設定的；記不住的（SRT、Simple）還是 A2
        for (set, want) in [
            ("spec", Found::Builtin(FormatId::Spec)),
            ("srt", a2.clone()),
            ("simple", a2),
        ] {
            let got = plain.default_export_format(&settings_with(set));
            assert_eq!(got, want, "{set}");
        }
        // 本來就是記得住的格式：照原檔
        let mut words = open(TEXT);
        tap(&mut words);
        let kept = words.default_export_format(&Settings::default());
        assert_eq!(kept, Found::Builtin(FormatId::A2));
        assert_eq!(words.default_export_format(&settings_with("spec")), kept);
    }

    fn settings_with(format: &str) -> Settings {
        let mut settings = Settings::default();
        settings.output.format = format.into();
        settings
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
