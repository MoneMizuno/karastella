//! 寫檔的共通部分（`docs/spec/formats/README.md` §8；契約見 ir-reference §9）：
//! 寫檔選項、輸出、會失去的分類、WriteError、編碼。
//!
//! 雙行、行內的翻譯、插成獨立的行：LRC 系列在 `lrc_write`（lrc-family §7.1、§7.4、§7.5），字幕格式共用
//! `sublayout`（README §10.3）；另存的翻譯檔在 `separate`。

use std::collections::{BTreeMap, HashMap, HashSet};

use encoding_rs::{EncoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE};

use crate::diag::{ArgValue, Diagnostic, Location};
use crate::formats::FormatId;
use crate::ir::Newline;

/// 讀音輸出（README §8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingOutput {
    /// ルビ（LRC 系列是 `@Ruby`）。
    Ruby,
    /// 雙行：每一行後面接一行假名行（lrc-family §7.4）。
    DualLine,
    /// ルビ與雙行都寫。
    Both,
    /// 不輸出：讀音列入 `loss.reading`。
    None,
}

impl ReadingOutput {
    /// 包含ルビ。
    pub fn ruby(self) -> bool {
        matches!(self, ReadingOutput::Ruby | ReadingOutput::Both)
    }

    /// 包含雙行。
    pub fn dual(self) -> bool {
        matches!(self, ReadingOutput::DualLine | ReadingOutput::Both)
    }
}

/// 翻譯與羅馬字的輸出（README §8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationOutput {
    /// 行內：接在配對的主軌行後面（lrc-family §7.5）。
    Inline,
    /// 另存：每一條軌另寫一個檔。
    Separate,
    /// 不輸出：列入 `loss.unpaired_line`。
    None,
}

/// 要輸出的翻譯軌、羅馬字軌（README §8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSelect {
    /// 預設：讀入時辨識出行內的翻譯（`recognize.translation`）就全部輸出，否則第一條翻譯軌與所有羅馬字軌。
    Auto,
    /// 全部。
    All,
    /// 這一條翻譯軌與所有羅馬字軌（每次匯出選，不存設定）；那條軌已經不在時照 `Auto`。
    One(crate::ir::Id),
}

impl TrackSelect {
    /// 選項的寫法：`auto`、`all`、`track:<軌的識別碼>`；看不懂時 None。
    #[must_use]
    pub fn parse(s: &str) -> Option<TrackSelect> {
        Some(match s {
            "auto" => TrackSelect::Auto,
            "all" => TrackSelect::All,
            _ => TrackSelect::One(crate::ir::Id::new(s.strip_prefix("track:")?.parse().ok()?)?),
        })
    }

    /// [`TrackSelect::parse`] 的反方向。
    #[must_use]
    pub fn key(self) -> String {
        match self {
            TrackSelect::Auto => "auto".into(),
            TrackSelect::All => "all".into(),
            TrackSelect::One(id) => format!("track:{}", id.get()),
        }
    }
}

/// 字幕格式的翻譯與假名行（README §10.3、§10.12 S-5）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleLayout {
    /// 同一個 cue：接在主歌詞的文字後面（ASS 用 `\N`）。
    Same,
    /// 各自一個 cue（ASS：各自一個事件）。
    Separate,
}

/// 同時歌詞軌（README §8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimultaneousOutput {
    /// 插成獨立的行（lrc-family §7.1 第 2 點之 5、§7.5）。
    Insert,
    /// 不輸出：列入 `loss.track`。
    None,
}

/// 演唱者前綴（lrc-family §7.6）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefixOutput {
    Keep,
    Rebuild,
    None,
}

/// 偏移（lrc-family §7.8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetOutput {
    KeepTag,
    Apply,
}

/// 小數位數（lrc-family §7.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decimals {
    Auto,
    /// A2、Simple LRC 0～3（0＝只寫到秒）；點毫秒 1～3。仕様書不用。
    Fixed(u8),
}

