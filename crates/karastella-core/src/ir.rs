//! IR（中間表現）的型別。權威定義：`docs/spec/ir-reference.md` §2～§4；
//! JSON 的寫法：同一份文件 §11 與 `docs/spec/ir.schema.json`。
//!
//! - 時間是標籤座標的整數毫秒（[`Ms`]），不先套用全曲偏移（§1 原則 1）。
//! - 型別只保證範圍與形狀；時間順序與跨物件的規則由 [`crate::validate`] 檢查（§6）。
//! - JSON：沒有值的欄位省略，不寫 null；false 與預設值省略；空陣列、空物件省略（§11）。
//!   這裡的反序列化是**嚴格版**（看不懂的欄位就是錯誤），給外掛輸入與自己寫出的內容用；
//!   讀專案檔的寬鬆解析另外做（§11）。

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// 標籤座標的時間：0～359,999,999 ms（未滿 100 小時）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "u32")]
pub struct Ms(u32);

impl Ms {
    /// 上限（含）。
    pub const MAX: u32 = 359_999_999;

    /// 範圍內才成立。
    pub fn new(ms: u32) -> Option<Ms> {
        (ms <= Self::MAX).then_some(Ms(ms))
    }

    /// 毫秒值。
    pub fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<i64> for Ms {
    type Error = RangeError;
    fn try_from(v: i64) -> Result<Self, Self::Error> {
        u32::try_from(v).ok().and_then(Ms::new).ok_or(RangeError {
            what: "Ms",
            value: v,
        })
    }
}

impl From<Ms> for u32 {
    fn from(v: Ms) -> u32 {
        v.0
    }
}

/// 全曲偏移：−86,400,000～86,400,000 ms（§2、§5.4）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i32")]
pub struct OffsetMs(i32);

impl OffsetMs {
    /// 絕對值的上限（含）。
    pub const LIMIT: i32 = 86_400_000;

    /// 範圍內才成立。
    pub fn new(ms: i32) -> Option<OffsetMs> {
        (-Self::LIMIT..=Self::LIMIT)
            .contains(&ms)
            .then_some(OffsetMs(ms))
    }

    /// 毫秒值。
    pub fn get(self) -> i32 {
        self.0
    }
}

impl TryFrom<i64> for OffsetMs {
    type Error = RangeError;
    fn try_from(v: i64) -> Result<Self, Self::Error> {
        i32::try_from(v)
            .ok()
            .and_then(OffsetMs::new)
            .ok_or(RangeError {
                what: "OffsetMs",
                value: v,
            })
    }
}

impl From<OffsetMs> for i32 {
    fn from(v: OffsetMs) -> i32 {
        v.0
    }
}

/// 識別碼：1～4,294,967,295；同一份文件內唯一、不重複使用（§8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "u32")]
pub struct Id(u32);

impl Id {
    /// 0 不是合法的識別碼。
    pub fn new(v: u32) -> Option<Id> {
        (v >= 1).then_some(Id(v))
    }

    /// 數值。
    pub fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<i64> for Id {
    type Error = RangeError;
    fn try_from(v: i64) -> Result<Self, Self::Error> {
        u32::try_from(v).ok().and_then(Id::new).ok_or(RangeError {
            what: "Id",
            value: v,
        })
    }
}

impl From<Id> for u32 {
    fn from(v: Id) -> u32 {
        v.0
    }
}

/// 數值超出型別的範圍。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeError {
    what: &'static str,
    value: i64,
}

impl fmt::Display for RangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} out of range: {}", self.what, self.value)
    }
}

impl std::error::Error for RangeError {}

/// 格式專屬的屬性（§4.5、§4.6 的 format_attrs，SourceInfo.options）。
pub type Attrs = BTreeMap<String, String>;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn one() -> u32 {
    1
}

/// 文件（§4.1）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// 目前是 1（§11）。
    pub ir_version: u32,
    pub meta: Meta,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub singers: Vec<Singer>,
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceInfo>,
    pub next_id: Id,
}

/// 目前的 IR 版本。
pub const IR_VERSION: u32 = 1;

/// 曲目資訊（§4.2）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_display: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_ms: Option<Ms>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credits: Vec<Credit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Offset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<MetaTag>,
}

/// 檔頭標籤與 @ 標籤（§4.2）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetaTag {
    pub key: String,
    pub value: String,
    pub origin: TagOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// 標籤在原檔的位置：緊接在這一行之後；沒有＝檔頭。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_line: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagOrigin {
    Lrc,
    Spec,
    Ass,
    Vtt,
    Other,
}

/// 製作資訊（§4.2）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credit {
    pub role: CreditRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreditRole {
    Lyrics,
    Music,
    Arrange,
    Vocal,
    Source,
    Other,
}

/// 全曲偏移（§5.4）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offset {
    pub ms: OffsetMs,
    pub origin: OffsetOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OffsetOrigin {
    Lrc,
    Spec,
    Other,
}

/// 演唱者（§4.3）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Singer {
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// `#RRGGBB`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "SingerKind::is_default")]
    pub kind: SingerKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SingerKind {
    #[default]
    Person,
    Group,
    All,
}

impl SingerKind {
    fn is_default(&self) -> bool {
        *self == SingerKind::Person
    }
}

