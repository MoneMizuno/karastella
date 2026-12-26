//! Studio Rust 版的「歌詞 ▸ 讀音 ▸ 我的讀音表…」（lyric.reading.table；Qt 版 `apps/karastella_studio/reading_table.py`；
//! design/auto-reading §2.5；藍圖 `bp-reading-table`；PV-461～PV-464）。
//!
//! - 讀音自動推測學到的讀音與你自己加的，所有歌共用；存在設定資料夾的 `dictionary/readings.json`（核心 `autoread::table`）。
//! - 搜尋寫法或讀音、照「怎麼來的」篩；五欄：寫法、讀音、怎麼來的、用在幾首、最後一次（本機日期，新的在前）。
//! - 新增、編輯（只改讀音，紀錄照舊）、刪除（先確認）、匯入（UTF-8 的 TSV，先預覽新增／已有／略過）、匯出（只寫工作目錄）。
//!   **改了立即寫檔**，和選項的確定／取消無關。
//! - 壞檔：當作空的、不覆寫，上方說明並提供「清除…」；較新版本存的：只能看。
//! - 問與選檔經 [`Host`]（PC 當場跳；測試換成給定的回答）。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use karastella_core::autoread::table::{self, Entry, How, Refusal};
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::store::SaveError;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// 選完／問完再接著做（PC 上當場呼叫）。
pub type Then<T> = Box<dyn FnOnce(T)>;
/// 詢問框（標題, 內容, 動作的按鈕, 回答後接著做：要不要）。
pub type Confirm = Rc<dyn Fn(&str, &str, &str, Then<bool>)>;
/// 匯出的位置（工作目錄, 選完接著做：選的檔；取消是 None）。
pub type PickExport = Rc<dyn Fn(&Path, Then<Option<PathBuf>>)>;
/// 匯入的檔（選完接著做；取消是 None）。
pub type PickImport = Rc<dyn Fn(Then<Option<PathBuf>>)>;

/// 「怎麼來的」的篩選順序（第 0 項是「全部」）。
pub const HOWS: [How; 4] = [How::Edited, How::Picked, How::Added, How::Imported];

fn tr(s: &str) -> String {
    crate::tc("ReadingTable", "", s)
}

/// 「怎麼來的」的說法（Qt 版 `how_text`）。
#[must_use]
pub fn how_text(h: How) -> String {
    tr(match h {
        How::Edited => "您修改的",
        How::Picked => "從候選中選取的",
        How::Added => "您新增的",
        How::Imported => "匯入的",
    })
}

/// 不合規則的說明（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: Refusal) -> String {
    tr(match r {
        Refusal::BadSurface => "寫法須包含漢字，最多 32 個字，不得包含空白。",
        Refusal::Empty => "請輸入讀音。",
        Refusal::NotKana => "讀音僅可使用假名（平假名、片假名、長音符號）。",
        Refusal::SameAsSurface => "讀音與寫法相同，不需記錄。",
        Refusal::TooLong => "讀音過長（每個漢字最多 6 個假名）。",
    })
}

/// 檢查一組寫法與讀音：合格 None（Qt 版 `Settings.readings_check`）。
#[must_use]
pub fn check_pair(surface: &str, reading: &str) -> Option<Refusal> {
    match table::check_surface(surface) {
        Err(r) => Some(r),
        Ok(s) => table::check_reading(&s, reading).err(),
    }
}

/// 千分位（`20000` → `20,000`；Qt 版 `f"{n:,}"`）。
#[must_use]
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `2000-01-01T12:00:00Z`（UTC）→ 本機的日期 `2000-01-01`；看不懂的回空字串（Qt 版 `local_date`）。
#[must_use]
pub fn local_date(stamp: &str) -> String {
    let Some(unix) = crate::studio_recovery::unix_of_rfc3339(stamp) else {
        return String::new();
    };
    #[cfg(windows)]
    if let Some(d) = karastella_shell::locale::local_ymd(unix) {
        return d;
    }
    #[cfg(target_os = "android")]
    if let Some(d) = crate::intent::local_text(unix, None) {
        return d;
    }
    let _ = unix;
    stamp.get(..10).unwrap_or_default().to_string()
}