/// ASS 的樣式（ass §7.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssStyles {
    /// 沿用原檔（讀入來源是 ASS 時的預設）。
    Keep,
    /// 本工具的樣式組（其他來源與新文件的預設）。
    Tool,
}

/// ASS 的卡拉 OK 效果（ass §7.4 第 6 點）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssKaraoke {
    Keep,
    Kf,
    K,
    Ko,
}

/// 換行（README §8.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::Crlf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }
}

/// 行尾空白（lrc-family §7.7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrailingSpace {
    Keep,
    Strip,
    Add,
}

/// 寫檔選項（README §8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteOptions {
    pub format: FormatId,
    pub reading: ReadingOutput,
    /// 讀音以括號內嵌（README §8.2、§10.4；WebVTT、ASS）：讀音輸出裡的「ルビ」改寫成括號內嵌。
    /// SRT 固定是括號內嵌，不看這個選項。
    pub reading_bracket: bool,
    /// 雙行冗餘摺疊（README §8.2）。
    pub dual_fold: bool,
    pub translation: TranslationOutput,
    pub tracks: TrackSelect,
    /// 字幕格式的翻譯與假名行（README §10.3）。
    pub subtitle_layout: SubtitleLayout,
    pub simultaneous: SimultaneousOutput,
    pub prefix: PrefixOutput,
    pub offset: OffsetOutput,
    pub decimals: Decimals,
    pub encoding: &'static Encoding,
    pub bom: bool,
    pub newline: LineEnding,
    pub guard_space: bool,
    pub trailing_space: TrailingSpace,
    /// 強調輸出成粗體（ASS、WebVTT、SRT；srt §11 SRT-2）。
    pub emphasis_bold: bool,
    /// 修正播放器讀不了的寫法（字幕格式；README §10.8）。
    pub fix_player: bool,
    /// 寫出語言標記（WebVTT；webvtt §11 VTT-2）：讀入來源不是 WebVTT 時把主軌的語言寫成每個 cue 的 `<lang>`。
    pub lang_tags: bool,
    pub ass_styles: AssStyles,
    pub ass_karaoke: AssKaraoke,
    /// 推算結束時的上限（`[timing] last_word_cap_ms`，ir-reference §5.2；字幕格式的 cue 結束用）。
    pub last_word_cap_ms: i64,
    /// 接演唱者的分隔符（`[metadata] artist_join_separator`）：只有結構化欄位、沒有標籤的演唱者
    /// 寫成標籤時用（ir-reference §4.2）。
    pub artist_join: JoinSep,
}

/// 接演唱者的分隔符（settings §8.4：最長 16 字）。存成固定長度，`WriteOptions` 才能維持 `Copy`。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JoinSep {
    len: u8,
    buf: [u8; 64],
}

impl JoinSep {
    /// 預設「、」。
    pub const DEFAULT: JoinSep = {
        let mut buf = [0u8; 64];
        buf[0] = 0xE3;
        buf[1] = 0x80;
        buf[2] = 0x81;
        JoinSep { len: 3, buf }
    };

    /// 超過 16 字時 None。
    pub fn new(s: &str) -> Option<JoinSep> {
        if s.chars().count() > 16 {
            return None;
        }
        let b = s.as_bytes();
        let mut buf = [0u8; 64];
        buf[..b.len()].copy_from_slice(b);
        Some(JoinSep {
            len: u8::try_from(b.len()).ok()?,
            buf,
        })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..usize::from(self.len)]).unwrap_or("、")
    }
}

