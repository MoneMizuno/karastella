//! 讀音自動推測（Rust 版 Studio；design/auto-reading §2.1～§2.3、§2.5「學什麼」「復原」；藍圖 `bp-auto-reading`；
//! Qt 版 apps/karastella_studio/auto_reading.py）。
//!
//! - 「歌詞 ▸ 讀音 ▸ 自動推測讀音…」（`lyric.reading.auto`）：作用在選取的行（有範圍時是範圍裡的行，沒有時是目前那一行）。
//!   打點中不能用；不是日文時先問（預設取消）。
//! - 辭典第一次用到時在背景執行緒載入（核心 `autoread::engine::load`：核對雜湊、讀進記憶體），整個行程共用一份；
//!   位置：環境變數 `KARASTELLA_DICTIONARY`，不然從程式所在的資料夾往上找第一個有 `dictionary/SHA256SUMS` 的
//!   （正式版是程式資料夾、開發版是 `target/`；不把本機路徑編進程式）。
//! - 預覽沿用辨識結果對話框（`StudioRecogDialog`，和藍圖同一個元件）：分區＝把握高／中／低／跳過，每列勾選｜漢字塊｜
//!   怎麼來的｜讀音（下拉：候選、最後一項「改讀音…」開讀音表的小對話框）。讀音不合規則時不能勾、在「怎麼來的」寫原因；
//!   改成合規則的讀音自動勾上。跳過區勾了＝加進來（重新預覽、保留改過的列）。
//! - 和 Qt 版不同（Slint 的下拉不能直接打字）：改讀音一律經小對話框（F2 或下拉的「改讀音…」）；Alt+↓ 換到下一個候選
//!   （Qt 版是打開候選清單）。
//! - 套用一個復原步驟；改過、或從候選挑了第一個以外的讀音學進我的讀音表（照別首學到的照用時更新它的紀錄）；
//!   復原那一步時學到的條目放回套用前的值，重做時再學一次（主視窗的復原接 [`AutoRead::undone`]、[`AutoRead::redone`]）。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use karastella_core::autoread::Piece;
use karastella_core::autoread::engine::{self, Engine, LoadError};
use karastella_core::autoread::guess::{Confidence, Item, Pick, Refused, Source};
use karastella_core::autoread::scan::Cjk;
use karastella_core::autoread::table::{self, Entry, How, Table};
use karastella_core::edit::session::{AutoReadingRefusal, Session};
use karastella_core::ir::Id;
use karastella_core::sandbox::ConfigDir;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::studio_recog::WithSession;

fn t(s: &str) -> String {
    crate::tc("AutoReading", "", s)
}

fn plain_t(s: &str) -> String {
    crate::plain(&t(s))
}

// ───────────────────────── 辭典

/// Android：辭典從 APK 複製到 App 資料夾之後交進來（`android::dictionary`）。
static INSTALLED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 辭典裝好的位置（Android 的 App 資料夾；只設一次）。
pub fn set_dictionary_dir(p: PathBuf) {
    let _ = INSTALLED.set(p);
}