/// 搜尋與篩選後要顯示的（最後一次新的在前；同時間照寫法、讀音；Qt 版 `visible_entries`）。
#[must_use]
pub fn visible<'a>(entries: &'a [Entry], query: &str, how: Option<How>) -> Vec<&'a Entry> {
    let q = query.trim();
    let mut out: Vec<&Entry> = entries
        .iter()
        .filter(|e| how.is_none_or(|h| e.how == h))
        .filter(|e| q.is_empty() || e.surface.contains(q) || e.reading.contains(q))
        .collect();
    out.sort_by(|a, b| {
        b.last
            .cmp(&a.last)
            .then_with(|| (&a.surface, &a.reading).cmp(&(&b.surface, &b.reading)))
    });
    out
}

/// 一列的五格（Qt 版 `refill` 的 cells）。
#[must_use]
pub fn row_of(e: &Entry) -> crate::ReadingTableRow {
    let used = if e.songs > 0 {
        tr("{0} 首").replace("{0}", &e.songs.to_string())
    } else {
        "—".into()
    };
    let last = local_date(&e.last);
    crate::ReadingTableRow {
        surface: e.surface.as_str().into(),
        reading: e.reading.as_str().into(),
        how: how_text(e.how).into(),
        used: used.into(),
        last: if last.is_empty() {
            "—".into()
        } else {
            last.into()
        },
    }
}

/// 匯入前的預覽說明（Qt 版 `import_current`）。
#[must_use]
pub fn import_summary(c: &table::ImportCount, bad: &[usize]) -> String {
    let mut text = tr("新增 {0} 筆、已經有 {1} 筆、表滿了略過 {2} 筆。")
        .replace("{0}", &c.added.to_string())
        .replace("{1}", &c.existing.to_string())
        .replace("{2}", &c.full.to_string());
    if !bad.is_empty() {
        let mut shown: Vec<String> = bad.iter().take(10).map(ToString::to_string).collect();
        if bad.len() > 10
            && let Some(l) = shown.last_mut()
        {
            l.push('…');
        }
        text.push('\n');
        text.push_str(&tr("不合規則、略過的行：{0}").replace("{0}", &shown.join("、")));
    }
    text
}

/// 小對話框的說明與能不能按確定：兩欄都空的時不寫原因，但不能按（Qt 版 PairDialog `_check`）。
#[must_use]
pub fn pair_state(surface: &str, reading: &str) -> (String, bool) {
    if surface.is_empty() && reading.is_empty() {
        return (String::new(), false);
    }
    match check_pair(surface, reading) {
        Some(c) => (refusal_text(c), false),
        None => (String::new(), true),
    }
}

pub(crate) fn pair_texts(p: &crate::StudioReadingPairDialog) {
    // 欄位標籤留著助記符：Alt＋字母把焦點移到欄位（KBuddy，PV-502）
    p.set_surface_label(tr("寫法(&S)：").into());
    p.set_reading_label(tr("讀音(&R)：").into());
    p.set_ok_text(crate::plain(&crate::tc("Options", "", "確定")).into());
    p.set_cancel_text(crate::plain(&crate::tc("Options", "", "取消")).into());
}

/// ui-shots 用：新增讀音的小對話框，填好這兩個字。
pub fn shot_pair(
    surface: &str,
    reading: &str,
) -> Result<crate::StudioReadingPairDialog, slint::PlatformError> {
    let p = crate::StudioReadingPairDialog::new()?;
    pair_texts(&p);
    p.set_window_title(tr("新增讀音").into());
    p.set_surface(surface.into());
    p.set_reading(reading.into());
    let (why, ok) = pair_state(surface, reading);
    p.set_why(why.into());
    p.set_ok_enabled(ok);
    Ok(p)
}