impl std::fmt::Debug for JoinSep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl WriteOptions {
    /// 新文件的預設（README §8.2）。BOM 與換行的預設在設定彙整時定；這裡先用 UTF-8 不帶 BOM、LF。
    pub fn new(format: FormatId) -> WriteOptions {
        WriteOptions {
            format,
            // SRT 沒有ルビ：預設不輸出（README §10.12 S-8）；ASS 的預設是雙行（ASS-2）
            reading: match format {
                FormatId::Srt => ReadingOutput::None,
                FormatId::Ass => ReadingOutput::DualLine,
                _ => ReadingOutput::Ruby,
            },
            reading_bracket: false,
            dual_fold: true,
            translation: TranslationOutput::Inline,
            tracks: TrackSelect::Auto,
            // 沒有紀錄時 SRT、WebVTT 是同一個 cue，ASS 是各自一個事件（README §10.3）
            subtitle_layout: if format == FormatId::Ass {
                SubtitleLayout::Separate
            } else {
                SubtitleLayout::Same
            },
            simultaneous: SimultaneousOutput::Insert,
            prefix: PrefixOutput::Keep,
            offset: OffsetOutput::KeepTag,
            decimals: Decimals::Auto,
            encoding: UTF_8,
            bom: false,
            newline: LineEnding::Lf,
            guard_space: false,
            trailing_space: TrailingSpace::Keep,
            emphasis_bold: false,
            fix_player: false,
            lang_tags: false,
            ass_styles: AssStyles::Tool,
            ass_karaoke: AssKaraoke::Kf,
            last_word_cap_ms: crate::time::TimeContext::DEFAULT_CAP_MS,
            artist_join: JoinSep::DEFAULT,
        }
    }

    /// 有讀入來源時：沿用原檔的寫法（ir-reference §9、§12 IR-14）；沒有紀錄的照內建預設。
    pub fn from_source(doc: &crate::ir::Document, format: FormatId) -> WriteOptions {
        WriteOptions::from_source_with(doc, format, WriteOptions::new(format))
    }

    /// 每個選項都和讀入時的寫法相同（原檔位元組捷徑的條件，ir-reference §9）。原檔不是雙行檔時不看雙行冗餘摺疊：
    /// 它在原檔裡沒有對應的寫法，設定的預設又和 [`WriteOptions::new`] 不同，比了就永遠不相同。
    pub(crate) fn same_as_source(&self, doc: &crate::ir::Document) -> bool {
        let mut d = WriteOptions::from_source(doc, self.format);
        let dual = doc.source.as_ref().is_some_and(|s| {
            s.options.get("recognize.dual_line").map(String::as_str) == Some("on")
        });
        if !dual {
            d.dual_fold = self.dual_fold;
        }
        *self == d
    }