/// 軌（§4.4）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub id: Id,
    pub role: TrackRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// 只用在羅馬字軌。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_part: Option<Part>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackRole {
    Main,
    Translation,
    Romanization,
    /// 同時歌詞軌（§12 IR-3）。
    Simultaneous,
}

/// 聲部（R27）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Lead,
    Backing,
    Adlib,
    Chorus,
}

/// 行（§4.5）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub id: Id,
    #[serde(default, skip_serializing_if = "LineKind::is_default")]
    pub kind: LineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Ms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Ms>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub singers: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub singer_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<Id>,
    #[serde(default, skip_serializing_if = "ReadingTiming::is_default")]
    pub reading_timing: ReadingTiming,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_end: Option<Ms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_unaligned: Option<LineReading>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub seg_manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_ws: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub format_attrs: Attrs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    #[default]
    Lyric,
    /// 原樣行：只存 raw（§4.5）。
    Passthrough,
}

impl LineKind {
    fn is_default(&self) -> bool {
        *self == LineKind::Lyric
    }
}

/// 行標記：結尾標記、資訊行（§4.5）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marks {
    #[serde(default, skip_serializing_if = "is_false")]
    pub end: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub info: bool,
}

impl Marks {
    fn is_empty(&self) -> bool {
        !self.end && !self.info
    }
}

/// 假名行的時間模式（§4.7）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadingTiming {
    #[default]
    Shared,
    Independent,
}

impl ReadingTiming {
    fn is_default(&self) -> bool {
        *self == ReadingTiming::Shared
    }
}

/// 單位（§4.6）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    pub id: Id,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Ms>,
    /// 明寫的結束時間；推算出來的不存（§5.2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Ms>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readings: Vec<Reading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub emphasis: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub format_attrs: Attrs,
}

/// 讀音（§4.7）：ルビ與雙行共用。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub text: String,
    /// 親文字範圍（純量值索引，含頭不含尾）；沒有＝整個單位（或整段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Base>,
    /// 親文字跨幾個單位（§12 IR-6）。
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub span: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
}

/// 親文字範圍（§4.7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Base {
    pub from: u32,
    pub to: u32,
}

/// 讀音的一段（逐字時間）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Ms>,
}

/// 行上對不齊的整行假名（§4.8）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineReading {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
}

/// 讀入來源（§4.9）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceInfo {
    /// FormatId：`a2`、`spec`、`dot`、`simple`、`srt`、`vtt`、`ass`、`ext:<外掛 id>:<格式 id>`。
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// 信心級距（1、0.8、0.5、0.2；encoding-detection §5.2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding_confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newline: Option<Newline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_newline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unedited: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: Attrs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Newline {
    Lf,
    Crlf,
    Cr,
    Mixed,
}

impl Document {
    /// 嚴格解析 JSON（§11：外掛輸入、本程式寫出的內容）。
    pub fn from_json(text: &str) -> Result<Document, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// 寫成 JSON（§11 的寫法：省略空值與預設值）。
    /// 只有 encoding_confidence 不是有限的數時會失敗。
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// 主軌（結構正確時恰好一條）。
    pub fn main_track(&self) -> Option<&Track> {
        self.tracks.iter().find(|t| t.role == TrackRole::Main)
    }

    /// 空的文件：一條沒有行的主軌（新增專案；ir-reference §6.1 要恰好一條主軌）。
    pub fn new_empty() -> Document {
        Document {
            ir_version: IR_VERSION,
            meta: Meta::default(),
            singers: Vec::new(),
            tracks: vec![Track::new(Id(1), TrackRole::Main)],
            source: None,
            next_id: Id(2),
        }
    }
}

impl Track {
    /// 沒有行、沒有設定的軌。
    pub fn new(id: Id, role: TrackRole) -> Track {
        Track {
            id,
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            lines: Vec::new(),
        }
    }
}

impl Line {
    /// 沒有時間、沒有單位的歌詞行。
    pub fn new(id: Id) -> Line {
        Line {
            id,
            kind: LineKind::Lyric,
            start: None,
            end: None,
            words: Vec::new(),
            singers: Vec::new(),
            singer_prefix: None,
            marks: Marks::default(),
            pair: None,
            reading_timing: ReadingTiming::Shared,
            reading_end: None,
            reading_unaligned: None,
            seg_manual: false,
            trailing_ws: None,
            format_attrs: Attrs::new(),
            raw: None,
        }
    }
}

impl Word {
    /// 沒有時間、沒有讀音的單位。
    pub fn new(id: Id, text: impl Into<String>) -> Word {
        Word {
            id,
            text: text.into(),
            start: None,
            end: None,
            readings: Vec::new(),
            part: None,
            emphasis: false,
            format_attrs: Attrs::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ms_range() {
        assert!(Ms::new(Ms::MAX).is_some());
        assert!(Ms::new(Ms::MAX + 1).is_none());
        assert!(Ms::try_from(-1).is_err());
    }

    #[test]
    fn id_rejects_zero() {
        assert!(Id::new(0).is_none());
        assert!(Id::try_from(4_294_967_296).is_err());
    }

    #[test]
    fn offset_range() {
        assert!(OffsetMs::new(-86_400_000).is_some());
        assert!(OffsetMs::new(86_400_001).is_none());
    }
}