/// 宿主給的東西（主視窗接；單元測試用假的）。
#[derive(Clone)]
pub struct Host {
    pub config: Option<Rc<ConfigDir>>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 工作目錄（沒設時 None）
    pub workdir: Rc<dyn Fn() -> Option<PathBuf>>,
    pub confirm: Confirm,
    pub pick_import: PickImport,
    pub pick_export: PickExport,
}

/// 新增或編輯哪一筆。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pair {
    Add,
    Edit { surface: String, old: String },
}

/// 我的讀音表的對話框（主視窗開一個）。
pub struct ReadingTable {
    host: Host,
    win: crate::StudioReadingTableDialog,
    pair: crate::StudioReadingPairDialog,
    table: RefCell<table::Table>,
    /// 畫面上每一列是哪一筆（寫法, 讀音）
    shown: RefCell<Vec<(String, String)>>,
    pairing: RefCell<Option<Pair>>,
}

impl ReadingTable {
    pub fn new(host: Host) -> Result<Rc<ReadingTable>, slint::PlatformError> {
        // 小對話框先建（ui-shots 的截圖平台抓最後建的那一個視窗）
        let pair = crate::StudioReadingPairDialog::new()?;
        pair_texts(&pair);
        let win = crate::StudioReadingTableDialog::new()?;
        win.set_text(crate::ReadingTableText {
            title: tr("我的讀音表").into(),
            search: tr("搜尋寫法或讀音…").into(),
            how: tr("來源(&H)：").into(),
            h_surface: tr("寫法").into(),
            h_reading: tr("讀音").into(),
            h_how: tr("來源").into(),
            h_used: tr("使用於").into(),
            h_last: tr("上次使用").into(),
            note: tr(
                "此處的變更會立即儲存，與選項的確定／取消無關。您在讀音自動推測的預覽中修改過的讀音，或從候選中選取第一個以外的讀音，會記錄於此，所有歌曲共用；在其他歌曲中會排在候選第一位，預設不勾選，同一首則直接套用。",
            )
            .into(),
            // 按鈕留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）
            add: tr("新增…(&N)").into(),
            edit: tr("編輯…(&E)").into(),
            delete: tr("刪除(&D)").into(),
            import: tr("匯入…(&I)").into(),
            export: tr("匯出…(&X)").into(),
            close: tr("關閉").into(),
            clear: tr("清除…(&C)").into(),
        });
        let mut hows: Vec<SharedString> = vec![tr("全部").into()];
        hows.extend(HOWS.iter().map(|h| SharedString::from(how_text(*h))));
        win.set_hows(ModelRc::new(VecModel::from(hows)));
        let s = Rc::new(ReadingTable {
            host,
            win,
            pair,
            table: RefCell::new(table::Table::default()),
            shown: RefCell::default(),
            pairing: RefCell::default(),
        });
        macro_rules! on {
            ($obj:ident . $cb:ident => |$me:ident $(, $a:ident)*| $body:expr) => {{
                let w = Rc::downgrade(&s);
                s.$obj.$cb(move |$($a),*| {
                    if let Some($me) = w.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(win.on_filter_changed => |me| me.refill(None));
        on!(win.on_pick => |me, i| me.win.set_current(i));
        on!(win.on_add => |me| me.add());
        on!(win.on_edit => |me| me.edit());
        on!(win.on_delete => |me| me.delete());
        on!(win.on_import => |me| me.import());
        on!(win.on_export => |me| me.export());
        on!(win.on_clear => |me| me.clear());
        on!(win.on_closed => |me| {
            let _ = crate::window_stack::hide(&me.pair);
            let _ = crate::window_stack::hide(&me.win);
        });
        on!(pair.on_changed => |me| me.pair_check());
        on!(pair.on_ok => |me| me.pair_ok());
        on!(pair.on_cancel => |me| {
            me.pairing.borrow_mut().take();
            let _ = crate::window_stack::hide(&me.pair);
        });
        Ok(s)
    }

    fn say(&self, text: &str) {
        println!("我的讀音表：{text}");
        (self.host.status)(text);
    }

    /// 開：讀檔、填好、顯示（沒有設定資料夾時不開）。
    pub fn open(&self) {
        if self.host.config.is_none() {
            return;
        }
        self.win.set_query(SharedString::new());
        self.win.set_how_index(0);
        self.reload(None);
        let _ = crate::window_stack::show(&self.win);
    }

    fn readonly(&self) -> bool {
        let t = self.table.borrow();
        t.corrupt || t.newer
    }

    fn reload(&self, select: Option<(String, String)>) {
        let Some(dir) = self.host.config.as_deref() else {
            return;
        };
        let t = table::load(dir);
        let banner = if t.corrupt {
            tr(
                "讀音表檔案已毀損：已視為空白，不會覆寫。按「清除…」會將毀損的檔案重新命名並保留，再從空白重新開始。",
            )
        } else if t.newer {
            tr("此讀音表由較新版本的 {app} 儲存：僅供檢視，無法修改。")
        } else {
            String::new()
        };
        self.win.set_banner(banner.into());
        self.win.set_show_clear(t.corrupt);
        self.win.set_readonly(t.corrupt || t.newer);
        self.win.set_has_entries(!t.entries.is_empty());
        *self.table.borrow_mut() = t;
        self.refill(select);
    }

    fn refill(&self, select: Option<(String, String)>) {
        let how = usize::try_from(self.win.get_how_index() - 1)
            .ok()
            .and_then(|i| HOWS.get(i).copied());
        let query = self.win.get_query().to_string();
        let t = self.table.borrow();
        let rows = visible(&t.entries, &query, how);
        let keep = select.or_else(|| self.chosen());
        let current = keep.as_ref().and_then(|k| {
            rows.iter()
                .position(|e| (&e.surface, &e.reading) == (&k.0, &k.1))
        });
        *self.shown.borrow_mut() = rows
            .iter()
            .map(|e| (e.surface.clone(), e.reading.clone()))
            .collect();
        let model: Vec<crate::ReadingTableRow> = rows.iter().map(|e| row_of(e)).collect();
        self.win.set_rows(ModelRc::new(VecModel::from(model)));
        self.win
            .set_current(current.and_then(|c| i32::try_from(c).ok()).unwrap_or(-1));
        self.win.set_count(
            tr("{0} 筆（上限 {1}）")
                .replace("{0}", &thousands(t.entries.len()))
                .replace("{1}", &thousands(table::MAX_ENTRIES))
                .into(),
        );
    }

    /// 選到的那一筆（寫法, 讀音）。
    fn chosen(&self) -> Option<(String, String)> {
        let i = usize::try_from(self.win.get_current()).ok()?;
        self.shown.borrow().get(i).cloned()
    }

    /// 寫不進去時說原因；回 true＝失敗了（Qt 版 `_failed`）。
    fn failed(&self, e: &SaveError) {
        if matches!(e, SaveError::Invalid(_)) {
            self.say(
                &tr("我的讀音表滿了（上限 {0} 筆，每個寫法 8 個讀音）。")
                    .replace("{0}", &thousands(table::MAX_ENTRIES)),
            );
        } else {
            self.say(&crate::codes::code_text(
                &e.diagnostic().code,
                &BTreeMap::new(),
            ));
        }
    }

    fn open_pair(&self, mode: Pair, title: &str, surface: &str, reading: &str) {
        let editable = mode == Pair::Add;
        *self.pairing.borrow_mut() = Some(mode);
        self.pair.set_window_title(title.into());
        self.pair.set_surface(surface.into());
        self.pair.set_reading(reading.into());
        self.pair.set_surface_editable(editable);
        self.pair_check();
        let _ = crate::window_stack::show(&self.pair);
        self.pair.invoke_focus_first();
    }

    fn pair_values(&self) -> (String, String) {
        (
            self.pair.get_surface().trim().to_string(),
            self.pair.get_reading().trim().to_string(),
        )
    }

    /// 打字時檢查（Qt 版 PairDialog `_check`）。
    fn pair_check(&self) {
        let (s, r) = self.pair_values();
        let (why, ok) = pair_state(&s, &r);
        self.pair.set_why(why.into());
        self.pair.set_ok_enabled(ok);
    }

    fn pair_ok(&self) {
        let (s, r) = self.pair_values();
        if check_pair(&s, &r).is_some() {
            return;
        }
        let Some(mode) = self.pairing.borrow_mut().take() else {
            return;
        };
        let _ = crate::window_stack::hide(&self.pair);
        let Some(dir) = self.host.config.clone() else {
            return;
        };
        match mode {
            Pair::Add => match table::add(&dir, &s, &r, SystemTime::now()) {
                Err(e) => self.failed(&e),
                Ok(added) => {
                    if !added {
                        self.say(
                            &tr("「{0}」讀作「{1}」已在表中。")
                                .replace("{0}", &s)
                                .replace("{1}", &r),
                        );
                    } else {
                        println!("我的讀音表：新增 {s} {r}");
                    }
                    self.reload(Some((s, r)));
                }
            },
            Pair::Edit { surface, old } => {
                if r == old {
                    return;
                }
                match table::replace(&dir, &surface, &old, &r) {
                    Err(e) => self.failed(&e),
                    Ok(done) => {
                        if !done {
                            self.say(&tr("這一筆已不在表中（可能已在其他視窗刪除）。"));
                        } else {
                            println!("我的讀音表：改 {surface} {old} → {r}");
                        }
                        self.reload(Some((surface, r)));
                    }
                }
            }
        }
    }

    pub fn add(&self) {
        if self.readonly() {
            return;
        }
        self.open_pair(Pair::Add, &tr("新增讀音"), "", "");
    }

    pub fn edit(&self) {
        let Some((surface, old)) = self.chosen() else {
            return;
        };
        if self.readonly() {
            return;
        }
        self.open_pair(
            Pair::Edit {
                surface: surface.clone(),
                old: old.clone(),
            },
            &tr("編輯讀音"),
            &surface,
            &old,
        );
    }

    pub fn delete(self: &Rc<Self>) {
        let Some((surface, reading)) = self.chosen() else {
            return;
        };
        if self.readonly() {
            return;
        }
        let me = Rc::downgrade(self);
        (self.host.confirm)(
            &tr("刪除讀音"),
            &tr("要從我的讀音表刪除「{0}」讀「{1}」嗎？")
                .replace("{0}", &surface)
                .replace("{1}", &reading),
            &tr("刪除(&D)"),
            Box::new(move |yes| {
                let Some(me) = me.upgrade() else { return };
                if !yes {
                    return;
                }
                let Some(dir) = me.host.config.clone() else {
                    return;
                };
                match table::remove(&dir, &surface, &reading) {
                    Err(e) => me.failed(&e),
                    Ok(()) => {
                        println!("我的讀音表：刪除 {surface} {reading}");
                        me.reload(None);
                    }
                }
            }),
        );
    }

    pub fn clear(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        (self.host.confirm)(
            &tr("清除讀音表"),
            &tr("要清除整份讀音表嗎？毀損的檔案將重新命名並保留。"),
            &tr("清除(&C)"),
            Box::new(move |yes| {
                let Some(me) = me.upgrade() else { return };
                if !yes {
                    return;
                }
                let Some(dir) = me.host.config.clone() else {
                    return;
                };
                match table::clear(&dir, SystemTime::now()) {
                    Err(e) => me.failed(&e),
                    Ok(kept) => {
                        if let Some(k) = kept {
                            let name = Path::new(&k)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or(k);
                            me.say(
                                &tr("已將毀損的讀音表重新命名並保留為 {0}。").replace("{0}", &name),
                            );
                        }
                        me.reload(None);
                    }
                }
            }),
        );
    }

    pub fn import(self: &Rc<Self>) {
        if self.readonly() {
            return;
        }
        let me = Rc::downgrade(self);
        (self.host.pick_import)(Box::new(move |path| {
            let (Some(me), Some(path)) = (me.upgrade(), path) else {
                return;
            };
            me.import_from(&path);
        }));
    }

    /// 匯入的第二步（選好檔之後）：讀、預覽、問、寫（Qt 版 `import_current`）。
    pub fn import_from(self: &Rc<Self>, path: &Path) {
        let bytes = match karastella_core::sandbox::read_any(path, table::MAX_FILE) {
            Ok(b) => b,
            Err(e) => {
                self.say(&crate::codes::read_failure(&e, path).1);
                return;
            }
        };
        let parsed = table::parse_tsv(&String::from_utf8_lossy(&bytes));
        if parsed.rows.is_empty() {
            self.say(&tr(
                "此檔案中沒有可用的讀音（格式為每行「寫法<Tab>讀音」）。",
            ));
            return;
        }
        let count = table::preview_import(&self.table.borrow(), &parsed.rows);
        let text = import_summary(&count, &parsed.bad_lines);
        if count.added == 0 {
            self.say(&text.replace('\n', " "));
            return;
        }
        let me = Rc::downgrade(self);
        let rows = parsed.rows;
        (self.host.confirm)(
            &tr("匯入讀音"),
            &format!("{text}\n\n{}", tr("要匯入嗎？")),
            &tr("匯入(&I)"),
            Box::new(move |yes| {
                let Some(me) = me.upgrade() else { return };
                if !yes {
                    return;
                }
                let Some(dir) = me.host.config.clone() else {
                    return;
                };
                match table::import(&dir, &rows, SystemTime::now()) {
                    Err(e) => me.failed(&e),
                    Ok(c) => {
                        me.say(&tr("已匯入 {0} 筆。").replace("{0}", &c.added.to_string()));
                        me.reload(None);
                    }
                }
            }),
        );
    }

    pub fn export(self: &Rc<Self>) {
        let Some(wd) = (self.host.workdir)().filter(|w| w.is_dir()) else {
            self.say(&tr(
                "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。",
            ));
            return;
        };
        let me = Rc::downgrade(self);
        let wd2 = wd.clone();
        (self.host.pick_export)(
            &wd,
            Box::new(move |path| {
                let (Some(me), Some(path)) = (me.upgrade(), path) else {
                    return;
                };
                me.export_to(&wd2, &path);
            }),
        );
    }

    /// 寫匯出檔（UTF-8 的 TSV，經沙箱、只寫工作目錄；Qt 版 `export_table`）。回有沒有寫好。
    pub fn export_to(&self, wd: &Path, path: &Path) -> bool {
        let text = table::export_tsv(&self.table.borrow());
        let policy = karastella_core::sandbox::Policy {
            config_dir: self.host.config.as_deref().map(|d| d.path().to_path_buf()),
            broad_confirmed: true,
            ..karastella_core::sandbox::Policy::default()
        };
        let written = karastella_core::sandbox::Sandbox::open(wd, &policy)
            .and_then(|sb| sb.write_atomic(path, text.as_bytes()).map(|_| ()));
        if let Err(e) = written {
            let mut args = BTreeMap::new();
            args.insert(
                "path".to_string(),
                karastella_core::diag::ArgValue::Str(path.display().to_string()),
            );
            self.say(&crate::codes::code_text(e.code, &args));
            return false;
        }
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.say(&tr("已匯出到 {0}").replace("{0}", &file));
        true
    }

    /// 測試用：`readingTable.search:<字>`、`readingTable.how:<0–4>`、`readingTable.pick:<列>`、
    /// `readingTable.add:<寫法>,<讀音>`、`readingTable.edit:<讀音>`、`readingTable.delete`、`readingTable.import:<檔>`、
    /// `readingTable.export:<檔>`、`readingTable.clear`、`readingTable.pair:<寫法>,<讀音>`（只填、不按確定）、`readingTable.dump`、
    /// `readingTable.close`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        let Some(c) = cmd.strip_prefix("readingTable.") else {
            return false;
        };
        let pair2 = |v: &str| -> (String, String) {
            let (a, b) = v.split_once(',').unwrap_or((v, ""));
            (a.to_string(), b.to_string())
        };
        if let Some(q) = c.strip_prefix("search:") {
            self.win.set_query(q.into());
            self.refill(None);
        } else if let Some(i) = c.strip_prefix("how:").and_then(|v| v.parse().ok()) {
            self.win.set_how_index(i);
            self.refill(None);
        } else if let Some(i) = c.strip_prefix("pick:").and_then(|v| v.parse().ok()) {
            self.win.set_current(i);
        } else if let Some(v) = c.strip_prefix("add:") {
            let (s, r) = pair2(v);
            self.add();
            self.pair.set_surface(s.into());
            self.pair.set_reading(r.into());
            self.pair_check();
            self.pair_ok();
        } else if let Some(r) = c.strip_prefix("edit:") {
            self.edit();
            self.pair.set_reading(r.into());
            self.pair_check();
            self.pair_ok();
        } else if let Some(v) = c.strip_prefix("pair:") {
            let (s, r) = pair2(v);
            self.pair.set_surface(s.into());
            self.pair.set_reading(r.into());
            self.pair_check();
            println!(
                "測試：讀音的小對話框 確定{}｜{}",
                if self.pair.get_ok_enabled() {
                    "可以按"
                } else {
                    "不能按"
                },
                self.pair.get_why()
            );
        } else if c == "delete" {
            self.delete();
        } else if c == "clear" {
            self.clear();
        } else if let Some(p) = c.strip_prefix("import:") {
            self.import_from(Path::new(p));
        } else if let Some(p) = c.strip_prefix("export:") {
            match (self.host.workdir)() {
                Some(wd) => {
                    self.export_to(&wd, &wd.join(p));
                }
                None => self.say("沒有工作目錄"),
            }
        } else if c == "close" {
            self.win.invoke_closed();
        } else if c == "dump" {
            let t = self.table.borrow();
            println!(
                "測試：我的讀音表 {}｜{}｜唯讀 {}｜選到 {}",
                self.win.get_count(),
                self.win.get_banner(),
                t.corrupt || t.newer,
                self.win.get_current()
            );
            for (s, r) in self.shown.borrow().iter() {
                println!("測試：我的讀音表 列 {s}\t{r}");
            }
        } else {
            return false;
        }
        true
    }
}

/// 藍圖與 Qt 版截圖同一份樣本（常見的當て字例子，不是歌詞）寫進 `dir`（清掉舊的再寫）：
/// （寫法, 讀音, 怎麼來的, 用在幾首, 最後一次〔UTC 03:00，換算到大多數時區仍是同一天〕）。
pub fn write_sample(dir: &ConfigDir) -> Result<(), SaveError> {
    use std::time::{Duration, UNIX_EPOCH};
    // 2000-01-01T03:00:00Z 起算的第幾天
    let day = |d: u64| UNIX_EPOCH + Duration::from_secs(946_695_600 + (d - 1) * 86_400);
    table::clear(dir, day(1))?;
    let sample: [(&str, &str, How, u32, u64); 8] = [
        ("宇宙", "そら", How::Edited, 4, 28),
        ("運命", "さだめ", How::Edited, 3, 27),
        ("本気", "まじ", How::Edited, 2, 25),
        ("瞬間", "とき", How::Edited, 2, 21),
        ("明日", "あす", How::Picked, 2, 20),
        ("地球", "ほし", How::Edited, 1, 18),
        ("永遠", "とわ", How::Picked, 1, 12),
        ("未来", "あす", How::Edited, 1, 9),
    ];
    for (s, r, how, songs, d) in sample {
        for k in 0..songs {
            table::learn(dir, s, r, how, Some(&format!("song-{k}")), day(d))?;
        }
    }
    table::import(dir, &[("強敵".into(), "とも".into())], day(2))?;
    table::add(dir, "約束", "やくそく", day(1))?;
    Ok(())
}

/// ui-shots 用（和藍圖 `bp-reading-table` 並排）：[`write_sample`] 的樣本，選到「運命」那一列。
pub fn shot_dialog(
    cfg: Rc<ConfigDir>,
) -> Result<crate::StudioReadingTableDialog, slint::PlatformError> {
    let rt = ReadingTable::new(Host {
        config: Some(cfg),
        status: Rc::new(|_| {}),
        workdir: Rc::new(|| None),
        confirm: Rc::new(|_, _, _, then| then(false)),
        pick_import: Rc::new(|then| then(None)),
        pick_export: Rc::new(|_, then| then(None)),
    })?;
    rt.reload(Some(("運命".into(), "さだめ".into())));
    Ok(rt.win.clone_strong())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(s: &str, r: &str, how: How, songs: u32, last: &str) -> Entry {
        Entry {
            surface: s.into(),
            reading: r.into(),
            how,
            songs,
            recent: Vec::new(),
            last: last.into(),
        }
    }

    #[test]
    fn visible_filters_and_puts_the_latest_first() {
        let v = vec![
            entry("運命", "さだめ", How::Edited, 3, "2000-01-01T00:00:00Z"),
            entry("本気", "マジ", How::Picked, 1, "2000-01-02T00:00:00Z"),
            entry("未来", "あした", How::Added, 0, "2000-01-02T00:00:00Z"),
        ];
        let all: Vec<&str> = visible(&v, "", None)
            .iter()
            .map(|e| e.surface.as_str())
            .collect();
        assert_eq!(all, ["未来", "本気", "運命"]);
        let picked: Vec<&str> = visible(&v, "", Some(How::Picked))
            .iter()
            .map(|e| e.surface.as_str())
            .collect();
        assert_eq!(picked, ["本気"]);
        assert_eq!(visible(&v, "さだ", None).len(), 1);
        assert_eq!(visible(&v, " 運命 ", None).len(), 1);
    }

    #[test]
    fn numbers_dates_and_refusals_like_qt() {
        assert_eq!(thousands(20_000), "20,000");
        assert_eq!(thousands(128), "128");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(local_date("看不懂"), "");
        assert_eq!(local_date("2000-01-02T00:00:00Z").len(), 10);
        assert_eq!(check_pair("運命", "さだめ"), None);
        assert_eq!(check_pair("abc", "さだめ"), Some(Refusal::BadSurface));
        assert_eq!(check_pair("運命", "fate"), Some(Refusal::NotKana));
        assert_eq!(check_pair("運命", ""), Some(Refusal::Empty));
    }

    #[test]
    fn import_summary_lists_at_most_ten_bad_lines() {
        let c = table::ImportCount {
            added: 2,
            existing: 1,
            full: 0,
        };
        assert_eq!(import_summary(&c, &[]).lines().count(), 1);
        let bad: Vec<usize> = (1..=12).collect();
        let t = import_summary(&c, &bad);
        assert!(t.contains("10…"), "{t}");
        assert!(!t.contains("11"), "{t}");
    }
}