    /// 有讀入來源時：原檔的寫法 ＞ `base`（設定算出的新文件預設，settings §8.2）。
    pub fn from_source_with(
        doc: &crate::ir::Document,
        format: FormatId,
        base: WriteOptions,
    ) -> WriteOptions {
        let mut o = base;
        let Some(src) = &doc.source else {
            return o;
        };
        if let Some(e) = src
            .encoding
            .as_deref()
            .and_then(|l| Encoding::for_label(l.as_bytes()))
        {
            o.encoding = e;
        }
        o.bom = src.bom.unwrap_or(o.bom);
        o.newline = match src.newline {
            Some(Newline::Crlf) => LineEnding::Crlf,
            Some(Newline::Cr) => LineEnding::Cr,
            Some(Newline::Lf) => LineEnding::Lf,
            _ => o.newline,
        };
        // 行尾守護空格、行尾空白：LRC 系列的讀入來源記了原檔的寫法（lrc-family §7.7）
        if matches!(src.format.as_str(), "a2" | "spec" | "dot" | "simple") {
            o.guard_space = src.options.get("lrc.guard_space").map(String::as_str) == Some("on");
            o.trailing_space =
                if src.options.get("lrc.trailing_space").map(String::as_str) == Some("add") {
                    TrailingSpace::Add
                } else {
                    TrailingSpace::Keep
                };
        }
        // ASS：讀入來源是 ASS 時沿用樣式與卡拉 OK 效果
        if format == FormatId::Ass && src.format == "ass" {
            o.ass_styles = AssStyles::Keep;
            o.ass_karaoke = AssKaraoke::Keep;
        }
        // 字幕格式的排法照原檔（recognize.subtitle_layout）
        match src
            .options
            .get("recognize.subtitle_layout")
            .map(String::as_str)
        {
            Some("same") => o.subtitle_layout = SubtitleLayout::Same,
            Some("separate") => o.subtitle_layout = SubtitleLayout::Separate,
            _ => {}
        }
        // 讀入時辨識出雙行假名行就是雙行；原檔也有ルビ就是兩者（ir-reference §9）
        {
            let opt = |k: &str| src.options.get(k).map(String::as_str);
            if opt("recognize.dual_line") == Some("on") {
                // 原檔的ルビ：`@Ruby`、WebVTT 的 `<ruby>`（ir-reference §9）
                let ruby_dict = doc.meta.tags.iter().any(|t| {
                    t.origin == crate::ir::TagOrigin::Spec
                        && t.key.to_ascii_lowercase().starts_with("ruby")
                }) || doc.tracks.iter().flat_map(|t| t.lines.iter()).any(|l| {
                    l.format_attrs
                        .get("vtt.markup")
                        .is_some_and(|m| m.to_ascii_lowercase().contains("<ruby"))
                });
                o.reading = if ruby_dict {
                    ReadingOutput::Both
                } else {
                    ReadingOutput::DualLine
                };
            }
            // 原檔的寫法優先於設定（IR-14）：設定的預設不摺，原檔摺過的照樣摺。
            // 雙行檔沒有紀錄（沒有主行沒有可讀段的組）時，原檔沒替沒有讀音的行另寫假名行：照原檔摺，不多寫一行
            match opt("recognize.dual_fold") {
                Some("off") => o.dual_fold = false,
                Some("on") => o.dual_fold = true,
                _ if opt("recognize.dual_line") == Some("on") => o.dual_fold = true,
                _ => {}
            }
        }
        // WebVTT 一律 UTF-8（webvtt §6.1）
        if format == FormatId::Vtt {
            o.encoding = UTF_8;
        }
        // ASS 的讀音照 ASS-2：ルビ、兩者 → 雙行；讀入來源是有振假名語法的 ASS 時才是ルビ
        // （同時有假名行事件時是兩者）。來源有沒有振假名語法看行的原文與模板（平移會清掉原文、模板留著）：
        // 開檔之後才加的讀音、分行分出來的行也沒有 reading_raw，不能只看這個
        if format == FormatId::Ass {
            let furigana = src.format == "ass"
                && doc.tracks.iter().flat_map(|t| t.lines.iter()).any(|l| {
                    !l.format_attrs.contains_key("reading_raw")
                        && l.words.iter().any(|w| !w.readings.is_empty())
                        && (l.raw.as_deref().is_some_and(has_furigana)
                            || l.format_attrs
                                .get("ass.markup")
                                .is_some_and(|m| has_furigana(m)))
                });
            let dual = src.options.get("recognize.dual_line").map(String::as_str) == Some("on");
            // 原檔沒有假名行事件：之後加了讀音，沒有讀音的行照樣是一行，不多寫一個一樣的事件
            if src.format == "ass" && !dual {
                o.dual_fold = true;
            }
            o.reading = match (furigana, dual, o.reading) {
                (true, true, _) => ReadingOutput::Both,
                (true, false, _) => ReadingOutput::Ruby,
                (false, _, ReadingOutput::Ruby | ReadingOutput::Both) => ReadingOutput::DualLine,
                (false, _, r) => r,
            };
        }
        // WebVTT 一律 UTF-8（webvtt §6.1）
        if format == FormatId::Vtt {
            o.encoding = UTF_8;
        }
        // SRT 沒有ルビ：算出來的「ルビ」那一份不寫（README §10.12 S-8）
        if format == FormatId::Srt {
            o.reading = match o.reading {
                ReadingOutput::Ruby => ReadingOutput::None,
                ReadingOutput::Both => ReadingOutput::DualLine,
                r => r,
            };
        }
        o
    }
}

/// ASS 事件的原文裡有振假名語法（`{\k…}親文字|讀音`）。
fn has_furigana(text: &str) -> bool {
    text.contains(['|', '｜']) && (text.contains("\\k") || text.contains("\\K"))
}