/// 辭典資料夾：`KARASTELLA_DICTIONARY`，再來是 Android 裝好的位置，不然從程式所在的資料夾往上找第一個有
/// `dictionary/SHA256SUMS` 的。
#[must_use]
pub fn dictionary_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("KARASTELLA_DICTIONARY") {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = INSTALLED.get() {
        return Some(p.clone());
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .map(|a| a.join("dictionary"))
        .find(|d| d.join("SHA256SUMS").is_file())
}

type Waiter = Box<dyn FnOnce(Result<Arc<Engine>, LoadError>)>;

thread_local! {
    static ENGINE: RefCell<Option<Arc<Engine>>> = const { RefCell::new(None) };
    static LOADING: Cell<bool> = const { Cell::new(false) };
    static WAITERS: RefCell<Vec<Waiter>> = const { RefCell::new(Vec::new()) };
}
/// 背景載入的進度（千分之幾）與要不要停下來。
static PROGRESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 辭典的問題寫進 Studio 的記錄檔（Qt 版同一組代碼）。
fn log(code: &str, detail: &str) {
    crate::logs::studio(|l| {
        l.event(karastella_core::diag::Severity::Warning, code, detail, &[]);
    });
}

/// 停下正在載入的辭典（狀態列的「取消」）；之後照 [`LoadError::Cancelled`] 回。
pub fn cancel_loading() {
    CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// 要辭典：載好了馬上回；載入中排隊、只載一次；失敗過的下次要時重新載。要在事件迴圈裡呼叫。
pub fn with_engine(then: impl FnOnce(Result<Arc<Engine>, LoadError>) + 'static) {
    if let Some(e) = ENGINE.with(|x| x.borrow().clone()) {
        then(Ok(e));
        return;
    }
    WAITERS.with(|w| w.borrow_mut().push(Box::new(then)));
    if LOADING.with(Cell::get) {
        return;
    }
    LOADING.with(|l| l.set(true));
    PROGRESS.store(0, std::sync::atomic::Ordering::Relaxed);
    CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = dictionary_dir();
    std::thread::spawn(move || {
        let got = match dir {
            Some(d) => engine::load_with(&d, &mut |f| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                PROGRESS.store((f * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
                !CANCEL.load(std::sync::atomic::Ordering::Relaxed)
            }),
            None => Err(LoadError::Missing("dictionary".into())),
        };
        let _ = slint::invoke_from_event_loop(move || deliver(got));
    });
}

/// 測試用：還沒載好時在這裡同步載入（端對端的指令一個接一個跑，等不到背景執行緒）。失敗時不記，照一般的路再試一次。
fn load_now() {
    if ENGINE.with(|x| x.borrow().is_some()) || LOADING.with(Cell::get) {
        return;
    }
    if let Some(Ok(e)) = dictionary_dir().map(|d| engine::load(&d)) {
        ENGINE.with(|x| *x.borrow_mut() = Some(e));
    }
}

fn deliver(got: Result<Arc<Engine>, LoadError>) {
    LOADING.with(|l| l.set(false));
    if let Ok(e) = &got {
        ENGINE.with(|x| *x.borrow_mut() = Some(e.clone()));
    }
    let waiting = WAITERS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    for w in waiting {
        w(got.clone());
    }
}

// ───────────────────────── 提示列（§2.4）

/// 開檔後的提示列要不要問這首：回那一句（沒有要問的＝None）。`reminder_never`＝選項「提醒」頁設成不再顯示。
/// 新文件（沒有這首記住的設定的鍵）、選過「這首不用」、不是日文、沒有要推的行都不問。
#[must_use]
pub fn prompt_offer(s: &Session, reminder_never: bool) -> Option<String> {
    if reminder_never || s.song_record_key().is_none() || !s.auto_reading_ask() {
        return None;
    }
    let n = s.auto_reading_count(Cjk::Auto);
    (n > 0).then(|| {
        t("這首歌有 {0} 行日文尚未標注讀音。要自動推測嗎？（推測結果經您確認後才會套用）")
            .replace("{0}", &n.to_string())
    })
}

/// 提示列的兩顆按鈕（自動推測讀音…、這首不用）的字（Qt 版 document.py 同一組翻譯）。
#[must_use]
pub fn prompt_labels() -> [String; 2] {
    let dt = |s: &str| crate::tc("Document", "", s);
    [dt("自動推測讀音…"), dt("此曲不使用")]
}

/// 「這首不用」之後狀態列的字：記得住（`true`）／新文件記不住。
#[must_use]
pub fn skip_text(remembered: bool) -> String {
    if remembered {
        t("此曲將不再詢問是否自動推測讀音（仍可從「歌詞 ▸ 讀音」使用）。")
    } else {
        t("本次不推測讀音（新文件無法記住此選擇，下次開啟時仍會詢問）。")
    }
}

// ───────────────────────── 預覽的狀態

/// 分區。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sec {
    High,
    Mid,
    Low,
    Skipped,
}

const SECS: [Sec; 4] = [Sec::High, Sec::Mid, Sec::Low, Sec::Skipped];

#[must_use]
pub fn section_text(s: Sec, n: usize) -> String {
    match s {
        Sec::High => t("把握高（{0}）"),
        Sec::Mid => t("把握中（{0}）——有多種讀法，或依我的讀音表；請確認後再勾選"),
        Sec::Low => t("把握低（{0}）——辭典中沒有，請先填入讀音"),
        Sec::Skipped => t("略過（{0}）——這些行已有讀音；如需補上，請逐行加入"),
    }
    .replace("{0}", &n.to_string())
}

#[must_use]
pub fn source_text(src: Source) -> String {
    match src {
        Source::Dictionary { kinds } if kinds <= 1 => t("辭典只有一種讀法"),
        Source::Dictionary { kinds } => t("有 {0} 種讀法").replace("{0}", &kinds.to_string()),
        Source::MyTable { same_song: true } => t("依我的讀音表（取自本曲）"),
        Source::MyTable { same_song: false } => t("依我的讀音表（取自其他歌曲）"),
        Source::None => t("沒有建議"),
    }
}

fn sec_of(c: Confidence) -> Sec {
    match c {
        Confidence::High => Sec::High,
        Confidence::Mid => Sec::Mid,
        Confidence::Low => Sec::Low,
    }
}

/// 一行在歌詞表上的樣子：（整行文字, 行 id, 軌 id, 行號）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineRef {
    pub text: String,
    pub line: Id,
    pub track: Id,
    pub number: String,
}

/// 預覽的一列（一個漢字塊）。
#[derive(Clone, Debug)]
pub struct Row {
    pub item: Item,
    pub at: LineRef,
    pub reading: String,
    pub checked: bool,
}

impl Row {
    /// 讀音不合規則的原因（合＝None）。
    #[must_use]
    pub fn why(&self) -> Option<table::Refusal> {
        crate::studio_readingtable::check_pair(&self.item.surface, &self.reading)
    }

    #[must_use]
    pub fn usable(&self) -> bool {
        self.why().is_none()
    }

    /// 拆到每個字：讀音是第一個建議時照它，改過的整塊一份。
    #[must_use]
    pub fn parts(&self) -> Vec<Piece> {
        if self.item.candidates.first() == Some(&self.reading) {
            self.item.parts.clone()
        } else {
            Vec::new()
        }
    }

    /// 要不要學進我的讀音表（§2.5「學什麼」）。
    #[must_use]
    pub fn how(&self) -> Option<How> {
        let c = &self.item.candidates;
        if !c.contains(&self.reading) {
            Some(How::Edited)
        } else if c.first() != Some(&self.reading)
            || matches!(self.item.source, Source::MyTable { same_song: false })
        {
            Some(How::Picked)
        } else {
            None
        }
    }

    /// 下拉的選項：候選（改過的讀音不在候選時放最前面；沒有讀音時是「填讀音」）＋「改讀音…」；回（選項, 目前第幾個）。
    #[must_use]
    pub fn options(&self) -> (Vec<String>, usize) {
        let mut v: Vec<String> = self.item.candidates.clone();
        if self.reading.is_empty() {
            v.insert(0, t("填入讀音"));
        } else if !v.contains(&self.reading) {
            v.insert(0, self.reading.clone());
        }
        let cur = if self.reading.is_empty() {
            0
        } else {
            v.iter().position(|x| *x == self.reading).unwrap_or(0)
        };
        v.push(plain_t("修改讀音(&E)"));
        (v, cur)
    }
}

/// 清單上的一列是什麼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disp {
    Section(Sec),
    Item(usize),
    Skipped(usize),
}

fn line_ref(s: &Session, line: Id) -> Option<LineRef> {
    let v = s.row_of_line(line).and_then(|r| s.row_view(r))?;
    Some(LineRef {
        text: v.units.iter().map(|u| u.text.as_str()).collect(),
        line,
        track: v.track,
        number: v.number.to_string(),
    })
}

/// 預覽。
pub struct Preview {
    pub revision: u64,
    pub rows: Vec<Row>,
    pub skipped: Vec<LineRef>,
    pub failed: usize,
    disp: Vec<Disp>,
}

