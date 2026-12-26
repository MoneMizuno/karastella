//! Session：一份正在編輯的文件，與畫面要的視圖。
//!
//! 開歌詞檔（或新增空的）、歌詞表的列與每一列的內容、開檔後的提示列要的辨識摘要。
//! 動作、復原、變更集在 `session/` 底下的模組。

use std::collections::BTreeMap;

use crate::diag::Diagnostic;
use crate::edit::actions::{self, Refusal, TimeAction};
use crate::edit::groups::{self, Row, RowKind, RowOptions};
use crate::edit::history::{History, Step, StepLabel, TrackPatch};
use crate::edit::open::{Opened, OpenedProject};
use crate::edit::selection::{Selection, Station};
use crate::ir::{Document, Id, Line, LineKind, Track, TrackRole};
use crate::plugins::host::Found;
use crate::project::{Project, RECOGNITION_VERSION, ReadingDisplay};
use crate::recognize::{Item, Outcome};
use crate::time::offset_of;

mod autoread;
mod clip;
mod convention;
mod export;
mod find;
mod follow;
mod interlude;
mod lines;
mod marks;
mod metaedit;
mod metatools;
mod movetrack;
mod multisel;
mod normalize;
mod pairpanel;
mod projset;
mod range;
mod readingedit;
mod realign;
mod revert;
mod seg;
mod songrec;
mod source;
mod stakes;
mod tap;
mod textpanel;
mod tidy;
mod timeclip;
mod tracks;
mod transform;
pub use autoread::{AutoReadingPreview, AutoReadingRefusal};
pub use clip::Clip;
pub use convention::{ConventionPlan, ConventionRefusal, LineChoice};
pub use export::{ExportChoice, ExportSnapshot};
pub use find::{FindHit, FindOptions, FindScope, ReadingEdit, find_in_text};
pub use follow::{FollowPlan, FollowRefusal, Followed};
pub use lines::{CrossChoice, LineAction, LineItem, LinePlan, LineRefusal};
pub use marks::{MarkKind, MarkRefusal, MarkState, SingerSpec};
pub use metaedit::{LineKept, MetaChange, MetaPlan, MetaRefusal, MetaSpec};
pub use metatools::{LegacyItem, LegacyPlan, LegacyRefusal};
pub use movetrack::{MovePlan, MoveRefusal, MoveTarget, Moved, Orphan};
pub use normalize::{
    Colon, NormalizeItem, NormalizeOptions, NormalizePlan, NormalizeRefusal, TitleCase,
};
pub use pairpanel::PairRow;
pub use projset::ProjectSettingRefusal;
pub use range::{RangeLines, SelRange};
pub use readingedit::{ReadingPlan, ReadingRefusal, RubyTarget, TimingItem};
pub use realign::{RealignPlan, RealignRefusal, Realigned};
pub use revert::{
    ItemRole, RecognitionStatus, RevertPlan, RevertRefusal, RevertUnit, UnitState, item_role,
};
pub use seg::{ReadingCut, SegAction, SegChange, SegPlan, SegPlanRefusal, SplitReading};
pub use songrec::RecordReport;
pub use source::{SourcePlan, SourceRefusal, SourceText};
pub(crate) use stakes::clear_stake_tags;
pub use stakes::{ReadingCuts, STAKE_TAG_MS, StakeEffect, StakeRefusal};
pub use tap::{
    LoopRefusal, Order, SetTimeNote, Stamped, StationInfo, TapMove, TapRefusal, TapState, TapTarget,
};
pub use textpanel::{TextItem, TextPlan, TextRefusal};
pub use tidy::{
    Fix, OffsetPreview, StallOptions, TidyItem, TidyKind, TidyPlan, TidyRefusal, TidyScope,
    render_filled,
};
pub use timeclip::{
    PasteHow, PasteTimesMode, PasteTimesPlan, PastedLine, TimeClip, TimeClipRefusal,
};
pub use tracks::{DeleteInfo, TrackPlan, TrackRefusal, TrackSpec};
pub use transform::{
    TRANSFORM_LIST_MAX, TransformChange, TransformOp, TransformParts, TransformPlan,
    TransformRefusal, TransformScope, TransformWhat,
};

/// 讀入的基準：之後判斷「沒編輯過」、匯出走原檔位元組捷徑、重開專案時用。
#[derive(Clone, Debug)]
pub struct Baseline {
    pub bytes: Vec<u8>,
    pub format: Found,
    /// reader 的輸出（辨識前）
    pub read: Document,
}

/// 軌名的組成（studio-ui §1.9）：畫面照語言組成「主歌詞」「同時歌詞 1」或自訂名稱，名稱重複時加序號。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackLabel {
    pub role: TrackRole,
    /// 自訂名稱；沒有時畫面寫種類加 `ordinal`
    pub name: Option<String>,
    /// 同一種軌裡的第幾條（從 1 起）
    pub ordinal: usize,
    /// 顯示名稱和前面的軌重複時的序號（從 2 起；不重複時 0）
    pub dup: usize,
}

/// 一個單位在歌詞表上要畫的東西。時間是存下來的值換成有效時間（加全曲偏移；ir-reference §5.1），沒存就是 None。
#[derive(Clone, Debug, PartialEq)]
pub struct UnitView {
    pub id: Id,
    pub text: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// 讀音（ルビ顯示用；好幾份時接起來）
    pub reading: Option<String>,
}

/// 歌詞表的一列（studio-ui §1.2、§1.9）。
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    pub kind: RowKind,
    pub track: Id,
    pub line: Id,
    /// 主軌是第 N 行；其他軌是 #K（這一行在那條軌裡是第幾行，從 1 起）
    pub number: usize,
    /// 非主軌的列首要寫的軌名
    pub label: Option<TrackLabel>,
    /// 行頭（有效時間；沒存是 None）
    pub head: Option<i64>,
    /// 行尾（明寫的結束；有效時間；沒存是 None）
    pub end: Option<i64>,
    pub singers: Vec<String>,
    pub units: Vec<UnitView>,
    /// 原樣行的原文（照原樣顯示；不是歌詞）
    pub raw: Option<String>,
    /// 讀音列：整行的讀音文字
    pub reading_text: Option<String>,
}

/// 診斷的位置換成畫面的位置（diagnostics §3.4）：軌、行、單位的序號都照目前的 IR 算。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// 非主軌時的軌名組成（主軌、只有原檔位置時 None）
    pub label: Option<TrackLabel>,
    /// 指到的軌在不在（只指到軌時用）
    pub track: bool,
    /// 這一行在它那條軌裡是第幾行（從 1 起）
    pub number: Option<usize>,
    /// 單位是這一行的第幾個（從 0 起）
    pub word: Option<usize>,
    /// 歌詞表的第幾列（跳至用；行不在表上時 None，例如在隱藏的軌上）
    pub row: Option<usize>,
    /// 指到的軌與行的 id（跳至隱藏的軌上的行時，先把那條軌勾回來用）
    pub track_id: Option<Id>,
    pub line_id: Option<Id>,
    /// 指到某一份讀音（的某一段）時：照全假名打點的站序（跳至選到那一段讀音）。
    /// 只指到讀音、沒寫第幾段時是那份讀音的第一站
    pub kana: Option<usize>,
}

/// 開檔後提示列的摘要（studio-ui §1.7）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecognitionSummary {
    /// 分到翻譯軌、羅馬字軌的行
    pub translation: usize,
    pub romanization: usize,
    /// 變成讀音的行（含對不齊的整行假名）
    pub reading: usize,
    /// 建議改成同時歌詞軌、認不出的行
    pub suggested: usize,
    pub unclassified: usize,
    /// 可能分錯的提示
    pub doubts: usize,
    /// 自動分軌沒做完
    pub incomplete: bool,
    /// 其他辨識（資訊行、結尾標記、演唱者前綴、效果疊層）
    pub other: usize,
    /// 開頭像「名字：」、但沒有辨識成演唱者前綴的歌詞行（前綴辨識關著時），與歌詞行數
    pub prefix_like: usize,
    pub lyric_lines: usize,
}

/// 顯示時間軸的快取：（文件世代, 選項）沒變就沿用。複製 Session 時不帶過去（下次用到再建）。
#[derive(Debug, Default)]
struct DisplayCache(
    std::sync::Mutex<
        Option<(
            u64,
            crate::display::Options,
            std::sync::Arc<crate::display::Display>,
        )>,
    >,
);

impl Clone for DisplayCache {
    fn clone(&self) -> Self {
        DisplayCache::default()
    }
}

impl DisplayCache {
    fn get(
        &self,
        revision: u64,
        opts: &crate::display::Options,
        doc: &Document,
    ) -> std::sync::Arc<crate::display::Display> {
        let mut g = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((rev, o, d)) = g.as_ref()
            && *rev == revision
            && o == opts
        {
            return std::sync::Arc::clone(d);
        }
        let d = std::sync::Arc::new(crate::display::Display::build(doc, opts));
        *g = Some((revision, opts.clone(), std::sync::Arc::clone(&d)));
        d
    }
}