/// 輸出檔的用途。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRole {
    Main,
    /// 另存的翻譯（或羅馬字）檔：那一條軌（lrc-family §7.5）。
    Translation(crate::ir::Id),
}

/// 一個輸出檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutFile {
    pub role: FileRole,
    /// 建議的副檔名（不含點）。
    pub ext: String,
    /// 建議的檔名後綴（加在主檔名與副檔名之間，不含點；例：`zh-Hant`）；主檔是 None。
    pub suffix: Option<String>,
    pub bytes: Vec<u8>,
}

/// 會失去的一類（diagnostics §3.2）：完整的位置清單，照 IR 的位置排序。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    pub code: String,
    pub count: usize,
    pub positions: Vec<Location>,
}

/// 位置的排序鍵：（軌的順序、行的順序、單位的順序、tags 的索引）；沒有的排在前面。
pub type PosKey = (usize, usize, usize, usize);

/// 收集會失去的資訊。
#[derive(Debug, Default)]
pub struct Losses {
    map: BTreeMap<&'static str, LossGroup>,
}

/// 一類會失去的資訊：照加入順序的清單，與已經有的位置（查有沒有列過用）。
#[derive(Debug, Default)]
struct LossGroup {
    list: Vec<(PosKey, Location)>,
    keys: HashSet<PosKey>,
}

impl Losses {
    /// 同一類在同一個位置只列一次。
    pub fn add(&mut self, code: &'static str, key: PosKey, at: Location) {
        let v = self.map.entry(code).or_default();
        if v.keys.insert(key) {
            v.list.push((key, at));
        }
    }

    /// 這一類在這個位置已經列過。
    pub fn has(&self, code: &str, key: PosKey) -> bool {
        self.map.get(code).is_some_and(|v| v.keys.contains(&key))
    }

    /// 只留下 `keep` 回傳 true 的位置。
    pub fn retain(&mut self, mut keep: impl FnMut(&str, PosKey) -> bool) {
        for (code, v) in &mut self.map {
            v.list.retain(|x| keep(code, x.0));
            v.keys = v.list.iter().map(|x| x.0).collect();
        }
        self.map.retain(|_, v| !v.list.is_empty());
    }

    /// 拿掉一種代碼。
    #[must_use]
    pub fn without(mut self, code: &str) -> Losses {
        self.map.remove(code);
        self
    }

    /// 併進另一組（試寫成功時用）。
    pub fn append(&mut self, other: Losses) {
        for (code, v) in other.map {
            let g = self.map.entry(code).or_default();
            g.list.extend(v.list);
            g.keys.extend(v.keys);
        }
    }

    pub fn finish(self) -> Vec<Loss> {
        self.map
            .into_iter()
            .map(|(code, v)| {
                let mut v = v.list;
                v.sort_by_key(|x| x.0);
                // 同一個位置只列一次（不同的內部鍵可能指到同一個位置，例：L 與它的假名行事件）
                let mut seen = HashSet::new();
                let positions: Vec<Location> = v
                    .into_iter()
                    .map(|x| x.1)
                    .filter(|at| seen.insert(at.clone()))
                    .collect();
                Loss {
                    code: code.to_string(),
                    count: positions.len(),
                    positions,
                }
            })
            .collect()
    }
}

/// 沒有 IR 位置的會失去：只加計數（例：外掛文字裡寫不出的字、沒有標籤的曲目資訊），照代碼排序。
pub fn add_count(losses: &mut Vec<Loss>, code: &str, n: usize) {
    match losses.iter_mut().find(|l| l.code == code) {
        Some(l) => l.count += n,
        None => {
            losses.push(Loss {
                code: code.to_string(),
                count: n,
                positions: Vec::new(),
            });
            losses.sort_by(|a, b| a.code.cmp(&b.code));
        }
    }
}

/// 寫檔的結果。
#[derive(Clone, Debug)]
pub struct WriteOutput {
    pub files: Vec<OutFile>,
    pub losses: Vec<Loss>,
    /// 匯出提示（`export.*`，嚴重度一律資訊）。
    pub notices: Vec<Diagnostic>,
}