impl Preview {
    /// 照核心的預覽建；`keep` 是之前的列（加進來重新預覽時保留你改過的讀音與勾選）。
    #[must_use]
    pub fn build(
        s: &Session,
        p: karastella_core::edit::session::AutoReadingPreview,
        keep: &[Row],
    ) -> Preview {
        let doc = s.document();
        let rows: Vec<Row> = p
            .items
            .into_iter()
            .filter_map(|it| {
                let id = doc.tracks.get(it.at.0)?.lines.get(it.at.1)?.id;
                let at = line_ref(s, id)?;
                let old = keep
                    .iter()
                    .find(|r| r.at.line == id && r.item.from == it.from && r.item.to == it.to);
                Some(match old {
                    Some(r) => Row {
                        reading: r.reading.clone(),
                        checked: r.checked,
                        item: it,
                        at,
                    },
                    None => Row {
                        reading: it.candidates.first().cloned().unwrap_or_default(),
                        checked: it.checked_by_default(),
                        item: it,
                        at,
                    },
                })
            })
            .collect();
        let skipped = p.skipped.iter().filter_map(|l| line_ref(s, *l)).collect();
        let mut out = Preview {
            revision: p.revision,
            rows,
            skipped,
            failed: p.failed,
            disp: Vec::new(),
        };
        out.layout();
        out
    }

    fn layout(&mut self) {
        let mut d = Vec::new();
        for sec in SECS {
            if sec == Sec::Skipped {
                if !self.skipped.is_empty() {
                    d.push(Disp::Section(sec));
                    d.extend((0..self.skipped.len()).map(Disp::Skipped));
                }
                continue;
            }
            let idx: Vec<usize> = (0..self.rows.len())
                .filter(|&i| sec_of(self.rows[i].item.confidence) == sec)
                .collect();
            if !idx.is_empty() {
                d.push(Disp::Section(sec));
                d.extend(idx.into_iter().map(Disp::Item));
            }
        }
        self.disp = d;
    }