/// 一份正在編輯的文件。
#[derive(Clone, Debug)]
pub struct Session {
    doc: Document,
    baseline: Option<Baseline>,
    read_diagnostics: Vec<Diagnostic>,
    recognition: Outcome,
    notes: Vec<Diagnostic>,
    row_opts: RowOptions,
    rows: Vec<Row>,
    /// 重排之後列的數量或位置變了，還沒有在變更集裡告訴畫面
    rows_moved: bool,
    /// 開專案時讀到、存回時照寫的部分（看不懂的鍵與檔案等）；從歌詞檔或空白開始時是 None
    project: Option<Project>,
    /// 讀音顯示（project-format `reading.display`）
    reading: ReadingDisplay,
    /// 開檔時的辨識結果（存進 `work.recognition`；有自己的版本號，project-format §3）
    recognition_record: Option<serde_json::Value>,
    /// 音檔（project-format §2 `audio`）；綁定或更換時記 `audio_changed`（不是編輯步驟，不進復原）
    audio: Option<crate::project::AudioRef>,
    audio_changed: bool,
    /// 嵌入在專案檔裡的音檔（內容和專案的快照共用）
    embedded: Option<crate::project::EmbeddedAudio>,
    /// 存檔時要不要嵌入：開到有嵌入的專案、或另存時勾了就一直是（換了音檔也照樣嵌入新的）
    embed_wanted: bool,
    /// 快速匯出記住的上次匯出（project-format `work.quick_export`）：不算未存變更，存專案時一併寫入
    quick_export: Option<serde_json::Value>,
    /// 這個專案上次匯出的選擇（project-format `work.last_export`）：不算未存變更，存專案時一併寫入
    last_export: Option<serde_json::Value>,
    /// 專案覆寫的設定（project-format `settings`；選項的「只用在本專案」，進復原歷史、算未存變更）
    project_settings: crate::edit::history::ProjectSettings,
    /// 每次套用、復原、重做加一
    revision: u64,
    /// 文件世代：每次重排歌詞表的列（文件改過之後一定會做）加一；顯示時間軸的快取以它當鍵
    doc_gen: u64,
    /// 顯示時間軸的快取（文件與選項沒變就不重建）
    display_cache: DisplayCache,
    history: History,
    selection: Selection,
    /// 打點模式開著時的狀態（游標就是 `selection`）
    tap: Option<TapState>,
    /// 打點時每蓋一下就補停留字元（`timing.stall_autofill_write = "tap"`；space-pullback §7.1 P-2 的 A）；None＝不補
    tap_fill: Option<StallOptions>,
    /// 這一次打點蓋過的行（離開打點時列出能補的停留字元用；進入打點模式時清空）
    tap_touched: std::collections::BTreeSet<Id>,
    /// 打點時自動補的停留字元：補了時間的單位 id →
    /// （補的值, 那一行的 id, 照哪一個單位算的〔它的 id；行尾是 None〕）。之後重打那個單位時，值沒被改過的跟著重算；
    /// 你手動改過（設定、清除、微調、在它上面蓋章）就拿掉，不再自動動它（既有時間不自動更改）。
    /// 只在這次編輯的記憶體裡，不寫進歌詞檔或專案檔（重開檔後都算你的時間）
    tap_auto: std::collections::HashMap<Id, (crate::ir::Ms, Id, Option<Id>)>,
    /// 原始碼模式讀回的試算（套用時修訂號要相同；spec/source-mode.md）
    source_pending: Option<SourcePlan>,
    /// 讀音的樁（只存在專案檔）：打樁、拿掉樁進復原歷史
    reading_stakes: crate::project::ReadingStakes,
    /// 從自動存檔復原的：存檔之前一律算未存變更（design/dialogs §3.2）
    recovered: bool,
    /// 切分指令最近一次的試算（套用時修訂號要相同）
    seg_pending: Option<SegPlan>,
    /// 影響預覽裡選了留哪一種聲部與強調的單位（那時的修訂號, 單位 → 第幾種）：重算試算時照舊；下新的指令就清掉
    seg_chosen: (u64, std::collections::BTreeMap<Id, usize>),
    /// 行的指令最近一次的試算
    line_pending: Option<LinePlan>,
    /// 整段平移、比例縮放最近一次的試算
    transform_pending: Option<TransformPlan>,
    /// 整理工具（行頭對齊、零間隔、逆序、停留字元補完）最近一次的試算
    tidy_pending: Option<TidyPlan>,
    /// 套用文字面板最近一次的試算
    text_pending: Option<TextPlan>,
    /// 軌設定最近一次的試算
    track_pending: Option<TrackPlan>,
    /// 移到軌最近一次的試算
    move_pending: Option<MovePlan>,
    /// 重新對齊到行最近一次的試算
    realign_pending: Option<RealignPlan>,
    follow_pending: Option<FollowPlan>,
    /// 複製下來的時間（工作狀態，不存檔）
    time_clip: Option<TimeClip>,
    /// 音檔的長度（特殊貼上時晚於它的站不寫；沒有音檔時 None）
    audio_length: Option<i64>,
    paste_times_pending: Option<PasteTimesPlan>,
    /// 多段選取的其他段（multisel）
    extra_segments: Vec<Selection>,
    /// 其他段收進來時，目前這一段起頭的那一站（之後換了起頭就不再算多段）
    extra_key: Option<(Id, Station)>,
    /// 剛才 Ctrl＋點選取消掉的段：接著拖曳的話要放回來（[`Session::drag_segment`]）
    segment_cancelled: Option<multisel::Cancelled>,
    /// 進行中的 Ctrl＋拖曳（每次移動都從按下時的選取重新算）
    segment_drag: Option<multisel::SegmentDrag>,
    /// 讀音指令最近一次的試算
    reading_pending: Option<ReadingPlan>,
    /// 編輯曲目資訊最近一次的試算
    meta_pending: Option<MetaPlan>,
    /// 清除舊檔標記最近一次的試算
    legacy_pending: Option<LegacyPlan>,
    /// 辨識結果的還原最近一次的試算
    revert_pending: Option<RevertPlan>,
    /// 辨識剛做完的文件（R0）與照組排好的基準（B）；逐項還原用
    recognized: Option<(Document, Document)>,
    /// 略過了的辨識建議：（代碼, 行），照略過的順序；存進專案的 `work.suggestions`。
    /// 和復原歷史裡 `skip_suggestion` 的步驟一一對應（復原的移到 `skipped_undone`）
    skipped: Vec<(String, Id)>,
    skipped_undone: Vec<(String, Id)>,
    /// 這首不自動分軌（這首記住的設定；寫紀錄時用）
    no_split: bool,
    /// 讀音自動推測的提示列要不要問這首（這首記住的設定 `auto_reading.ask`；design/auto-reading §2.4）
    auto_reading_ask: bool,
    /// 這一首的間奏設定（門檻與空白行的標記）：不進復原，改了算未存變更（`interlude_changed`）
    interlude: crate::display::SongInterlude,
    interlude_changed: bool,
    /// 第一位與自動的顏色照演唱者表的順序（管理演唱者改過順序；singer-display V-3）
    singers_by_list: bool,
    /// 依慣例辨識跑完、還沒套用的狀態
    convention: Option<convention::ConventionRun>,
    /// 開檔時照這首記住的設定做了什麼（有找到紀錄時）
    record_report: Option<RecordReport>,
    /// 指定每組的角色（這首記住的設定的 `roles`）
    roles: convention::RolesState,
}

/// 方向鍵。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
}

/// 變更集：畫面照它更新，不自己猜。
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeSet {
    /// 內容改了的行
    pub lines: Vec<Id>,
    /// 列序變了（畫面整份重排）
    pub reordered: bool,
    pub selection: Selection,
    pub undo: Option<StepLabel>,
    pub redo: Option<StepLabel>,
    pub dirty: bool,
}

impl Session {
    /// 新增專案：空的文件。
    pub fn new_empty() -> Session {
        Session::with(
            Document::new_empty(),
            None,
            Vec::new(),
            Outcome::default(),
            Vec::new(),
        )
    }

    /// 開好的歌詞檔。非主軌照組做穩定排序（studio-ui §1.9；不算未存變更）。
    pub fn from_opened(opened: Opened, bytes: Vec<u8>) -> Session {
        let Opened {
            format,
            read,
            baseline,
            recognition,
            notes,
            record: song,
            ran,
        } = opened;
        let mut doc = read.document;
        groups::sort_by_groups(&mut doc);
        let record = serde_json::json!({
            "version": RECOGNITION_VERSION,
            "items": recognition.items,
            "diagnostics": recognition.diagnostics,
        });
        let mut s = Session::with(
            doc,
            Some(Baseline {
                bytes,
                format,
                read: baseline,
            }),
            read.diagnostics,
            recognition,
            notes,
        );
        s.recognition_record = Some(record);
        if let Some(b) = &s.baseline {
            let mut base = b.read.clone();
            groups::sort_by_groups(&mut base);
            s.recognized = Some((s.doc.clone(), base));
        }
        if let Some(song) = song {
            s.apply_song_record(&song, ran);
            let marks: Vec<(i64, bool)> =
                song.interlude.iter().map(|m| (m.at, m.interlude)).collect();
            s.apply_interlude_record(song.interlude_gap_ms, &marks);
        }
        // 匯出時寫成暫存標籤的讀音的樁：分了段但全部沒有時間的讀音改回樁
        s.adopt_untimed_segments();
        s
    }

    /// 開好的專案：非主軌照組做穩定排序（不算未存變更，下次存檔時一併寫入）。
    pub fn from_project(opened: OpenedProject) -> Session {
        let OpenedProject {
            project,
            baseline,
            rederived,
            notes,
            record: song,
        } = opened;
        let mut doc = project.doc.clone();
        groups::sort_by_groups(&mut doc);
        let base = match (&project.source, baseline, doc.source.as_ref()) {
            (Some(bytes), Some(read), Some(src)) => crate::plugins::host::Found::parse(&src.format)
                .map(|format| Baseline {
                    bytes: bytes.clone(),
                    format,
                    read,
                }),
            _ => None,
        };
        let mut s = Session::with(
            doc,
            base,
            project.diagnostics.clone(),
            Outcome::default(),
            notes,
        );
        s.reading = project.reading;
        s.recognition_record = project.recognition.clone();
        // 重跑的辨識結果和專案存的相同（同一版程式、同一組設定）才能逐項還原；不同時當作沒有辨識結果
        if let (Some((mut r0, outcome)), Some(record)) = (rederived, project.recognition.as_ref())
            && record.get("version").and_then(serde_json::Value::as_u64)
                == Some(u64::from(RECOGNITION_VERSION))
            && serde_json::to_value(&outcome.items).ok().as_ref() == record.get("items")
            && let Some(b) = &s.baseline
        {
            groups::sort_by_groups(&mut r0);
            let mut base = b.read.clone();
            groups::sort_by_groups(&mut base);
            s.recognition = outcome;
            s.recognized = Some((r0, base));
        }
        // 專案的還原狀態就在專案裡；紀錄只用它的「不自動分軌」（寫紀錄時不會把它洗掉）
        if let Some(song) = &song {
            s.no_split = song.no_split;
            s.auto_reading_ask = song.auto_reading.is_none_or(|a| a.ask);
        }
        // 這一首的間奏設定：專案有存就照專案；沒有時照紀錄（從歌詞檔存成專案之前記的）
        s.singers_by_list = project.singers_by_list;
        if project.interlude.is_empty() {
            if let Some(song) = &song {
                let marks: Vec<(i64, bool)> =
                    song.interlude.iter().map(|m| (m.at, m.interlude)).collect();
                s.apply_interlude_record(song.interlude_gap_ms, &marks);
            }
        } else {
            s.apply_project_interlude(&project.interlude);
        }
        s.reading_stakes = project.reading_stakes.clone();
        s.sync_stakes();
        s.skipped.clone_from(&project.skipped_suggestions);
        s.row_opts.hidden = project.hidden.iter().copied().collect();
        s.row_opts.reading_rows = project.reading == ReadingDisplay::DualLine;
        s.audio = project.audio.clone();
        s.embedded = project.embedded_audio();
        s.embed_wanted = s.embedded.is_some() || project.audio.as_ref().is_some_and(|a| a.embedded);
        s.quick_export = project.quick_export.clone();
        s.last_export = project.last_export.clone();
        s.project_settings = project.settings().clone();
        s.project = Some(project);
        s.rebuild_rows();
        // 剛打開：畫面本來就整份畫
        s.rows_moved = false;
        s
    }