/// 寫檔失敗（diagnostics §3.2、§5.7）：列出所有違反的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteError {
    pub code: String,
    pub args: BTreeMap<String, ArgValue>,
    pub positions: Vec<Location>,
    pub message: String,
}

/// 編碼一行文字：寫不出的字（編了再解回來和原字不同）換成 `?`。回傳換掉的字數。
#[derive(Debug)]
pub struct Encoder {
    encoding: &'static Encoding,
    ok: HashMap<char, bool>,
}

impl Encoder {
    pub fn new(encoding: &'static Encoding) -> Encoder {
        Encoder {
            encoding,
            ok: HashMap::new(),
        }
    }

    fn writable(&mut self, c: char) -> bool {
        if self.encoding == UTF_8 || self.encoding == UTF_16LE || self.encoding == UTF_16BE {
            return true;
        }
        if c.is_ascii() && c != '\\' && c != '~' {
            return true;
        }
        let enc = self.encoding;
        *self.ok.entry(c).or_insert_with(|| {
            let mut buf = [0u8; 4];
            let s: &str = c.encode_utf8(&mut buf);
            let (bytes, _, unmappable) = enc.encode(s);
            if unmappable {
                return false;
            }
            let (back, malformed) = enc.decode_without_bom_handling(&bytes);
            !malformed && back == s
        })
    }

    /// 換掉寫不出的字，回傳（換好的文字、換掉的字數）。
    pub fn sanitize(&mut self, text: &str) -> (String, usize) {
        let mut out = String::with_capacity(text.len());
        let mut n = 0usize;
        for c in text.chars() {
            if self.writable(c) {
                out.push(c);
            } else {
                out.push('?');
                n += 1;
            }
        }
        (out, n)
    }

    /// 已經換好的整份文字 → 位元組（UTF-16 自己編，README §8.1）。
    pub fn encode(&self, text: &str, bom: bool) -> Vec<u8> {
        let e = self.encoding;
        let mut out = Vec::with_capacity(text.len() + 3);
        if e == UTF_16LE || e == UTF_16BE {
            let le = e == UTF_16LE;
            if bom {
                out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
            }
            for u in text.encode_utf16() {
                out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
            }
            return out;
        }
        if e == UTF_8 {
            if bom {
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            out.extend_from_slice(text.as_bytes());
            return out;
        }
        let mut enc = e.new_encoder();
        let mut rest = text;
        loop {
            let need = enc
                .max_buffer_length_from_utf8_without_replacement(rest.len())
                .unwrap_or(rest.len() * 4 + 16);
            let start = out.len();
            out.resize(start + need.max(16), 0);
            let (res, read, written) =
                enc.encode_from_utf8_without_replacement(rest, &mut out[start..], true);
            out.truncate(start + written);
            rest = &rest[read..];
            match res {
                EncoderResult::InputEmpty => break,
                EncoderResult::OutputFull => {}
                // sanitize 之後不會發生；保險起見寫成 `?`
                EncoderResult::Unmappable(_) => out.push(b'?'),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwritable_chars_become_question_marks() {
        let mut e = Encoder::new(encoding_rs::SHIFT_JIS);
        let (t, n) = e.sanitize("a¥b한c日");
        assert_eq!(
            (t.as_str(), n),
            ("a?b?c日", 2),
            "¥ 寫成 0x5C 讀回來是 \\，也算寫不出"
        );
        let bytes = e.encode(&t, true);
        assert_eq!(&bytes[..5], b"a?b?c", "Shift_JIS 沒有 BOM");
    }

    #[test]
    fn utf16_is_encoded_by_hand() {
        let e = Encoder::new(UTF_16LE);
        assert_eq!(e.encode("a", true), vec![0xFF, 0xFE, b'a', 0]);
        let e = Encoder::new(UTF_16BE);
        assert_eq!(e.encode("a", false), vec![0, b'a']);
    }
}