    fn members(&self, sec: Sec) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| sec_of(self.rows[i].item.confidence) == sec)
            .collect()
    }

    /// 清單的列（給 `StudioRecogDialog`）。
    #[must_use]
    pub fn view(&self) -> Vec<crate::RecogRow> {
        let ss = |v: Vec<String>| {
            ModelRc::new(VecModel::from(
                v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
            ))
        };
        self.disp
            .iter()
            .map(|d| match *d {
                Disp::Section(sec) => {
                    let (n, checked, enabled) = if sec == Sec::Skipped {
                        (self.skipped.len(), false, true)
                    } else {
                        let m = self.members(sec);
                        let usable: Vec<&Row> = m
                            .iter()
                            .map(|&i| &self.rows[i])
                            .filter(|r| r.usable())
                            .collect();
                        (
                            m.len(),
                            !usable.is_empty() && usable.iter().all(|r| r.checked),
                            !usable.is_empty(),
                        )
                    };
                    crate::RecogRow {
                        level: 0,
                        line: section_text(sec, n).into(),
                        checked,
                        enabled,
                        mark: match sec {
                            Sec::High => 1,
                            Sec::Mid => 2,
                            Sec::Low => 3,
                            Sec::Skipped => 4,
                        },
                        ..Default::default()
                    }
                }
                Disp::Item(i) => {
                    let r = &self.rows[i];
                    let (opts, cur) = r.options();
                    let note = match r.why() {
                        None => source_text(r.item.source),
                        Some(_) if r.reading.is_empty() => source_text(r.item.source),
                        Some(why) => crate::studio_readingtable::refusal_text(why),
                    };
                    // 讀音拆到每個字（「で｜あ」）：拆得開而且是第一個建議時才有
                    let parts = r.parts();
                    let split = if parts.len() > 1 {
                        parts
                            .iter()
                            .map(|p| p.reading.as_str())
                            .collect::<Vec<_>>()
                            .join("｜")
                    } else {
                        String::new()
                    };
                    let mut tip = r.at.text.clone();
                    if !split.is_empty() {
                        tip.push('\n');
                        tip.push_str(
                            &t("採用第一個建議時，拆分至每個字：{0}").replace("{0}", &split),
                        );
                    }
                    crate::RecogRow {
                        state: split.into(),
                        tip: tip.into(),
                        level: 2,
                        line: r.at.number.clone().into(),
                        text: r.item.surface.clone().into(),
                        note: note.into(),
                        checked: r.checked && r.usable(),
                        enabled: r.usable(),
                        options: ss(opts),
                        option_index: i32::try_from(cur).unwrap_or(0),
                        jump: true,
                        check_too: true,
                        ..Default::default()
                    }
                }
                Disp::Skipped(k) => crate::RecogRow {
                    level: 2,
                    line: self.skipped[k].number.clone().into(),
                    text: t("（此行已有讀音）").into(),
                    tip: self.skipped[k].text.clone().into(),
                    note: t("加入…").into(),
                    enabled: true,
                    jump: true,
                    can_add: true,
                    ..Default::default()
                },
            })
            .collect()
    }

    fn item_at(&self, row: usize) -> Option<usize> {
        match self.disp.get(row)? {
            Disp::Item(i) => Some(*i),
            _ => None,
        }
    }

    /// 第 `row` 列是跳過區的哪一行。
    #[must_use]
    pub fn skipped_at(&self, row: usize) -> Option<Id> {
        match self.disp.get(row)? {
            Disp::Skipped(k) => self.skipped.get(*k).map(|l| l.line),
            _ => None,
        }
    }

    /// 第 `row` 列所在的分區那一列。
    #[must_use]
    pub fn section_row(&self, row: usize) -> Option<usize> {
        (0..=row.min(self.disp.len().checked_sub(1)?))
            .rev()
            .find(|&k| matches!(self.disp[k], Disp::Section(_)))
    }

    /// 全部勾選；`high`＝只勾把握高的（讀音不合規則的都不勾）。
    pub fn check_all(&mut self, high: bool) {
        for r in &mut self.rows {
            r.checked = r.usable() && (!high || r.item.confidence == Confidence::High);
        }
    }

    /// 勾選或取消（項目、或分區那一列＝整區）。
    pub fn toggle(&mut self, row: usize, on: bool) {
        match self.disp.get(row).copied() {
            Some(Disp::Item(i)) => {
                let r = &mut self.rows[i];
                r.checked = on && r.usable();
            }
            Some(Disp::Section(sec)) if sec != Sec::Skipped => {
                for i in self.members(sec) {
                    let r = &mut self.rows[i];
                    r.checked = on && r.usable();
                }
            }
            _ => {}
        }
    }

    /// 改讀音（打字或挑候選）：合規則就勾上。
    pub fn set_reading(&mut self, row: usize, reading: &str) {
        if let Some(i) = self.item_at(row) {
            let r = &mut self.rows[i];
            r.reading = reading.trim().to_string();
            r.checked = r.usable();
        }
    }

    /// 下拉選了第 `idx` 個：回 true＝是「改讀音…」（要開小對話框）。
    pub fn pick(&mut self, row: usize, idx: usize) -> bool {
        let Some(i) = self.item_at(row) else {
            return false;
        };
        let (opts, _) = self.rows[i].options();
        if idx + 1 == opts.len() {
            return true;
        }
        if self.rows[i].reading.is_empty() && idx == 0 {
            return false;
        }
        if let Some(v) = opts.get(idx) {
            let v = v.clone();
            self.set_reading(row, &v);
        }
        false
    }

    /// Alt+↓：換到下一個候選（最後一個之後回到第一個）。
    pub fn next_candidate(&mut self, row: usize) {
        let Some(i) = self.item_at(row) else { return };
        let c = &self.rows[i].item.candidates;
        if c.is_empty() {
            return;
        }
        let next = c
            .iter()
            .position(|x| *x == self.rows[i].reading)
            .map_or(0, |k| (k + 1) % c.len());
        let v = c[next].clone();
        self.set_reading(row, &v);
    }

    /// 第 `row` 列的（寫法, 讀音）——改讀音的小對話框用。
    #[must_use]
    pub fn pair_of(&self, row: usize) -> Option<(String, String)> {
        let r = &self.rows[self.item_at(row)?];
        Some((r.item.surface.clone(), r.reading.clone()))
    }

    /// 要跳去的（軌, 行）。
    #[must_use]
    pub fn jump_of(&self, row: usize) -> Option<(Id, Id)> {
        match self.disp.get(row)? {
            Disp::Item(i) => Some((self.rows[*i].at.track, self.rows[*i].at.line)),
            Disp::Skipped(k) => self.skipped.get(*k).map(|l| (l.track, l.line)),
            Disp::Section(_) => None,
        }
    }

    /// 勾著、讀音合規則的列。
    #[must_use]
    pub fn chosen(&self) -> Vec<&Row> {
        self.rows
            .iter()
            .filter(|r| r.checked && r.usable())
            .collect()
    }

    #[must_use]
    pub fn picks(&self) -> Vec<Pick> {
        self.chosen()
            .into_iter()
            .map(|r| Pick {
                at: r.item.at,
                from: r.item.from,
                to: r.item.to,
                reading: r.reading.clone(),
                parts: r.parts(),
            })
            .collect()
    }

    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = if self.rows.is_empty() {
            t("這些行已有讀音；如需補上，請逐行加入。")
        } else {
            t("將補上 {0} 份讀音、略過 {1} 行。勾選的項目將填入讀音；修改過，或從候選中選取第一個以外的讀音，將記錄至「我的讀音表」。補上之後，匯出時 @Ruby 將重新產生，原檔的雙行寫法將不再保持原樣。")
                .replace("{0}", &self.rows.len().to_string())
                .replace("{1}", &self.skipped.len().to_string())
        };
        if self.failed > 0 {
            text += &t("有 {0} 行在推測時發生錯誤（辭典可能已毀損），未列出。")
                .replace("{0}", &self.failed.to_string());
        }
        text
    }

    #[must_use]
    pub fn apply_text(&self) -> String {
        plain_t("套用（{0} 項）(&A)").replace("{0}", &self.chosen().len().to_string())
    }

    /// 複製清單（右鍵）：一列一行、欄位用 Tab 分開。
    #[must_use]
    pub fn copy_text(&self) -> String {
        self.view()
            .iter()
            .map(|r| {
                let mut cols = vec![r.line.to_string()];
                if r.level > 0 {
                    cols.push(r.text.to_string());
                    cols.push(r.note.to_string());
                }
                cols.join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ───────────────────────── 主視窗接的部分

/// 跳至那一行（主視窗給）。
pub type Jump = Rc<dyn Fn(Id, Id)>;
/// 問要不要做（標題, 內容, 動作的按鈕, 回答後接著做；不是日文時；測試給答案）。
pub type Confirm = Rc<dyn Fn(&str, &str, &str, Box<dyn FnOnce(bool)>)>;
/// 辭典壞了的警告。
pub type Warn = Rc<dyn Fn(&str, &str)>;

#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    pub tapping: Rc<dyn Fn() -> bool>,
    pub changed: Rc<dyn Fn()>,
    pub status: Rc<dyn Fn(&str)>,
    pub config: Option<Rc<ConfigDir>>,
    pub confirm: Confirm,
    pub warn: Warn,
    /// 狀態列右邊的「取消」（空字串＝收起來）
    pub cancel_text: Rc<dyn Fn(&str)>,
    pub jump: Jump,
}

/// 學到的一筆：（寫法, 讀音, 怎麼來的, 套用前那一筆）。
type Learned = (String, String, How, Option<Entry>);

pub struct AutoRead {
    host: Host,
    pub dlg: crate::StudioRecogDialog,
    pair: crate::StudioReadingPairDialog,
    pub state: RefCell<Option<Preview>>,
    engine: RefCell<Option<Arc<Engine>>>,
    only: RefCell<Option<Vec<Id>>>,
    added: RefCell<Vec<Id>>,
    /// 小對話框正在改哪一列
    editing: Cell<Option<usize>>,
    done: RefCell<Vec<Vec<Learned>>>,
    undone: RefCell<Vec<Vec<Learned>>>,
    /// 逐字讀音資料壞了說明過了沒
    told_furigana: Cell<bool>,
}

fn menu_text() -> ModelRc<SharedString> {
    let rt = |s: &str| crate::menu_label(&crate::tc("Recognition", "", s));
    let at = |s: &str| crate::menu_label(&t(s));
    ModelRc::new(VecModel::from(
        [
            at("跳至該行(&J)"),
            at("套用此列(&P)"),
            at("套用此列(&P)"),
            at("整區勾選(&S)"),
            at("整區取消(&N)"),
            rt("複製清單(&C)"),
            at("全部勾選(&L)"),
            at("僅勾選把握高的(&H)"),
            at("修改讀音(&E)"),
            at("加入(&D)"),
        ]
        .map(SharedString::from)
        .to_vec(),
    ))
}

/// 預覽對話框的字（截圖與 [`AutoRead::new`] 共用）。
pub fn dialog_texts(dlg: &crate::StudioRecogDialog) {
    dlg.set_text(crate::RecogText {
        title: t("自動推測讀音（預覽）").into(),
        summary: SharedString::new(),
        hint: t("↑↓ 移動　Enter 跳至該行　Space 切換勾選　F2 修改讀音　Alt+↓ 候選\n套用後可用 Ctrl+Z 復原").into(),
        cancel: plain_t("取消").into(),
        apply: SharedString::new(),
        headers: ModelRc::new(VecModel::from(
            ["行", "漢字塊", "來源", "讀音"]
                .map(|h| SharedString::from(t(h)))
                .to_vec(),
        )),
    });
    dlg.set_no_split_text(SharedString::new());
    dlg.set_no_split_shown(false);
    dlg.set_menu_text(menu_text());
    dlg.set_preview(true);
}

/// 把預覽畫進對話框（字、清單、按鈕）。
pub fn show_preview(dlg: &crate::StudioRecogDialog, p: &Preview) {
    dlg.set_rows(ModelRc::new(VecModel::from(p.view())));
    let mut text = dlg.get_text();
    text.summary = p.summary().into();
    text.apply = p.apply_text().into();
    dlg.set_text(text);
    dlg.set_can_apply(!p.chosen().is_empty());
}

impl AutoRead {
    /// 建好對話框（小對話框先建：ui-shots 抓最後建的視窗）。
    pub fn new(host: Host) -> Result<Rc<AutoRead>, slint::PlatformError> {
        let pair = crate::StudioReadingPairDialog::new()?;
        crate::studio_readingtable::pair_texts(&pair);
        let dlg = crate::StudioRecogDialog::new()?;
        dialog_texts(&dlg);
        let a = Rc::new(AutoRead {
            host,
            dlg,
            pair,
            state: RefCell::new(None),
            engine: RefCell::new(None),
            only: RefCell::new(None),
            added: RefCell::new(Vec::new()),
            editing: Cell::new(None),
            done: RefCell::new(Vec::new()),
            undone: RefCell::new(Vec::new()),
            told_furigana: Cell::new(false),
        });
        a.wire();
        Ok(a)
    }

    fn say(&self, s: &str) {
        println!("自動推測讀音：{s}");
        (self.host.status)(s);
    }

    fn sync(&self) {
        if let Some(p) = self.state.borrow().as_ref() {
            show_preview(&self.dlg, p);
        }
    }

    fn wire(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.dlg.on_toggled(move |row, on| {
            if let (Some(a), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
                a.toggled(row, on);
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_option_picked(move |row, idx| {
            if let (Some(a), Ok(row), Ok(idx)) =
                (w.upgrade(), usize::try_from(row), usize::try_from(idx))
            {
                a.picked(row, idx);
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_edit_requested(move |row| {
            if let (Some(a), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
                a.edit(row);
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_next_option(move |row| {
            if let (Some(a), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
                if let Some(p) = a.state.borrow_mut().as_mut() {
                    p.next_candidate(row);
                }
                a.sync();
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_section_of(move |row| {
            w.upgrade()
                .and_then(|a| {
                    let st = a.state.borrow();
                    st.as_ref()?.section_row(usize::try_from(row).ok()?)
                })
                .and_then(|k| i32::try_from(k).ok())
                .unwrap_or(-1)
        });
        let w = Rc::downgrade(self);
        self.dlg.on_section_set(move |row, on| {
            if let (Some(a), Ok(row)) = (w.upgrade(), usize::try_from(row)) {
                let sec = a.state.borrow().as_ref().and_then(|p| p.section_row(row));
                if let Some(k) = sec {
                    a.toggled(k, on);
                }
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_check_all(move |high| {
            if let Some(a) = w.upgrade() {
                if let Some(p) = a.state.borrow_mut().as_mut() {
                    p.check_all(high);
                }
                a.sync();
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_copy_list(move || {
            let Some(a) = w.upgrade() else { return };
            let text = a
                .state
                .borrow()
                .as_ref()
                .map(Preview::copy_text)
                .unwrap_or_default();
            let ok = crate::shell::set_clipboard_text(&text);
            if !ok {
                (a.host.status)(&crate::tc("Welcome", "", "沒有複製到剪貼簿。"));
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_activated(move |row| {
            let Some(a) = w.upgrade() else { return };
            let target = usize::try_from(row)
                .ok()
                .and_then(|r| a.state.borrow().as_ref()?.jump_of(r));
            if let Some((track, line)) = target {
                (a.host.jump)(track, line);
            }
        });
        let w = self.dlg.as_weak();
        self.dlg.on_cancel(move || {
            if let Some(x) = w.upgrade() {
                let _ = crate::window_stack::hide(&x);
            }
        });
        let w = Rc::downgrade(self);
        self.dlg.on_apply(move || {
            if let Some(a) = w.upgrade() {
                a.apply();
            }
        });
        // 改讀音的小對話框
        let w = Rc::downgrade(self);
        self.pair.on_changed(move || {
            if let Some(a) = w.upgrade() {
                let (s, r) = (
                    a.pair.get_surface().to_string(),
                    a.pair.get_reading().trim().to_string(),
                );
                let (why, ok) = crate::studio_readingtable::pair_state(&s, &r);
                a.pair.set_why(why.into());
                a.pair.set_ok_enabled(ok);
            }
        });
        let w = Rc::downgrade(self);
        self.pair.on_ok(move || {
            if let Some(a) = w.upgrade() {
                let r = a.pair.get_reading().trim().to_string();
                if crate::studio_readingtable::check_pair(&a.pair.get_surface(), &r).is_some() {
                    return;
                }
                let _ = crate::window_stack::hide(&a.pair);
                if let Some(row) = a.editing.take() {
                    if let Some(p) = a.state.borrow_mut().as_mut() {
                        p.set_reading(row, &r);
                    }
                    a.sync();
                }
            }
        });
        let w = Rc::downgrade(self);
        self.pair.on_cancel(move || {
            if let Some(a) = w.upgrade() {
                a.editing.set(None);
                let _ = crate::window_stack::hide(&a.pair);
                a.sync();
            }
        });
    }

    fn toggled(self: &Rc<Self>, row: usize, on: bool) {
        let add = self.state.borrow().as_ref().and_then(|p| p.skipped_at(row));
        match add {
            Some(line) if on => self.add_lines(&[line]),
            Some(_) => {}
            None => {
                if let Some(p) = self.state.borrow_mut().as_mut() {
                    p.toggle(row, on);
                }
            }
        }
        self.sync();
    }

    fn picked(&self, row: usize, idx: usize) {
        let edit = self
            .state
            .borrow_mut()
            .as_mut()
            .is_some_and(|p| p.pick(row, idx));
        if edit {
            self.edit(row);
        }
        self.sync();
    }

    /// 開改讀音的小對話框（F2、下拉的「改讀音…」）。
    pub fn edit(&self, row: usize) {
        let Some((surface, reading)) = self.state.borrow().as_ref().and_then(|p| p.pair_of(row))
        else {
            return;
        };
        self.editing.set(Some(row));
        self.pair.set_window_title(plain_t("修改讀音(&E)").into());
        self.pair.set_surface(surface.into());
        self.pair.set_reading(reading.into());
        self.pair.set_surface_editable(false);
        self.pair.invoke_changed();
        let _ = crate::window_stack::show(&self.pair);
        self.pair.invoke_focus_first();
    }

    fn add_lines(self: &Rc<Self>, lines: &[Id]) {
        let engine = self.engine.borrow().clone();
        let Some(engine) = engine else { return };
        {
            let mut a = self.added.borrow_mut();
            for l in lines {
                if !a.contains(l) {
                    a.push(*l);
                }
            }
        }
        let only = self.only.borrow().clone();
        let added = self.added.borrow().clone();
        let keep: Vec<Row> = self
            .state
            .borrow()
            .as_ref()
            .map(|p| p.rows.clone())
            .unwrap_or_default();
        let table = self.table();
        let song = self.song();
        let mut got = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let p = s.auto_reading_preview(
                only.as_deref(),
                &added,
                engine.as_ref(),
                &table,
                song.as_deref(),
                Some(engine.furigana()),
            );
            got = Some(Preview::build(s, p, &keep));
        });
        if let Some(p) = got {
            *self.state.borrow_mut() = Some(p);
        }
    }

    fn table(&self) -> Table {
        self.host
            .config
            .as_deref()
            .map(table::load)
            .unwrap_or_default()
    }

    fn song(&self) -> Option<String> {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = s
                .song_record_key()
                .and_then(|k| k.get("sha256").and_then(|v| v.as_str()).map(String::from));
        });
        out
    }

    /// 開始（`selection`：作用在選取的行；false＝整首，提示列用）。
    pub fn start(self: &Rc<Self>, selection: bool) {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法使用自動推測讀音。"));
            return;
        }
        if LOADING.with(Cell::get) {
            self.say(&t("正在載入辭典，請稍候。"));
            return;
        }
        let mut japanese = None;
        let mut only = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            japanese = Some(s.auto_reading_is_japanese(Cjk::Auto));
            if selection {
                only = Some(match s.range_lines() {
                    Some((_, lines)) => lines.into_iter().map(|(l, _)| l).collect(),
                    None => s.selection().line.map(|(_, l)| vec![l]).unwrap_or_default(),
                });
            }
        });
        let Some(japanese) = japanese else { return };
        let me = self.clone();
        let go = move |yes: bool| {
            if yes {
                me.load_and_preview(only);
            }
        };
        if japanese {
            go(true);
        } else {
            (self.host.confirm)(
                &t("自動推測讀音"),
                &t("這首歌似乎不是日文，漢字將以日文推測讀音。仍要推測嗎？"),
                &t("仍要推測(&G)"),
                Box::new(go),
            );
        }
    }

    fn load_and_preview(self: &Rc<Self>, only: Option<Vec<Id>>) {
        let watch = slint::Timer::default();
        if ENGINE.with(|x| x.borrow().is_none()) {
            // 狀態列寫進度，旁邊有「取消」（studio-ui §1.6）
            (self.host.status)(&t("正在載入辭典…"));
            (self.host.cancel_text)(&crate::tc("Transport", "", "取消"));
            let status = self.host.status.clone();
            watch.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(100),
                move || {
                    let n = PROGRESS.load(std::sync::atomic::Ordering::Relaxed) / 10;
                    if LOADING.with(Cell::get) && n > 0 {
                        status(&format!("{} {n}%", t("正在載入辭典…")));
                    }
                },
            );
        }
        let me = self.clone();
        with_engine(move |got| {
            drop(watch);
            (me.host.cancel_text)("");
            me.engine_ready(got, only);
        });
    }

    fn engine_ready(self: &Rc<Self>, got: Result<Arc<Engine>, LoadError>, only: Option<Vec<Id>>) {
        let me = self;
        match got {
            Ok(engine) => {
                (me.host.status)("");
                if let Some(why) = engine.furigana_problem()
                    && !me.told_furigana.replace(true)
                {
                    // 逐字讀音資料壞了：整塊一份、說明一次（§2.6）
                    log("dictionary.furigana", why);
                    (me.host.status)(&t(
                        "逐字讀音資料已毀損或不完整：讀音將以整個漢字塊標注，不拆分至每個字。",
                    ));
                }
                me.preview(engine, only);
            }
            Err(LoadError::Cancelled) => (me.host.status)(&t("已取消載入辭典。")),
            Err(e) => {
                eprintln!("自動推測讀音：辭典載入失敗：{e:?}");
                let (code, detail) = match &e {
                    LoadError::Missing(d) => ("dictionary.missing", d.as_str()),
                    LoadError::Broken(d) => ("dictionary.broken", d.as_str()),
                    LoadError::Cancelled => ("dictionary.cancelled", ""),
                };
                log(code, detail);
                (me.host.status)("");
                (me.host.warn)(
                    &t("自動推測讀音"),
                    &t("辭典檔已毀損或不完整，請重新安裝 {app}。"),
                );
            }
        }
    }

    fn preview(self: &Rc<Self>, engine: Arc<Engine>, only: Option<Vec<Id>>) {
        *self.engine.borrow_mut() = Some(engine.clone());
        *self.only.borrow_mut() = only.clone();
        self.added.borrow_mut().clear();
        let table = self.table();
        let song = self.song();
        let mut got = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let p = s.auto_reading_preview(
                only.as_deref(),
                &[],
                engine.as_ref(),
                &table,
                song.as_deref(),
                Some(engine.furigana()),
            );
            got = Some(Preview::build(s, p, &[]));
        });
        let Some(p) = got else { return };
        if p.rows.is_empty() && p.skipped.is_empty() {
            self.say(&if only.is_some() {
                t("選取的行中沒有需要標注讀音的漢字。")
            } else {
                t("此曲沒有需要標注讀音的漢字。")
            });
            return;
        }
        (self.host.status)("");
        *self.state.borrow_mut() = Some(p);
        self.sync();
        self.dlg.set_current(-1);
        let _ = crate::window_stack::show(&self.dlg);
        self.dlg.invoke_focus_list();
    }

    fn apply(&self) {
        let (revision, picks, wanted) = {
            let st = self.state.borrow();
            let Some(p) = st.as_ref() else { return };
            let chosen = p.chosen();
            if chosen.is_empty() {
                return;
            }
            let wanted: Vec<Option<(String, String, How)>> = chosen
                .iter()
                .map(|r| {
                    r.how()
                        .map(|h| (r.item.surface.clone(), r.reading.clone(), h))
                })
                .collect();
            (p.revision, p.picks(), wanted)
        };
        let _ = crate::window_stack::hide(&self.dlg);
        let mut result = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            result = Some(s.auto_reading_commit(revision, &picks));
        });
        let results = match result {
            Some(Ok((_cs, results))) => results,
            Some(Err(AutoReadingRefusal::Tapping)) => {
                self.say(&t("打點模式中無法使用自動推測讀音。"));
                return;
            }
            Some(Err(AutoReadingRefusal::Stale)) => {
                self.say(&t("預覽開啟期間歌詞已變更，未套用；請重新推測。"));
                return;
            }
            None => return,
        };
        (self.host.changed)();
        let ok = results.iter().filter(|r| r.is_ok()).count();
        if ok > 0 {
            let learn: Vec<(String, String, How)> = wanted
                .into_iter()
                .zip(&results)
                .filter_map(|(w, r)| if r.is_ok() { w } else { None })
                .collect();
            let learned = self.learn(&learn);
            self.done.borrow_mut().push(learned);
            self.undone.borrow_mut().clear();
        }
        let mut text = t("已補上 {0} 份讀音。").replace("{0}", &ok.to_string());
        let missed = results.len() - ok;
        if missed > 0 {
            text += &t("{0} 份未套用（該段文字已有讀音，或跨越單位的中間）。")
                .replace("{0}", &missed.to_string());
        }
        for r in &results {
            if let Err(e) = r {
                println!(
                    "自動推測讀音：沒套上：{}",
                    match e {
                        Refused::Gone => "gone",
                        Refused::Covered => "covered",
                        Refused::SplitsUnit => "splits_unit",
                    }
                );
            }
        }
        self.say(&text);
    }

    /// 學進我的讀音表；回學到的（復原用）。寫不進去時在狀態列說一次。
    fn learn(&self, wanted: &[(String, String, How)]) -> Vec<Learned> {
        let Some(dir) = self.host.config.clone() else {
            return Vec::new();
        };
        let song = self.song();
        let mut out = Vec::new();
        let mut failed = false;
        for (surface, reading, how) in wanted {
            match table::learn(
                &dir,
                surface,
                reading,
                *how,
                song.as_deref(),
                SystemTime::now(),
            ) {
                Ok(before) => {
                    println!("自動推測讀音：學 {surface} {reading} {}", how.as_str());
                    out.push((surface.clone(), reading.clone(), *how, before));
                }
                Err(e) => {
                    eprintln!("自動推測讀音：我的讀音表寫不進去：{e:?}");
                    failed = true;
                }
            }
        }
        if failed {
            self.say(&t("讀音已補上，但我的讀音表未能儲存（{0}）。").replace("{0}", "readings"));
        }
        out
    }

    /// 主視窗復原了「自動推測讀音」那一步：學到的條目放回套用前的值。
    pub fn undone(&self) {
        let Some(learned) = self.done.borrow_mut().pop() else {
            return;
        };
        if let Some(dir) = self.host.config.as_deref() {
            for (surface, reading, _how, before) in learned.iter().rev() {
                let _ = table::restore(dir, surface, reading, before.clone());
                println!("自動推測讀音：復原學到的 {surface} {reading}");
            }
        }
        self.undone.borrow_mut().push(learned);
    }

    /// 主視窗重做了「自動推測讀音」那一步：再學一次。
    pub fn redone(&self) {
        let Some(learned) = self.undone.borrow_mut().pop() else {
            return;
        };
        let wanted: Vec<(String, String, How)> =
            learned.into_iter().map(|(s, r, h, _)| (s, r, h)).collect();
        let again = self.learn(&wanted);
        self.done.borrow_mut().push(again);
    }

    /// 換了文件：學到的紀錄不再對應復原歷史。
    pub fn reset(&self) {
        self.done.borrow_mut().clear();
        self.undone.borrow_mut().clear();
    }

    /// 測試用（辭典在這裡同步載入）：`autoReading.run`（整首）、`autoReading.runSel`、`autoReading.dump`、`autoReading.toggle:<列>=<0|1>`、
    /// `autoReading.pick:<列>=<第幾個>`、`autoReading.read:<列>=<讀音>`（照小對話框按確定）、`autoReading.next:<列>`、
    /// `autoReading.jump:<列>`、`autoReading.apply`、`autoReading.close`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        let row_eq = |v: &str| {
            let (r, x) = v.split_once('=').unwrap_or((v, ""));
            (r.parse::<i32>().unwrap_or(-1), x.to_string())
        };
        if cmd == "autoReading.load" {
            load_now();
        } else if cmd == "autoReading.run" {
            load_now();
            self.start(false);
        } else if cmd == "autoReading.runSel" {
            load_now();
            self.start(true);
        } else if let Some(v) = cmd.strip_prefix("autoReading.toggle:") {
            let (r, on) = row_eq(v);
            self.dlg.invoke_toggled(r, on == "1");
        } else if let Some(v) = cmd.strip_prefix("autoReading.pick:") {
            let (r, i) = row_eq(v);
            self.dlg.invoke_option_picked(r, i.parse().unwrap_or(-1));
        } else if let Some(v) = cmd.strip_prefix("autoReading.read:") {
            let (r, reading) = row_eq(v);
            self.dlg.invoke_edit_requested(r);
            self.pair.set_reading(reading.into());
            self.pair.invoke_changed();
            println!(
                "測試：自動推測 小對話框「{}」{}",
                self.pair.get_why(),
                if self.pair.get_ok_enabled() {
                    "可以按確定"
                } else {
                    "不能按確定"
                }
            );
            if self.pair.get_ok_enabled() {
                self.pair.invoke_ok();
            } else {
                self.pair.invoke_cancel();
            }
        } else if let Some(v) = cmd.strip_prefix("autoReading.next:") {
            self.dlg.invoke_next_option(v.parse().unwrap_or(-1));
        } else if let Some(v) = cmd.strip_prefix("autoReading.jump:") {
            self.dlg.invoke_activated(v.parse().unwrap_or(-1));
        } else if cmd == "autoReading.apply" {
            self.dlg.invoke_apply();
        } else if cmd == "autoReading.close" {
            self.dlg.invoke_cancel();
        } else if cmd == "autoReading.dump" {
            use slint::Model;
            println!("測試：自動推測 摘要｜{}", self.dlg.get_text().summary);
            for (i, r) in self.dlg.get_rows().iter().enumerate() {
                let opts: Vec<String> = r.options.iter().map(|s| s.to_string()).collect();
                let cur = usize::try_from(r.option_index)
                    .ok()
                    .and_then(|k| opts.get(k).cloned())
                    .unwrap_or_default();
                println!(
                    "測試：自動推測 {i}｜{}｜{}｜{}｜{}｜{}｜{}｜{}｜選 {cur}",
                    r.level,
                    r.line,
                    r.text,
                    r.note,
                    if r.checked { "勾" } else { "不勾" },
                    if r.enabled { "可動" } else { "停用" },
                    opts.join("／")
                );
            }
            println!(
                "測試：自動推測 按鈕「{}」{}",
                self.dlg.get_text().apply,
                if self.dlg.get_can_apply() {
                    "可以按"
                } else {
                    "不能按"
                }
            );
        } else {
            return false;
        }
        true
    }
}

/// ui-shots 用：照合成的文件推一次（要辭典；沒有時 None），回填好的預覽對話框（和藍圖 bp-auto-reading 並排）。
#[must_use]
pub fn shot_dialog(text: &str) -> Option<crate::StudioRecogDialog> {
    let dir = dictionary_dir()?;
    let engine = engine::load(&dir).ok()?;
    let s = crate::studio_tidy::session_of(text)?;
    let p = s.auto_reading_preview(
        None,
        &[],
        engine.as_ref(),
        &Table::default(),
        None,
        Some(engine.furigana()),
    );
    let pv = Preview::build(&s, p, &[]);
    let dlg = crate::StudioRecogDialog::new().ok()?;
    dialog_texts(&dlg);
    show_preview(&dlg, &pv);
    Some(dlg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cands: &[&str], reading: &str, source: Source) -> Row {
        Row {
            item: Item {
                at: (0, 0),
                from: 0,
                to: 2,
                surface: "宇宙".into(),
                candidates: cands.iter().map(|s| (*s).to_string()).collect(),
                parts: Vec::new(),
                confidence: Confidence::Mid,
                source,
            },
            at: LineRef {
                text: String::new(),
                line: Id::new(1).unwrap_or_else(|| unreachable!()),
                track: Id::new(1).unwrap_or_else(|| unreachable!()),
                number: "1".into(),
            },
            reading: reading.into(),
            checked: false,
        }
    }

    #[test]
    fn what_is_learned() {
        let dict = Source::Dictionary { kinds: 2 };
        // 第一個建議：不學；挑第二個：picked；打的：edited；照別首學到的照用：picked
        assert_eq!(row(&["うちゅう", "そら"], "うちゅう", dict).how(), None);
        assert_eq!(
            row(&["うちゅう", "そら"], "そら", dict).how(),
            Some(How::Picked)
        );
        assert_eq!(row(&["うちゅう"], "ほし", dict).how(), Some(How::Edited));
        let other = Source::MyTable { same_song: false };
        assert_eq!(row(&["そら"], "そら", other).how(), Some(How::Picked));
        let same = Source::MyTable { same_song: true };
        assert_eq!(row(&["そら"], "そら", same).how(), None);
    }

    #[test]
    fn options_and_rules() {
        let r = row(
            &["うちゅう", "そら"],
            "そら",
            Source::Dictionary { kinds: 2 },
        );
        let (opts, cur) = r.options();
        assert_eq!(opts.len(), 3);
        assert_eq!(cur, 1);
        // 打的讀音不在候選：放最前面
        let r = row(&["うちゅう"], "ほし", Source::Dictionary { kinds: 1 });
        assert_eq!(r.options().0[0], "ほし");
        assert!(r.usable());
        // 沒有讀音：不能勾；不是假名、和原文相同：不能勾
        assert!(!row(&[], "", Source::None).usable());
        assert!(!row(&[], "abc", Source::None).usable());
        assert!(!row(&[], "宇宙", Source::None).usable());
    }
}