    /// 存成專案檔的位元組（一律存成專案）。音檔的相對路徑照 `dest`（要存的位置）重算。
    pub fn project_bytes(&self) -> Result<Vec<u8>, String> {
        self.project_bytes_for(None)
    }

    pub fn project_bytes_for(&self, dest: Option<&std::path::Path>) -> Result<Vec<u8>, String> {
        self.project_snapshot(None)
            .write_to(&crate::project::Limits::current(), dest)
    }

    /// 要存的專案（還沒寫成位元組；由背景執行緒寫，畫面不等它）。`autosave`：自動存檔的資訊，
    /// 正常存檔是 None（復原來的文件存檔時也就不帶它）。
    pub fn project_snapshot(&self, autosave: Option<crate::project::AutosaveInfo>) -> Project {
        let mut p = self
            .project
            .clone()
            .unwrap_or_else(|| Project::new(Document::new_empty(), None));
        p.doc = self.doc.clone();
        p.source = self.baseline.as_ref().map(|b| b.bytes.clone());
        p.reading = self.reading;
        p.hidden = self.row_opts.hidden.iter().copied().collect();
        p.recognition = self.recognition_record.clone();
        p.audio = self.audio.clone();
        // 自動存檔不帶音檔，只留「有嵌入」的記號（dialogs §3.2）
        if let Some(a) = p.audio.as_mut() {
            a.embedded = self.embedded.is_some();
        }
        p.set_embedded_audio(self.embedded.clone().filter(|_| autosave.is_none()));
        p.quick_export = self.quick_export.clone();
        p.last_export = self.last_export.clone();
        p.set_settings(self.project_settings.clone());
        p.interlude = self.interlude_for_project();
        p.singers_by_list = self.singers_by_list;
        p.reading_stakes = self.stakes_for_project();
        p.skipped_suggestions.clone_from(&self.skipped);
        p.autosave = autosave;
        p
    }

    /// 存好了：清掉未存變更。
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
        self.audio_changed = false;
        self.interlude_changed = false;
        self.recovered = false;
    }

    /// 從自動存檔復原的文件：存檔之前算未存變更（專案檔還是舊的）。
    pub fn mark_recovered(&mut self) {
        self.recovered = true;
    }

    /// 記住的紀錄的鍵（ir-reference §9）：（交給 reader 的位元組的 SHA-256, 採用的格式, 採用的編碼）；新文件是 None。
    pub fn source_key(&self) -> Option<(String, String, String)> {
        use sha2::{Digest, Sha256};
        let src = self.doc.source.as_ref()?;
        let sha = match &src.sha256 {
            Some(h) => h.clone(),
            None => Sha256::digest(&self.baseline.as_ref()?.bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        };
        Some((
            sha,
            src.format.clone(),
            src.encoding.clone()?.to_ascii_lowercase(),
        ))
    }

    /// 快速匯出記住的上次匯出（畫面定內容；核心只保存）。
    pub fn quick_export(&self) -> Option<&serde_json::Value> {
        self.quick_export.as_ref()
    }

    /// 記住這次匯出（不算未存變更；design/dialogs §3「快速匯出」）。
    pub fn set_quick_export(&mut self, v: Option<serde_json::Value>) {
        self.quick_export = v;
    }

    /// 這個專案上次匯出的選擇（畫面定內容；核心只保存；design/dialogs §3.1）。
    pub fn last_export(&self) -> Option<&serde_json::Value> {
        self.last_export.as_ref()
    }

    /// 記住這次匯出的選擇（不算未存變更）。
    pub fn set_last_export(&mut self, v: Option<serde_json::Value>) {
        self.last_export = v;
    }

    /// 專案記的音檔。
    pub fn audio(&self) -> Option<&crate::project::AudioRef> {
        self.audio.as_ref()
    }

    /// 剛打開專案檔（或自動存檔）時叫一次：音檔寫在使用者沒有用過的主機上（`known` 不認得）時，等使用者自己重新定位
    /// （[`crate::project::AudioRef::hold_back`]）。不算未存變更。
    pub fn hold_back_audio(
        &mut self,
        project_file: Option<&std::path::Path>,
        known: impl FnOnce(&str) -> bool,
    ) {
        if let Some(a) = self.audio.as_mut() {
            a.hold_back(project_file, known);
        }
    }

    /// 開專案時在 `path` 找到了記的音檔：只更新絕對路徑（專案和音檔一起搬了時，下次存檔算出的相對路徑才對）。
    /// 不算未存變更（內容沒變，只是找到的位置）。
    pub fn audio_found(&mut self, path: std::path::PathBuf) {
        if let Some(a) = self.audio.as_mut() {
            a.found(path);
        }
    }

    /// 綁定或更換音檔（studio-ui「載入音訊…」「重新定位音訊…」）：算未存變更，不進復原。
    pub fn set_audio(&mut self, mut audio: crate::project::AudioRef) {
        let old = self.audio.as_ref();
        let same = old.is_some_and(|a| a.sha256.is_some() && a.sha256 == audio.sha256);
        if same {
            audio.embedded = old.is_some_and(|a| a.embedded);
        }
        if old != Some(&audio) {
            // 換成另一個音檔：嵌入的那一份不再是它（存檔前再嵌入新的）
            if !same {
                self.embedded = None;
            }
            self.audio = Some(audio);
            self.audio_changed = true;
        }
    }

    /// 嵌入在專案檔裡的音檔（名稱, 內容）。
    pub fn embedded_audio(&self) -> Option<&crate::project::EmbeddedAudio> {
        self.embedded.as_ref()
    }

    /// 存檔時要不要嵌入音檔（另存時的勾選）；不要時拿掉已經嵌入的那一份。
    pub fn set_embed_wanted(&mut self, on: bool) {
        self.embed_wanted = on;
        if !on {
            self.embedded = None;
        }
    }

    pub fn embed_wanted(&self) -> bool {
        self.embed_wanted
    }

    /// 存檔前要先讀進來嵌入的音檔：要嵌入、還沒有內容、有綁定音檔時才有（`candidates` 照順序找）。
    pub fn embed_pending(&self, project_file: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
        match (&self.audio, &self.embedded, self.embed_wanted) {
            (Some(a), None, true) => a.candidates(project_file),
            _ => Vec::new(),
        }
    }

    /// 嵌入這份內容。和綁定的音檔不是同一個（雜湊不同）時不收、回 false。
    pub fn embed_audio(&mut self, name: String, bytes: std::sync::Arc<Vec<u8>>) -> bool {
        let Some(a) = &self.audio else { return false };
        if a.sha256.is_none() {
            return self.embed_known(name, bytes, "");
        }
        crate::project::audio::sha256_hex(&bytes, &mut |_| true)
            .is_some_and(|sha| self.embed_known(name, bytes, &sha))
    }

    /// 同 [`Session::embed_audio`]，雜湊已經在背景算好了（[`crate::project::audio::read_to_embed`]）。
    pub fn embed_known(
        &mut self,
        name: String,
        bytes: std::sync::Arc<Vec<u8>>,
        sha256: &str,
    ) -> bool {
        let Some(a) = &self.audio else { return false };
        let same = a.sha256.as_deref().is_none_or(|want| want == sha256);
        if same {
            self.embedded = Some((name, bytes));
            self.embed_wanted = true;
        }
        same
    }

    /// 從自動存檔復原時，音檔在原專案檔裡：把那一份拿回來（`original`＝原專案檔的位元組）。
    /// 不需要、讀不出或不是同一個音檔時回 false。
    pub fn restore_embedded(&mut self, original: &[u8]) -> bool {
        if self.embedded.is_some() || !self.audio.as_ref().is_some_and(|a| a.embedded) {
            return false;
        }
        crate::project::read(original, &crate::project::Limits::current())
            .ok()
            .and_then(|p| p.embedded_audio())
            .is_some_and(|(name, bytes)| self.embed_audio(name, bytes))
    }

    /// 只能檢視的原因（版本較新、結構規則不過）；可以編輯時 None。
    pub fn read_only(&self) -> Option<crate::project::ReadOnly> {
        self.project.as_ref().and_then(Project::read_only)
    }

    /// 存檔前列出這次會丟的看不懂的欄位（IR-8）：（所屬物件的鍵, 欄位名稱）。
    pub fn would_drop(&self) -> Vec<(String, Vec<String>)> {
        match &self.project {
            Some(p) => {
                let mut p = p.clone();
                p.doc = self.doc.clone();
                p.would_drop()
            }
            None => Vec::new(),
        }
    }

    fn with(
        doc: Document,
        baseline: Option<Baseline>,
        read_diagnostics: Vec<Diagnostic>,
        recognition: Outcome,
        notes: Vec<Diagnostic>,
    ) -> Session {
        let mut s = Session {
            doc,
            baseline,
            read_diagnostics,
            recognition,
            notes,
            row_opts: RowOptions::default(),
            rows: Vec::new(),
            rows_moved: false,
            project: None,
            reading: ReadingDisplay::default(),
            recognition_record: None,
            audio: None,
            audio_changed: false,
            embedded: None,
            embed_wanted: false,
            quick_export: None,
            last_export: None,
            project_settings: serde_json::Map::new(),
            revision: 0,
            history: History::new(),
            selection: Selection::default(),
            tap: None,
            tap_fill: None,
            tap_touched: std::collections::BTreeSet::new(),
            tap_auto: std::collections::HashMap::new(),
            source_pending: None,
            reading_stakes: crate::project::ReadingStakes::new(),
            recovered: false,
            doc_gen: 0,
            display_cache: DisplayCache::default(),
            seg_pending: None,
            seg_chosen: Default::default(),
            line_pending: None,
            transform_pending: None,
            tidy_pending: None,
            text_pending: None,
            track_pending: None,
            move_pending: None,
            realign_pending: None,
            follow_pending: None,
            time_clip: None,
            audio_length: None,
            paste_times_pending: None,
            extra_segments: Vec::new(),
            extra_key: None,
            segment_cancelled: None,
            segment_drag: None,
            reading_pending: None,
            meta_pending: None,
            legacy_pending: None,
            revert_pending: None,
            recognized: None,
            skipped: Vec::new(),
            skipped_undone: Vec::new(),
            no_split: false,
            auto_reading_ask: true,
            interlude: crate::display::SongInterlude::default(),
            interlude_changed: false,
            singers_by_list: false,
            convention: None,
            record_report: None,
            roles: convention::RolesState::default(),
        };
        s.rebuild_rows();
        s
    }

    fn rebuild_rows(&mut self) {
        self.history.settle_tags(&mut self.doc);
        self.sync_stakes();
        self.doc_gen += 1;
        // 選取不留在隱藏的軌上（例：在翻譯行改時間 → 隱藏翻譯軌 → 復原）：畫面上沒有標示，接著的「刪除行」會刪掉看不見的那一行
        if let Some((t, _)) = self.selection.line
            && self.row_opts.hidden.contains(&t)
        {
            self.selection = self.selection_off_track(t);
        }
        let rows = groups::rows(&self.doc, &self.row_opts);
        // 雙行顯示時，一行有了第一個讀音（或拿掉最後一個）會多（少）一列
        self.rows_moved |= !self.rows.is_empty() && rows != self.rows;
        self.rows = rows;
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn baseline(&self) -> Option<&Baseline> {
        self.baseline.as_ref()
    }

    /// 讀檔的診斷（驗證面板裡描述原檔的那一部分；diagnostics §11）。
    pub fn read_diagnostics(&self) -> &[Diagnostic] {
        &self.read_diagnostics
    }

    pub fn recognition(&self) -> &Outcome {
        &self.recognition
    }

    /// 偵測與外掛的事件（給記錄檔）。
    pub fn notes(&self) -> &[Diagnostic] {
        &self.notes
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 未存變更（標題列的 ●）：和存檔或開檔時的狀態不同（復原回去就不算）。
    pub fn dirty(&self) -> bool {
        self.history.dirty() || self.audio_changed || self.interlude_changed || self.recovered
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// 改選取（檢視動作：不進復原歷史）。行不存在時清掉選取。
    pub fn select(&mut self, sel: Selection) -> Selection {
        let before = self.selection;
        self.set_selection(sel);
        self.leave_segments(before);
        // 打點到最後之後跳到別站（驗證清單、移至、尋找）：不在終點了，下一次打點寫在新的那一站
        if self.selection != before
            && let Some(t) = self.tap.as_mut()
        {
            t.at_end = false;
        }
        self.selection
    }

    /// 同 [`Session::select`]，不管多段選取（多段選取自己用）。
    fn set_selection(&mut self, sel: Selection) {
        self.selection = self.settled(sel).unwrap_or_default();
    }

    /// 行還在時的選取：要選的單位是之前算的（驗證、尋找的清單、還原之前的游標）、那一行已經改短了，就停在最後一個單位，
    /// 沒有單位時停在行頭。行不在了是 None。
    fn settled(&self, sel: Selection) -> Option<Selection> {
        let (ti, li) = sel.line.and_then(|(t, l)| self.locate(t, l))?;
        let n = self.doc.tracks[ti].lines[li].words.len();
        let station = match sel.station {
            Station::Unit(i) if i >= n => n.checked_sub(1).map_or(Station::Head, Station::Unit),
            s => s,
        };
        Some(Selection { station, ..sel })
    }

    /// （軌索引, 行索引）。
    fn locate(&self, track: Id, line: Id) -> Option<(usize, usize)> {
        let ti = self.doc.tracks.iter().position(|t| t.id == track)?;
        let li = self.doc.tracks[ti]
            .lines
            .iter()
            .position(|l| l.id == line)?;
        Some((ti, li))
    }

    /// 用方向鍵移動選取（studio-ui §1.9「選取與鍵盤」；檢視動作，不進復原歷史）：
    /// ↑／↓ 依歌詞表的列序，只停主歌詞列與同時歌詞列（讀音列、翻譯列不停），單位照原本的序號（超出時取最後一個）；
    /// ←／→ 在單位之間移動，在行首、行尾時移到同一條軌（照歌詞表的列序）的上一行或下一行。沒有選取時選第一列。
    ///
    /// 走不動時（第一個字按 ←、最後一行按 ↓）也只留游標：範圍與其他段收掉，不會留著接下來的清除時間一起清到。
    pub fn move_selection(&mut self, dir: Move) -> ChangeSet {
        let mut cs = self.step_selection(dir);
        self.selection.anchor = None;
        self.clear_segments();
        cs.selection = self.selection;
        cs
    }

    /// 同 [`Session::move_selection`]，不管多段選取（Shift＋方向鍵延伸用）。
    fn step_selection(&mut self, dir: Move) -> ChangeSet {
        let rows: Vec<Row> = self.rows.clone();
        let current = self
            .selection
            .line
            .and_then(|(t, l)| self.locate(t, l))
            .and_then(|(ti, li)| {
                rows.iter()
                    .position(|r| r.track == ti && r.line == li && r.kind != RowKind::Reading)
            });
        let stops = |r: &Row| matches!(r.kind, RowKind::Main | RowKind::Simultaneous);
        let words = |r: &Row| self.doc.tracks[r.track].lines[r.line].words.len();
        let pick = |r: &Row, station: Station| {
            let t = &self.doc.tracks[r.track];
            Selection::at(t.id, t.lines[r.line].id, station)
        };
        let Some(i) = current else {
            if let Some(r) = rows.iter().find(|r| stops(r)) {
                let st = if words(r) > 0 {
                    Station::Unit(0)
                } else {
                    Station::Head
                };
                self.selection = pick(r, st);
            }
            return self.change_set(Vec::new(), false);
        };
        let row = rows[i];
        let n = words(&row);
        // 假名行的站（讀音行打點留下的）：方向鍵從行頭算
        let station = match self.selection.station {
            Station::Reading(_) | Station::ReadingEnd | Station::Kana(_) | Station::KanaEnd => {
                Station::Head
            }
            s => s,
        };
        let same_track =
            |k: &usize| rows[*k].track == row.track && rows[*k].kind != RowKind::Reading;
        let next = match dir {
            Move::Up | Move::Down => {
                let found = if dir == Move::Up {
                    (0..i).rev().find(|k| stops(&rows[*k]))
                } else {
                    (i + 1..rows.len()).find(|k| stops(&rows[*k]))
                };
                found.map(|k| {
                    let m = words(&rows[k]);
                    let st = match station {
                        Station::Unit(u) if m > 0 => Station::Unit(u.min(m - 1)),
                        Station::Unit(_) => Station::Head,
                        other => other,
                    };
                    pick(&rows[k], st)
                })
            }
            Move::Left => match station {
                Station::Unit(u) if u > 0 => Some(pick(&row, Station::Unit(u - 1))),
                Station::End if n > 0 => Some(pick(&row, Station::Unit(n - 1))),
                _ => (0..i).rev().find(same_track).map(|k| {
                    let m = words(&rows[k]);
                    pick(
                        &rows[k],
                        if m > 0 {
                            Station::Unit(m - 1)
                        } else {
                            Station::Head
                        },
                    )
                }),
            },
            Move::Right => match station {
                Station::Unit(u) if u + 1 < n => Some(pick(&row, Station::Unit(u + 1))),
                Station::Head if n > 0 => Some(pick(&row, Station::Unit(0))),
                _ => (i + 1..rows.len()).find(same_track).map(|k| {
                    let m = words(&rows[k]);
                    pick(
                        &rows[k],
                        if m > 0 {
                            Station::Unit(0)
                        } else {
                            Station::Head
                        },
                    )
                }),
            },
        };
        if let Some(sel) = next {
            self.selection = sel;
        }
        self.change_set(Vec::new(), false)
    }

    /// 這一行（照 id 找，不論在哪條軌）在歌詞表上是第幾列；不在表上時 None。
    pub fn row_of_line(&self, line: Id) -> Option<usize> {
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.lines.iter().any(|l| l.id == line))?;
        self.row_of(self.doc.tracks[ti].id, line)
    }

    /// 目前狀態的變更集（只改了選取時用）。
    pub fn move_selection_noop(&self) -> ChangeSet {
        ChangeSet {
            lines: Vec::new(),
            reordered: false,
            selection: self.selection,
            undo: self.history.undo_label().cloned(),
            redo: self.history.redo_label().cloned(),
            dirty: self.dirty(),
        }
    }

    /// 這一行在歌詞表上是第幾列（主歌詞或同時歌詞等，不含讀音列）。
    pub fn row_of(&self, track: Id, line: Id) -> Option<usize> {
        let (ti, li) = self.locate(track, line)?;
        self.rows
            .iter()
            .position(|r| r.track == ti && r.line == li && r.kind != RowKind::Reading)
    }

    /// `reordered`：指令自己知道列序變了；列的數量或位置在重排時變了的也算（[`Session::rebuild_rows`]）。
    fn change_set(&mut self, lines: Vec<Id>, reordered: bool) -> ChangeSet {
        // 只改了選取的不收：留給改了內容的那一份回報
        let content = reordered || !lines.is_empty();
        let moved = content && std::mem::take(&mut self.rows_moved);
        ChangeSet {
            lines,
            reordered: reordered || moved,
            ..self.move_selection_noop()
        }
    }

    /// 在目前選取的站做時間動作（設定時間、清除時間、微調）；一步復原。
    pub fn apply_time(&mut self, action: TimeAction) -> Result<ChangeSet, Refusal> {
        let kind = match action {
            TimeAction::Set { .. } => "set_time",
            TimeAction::Stamp { .. } => "stamp",
            TimeAction::Clear { .. } => "clear_time",
            TimeAction::Nudge { .. } => "nudge",
        };
        self.apply_time_as(action, kind)
    }

    /// 同 [`Session::apply_time`]，復原步驟的名稱用 `kind`（例：蓋章是 `stamp`）。
    fn apply_time_as(
        &mut self,
        action: TimeAction,
        kind: &'static str,
    ) -> Result<ChangeSet, Refusal> {
        if self.read_only().is_some() {
            return Err(Refusal::ReadOnly);
        }
        let (track_id, line_id) = self.selection.line.ok_or(Refusal::NoSelection)?;
        let (ti, li) = self.locate(track_id, line_id).ok_or(Refusal::NoSelection)?;
        let offset = offset_of(&self.doc);
        let before = self.doc.tracks[ti].lines[li].clone();
        let after = actions::apply(&before, action, offset)?;
        let value = match action {
            TimeAction::Set { eff, .. } | TimeAction::Stamp { eff, .. } => Some(eff),
            TimeAction::Clear { .. } => None,
            TimeAction::Nudge { delta, .. } => Some(delta),
        };
        Ok(self.commit_line((ti, li), before, after, kind, value))
    }

    /// 時間軸上拖單位方塊的右緣：改這個單位自己的結束時間（行中的停頓），並選到它；一步復原。
    pub fn set_unit_end(
        &mut self,
        track: Id,
        line: Id,
        unit: usize,
        eff: i64,
    ) -> Result<ChangeSet, Refusal> {
        if self.read_only().is_some() {
            return Err(Refusal::ReadOnly);
        }
        let (ti, li) = self.locate(track, line).ok_or(Refusal::NoSelection)?;
        let before = self.doc.tracks[ti].lines[li].clone();
        let after = actions::set_unit_end(&before, unit, eff, offset_of(&self.doc))?;
        self.select(Selection::at(track, line, Station::Unit(unit)));
        Ok(self.commit_line((ti, li), before, after, "set_time", Some(eff)))
    }

    /// 選到的那一行換成 `after`、記一步復原。
    fn commit_line(
        &mut self,
        (ti, li): (usize, usize),
        before: Line,
        after: Line,
        kind: &'static str,
        value: Option<i64>,
    ) -> ChangeSet {
        let (track_id, line_id) = (self.doc.tracks[ti].id, before.id);
        // 你動過的單位：不再當成「自動補的」
        if let Station::Unit(i) = self.selection.station
            && let Some(w) = before.words.get(i)
        {
            self.tap_auto.remove(&w.id);
        }
        self.doc.tracks[ti].lines[li] = after.clone();
        // 非主軌的行換了組：照組重新排好（studio-ui §1.9），算同一步
        let order_before: Vec<Id> = self.doc.tracks[ti].lines.iter().map(|l| l.id).collect();
        let mut order = None;
        if self.doc.tracks[ti].role != crate::ir::TrackRole::Main {
            groups::sort_by_groups(&mut self.doc);
            let order_after: Vec<Id> = self.doc.tracks[ti].lines.iter().map(|l| l.id).collect();
            if order_after != order_before {
                order = Some((order_before, order_after));
            }
        }
        let reordered = order.is_some();
        let unit = match self.selection.station {
            Station::Unit(i) => Some(i),
            _ => None,
        };
        self.history.push(Step {
            label: StepLabel {
                kind,
                at: Some((track_id, line_id, unit)),
                value,
                count: 1,
            },
            patches: vec![TrackPatch::changed(
                track_id,
                vec![(line_id, before, after)],
                order,
            )],
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: self.selection,
        });
        self.revision += 1;
        self.rebuild_rows();
        self.change_set(vec![line_id], reordered)
    }

    fn step_change(&mut self, step: Option<(Vec<Id>, bool, Selection)>) -> Option<ChangeSet> {
        let (lines, reordered, sel) = step?;
        self.selection = sel;
        // 打點中復原、重做：游標回到一站上（不在終點）
        if let Some(t) = self.tap.as_mut() {
            t.at_end = false;
        }
        self.revision += 1;
        self.rebuild_rows();
        Some(self.change_set(lines, reordered))
    }

    /// 下一次「復原」會做的那一步（選單寫它的名稱）；沒有時 None。
    #[must_use]
    pub fn undo_step(&self) -> Option<&StepLabel> {
        self.history.undo_label()
    }

    /// 下一次「重做」會做的那一步；沒有時 None。
    #[must_use]
    pub fn redo_step(&self) -> Option<&StepLabel> {
        self.history.redo_label()
    }

    /// 復原一步（沒有可復原的時 None）。選取回到那一步做之前的位置（tap-flow §2.3）。
    pub fn undo(&mut self) -> Option<ChangeSet> {
        self.clear_segments();
        let roles = self
            .history
            .undo_label()
            .is_some_and(|l| l.kind == "recognize_roles");
        let skip = self
            .history
            .undo_label()
            .is_some_and(|l| l.kind == "skip_suggestion");
        let order = marks::order_after(self.history.undo_label(), true);
        let info = self
            .history
            .undo(
                &mut self.doc,
                &mut self.project_settings,
                &mut self.reading_stakes,
            )
            .map(summary_before);
        if roles && info.is_some() {
            self.roles.undo();
        }
        if skip && let Some(x) = self.skipped.pop() {
            self.skipped_undone.push(x);
        }
        if let Some(on) = order {
            self.singers_by_list = on;
        }
        self.sync_stakes();
        self.step_change(info)
    }

    /// 重做一步。選取回到那一步做完時的位置。
    pub fn redo(&mut self) -> Option<ChangeSet> {
        self.clear_segments();
        let roles = self
            .history
            .redo_label()
            .is_some_and(|l| l.kind == "recognize_roles");
        let skip = self
            .history
            .redo_label()
            .is_some_and(|l| l.kind == "skip_suggestion");
        let order = marks::order_after(self.history.redo_label(), false);
        let info = self
            .history
            .redo(
                &mut self.doc,
                &mut self.project_settings,
                &mut self.reading_stakes,
            )
            .map(summary_after);
        if roles && info.is_some() {
            self.roles.redo();
        }
        if let Some(on) = order {
            self.singers_by_list = on;
        }
        if skip && let Some(x) = self.skipped_undone.pop() {
            self.skipped.push(x);
        }
        self.sync_stakes();
        self.step_change(info)
    }

    /// 讀音顯示（不顯示、ルビ、雙行；雙行時歌詞表多讀音列）。
    /// 回傳變更集（雙行時歌詞表多讀音列：列有變時 `reordered`）；不進復原歷史、不算未存變更（存在專案的 `reading.display`）。
    pub fn set_reading_display(&mut self, d: ReadingDisplay) -> ChangeSet {
        self.reading = d;
        let on = d == ReadingDisplay::DualLine;
        let changed = self.row_opts.reading_rows != on;
        if changed {
            self.row_opts.reading_rows = on;
            self.rebuild_rows();
        }
        self.change_set(Vec::new(), changed)
    }

    pub fn reading_display(&self) -> ReadingDisplay {
        self.reading
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// 第 i 列要畫的東西（超出範圍時 None）。
    pub fn row_view(&self, i: usize) -> Option<RowView> {
        let row = *self.rows.get(i)?;
        let track = self.doc.tracks.get(row.track)?;
        let line = track.lines.get(row.line)?;
        let offset = offset_of(&self.doc);
        let eff = |ms: Option<crate::ir::Ms>| ms.map(|m| i64::from(m.get()) + offset);
        let label = (track.role != TrackRole::Main).then(|| self.track_label(row.track));
        let reading_text = (row.kind == RowKind::Reading).then(|| reading_line(line));
        let units = if row.kind == RowKind::Reading {
            Vec::new()
        } else {
            line.words
                .iter()
                .map(|w| UnitView {
                    id: w.id,
                    text: w.text.clone(),
                    start: eff(w.start),
                    end: eff(w.end),
                    reading: (!w.readings.is_empty()).then(|| {
                        w.readings
                            .iter()
                            .map(|r| r.text.as_str())
                            .collect::<Vec<_>>()
                            .join("")
                    }),
                })
                .collect()
        };
        Some(RowView {
            kind: row.kind,
            track: track.id,
            line: line.id,
            number: row.line + 1,
            label,
            head: eff(line.start),
            end: eff(line.end),
            singers: line
                .singers
                .iter()
                .filter_map(|id| self.doc.singers.iter().find(|s| s.id == *id))
                .map(|s| s.name.clone())
                .collect(),
            units,
            raw: (line.kind == LineKind::Passthrough).then(|| line.raw.clone().unwrap_or_default()),
            reading_text,
        })
    }

    /// 第 i 條軌（索引）的軌名組成。
    /// 時間軸的軌道與看得到的方塊。`simultaneous`、`translation`：「時間軸 ▸ 顯示軌道」；
    /// `ctx`：曲長與推算的上限（有音檔時用音檔的長度）。
    pub fn timeline_lanes(
        &self,
        simultaneous: bool,
        translation: bool,
        ctx: crate::time::TimeContext,
    ) -> Vec<super::timeline::Lane> {
        super::timeline::lanes(
            &self.doc,
            &self.lane_options(simultaneous, translation, ctx),
        )
    }

    pub fn timeline_spans(
        &self,
        t0: i64,
        t1: i64,
        simultaneous: bool,
        translation: bool,
        ctx: crate::time::TimeContext,
    ) -> Vec<super::timeline::Span> {
        super::timeline::spans(
            &self.doc,
            t0,
            t1,
            &self.lane_options(simultaneous, translation, ctx),
        )
    }

    /// 讀音列的方塊（studio-ui §1.9）。
    pub fn timeline_reading_spans(
        &self,
        t0: i64,
        t1: i64,
        simultaneous: bool,
        ctx: crate::time::TimeContext,
    ) -> Vec<super::timeline::ReadingSpan> {
        super::timeline::reading_spans(
            &self.doc,
            t0,
            t1,
            &self.lane_options(simultaneous, true, ctx),
        )
    }

    pub fn timeline_extent(
        &self,
        simultaneous: bool,
        translation: bool,
        ctx: crate::time::TimeContext,
    ) -> Option<(i64, i64)> {
        super::timeline::extent(
            &self.doc,
            &self.lane_options(simultaneous, translation, ctx),
        )
    }

    /// 顯示視圖（即時預覽）：`t` 這個時刻要顯示的東西。顯示時間軸照文件、讀音顯示與隱藏的軌建一次、
    /// 快取到它們改變為止。Studio 的預覽一律顯示同時歌詞與羅馬字（隱藏的軌除外），翻譯照「顯示翻譯軌」。
    /// `stall`：停留字元的渲染期安全呈現（`None`＝關）。
    pub fn display_scene(
        &self,
        t: i64,
        ctx: crate::time::TimeContext,
        stall: Option<StallOptions>,
        layout: crate::display::Layout,
    ) -> crate::display::Scene {
        let opts = crate::display::Options {
            ctx,
            hidden: self.row_opts.hidden.clone(),
            reading: self.reading,
            stall,
            flow: layout.flow,
            lines: layout.lines,
            interlude_gap_ms: layout.interlude_gap_ms,
            hints: layout.hints,
            interlude_marks: self.interlude.marks.clone(),
            singers: layout.singers.map(|mut o| {
                o.by_list = self.singers_by_list;
                o
            }),
            credits: layout.credits,
            ..crate::display::Options::default()
        };
        self.display_cache
            .get(self.doc_gen, &opts, &self.doc)
            .scene_at(t)
    }

    fn lane_options(
        &self,
        simultaneous: bool,
        translation: bool,
        ctx: crate::time::TimeContext,
    ) -> super::timeline::LaneOptions<'_> {
        super::timeline::LaneOptions {
            hidden: &self.row_opts.hidden,
            simultaneous,
            translation,
            ctx,
        }
    }

    pub fn track_label(&self, index: usize) -> TrackLabel {
        let labels = track_labels(&self.doc.tracks);
        labels.get(index).cloned().unwrap_or(TrackLabel {
            role: TrackRole::Main,
            name: None,
            ordinal: 1,
            dup: 0,
        })
    }

    /// 這一行假名行上的站（讀音行打點；假名行時間不獨立時 None）：每站（所在單位, 文字, 有效時間），以及假名行行尾的
    /// 有效時間。
    #[allow(clippy::type_complexity)]
    pub fn reading_stations(
        &self,
        track: Id,
        line: Id,
    ) -> Option<(Vec<(Option<usize>, String, Option<i64>)>, Option<i64>)> {
        let (ti, li) = self.locate(track, line)?;
        let l = &self.doc.tracks[ti].lines[li];
        let stops = actions::reading_stops(l);
        if stops.is_empty() {
            return None;
        }
        let off = offset_of(&self.doc);
        let eff = |m: crate::ir::Ms| i64::from(m.get()) + off;
        let list = stops
            .iter()
            .enumerate()
            .map(|(k, s)| {
                (
                    s.word(),
                    actions::reading_stop_text(l, *s),
                    actions::get(l, Station::Reading(k)).flatten().map(eff),
                )
            })
            .collect();
        Some((list, l.reading_end.map(eff)))
    }

    /// 這一行照全假名打點的站（tap-flow §2.7）：每站（所在單位, 文字, 這一站存的有效時間, 一起寫的單位），以及行尾的
    /// 有效時間（行的結束；獨立的行沒有時是假名行的行尾）。沒有站時清單是空的。
    #[allow(clippy::type_complexity)]
    pub fn kana_stations(
        &self,
        track: Id,
        line: Id,
    ) -> Option<(
        Vec<(Option<usize>, String, Option<i64>, Option<usize>)>,
        Option<i64>,
    )> {
        self.sync_stakes();
        let (ti, li) = self.locate(track, line)?;
        let l = &self.doc.tracks[ti].lines[li];
        let off = offset_of(&self.doc);
        let eff = |m: crate::ir::Ms| i64::from(m.get()) + off;
        let list = actions::kana_stops(l)
            .iter()
            .enumerate()
            .map(|(k, s)| {
                (
                    s.word(),
                    actions::reading_stop_text(l, *s),
                    actions::get(l, Station::Kana(k)).flatten().map(eff),
                    actions::kana_unit_of(l, k),
                )
            })
            .collect();
        Some((list, actions::get(l, Station::KanaEnd).flatten().map(eff)))
    }

    /// 假名對不上原文的行（tap-flow §2.7）：主軌與同時歌詞軌上有對不齊整行假名的行，照文件順序。
    /// 每行（軌 id, 行 id, 部分對齊, 沒有讀音的漢字段）：部分對齊＝有些字已經有讀音；漢字段是沒被讀音蓋到的
    /// 漢字，連續的接成一段。打點對象 4 在這些行只蓋整行假名、不寫原文的時間。
    pub fn kana_misaligned(&self) -> Vec<(Id, Id, bool, Vec<String>)> {
        use crate::chars::{Class, Letter, class_of};
        let mut out = Vec::new();
        for t in &self.doc.tracks {
            if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
                continue;
            }
            for l in t.lines.iter().filter(|l| l.reading_unaligned.is_some()) {
                // 每個字有沒有被讀音蓋到：親文字範圍（沒有＝整個單位）；跨單位的讀音蓋到它跨的每個單位
                let chars: Vec<Vec<char>> =
                    l.words.iter().map(|w| w.text.chars().collect()).collect();
                let mut covered: Vec<Vec<bool>> =
                    chars.iter().map(|c| vec![false; c.len()]).collect();
                let mut any = false;
                for (i, w) in l.words.iter().enumerate() {
                    for r in &w.readings {
                        any = true;
                        let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                        if span > 1 || r.base.is_none() {
                            for c in covered.iter_mut().skip(i).take(span) {
                                c.fill(true);
                            }
                        } else if let Some(base) = r.base {
                            let from = usize::try_from(base.from).unwrap_or(usize::MAX);
                            let to = usize::try_from(base.to).unwrap_or(usize::MAX);
                            for c in covered[i].iter_mut().take(to).skip(from) {
                                *c = true;
                            }
                        }
                    }
                }
                // 沒被蓋到的漢字，連續的接成一段（中間隔了別的字就分開）
                let mut gaps = Vec::new();
                let mut cur = String::new();
                for (cs, cov) in chars.iter().zip(&covered) {
                    for (c, done) in cs.iter().zip(cov) {
                        if !*done && class_of(*c) == Some(Class::Letter(Letter::Han)) {
                            cur.push(*c);
                        } else if !cur.is_empty() {
                            gaps.push(std::mem::take(&mut cur));
                        }
                    }
                }
                if !cur.is_empty() {
                    gaps.push(cur);
                }
                out.push((t.id, l.id, any, gaps));
            }
        }
        out
    }

    /// 驗證：結構規則，結構沒問題時再加時間規則（ir-reference §6.1、§6.2）。
    /// 每次整份重跑；讀檔的診斷另外取（[`Session::read_diagnostics`]）。同一個代碼最多 `per_code`
    /// 條，其餘略過並在最後加 `diag.truncated`（diagnostics §8：和讀檔用同一個設定值）。
    pub fn validate(&self, ctx: crate::time::TimeContext, per_code: usize) -> Vec<Diagnostic> {
        let mut out = crate::validate::check_structure(&self.doc);
        if out.is_empty() {
            out.extend(crate::timecheck::check_times(&self.doc, ctx));
        }
        crate::diag::cap_per_code(&mut out, per_code);
        out
    }

    /// 開檔時辨識的建議（`recognize.suggest_simultaneous`、`recognize.unclassified`；studio-ui §1.9）：留在驗證面板，
    /// 只列還沒處理的：那一行還在原本那條軌上（移走、刪掉或依慣例辨識改過之後就不列）、它和同一時間的主行的文字與
    /// 開始時間都沒改過、也沒有略過。都照目前的文件判斷，所以復原回來就又列。
    pub fn recognition_suggestions(&self) -> Vec<Diagnostic> {
        /// 每一行在哪一條軌、文字、開始時間
        type Marks = std::collections::HashMap<Id, (Id, String, Option<i64>)>;
        fn marks(doc: &Document) -> Marks {
            doc.tracks
                .iter()
                .flat_map(|t| t.lines.iter().map(move |l| (t.id, l)))
                .map(|(t, l)| {
                    let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
                    (l.id, (t, text, l.start.map(|m| i64::from(m.get()))))
                })
                .collect()
        }
        let open: Vec<(&Diagnostic, Id, Id)> = self
            .recognition
            .diagnostics
            .iter()
            .filter(|d| {
                matches!(
                    d.code.as_str(),
                    "recognize.suggest_simultaneous" | "recognize.unclassified"
                )
            })
            .filter_map(|d| {
                let at = d.at.as_ref()?;
                Some((d, at.track?, at.line?))
            })
            .filter(|(d, _, l)| !self.skipped.iter().any(|(c, x)| *c == d.code && x == l))
            .collect();
        if open.is_empty() || self.split_reverted() {
            return Vec::new();
        }
        let now = marks(&self.doc);
        // 辨識剛做完時的樣子（沒有來源時照目前的：只看還在不在原本那條軌）
        let then = self.recognized.as_ref().map(|(r0, _)| (r0, marks(r0)));
        open.into_iter()
            .filter(|(_, t, l)| {
                let Some(cur) = now.get(l).filter(|m| m.0 == *t) else {
                    return false;
                };
                let Some((r0, then)) = &then else { return true };
                let Some(old) = then.get(l) else { return true };
                // 同一時間的主行
                let main = r0
                    .tracks
                    .iter()
                    .filter(|x| x.role == TrackRole::Main)
                    .flat_map(|x| x.lines.iter())
                    .find(|x| x.id != *l && x.start.map(|m| i64::from(m.get())) == old.2);
                cur == old && main.is_none_or(|m| now.get(&m.id) == then.get(&m.id))
            })
            .map(|(d, ..)| d.clone())
            .collect()
    }

    /// 自動分軌的項目是不是全部還原了（一鍵還原、這首不自動分軌、逐項還原到全部）：建議跟著消失（§1.9）。
    fn split_reverted(&self) -> bool {
        let items = &self.recognition.items;
        let is_split = |i: usize| {
            items
                .get(i)
                .is_some_and(|it| crate::edit::songrecord::family_of_item(it) == "split")
        };
        let mut any = false;
        for u in self.revert_units() {
            if u.items.iter().any(|&i| is_split(i)) {
                if u.state != UnitState::Reverted {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    /// 略過一條辨識的建議（studio-ui §1.9）：一個復原步驟，存進專案。沒有這一條（或已經不列了）時 None。
    pub fn skip_suggestion(&mut self, code: &str, line: Id) -> Option<ChangeSet> {
        let track = self
            .recognition_suggestions()
            .iter()
            .filter(|d| d.code == code)
            .filter_map(|d| d.at.as_ref())
            .find(|at| at.line == Some(line))?
            .track?;
        self.skipped.push((code.to_string(), line));
        self.skipped_undone.clear();
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "skip_suggestion",
                at: Some((track, line, None)),
                value: None,
                count: 1,
            },
            patches: Vec::new(),
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        Some(self.change_set(Vec::new(), false))
    }

    /// 診斷的位置在畫面上是哪裡（diagnostics §3.4）。指到的軌、行、單位不在了時，那一項是 None。
    pub fn place(&self, at: &crate::diag::Location) -> Place {
        let labels = track_labels(&self.doc.tracks);
        let mut p = Place::default();
        let ti = at
            .track
            .and_then(|t| self.doc.tracks.iter().position(|x| x.id == t))
            .or_else(|| {
                // 只有行：找它在哪一條軌
                let l = at.line?;
                self.doc
                    .tracks
                    .iter()
                    .position(|t| t.lines.iter().any(|x| x.id == l))
            });
        let Some(ti) = ti else {
            return p;
        };
        let track = &self.doc.tracks[ti];
        p.track = true;
        p.track_id = Some(track.id);
        if track.role != TrackRole::Main {
            p.label = labels.get(ti).cloned();
        }
        if let Some(li) = at
            .line
            .and_then(|l| track.lines.iter().position(|x| x.id == l))
        {
            let line = &track.lines[li];
            p.number = Some(li + 1);
            p.word = at
                .word
                .and_then(|w| line.words.iter().position(|x| x.id == w));
            p.row = self.row_of(track.id, line.id);
            p.line_id = Some(line.id);
            if at.reading.is_some() || at.segment.is_some() {
                p.kana = p.word.and_then(|w| {
                    actions::kana_stop_of(
                        &actions::kana_stops(line),
                        w,
                        at.reading.map_or(0, |r| r as usize),
                        at.segment.map(|s| s as usize),
                    )
                });
            }
        }
        p
    }

    /// 開檔後提示列的摘要。
    pub fn recognition_summary(&self) -> RecognitionSummary {
        let role_of = |id: Id| self.doc.tracks.iter().find(|t| t.id == id).map(|t| t.role);
        let mut s = RecognitionSummary::default();
        for item in &self.recognition.items {
            match item {
                Item::Moved { track, .. } => match role_of(*track) {
                    Some(TrackRole::Romanization) => s.romanization += 1,
                    _ => s.translation += 1,
                },
                Item::Reading { .. } | Item::Unaligned { .. } => s.reading += 1,
                Item::MaybeWrong { .. } => s.doubts += 1,
                Item::Incomplete => s.incomplete = true,
                Item::InfoLine { .. }
                | Item::EndMark { .. }
                | Item::Prefix { .. }
                | Item::LayerCopy { .. } => s.other += 1,
                _ => {}
            }
        }
        for d in &self.recognition.diagnostics {
            match d.code.as_str() {
                "recognize.suggest_simultaneous" => s.suggested += 1,
                "recognize.unclassified" => s.unclassified += 1,
                _ => {}
            }
        }
        for t in &self.doc.tracks {
            if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
                continue;
            }
            for l in t
                .lines
                .iter()
                .filter(|l| l.kind == LineKind::Lyric && !l.words.is_empty())
            {
                s.lyric_lines += 1;
                if l.singer_prefix.is_none() {
                    let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
                    if crate::chars::prefix_len(&text).is_some() {
                        s.prefix_like += 1;
                    }
                }
            }
        }
        s
    }
}

fn changed(step: &Step) -> (Vec<Id>, bool) {
    (
        step.patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|(id, _, _)| *id))
            // 讀音的樁：那一行重畫
            .chain(
                step.stakes
                    .as_ref()
                    .and(step.label.at)
                    .map(|(_, line, _)| line),
            )
            .collect(),
        step.patches.iter().any(|p| p.order.is_some())
            || step.meta.is_some()
            || step.tracks.is_some(),
    )
}

fn summary_before(step: &Step) -> (Vec<Id>, bool, Selection) {
    let (l, r) = changed(step);
    (l, r, step.before)
}

fn summary_after(step: &Step) -> (Vec<Id>, bool, Selection) {
    let (l, r) = changed(step);
    (l, r, step.after)
}

/// 讀音列的文字：對不齊的整行假名，或照單位接起來的讀音。
fn reading_line(line: &Line) -> String {
    if let Some(u) = &line.reading_unaligned {
        return u.text.clone();
    }
    line.words
        .iter()
        .map(|w| {
            if w.readings.is_empty() {
                w.text.clone()
            } else {
                w.readings
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<Vec<_>>()
                    .join("")
            }
        })
        .collect()
}

/// 每條軌的軌名組成（studio-ui §1.9：沒有名稱的寫種類加序號；名稱重複時加序號區分，只影響顯示）。
pub fn track_labels(tracks: &[Track]) -> Vec<TrackLabel> {
    let mut ordinals: BTreeMap<u8, usize> = BTreeMap::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    tracks
        .iter()
        .map(|t| {
            let key = t.role as u8;
            let n = ordinals.entry(key).or_insert(0);
            *n += 1;
            // 重複的判斷用「實際顯示的名稱」：自訂名稱，或種類＋序號
            let shown = match &t.name {
                Some(name) => format!("n:{name}"),
                None => format!("r:{key}:{n}"),
            };
            let count = seen.entry(shown).or_insert(0);
            *count += 1;
            TrackLabel {
                role: t.role,
                name: t.name.clone(),
                ordinal: *n,
                dup: if *count > 1 { *count } else { 0 },
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    fn open(bytes: &[u8]) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let o = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: bytes.to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(o, bytes.to_vec())
    }

    #[test]
    fn rows_show_units_times_and_translations() {
        let bytes =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let s = open(bytes);
        assert!(s.row_count() > 0);
        let first = s.row_view(0).unwrap();
        assert_eq!(first.kind, RowKind::Main);
        assert_eq!(first.number, 1);
        assert!(!first.units.is_empty());
        let tr = (0..s.row_count())
            .filter_map(|i| s.row_view(i))
            .find(|r| r.kind == RowKind::Translation)
            .unwrap();
        let label = tr.label.unwrap();
        assert_eq!(label.role, TrackRole::Translation);
        assert_eq!((label.ordinal, label.dup), (1, 0));
        assert!(s.recognition_summary().translation > 0);
        assert!(s.baseline().is_some() && !s.dirty());
        assert!(s.row_view(s.row_count()).is_none());
    }

    #[test]
    fn offset_is_applied_to_shown_times() {
        let s = open(b"[offset:500]\n[00:01.00]<00:01.00>a<00:01.20>b\n");
        let r = s.row_view(0).unwrap();
        // LRC 的 [offset:+500] 是歌詞提早 500 ms：畫面上的時間是有效時間（ir-reference §5.1）
        assert_eq!(r.head, Some(500));
        assert_eq!(r.units[0].start, Some(500));
        assert_eq!(r.units[1].start, Some(700));
    }

    #[test]
    fn labels_number_kinds_and_mark_duplicates() {
        let mk = |n: u32, role, name: Option<&str>| {
            let mut t = Track::new(Id::new(n).unwrap(), role);
            t.name = name.map(str::to_string);
            t
        };
        let tracks = vec![
            mk(1, TrackRole::Main, None),
            mk(2, TrackRole::Simultaneous, None),
            mk(3, TrackRole::Simultaneous, Some("和聲")),
            mk(4, TrackRole::Simultaneous, Some("和聲")),
            mk(5, TrackRole::Translation, None),
        ];
        let l = track_labels(&tracks);
        assert_eq!((l[1].ordinal, l[1].dup), (1, 0));
        assert_eq!((l[3].ordinal, l[3].dup), (3, 2));
        assert_eq!((l[4].role, l[4].ordinal), (TrackRole::Translation, 1));
    }

    #[test]
    fn audio_binding_is_unsaved_and_survives_the_project() {
        use crate::edit::open::open_project;
        use crate::project::AudioRef;
        let bytes =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let mut s = open(bytes);
        assert!(!s.dirty() && s.audio().is_none());
        // 只是路徑（不碰檔案系統）
        let root = std::path::PathBuf::from(if cfg!(windows) { r"C:\m" } else { "/m" });
        let abs = root.join("song.flac");
        let a = AudioRef::bound(abs.clone(), "ab".repeat(32), 61_000);
        s.set_audio(a.clone());
        assert!(s.dirty());
        let dest = root.join("x").join("p.ktnproj");
        let file = s.project_bytes_for(Some(&dest)).unwrap();
        s.mark_saved();
        assert!(!s.dirty());
        // 同一個再綁一次不算改動
        s.set_audio(a);
        assert!(!s.dirty());
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let back = Session::from_project(open_project(&host, &Settings::default(), &file).unwrap());
        let got = back.audio().unwrap();
        assert_eq!(got.absolute.as_deref(), Some(abs.as_path()));
        assert_eq!(got.path.as_deref(), Some("../song.flac"));
        assert_eq!(
            (got.duration_ms, got.sha256.as_deref()),
            (Some(61_000), Some("ab".repeat(32).as_str()))
        );
        assert!(!back.dirty());
        assert_eq!(got.candidates(Some(&dest))[0], abs);
    }

    #[test]
    fn embedded_audio_follows_the_project_but_not_the_autosave() {
        use std::sync::Arc;

        use crate::edit::open::open_project;
        use crate::project::autosave::{Origin, new_session_id};
        use crate::project::{AudioRef, AutosaveInfo, Limits, audio::sha256_hex};
        let sha = |b: &[u8]| sha256_hex(b, &mut |_| true).unwrap();
        let reopen = |file: &[u8]| {
            let calls = NoCalls;
            let host = Host::new(std::iter::empty(), &calls);
            Session::from_project(open_project(&host, &Settings::default(), file).unwrap())
        };
        let song = Arc::new(vec![5u8; 30_000]);
        let path = std::path::PathBuf::from(if cfg!(windows) {
            r"C:\m\song.flac"
        } else {
            "/m/song.flac"
        });
        let mut s = open(b"[00:01.00]a\n");
        assert!(
            !s.embed_audio("song.flac".into(), song.clone()),
            "還沒有綁定音檔"
        );
        s.set_audio(AudioRef::bound(path.clone(), sha(&song), 1_000));
        assert!(s.embed_pending(None).is_empty(), "沒有要嵌入");
        s.set_embed_wanted(true);
        assert_eq!(s.embed_pending(None), vec![path.clone()]);
        assert!(
            !s.embed_audio("x.flac".into(), Arc::new(vec![1])),
            "不是同一個音檔"
        );
        assert!(s.embed_audio("song.flac".into(), song.clone()));
        assert!(s.embed_pending(None).is_empty());

        // 存了再開：音檔在裡面
        let file = s.project_bytes().unwrap();
        let mut back = reopen(&file);
        assert_eq!(
            back.embedded_audio(),
            Some(&("song.flac".to_string(), song.clone()))
        );
        assert!(back.embed_wanted() && !back.dirty());

        // 自動存檔不帶音檔；復原時從原專案檔拿回來
        let auto = back
            .project_snapshot(Some(AutosaveInfo {
                session_id: new_session_id(),
                origin: Origin::None,
                saved_at: "1970-01-01T00:00:00Z".into(),
            }))
            .write(&Limits::default())
            .unwrap();
        assert!(auto.len() < song.len());
        let mut recovered = reopen(&auto);
        assert!(recovered.embedded_audio().is_none() && recovered.embed_wanted());
        assert!(!recovered.restore_embedded(b"not a project"));
        assert!(recovered.restore_embedded(&file));
        assert!(!recovered.restore_embedded(&file), "已經有了");
        assert_eq!(recovered.embedded_audio().unwrap().1, song);

        // 同一個音檔再綁一次不算改動；換了音檔：舊的不留，存檔前要再嵌入新的
        back.set_audio(AudioRef::bound(path.clone(), sha(&song), 1_000));
        assert!(back.embedded_audio().is_some());
        back.set_audio(AudioRef::bound(path.clone(), sha(b"other"), 1_000));
        assert!(back.embedded_audio().is_none());
        assert_eq!(back.embed_pending(None), vec![path]);
        // 不嵌入了
        back.set_embed_wanted(false);
        assert!(back.embed_pending(None).is_empty());
        assert!(
            reopen(&back.project_bytes().unwrap())
                .embedded_audio()
                .is_none()
        );
    }

    /// 音檔在另一台主機的共用資料夾：當掉後復原，主機是使用者用過的就照樣是那個音檔；沒有用過的（別人給的自動存檔）
    /// 不直接去開。
    #[cfg(windows)]
    #[test]
    fn a_recovered_file_keeps_the_audio_its_owner_picked() {
        let nas = std::path::PathBuf::from(r"\\nas\music\a.wav");
        let lyrics = std::path::Path::new(r"C:\Downloads\a.lrc");
        let mut s = open(b"[00:01.00]a\n");
        s.set_audio(crate::project::AudioRef::bound(
            nas.clone(),
            "ab".repeat(32),
            1_000,
        ));
        let auto = s.project_bytes().unwrap();
        let reopen = |file: &[u8]| {
            let calls = NoCalls;
            let host = Host::new(std::iter::empty(), &calls);
            let settings = Settings::default();
            Session::from_project(crate::edit::open::open_project(&host, &settings, file).unwrap())
        };
        let back = |file: &[u8], used: bool| {
            let mut s = reopen(file);
            s.mark_recovered();
            s.hold_back_audio(Some(lyrics), |h| used && h == "nas");
            s
        };
        let s = back(&auto, true);
        assert_eq!(s.audio().unwrap().held_back(), None);
        assert!(s.audio().unwrap().candidates(Some(lyrics)).contains(&nas));
        let s = back(&auto, false);
        assert!(s.audio().unwrap().held_back().is_some());
        // 還沒確認時又當掉一次：還是等使用者
        let again = s.project_bytes().unwrap();
        assert!(back(&again, false).audio().unwrap().held_back().is_some());
        assert_eq!(back(&again, true).audio().unwrap().held_back(), None);
    }

    #[test]
    fn project_roundtrip_keeps_document_and_view() {
        use crate::edit::open::open_project;
        let bytes =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let mut s = open(bytes);
        let _ = s.set_reading_display(ReadingDisplay::DualLine);
        let file = s.project_bytes().unwrap();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let back = Session::from_project(open_project(&host, &Settings::default(), &file).unwrap());
        // IR 與工作狀態相同：存下的原檔資訊（stored_as、sha256）以外
        let strip = |d: &Document| {
            let mut d = d.clone();
            if let Some(src) = d.source.as_mut() {
                src.stored_as = None;
                src.sha256 = None;
            }
            d
        };
        assert_eq!(strip(back.document()), strip(s.document()));
        assert_eq!(back.reading_display(), ReadingDisplay::DualLine);
        assert_eq!(back.row_count(), s.row_count());
        assert_eq!(back.recognition_record, s.recognition_record);
        // 基準：從 source/ 照記下的編碼重讀（指定編碼，所以沒有「編碼信心」；它不影響輸出）
        let (a, b) = (back.baseline().unwrap(), s.baseline().unwrap());
        let no_conf = |d: &Document| {
            let mut d = d.clone();
            if let Some(src) = d.source.as_mut() {
                src.encoding_confidence = None;
            }
            d
        };
        assert_eq!((&a.bytes, &a.format), (&b.bytes, &b.format));
        assert_eq!(no_conf(&a.read), no_conf(&b.read));
        // 再存再開：完全相同
        let again = Session::from_project(
            open_project(&host, &Settings::default(), &back.project_bytes().unwrap()).unwrap(),
        );
        assert_eq!(again.document(), back.document());
    }

    /// 驗證、尋找的清單是剛才算的：要選的單位已經不在時停在最後一個，沒有單位的行停在行頭。
    #[test]
    fn selecting_a_unit_that_is_gone_stops_at_the_last_one() {
        let mut s = open("[00:01.00]<00:01.00>a<00:01.50>b\n[00:03.00]\n".as_bytes());
        let r = s.row_view(0).unwrap();
        let at = |s: &mut Session, line, station| {
            s.select(Selection::at(r.track, line, station)).station
        };
        assert_eq!(at(&mut s, r.line, Station::Unit(1)), Station::Unit(1));
        assert_eq!(at(&mut s, r.line, Station::Unit(7)), Station::Unit(1));
        assert_eq!(at(&mut s, r.line, Station::End), Station::End);
        let empty = s.row_view(1).unwrap().line;
        assert_eq!(at(&mut s, empty, Station::Unit(0)), Station::Head);
        // 那一行不在（軌的識別碼不是行的）：沒有選取
        assert_eq!(
            s.select(Selection::at(r.track, r.track, Station::Unit(0))),
            Selection::default()
        );
    }

    #[test]
    fn time_edits_undo_redo_and_dirty() {
        let mut s = open(b"[00:01.00]<00:01.00>a<00:01.50>b\n[00:03.00]<00:03.00>c\n");
        let r = s.row_view(0).unwrap();
        assert!(!s.dirty());
        assert_eq!(
            s.apply_time(TimeAction::Nudge {
                station: Station::Unit(1),
                delta: 10
            }),
            Err(Refusal::NoSelection)
        );
        s.select(Selection::at(r.track, r.line, Station::Unit(1)));
        let cs = s
            .apply_time(TimeAction::Nudge {
                station: Station::Unit(1),
                delta: 10,
            })
            .unwrap();
        assert_eq!(cs.lines, vec![r.line]);
        assert!(cs.dirty && cs.undo.as_ref().unwrap().kind == "nudge");
        assert_eq!(s.row_view(0).unwrap().units[1].start, Some(1510));
        // 同值的行頭與第一個單位一起改
        s.select(Selection::at(r.track, r.line, Station::Head));
        s.apply_time(TimeAction::Set {
            station: Station::Head,
            eff: 900,
        })
        .unwrap();
        let v = s.row_view(0).unwrap();
        assert_eq!((v.head, v.units[0].start), (Some(900), Some(900)));
        // 復原兩步回到讀入時：不算未存變更；選取回到第一步之前
        s.undo().unwrap();
        let cs = s.undo().unwrap();
        assert!(!cs.dirty && cs.redo.is_some() && cs.undo.is_none());
        assert_eq!(s.row_view(0).unwrap().units[1].start, Some(1500));
        assert_eq!(cs.selection.station, Station::Unit(1));
        assert!(s.undo().is_none());
        // 重做
        s.redo().unwrap();
        assert_eq!(s.row_view(0).unwrap().units[1].start, Some(1510));
        // 存檔後就不算未存變更；再復原就算
        s.mark_saved();
        assert!(!s.dirty());
        s.undo().unwrap();
        assert!(s.dirty());
    }

    #[test]
    fn arrows_follow_the_table_and_tracks() {
        let bytes =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let mut s = open(bytes);
        // 沒有選取：選第一列的第一個單位
        let cs = s.move_selection(Move::Down);
        let first = s.row_view(0).unwrap();
        assert_eq!(
            cs.selection,
            Selection::at(first.track, first.line, Station::Unit(0))
        );
        // ↓：跳過翻譯列，到下一行主歌詞
        s.move_selection(Move::Down);
        let (_, line) = s.selection().line.unwrap();
        let main_rows: Vec<_> = (0..s.row_count())
            .filter_map(|i| s.row_view(i))
            .filter(|r| r.kind == RowKind::Main)
            .collect();
        assert_eq!(line, main_rows[1].line);
        // ←：在行首時到同一條軌的上一行最後一個單位
        s.move_selection(Move::Left);
        let sel = s.selection();
        assert_eq!(sel.line.unwrap().1, main_rows[0].line);
        let last = main_rows[0].units.len() - 1;
        assert_eq!(sel.station, Station::Unit(last));
        // →：回到下一行的第一個單位
        s.move_selection(Move::Right);
        assert_eq!(s.selection().line.unwrap().1, main_rows[1].line);
        // 最上面再按 ↑：不動
        let mut t = open(bytes);
        t.move_selection(Move::Down);
        let before = t.selection();
        t.move_selection(Move::Up);
        assert_eq!(t.selection(), before);
    }

    #[test]
    fn autosave_snapshot_carries_the_info_and_saves_drop_it() {
        use crate::edit::open::open_project;
        use crate::project::autosave::{AutosaveInfo, Origin};
        let bytes =
            include_bytes!("../../../../tests/fixtures/recognize/simple/001-translation.lrc");
        let s = open(bytes);
        let info = AutosaveInfo {
            session_id: "0f".repeat(16),
            origin: Origin::Lyrics(std::path::PathBuf::from("song.lrc")),
            saved_at: "2000-01-01T00:00:00Z".into(),
        };
        let file = s
            .project_snapshot(Some(info.clone()))
            .write(&crate::project::Limits::default())
            .unwrap();
        assert_eq!(
            crate::project::autosave::peek(&file, &crate::project::Limits::default()).unwrap(),
            Some(info)
        );
        // 復原：內容相同、算未存變更；存成專案時不帶自動存檔的資訊
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let mut back =
            Session::from_project(open_project(&host, &Settings::default(), &file).unwrap());
        assert_eq!(back.document(), &{
            let mut d = s.document().clone();
            let src = d.source.as_mut().unwrap();
            let b = back.document().source.as_ref().unwrap();
            src.stored_as.clone_from(&b.stored_as);
            src.sha256.clone_from(&b.sha256);
            d
        });
        assert!(!back.dirty());
        back.mark_recovered();
        assert!(back.dirty());
        let saved = back.project_bytes().unwrap();
        assert_eq!(
            crate::project::autosave::peek(&saved, &crate::project::Limits::default()).unwrap(),
            None
        );
        back.mark_saved();
        assert!(!back.dirty());
    }

    #[test]
    fn validation_runs_on_the_current_document_and_places_follow_it() {
        // 第 2 個單位倒退：time.non_monotonic，指到第 1 行第 2 個
        let mut s = open(b"[00:01.00]<00:01.00>a<00:00.50>b\n[00:03.00]<00:03.00>c\n");
        let ctx = crate::time::TimeContext::without_audio(s.document());
        let d = s.validate(ctx, 200);
        let bad = d.iter().find(|d| d.code == "time.non_monotonic").unwrap();
        let p = s.place(bad.at.as_ref().unwrap());
        assert_eq!(
            (p.number, p.word, p.row, p.label),
            (Some(1), Some(1), Some(0), None)
        );
        // 改好之後就沒有了（每次照目前的文件重跑）
        let r = s.row_view(0).unwrap();
        s.select(Selection::at(r.track, r.line, Station::Unit(1)));
        s.apply_time(TimeAction::Set {
            station: Station::Unit(1),
            eff: 1500,
        })
        .unwrap();
        let ctx = crate::time::TimeContext::without_audio(s.document());
        assert!(
            s.validate(ctx, 200)
                .iter()
                .all(|d| d.code != "time.non_monotonic")
        );
        // 不在了的位置
        let gone = crate::diag::Location {
            line: Id::new(9999),
            ..crate::diag::Location::default()
        };
        assert_eq!(s.place(&gone), Place::default());
    }

    #[test]
    fn empty_session_has_no_rows() {
        let s = Session::new_empty();
        assert_eq!(s.row_count(), 0);
        assert!(s.baseline().is_none());
    }
}
