//! Studio Rust 版的「工具 ▸ 同曲多版本對齊…」（design/dialogs §9；metadata-and-info-block §3；
//! 右鍵 D11、D12；Qt 版 `apps/karastella_studio/align.py`）。
//!
//! - **歸群**：標題正規化後相同就同群——全半形（NFKC）、大小寫、空白不算，括號裡的版本註記不算；沒有標題的檔用
//!   檔名主幹（去掉語言、版本之類的後綴），和同一個主幹的檔同群。可以把檔移到別群或拆成新群（D11）。掃描時顯示進度、可取消。
//! - **對齊**：標題、演唱者、專輯與製作資訊（各角色取第一筆）；某個版本缺的從別的版本補；同一欄各版本不一樣時
//!   逐欄選（預設選最多版本共用的值，同數時照清單順序）。歌詞與時間一律不動；改曲目資訊走「編輯曲目資訊」同一條路
//!   （`Session::meta_plan`／`meta_commit`，標籤跟著同步）。
//! - **結果另存**到工作目錄的子資料夾（預設「版本對齊」），檔名與格式照原檔，同名加編號；原檔與目前開的文件都不動。
//!   這首記住的設定不轉到另存的檔（dialogs §9.3）。不強制回應。
//!
//! 列資料夾、開檔、套用都在背景（[`crate::later`]），顯示進度；掃描可以取消。
//!
//! 和 Qt 版不同（簡化，暫定 PV-368）：群清單與差異表的右鍵選單之外，各自下面另有一排按鈕（同 PV-366），
//! 「移到其他群」的目的群是按鈕旁的下拉。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::edit::session::MetaSpec;
use karastella_core::ir::{Credit, CreditRole};
use karastella_core::scan::TreeList;
use karastella_core::settings::Settings;
use slint::{ModelRc, SharedString, VecModel};
use unicode_normalization::UnicodeNormalization;

use crate::later::{Later, Start};
use crate::studio_batch::{Confirm, Listed, PickFiles, PickFolder};

/// 檔名主幹最後拿掉的後綴（語言、版本之類；Qt 版 `SUFFIXES`）。
pub const SUFFIXES: [&str; 27] = [
    "ja",
    "jp",
    "jpn",
    "zh",
    "tw",
    "cn",
    "hk",
    "chs",
    "cht",
    "en",
    "eng",
    "ko",
    "kr",
    "romaji",
    "kana",
    "translation",
    "trans",
    "tv",
    "full",
    "short",
    "ver",
    "version",
    "inst",
    "instrumental",
    "offvocal",
    "karaoke",
    "lyrics",
];
const OPEN: &str = "(（[［【〔｛{<＜〈《";
const CLOSE: &str = ")）]］】〕｝}>＞〉》";
/// 製作資訊的角色（Qt 版 `metainfo.ROLES` 的順序）。
pub const ROLES: [(CreditRole, &str); 6] = [
    (CreditRole::Lyrics, "lyrics"),
    (CreditRole::Music, "music"),
    (CreditRole::Arrange, "arrange"),
    (CreditRole::Vocal, "vocal"),
    (CreditRole::Source, "source"),
    (CreditRole::Other, "other"),
];

fn ta(src: &str) -> String {
    crate::tc("Align", "", src)
}

/// 拿掉括號註記（一個開括號到後面第一個關括號；和 Qt 版的正規表示式一樣不管巢狀）換成空白。
fn strip_brackets(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if OPEN.contains(chars[i])
            && let Some(k) = chars[i + 1..].iter().position(|c| CLOSE.contains(*c))
        {
            // 中間不能再有關括號以外的…照 Qt 的 `[^close]*`：第一個關括號就收
            out.push(' ');
            i += k + 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 標題的比較用鍵；空的時 None。
#[must_use]
pub fn title_key(title: Option<&str>) -> Option<String> {
    let t = title?;
    if t.trim().is_empty() {
        return None;
    }
    let s: String = t.nfkc().collect();
    let bare = squash(&strip_brackets(&s)).to_lowercase();
    Some(if bare.is_empty() {
        squash(&s).to_lowercase()
    } else {
        bare
    })
}

/// 檔名主幹（去掉括號註記與語言、版本之類的後綴）。
#[must_use]
pub fn stem_key(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let s = strip_brackets(&stem.nfkc().collect::<String>()).to_lowercase();
    let mut tokens: Vec<&str> = s
        .split(|c: char| c == '.' || c == '_' || c == '-' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    while tokens.len() > 1 && tokens.last().is_some_and(|t| SUFFIXES.contains(t)) {
        tokens.pop();
    }
    tokens.join(" ")
}

/// 一欄的值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Artists(Vec<String>),
    /// 製作資訊：（標籤, 值）
    Credit(Option<String>, String),
}

/// 欄位：title、artists、album、credit:<角色>（Qt 版 `FIELD_ORDER`）。
#[must_use]
pub fn field_order() -> Vec<String> {
    ["title", "artists", "album"]
        .iter()
        .map(|s| (*s).to_string())
        .chain(ROLES.iter().map(|(_, r)| format!("credit:{r}")))
        .collect()
}

fn role_key(role: CreditRole) -> &'static str {
    ROLES
        .iter()
        .find(|(r, _)| *r == role)
        .map_or("other", |(_, k)| k)
}

/// 對齊的欄位（空的不列）；製作資訊照角色各取第一筆。
#[must_use]
pub fn fields_of(spec: &MetaSpec) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if let Some(t) = spec.title.as_ref().filter(|t| !t.is_empty()) {
        out.insert("title".into(), Value::Text(t.clone()));
    }
    if !spec.artists.is_empty() {
        out.insert("artists".into(), Value::Artists(spec.artists.clone()));
    }
    if let Some(a) = spec.album.as_ref().filter(|a| !a.is_empty()) {
        out.insert("album".into(), Value::Text(a.clone()));
    }
    for c in &spec.credits {
        let k = format!("credit:{}", role_key(c.role));
        if !c.value.is_empty() && !out.contains_key(&k) {
            out.insert(k, Value::Credit(c.label.clone(), c.value.clone()));
        }
    }
    out
}

/// 欄名（三語）。
#[must_use]
pub fn field_name(fid: &str) -> String {
    match fid {
        "title" => ta("標題"),
        "artists" => ta("演唱者"),
        "album" => ta("專輯"),
        _ => {
            let r = fid.strip_prefix("credit:").unwrap_or(fid);
            crate::tc(
                "MetaInfo",
                "",
                match r {
                    "lyrics" => "作詞",
                    "music" => "作曲",
                    "arrange" => "編曲",
                    "vocal" => "歌手",
                    "source" => "出處",
                    _ => "其他",
                },
            )
        }
    }
}

/// 值的寫法（沒有時「—」）。
#[must_use]
pub fn value_text(v: Option<&Value>) -> String {
    match v {
        None => "—".into(),
        Some(Value::Text(t)) => t.clone(),
        Some(Value::Artists(a)) => a.join(&ta("、")),
        Some(Value::Credit(_, v)) => v.clone(),
    }
}

/// 一個版本（一個檔）。
#[derive(Clone, Debug)]
pub struct Version {
    pub path: PathBuf,
    pub spec: MetaSpec,
    pub fields: BTreeMap<String, Value>,
}

impl Version {
    #[must_use]
    pub fn new(path: PathBuf, spec: MetaSpec) -> Version {
        let fields = fields_of(&spec);
        Version { path, spec, fields }
    }

    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// V-1：同標題同群；沒有標題的檔照檔名主幹併進同一個主幹的群。回傳各群（清單裡的位置），照第一個出現的順序。
#[must_use]
pub fn group_versions(versions: &[Version]) -> Vec<Vec<usize>> {
    let n = versions.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let union = |parent: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    };
    let mut by_title: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_stem: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, v) in versions.iter().enumerate() {
        if let Some(k) = title_key(v.spec.title.as_deref()) {
            if let Some(&j) = by_title.get(&k) {
                union(&mut parent, i, j);
            } else {
                by_title.insert(k, i);
            }
        }
        by_stem.entry(stem_key(&v.path)).or_default().push(i);
    }
    for (i, v) in versions.iter().enumerate() {
        if title_key(v.spec.title.as_deref()).is_none() {
            for &j in &by_stem[&stem_key(&v.path)] {
                union(&mut parent, i, j);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    groups.into_values().collect()
}

/// 差異表的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub field: String,
    /// 各版本的值（沒有時 None）
    pub values: Vec<Option<Value>>,
    /// 不重複的值（清單順序；下拉的選項）
    pub distinct: Vec<Value>,
    pub pick: Value,
    pub conflict: bool,
}

/// 每個欄位要採用的值；`chosen` 是選過的。
#[must_use]
pub fn plan_group(group: &[&Version], chosen: &BTreeMap<String, Value>) -> Vec<Row> {
    let mut rows = Vec::new();
    for fid in field_order() {
        let values: Vec<Option<Value>> =
            group.iter().map(|v| v.fields.get(&fid).cloned()).collect();
        let present: Vec<&Value> = values.iter().flatten().collect();
        if present.is_empty() {
            continue;
        }
        let mut distinct: Vec<Value> = Vec::new();
        for x in &present {
            if !distinct.contains(x) {
                distinct.push((*x).clone());
            }
        }
        let conflict = distinct.len() > 1;
        let pick = match chosen.get(&fid) {
            Some(c) if distinct.contains(c) => c.clone(),
            // 最多版本共用的值；同數時照清單順序
            _ => {
                let mut best = 0;
                let mut best_n = 0;
                for (k, d) in distinct.iter().enumerate() {
                    let n = present.iter().filter(|x| **x == d).count();
                    if n > best_n {
                        best = k;
                        best_n = n;
                    }
                }
                distinct[best].clone()
            }
        };
        rows.push(Row {
            field: fid,
            values,
            distinct,
            pick,
            conflict,
        });
    }
    rows
}

/// 這個版本對齊後的曲目資訊（完整的，給 `meta_plan`）；沒有要改的時 None。
#[must_use]
pub fn new_spec(version: &Version, rows: &[Row]) -> Option<MetaSpec> {
    let mut spec = version.spec.clone();
    let mut changed = false;
    for r in rows {
        if version.fields.get(&r.field) == Some(&r.pick) {
            continue;
        }
        changed = true;
        match (&r.pick, r.field.as_str()) {
            (Value::Text(t), "title") => spec.title = Some(t.clone()),
            (Value::Text(t), "album") => spec.album = Some(t.clone()),
            (Value::Artists(a), _) => spec.artists = a.clone(),
            (Value::Credit(label, value), f) => {
                let key = f.strip_prefix("credit:").unwrap_or("other");
                let role = ROLES
                    .iter()
                    .find(|(_, k)| *k == key)
                    .map_or(CreditRole::Other, |(r, _)| *r);
                if let Some(c) = spec.credits.iter_mut().find(|c| c.role == role) {
                    c.value = value.clone();
                } else {
                    spec.credits.push(Credit {
                        role,
                        label: label.clone(),
                        value: value.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    changed.then_some(spec)
}

/// 主視窗交給對話框的東西。
pub struct Host {
    pub workdir: Rc<dyn Fn() -> Option<PathBuf>>,
    pub config_dir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 生效的設定（全域，不疊目前專案；Qt 版 `effective(settings, None)`）
    pub settings: Rc<dyn Fn() -> Settings>,
    /// 演唱者合併時的分隔（`metadata.artist_join_separator`；沒寫時「、」）
    pub join: Rc<dyn Fn() -> String>,
    pub status: Rc<dyn Fn(&str)>,
    pub confirm: Confirm,
    /// 選檔、選資料夾（選完接著做；design/tablet-adaptation §9 A-3）
    pub pick_files: PickFiles,
    pub pick_folder: PickFolder,
}

/// 開好的一個檔：第幾個、路徑、曲目資訊（打不開時沒有）。
type Scanned = (usize, PathBuf, Option<MetaSpec>);

/// 做好、還沒寫的一個檔：來源、要寫的內容。
type Made = (PathBuf, Vec<u8>);

/// 套用時背景交回來的。先全部做好才一起寫：取消或哪個檔做不成時，一個檔都還沒寫。
enum Applied {
    /// 做好了幾個
    Made(usize),
    /// 全部做好了，接著寫
    Ready(Vec<Made>),
    /// 寫完了：寫了幾個；哪裡沒做成、沒寫成（前面寫好的留著）
    End(usize, Result<(), String>),
}

/// 套用要寫去哪裡、照什麼寫。
#[derive(Clone)]
struct Target {
    settings: Settings,
    config_dir: Option<PathBuf>,
    join: String,
    folder: PathBuf,
    workdir: PathBuf,
}

impl Target {
    /// 一個版本：改曲目資訊、照原格式做出要寫的內容（還不寫）。
    fn make(&self, v: &Version, spec: &MetaSpec) -> Result<Made, String> {
        let mut s = crate::studio_batch::open(&v.path, &self.settings, None, None, false)?;
        let plan = s
            .meta_plan(spec, &self.join)
            .map_err(|e| format!("{e:?}"))?;
        s.meta_commit(plan.revision).map_err(|e| format!("{e:?}"))?;
        let fmt = s
            .document()
            .source
            .as_ref()
            .map_or_else(|| "a2".to_string(), |src| src.format.clone());
        let o = crate::studio_export::run(
            &s,
            &self.settings,
            &fmt,
            &crate::studio_export::Choice::default(),
        )
        .map_err(|e| crate::studio_export::blocked_text(&e))?;
        // 只寫主檔（另存的翻譯檔不跟著；Qt 版同）
        let bytes = o.out.files.into_iter().next().map(|f| f.bytes);
        Ok((v.path.clone(), bytes.unwrap_or_default()))
    }

    /// 全部寫到輸出資料夾。回寫了幾個；寫到一半才失敗時，前面寫好的留著。
    fn write_all(&self, files: &[Made]) -> (usize, Result<(), String>) {
        let mut written = 0;
        let r = self.write_each(files, &mut written);
        (written, r)
    }

    /// 檔名照原檔，同名（這次寫過的、本來就有的）加編號。
    fn write_each(&self, files: &[Made], written: &mut usize) -> Result<(), String> {
        use karastella_core::sandbox::{Policy, Sandbox};
        let policy = Policy {
            config_dir: self.config_dir.clone(),
            broad_confirmed: true,
            ..Policy::default()
        };
        let sb = Sandbox::open(&self.workdir, &policy).map_err(|e| format!("{}：{e}", e.code))?;
        sb.create_dir_all(&self.folder)
            .map_err(|e| format!("{}：{e}", e.code))?;
        let text = |n: Option<&std::ffi::OsStr>| {
            n.map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let mut used = std::collections::BTreeSet::new();
        for (from, bytes) in files {
            let stem = text(from.file_stem());
            let ext = from
                .extension()
                .map(|n| format!(".{}", n.to_string_lossy()))
                .unwrap_or_default();
            let mut target = self.folder.join(text(from.file_name()));
            let mut n = 2;
            while used.contains(&target.to_string_lossy().to_lowercase()) || target.exists() {
                target = self.folder.join(format!("{stem} ({n}){ext}"));
                n += 1;
            }
            used.insert(target.to_string_lossy().to_lowercase());
            sb.write_atomic(&target, bytes)
                .map_err(|e| format!("{}：{e}", e.code))?;
            *written += 1;
        }
        Ok(())
    }
}

/// 同曲多版本對齊的對話框。
pub struct Align {
    host: Host,
    win: crate::StudioAlignDialog,
    versions: RefCell<Vec<Version>>,
    /// 各群（`versions` 裡的位置）
    groups: RefCell<Vec<Vec<usize>>>,
    /// 各群選過的值
    chosen: RefCell<BTreeMap<usize, BTreeMap<String, Value>>>,
    /// 目前選的：（群, 群裡第幾個檔；選群本身時 None）
    current: Cell<Option<(usize, Option<usize>)>>,
    cell: Cell<Option<(usize, usize)>>,
    rows: RefCell<Vec<Row>>,
    /// 正在背景列的資料夾、略過了幾個讀不了的子資料夾
    listing: RefCell<Option<Later<Listed>>>,
    skipped: Cell<usize>,
    /// 正在背景開的檔、已經開好的
    scan: RefCell<Option<Later<Scanned>>>,
    scanned: RefCell<Vec<Scanned>>,
    /// 正在背景套用；輸出資料夾的名稱（做完時寫在狀態列）
    applying: RefCell<Option<Later<Applied>>>,
    /// 正在套用的那一次要寫去哪裡（全部做好之後接著寫）
    target: RefCell<Option<Target>>,
    folder: RefCell<String>,
    scan_failed: RefCell<Vec<String>>,
    timer: slint::Timer,
}

impl Align {
    pub fn new(host: Host) -> Result<Rc<Align>, slint::PlatformError> {
        let win = crate::StudioAlignDialog::new()?;
        texts(&win);
        let a = Rc::new(Align {
            host,
            win,
            versions: RefCell::default(),
            groups: RefCell::default(),
            chosen: RefCell::default(),
            current: Cell::new(None),
            cell: Cell::new(None),
            rows: RefCell::default(),
            listing: RefCell::default(),
            skipped: Cell::new(0),
            scan: RefCell::default(),
            scanned: RefCell::default(),
            applying: RefCell::default(),
            target: RefCell::default(),
            folder: RefCell::default(),
            scan_failed: RefCell::default(),
            timer: slint::Timer::default(),
        });
        macro_rules! on {
            ($cb:ident, |$p:ident $(, $a:ident)*| $body:expr) => {{
                let w = Rc::downgrade(&a);
                a.win.$cb(move |$($a),*| {
                    if let Some($p) = w.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(on_add_files, |p| p.add_files());
        on!(on_add_folder, |p| p.add_folder());
        on!(on_cancel_scan, |p| p.cancel_scan());
        on!(on_cancel_apply, |p| p.cancel_apply());
        on!(on_group_clicked, |p, i| p.click_group_row(i));
        on!(on_move_to, |p, i| p.move_current(i));
        on!(on_split, |p| p.split_current());
        on!(on_copy_groups, |p| p.copy(&p.groups_text()));
        on!(on_cell_clicked, |p, r, c| p.click_cell(r, c));
        on!(on_pick, |p, r, i| p.pick(r, i));
        on!(on_adopt, |p| p.adopt_current());
        on!(on_copy_cell, |p| p.copy(&p.cell_text()));
        on!(on_apply, |p| p.apply());
        on!(on_close_clicked, |p| {
            p.leave();
            let _ = crate::window_stack::hide(&p.win);
        });
        let w = Rc::downgrade(&a);
        crate::window_stack::on_close(&a.win, move || {
            if let Some(p) = w.upgrade() {
                p.leave();
            }
            slint::CloseRequestResponse::HideWindow
        });
        a.update();
        Ok(a)
    }

    #[must_use]
    pub fn window(&self) -> &crate::StudioAlignDialog {
        &self.win
    }

    pub fn show(&self) {
        let _ = crate::window_stack::show(&self.win);
    }

    // ------------------------------------------------------------------ 來源與掃描

    pub fn add_files(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        (self.host.pick_files)(Box::new(move |picked| {
            if let Some(p) = w.upgrade()
                && !picked.is_empty()
            {
                p.scan(picked);
            }
        }));
    }

    pub fn add_folder(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        (self.host.pick_folder)(Box::new(move |f| {
            if let (Some(p), Some(f)) = (w.upgrade(), f) {
                p.add_folder_path(&f);
            }
        }));
    }

    pub fn add_folder_path(self: &Rc<Self>, folder: &Path) {
        use crate::studio_batch::{exts, list_folder};
        match list_folder(folder, &exts(), self.win.get_subfolders()) {
            Start::Done(r) => self.listed(r, false),
            Start::Later(l) => {
                // 還不知道有幾個檔：進度先是 0／0
                *self.listing.borrow_mut() = Some(l);
                self.win.set_scanning(true);
                self.win.set_progress(0);
                self.win.set_progress_max(0);
                self.win.set_status(ta("正在列出資料夾…").into());
                self.update();
                self.watch();
            }
        }
    }

    /// 資料夾列好了：開始掃描（`waited`＝在背景列的，掃描的樣子已經出來了）。
    fn listed(self: &Rc<Self>, r: Listed, waited: bool) {
        match r {
            Ok(l) => {
                self.skipped.set(l.skipped);
                if !self.scan(l.files) && (waited || l.skipped > 0) {
                    self.scan_done(false);
                }
            }
            Err(e) => {
                if waited {
                    self.scan_done(false);
                }
                self.win
                    .set_status(crate::tf("Align", "無法讀取這個資料夾：{0}", &[&e]).into());
            }
        }
    }

    /// 在背景開每一個檔、讀曲目資訊（好幾個一起）；顯示進度、可取消。都開過了＝沒有事做，回 false。
    pub fn scan(self: &Rc<Self>, paths: Vec<PathBuf>) -> bool {
        let known: std::collections::BTreeSet<String> = self
            .versions
            .borrow()
            .iter()
            .map(|v| v.path.to_string_lossy().to_lowercase())
            .collect();
        let todo: Vec<(usize, PathBuf)> = paths
            .into_iter()
            .filter(|p| !known.contains(&p.to_string_lossy().to_lowercase()))
            .enumerate()
            .collect();
        if todo.is_empty() {
            return false;
        }
        self.win.set_scanning(true);
        self.win.set_progress(0);
        self.win
            .set_progress_max(i32::try_from(todo.len()).unwrap_or(i32::MAX));
        self.scanned.borrow_mut().clear();
        self.scan_failed.borrow_mut().clear();
        let settings = (self.host.settings)();
        *self.scan.borrow_mut() = Some(Later::spawn(move |out| {
            karastella_core::scan::each(&todo, &|| out.stopped(), &|(i, p)| {
                let s = crate::studio_batch::open(p, &settings, None, None, false);
                out.send((*i, p.clone(), s.ok().map(|s| s.meta_spec())));
            });
        }));
        self.update();
        self.watch();
        true
    }

    /// 開好的收進清單：照列出來的順序（背景好幾個一起開，做完的先後不一定）。
    fn collect(&self) {
        let mut got = self.scanned.take();
        got.sort_by_key(|(i, ..)| *i);
        for (_, path, spec) in got {
            match spec {
                Some(spec) => self.versions.borrow_mut().push(Version::new(path, spec)),
                None => self.scan_failed.borrow_mut().push(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            }
        }
    }

    /// 有背景工作時每一下看一次。
    fn watch(self: &Rc<Self>) {
        if self.timer.running() {
            return;
        }
        let w = Rc::downgrade(self);
        self.timer
            .start(slint::TimerMode::Repeated, crate::later::POLL, move || {
                if let Some(p) = w.upgrade() {
                    p.poll();
                }
            });
    }

    /// 背景還有事（列資料夾、開檔、套用）。
    #[must_use]
    pub fn busy(&self) -> bool {
        self.listing.borrow().is_some()
            || self.scan.borrow().is_some()
            || self.applying.borrow().is_some()
    }

    /// 正在寫檔（已經不能取消）。
    #[must_use]
    pub fn writing(&self) -> bool {
        self.applying.borrow().is_some() && !self.win.get_can_cancel_apply()
    }

    /// 結束程式前：正在寫檔就等寫完才接著做（每個檔都是整份換上，中途結束會只寫了前面幾個）；其他時候馬上接著做。
    pub fn after_writing(self: &Rc<Self>, go: crate::studio_batch::Then<()>) {
        if !self.writing() {
            go(());
            return;
        }
        let (w, timer) = (Rc::downgrade(self), Rc::new(slint::Timer::default()));
        let (keep, go) = (timer.clone(), RefCell::new(Some(go)));
        timer.start(slint::TimerMode::Repeated, crate::later::POLL, move || {
            if w.upgrade().is_some_and(|p| p.writing()) {
                return;
            }
            keep.stop();
            if let Some(go) = go.borrow_mut().take() {
                go(());
            }
        });
    }

    /// 收背景的結果；都做完就停掉計時器。
    pub fn poll(self: &Rc<Self>) {
        let listed = self.listing.borrow().as_ref().and_then(Later::take);
        if let Some(r) = listed {
            *self.listing.borrow_mut() = None;
            self.listed(r.unwrap_or_else(|| Ok(TreeList::default())), true);
        }
        let opened = self.scan.borrow().as_ref().map(Later::drain);
        if let Some((got, more)) = opened {
            let done = {
                let mut all = self.scanned.borrow_mut();
                all.extend(got);
                all.len()
            };
            self.win
                .set_progress(i32::try_from(done).unwrap_or(i32::MAX));
            if !more {
                *self.scan.borrow_mut() = None;
                self.collect();
                self.scan_done(false);
            }
        }
        let applied = self.applying.borrow().as_ref().map(Later::drain);
        if let Some((got, more)) = applied {
            let (mut end, mut ready) = (None, None);
            for a in got {
                match a {
                    Applied::Made(n) => {
                        self.win.set_progress(i32::try_from(n).unwrap_or(i32::MAX));
                    }
                    Applied::Ready(files) => ready = Some(files),
                    Applied::End(n, r) => end = Some((n, r)),
                }
            }
            let target = self.target.borrow_mut().take();
            if let (Some(files), Some(to)) = (ready, target.clone()) {
                // 都做好了：從這裡開始寫，不能再取消
                self.win.set_can_cancel_apply(false);
                *self.applying.borrow_mut() = Some(Later::spawn(move |out| {
                    let (n, r) = to.write_all(&files);
                    out.send(Applied::End(n, r));
                }));
            } else if !more {
                *self.applying.borrow_mut() = None;
                let (n, r) = end.unwrap_or((0, Ok(())));
                self.applied(n, r);
            } else {
                *self.target.borrow_mut() = target;
            }
        }
        if !self.busy() {
            self.timer.stop();
        }
    }

    /// 取消掃描：已經讀好的留著。
    pub fn cancel_scan(&self) {
        if self.win.get_scanning() {
            *self.listing.borrow_mut() = None;
            let rest = self.scan.borrow_mut().take();
            if let Some(l) = rest {
                self.scanned.borrow_mut().extend(l.drain().0);
            }
            self.collect();
            self.scan_done(true);
        }
    }

    /// 視窗關掉：還在找檔案的停下來；套用到一半的也停下來、什麼都不寫。
    fn leave(&self) {
        self.cancel_scan();
        self.cancel_apply();
    }

    /// 取消套用：還沒寫任何檔案；做到一半的那個檔做完就停。已經開始寫就不能取消。
    pub fn cancel_apply(&self) {
        if !self.win.get_can_cancel_apply() {
            return;
        }
        *self.applying.borrow_mut() = None;
        *self.target.borrow_mut() = None;
        self.win.set_can_cancel_apply(false);
        self.win.set_applying(false);
        self.win
            .set_status(ta("已取消套用：未寫入任何檔案。").into());
        self.update();
    }

    fn scan_done(&self, cancelled: bool) {
        self.win.set_scanning(false);
        *self.groups.borrow_mut() = group_versions(&self.versions.borrow());
        self.chosen.borrow_mut().clear();
        self.current
            .set((!self.groups.borrow().is_empty()).then_some((0, None)));
        let mut parts = vec![crate::tf(
            "Align",
            "{0} 個檔案、{1} 群。",
            &[
                &self.versions.borrow().len().to_string(),
                &self.groups.borrow().len().to_string(),
            ],
        )];
        let failed = self.scan_failed.borrow();
        if !failed.is_empty() {
            let names: Vec<&str> = failed.iter().take(5).map(String::as_str).collect();
            parts.push(crate::tf(
                "Align",
                "無法開啟的 {0} 個：{1}",
                &[&failed.len().to_string(), &names.join("、")],
            ));
        }
        let skipped = self.skipped.replace(0);
        if skipped > 0 {
            parts.push(crate::tf(
                "Align",
                "有 {0} 個子資料夾無法讀取，已略過。",
                &[&skipped.to_string()],
            ));
        }
        if cancelled {
            parts.push(ta("已取消掃描。"));
        }
        drop(failed);
        self.win.set_status(parts.join(" ").into());
        self.fill();
    }

    // ------------------------------------------------------------------ 群（D11）

    fn group_name(&self, g: &[usize]) -> String {
        let versions = self.versions.borrow();
        g.iter()
            .find_map(|&i| versions[i].spec.title.clone().filter(|t| !t.is_empty()))
            .unwrap_or_else(|| {
                g.first()
                    .and_then(|&i| versions[i].path.file_stem())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
    }

    /// 群清單的列：（群, 群裡第幾個檔）。
    fn group_rows(&self) -> Vec<(usize, Option<usize>)> {
        let mut out = Vec::new();
        for (gi, g) in self.groups.borrow().iter().enumerate() {
            out.push((gi, None));
            for vi in 0..g.len() {
                out.push((gi, Some(vi)));
            }
        }
        out
    }

    fn click_group_row(&self, i: i32) {
        if let Some(r) = usize::try_from(i)
            .ok()
            .and_then(|i| self.group_rows().get(i).copied())
        {
            self.current.set(Some(r));
            self.cell.set(None);
            self.fill();
        }
    }

    /// 其他群（「移到其他群」的下拉；目前這一群以外）。
    fn others(&self) -> Vec<usize> {
        let gi = self.current.get().map(|(g, _)| g);
        (0..self.groups.borrow().len())
            .filter(|&i| Some(i) != gi)
            .collect()
    }

    /// 把選到的檔移到「其他群」下拉的第 `k` 群。
    pub fn move_current(&self, k: i32) {
        let Some((gi, Some(vi))) = self.current.get() else {
            return;
        };
        let others = self.others();
        let Some(&dest) = usize::try_from(k).ok().and_then(|k| others.get(k)) else {
            return;
        };
        let dest = {
            let mut groups = self.groups.borrow_mut();
            let v = groups[gi].remove(vi);
            groups[dest].push(v);
            // 原來的群空了就拿掉；在它後面的群編號往前一格
            if groups[gi].is_empty() {
                groups.remove(gi);
                if dest > gi { dest - 1 } else { dest }
            } else {
                dest
            }
        };
        self.chosen.borrow_mut().clear();
        self.current.set(Some((dest, None)));
        self.fill();
    }

    /// 選到的檔拆成新群。
    pub fn split_current(&self) {
        let Some((gi, Some(vi))) = self.current.get() else {
            return;
        };
        if self.groups.borrow()[gi].len() < 2 {
            return;
        }
        {
            let mut groups = self.groups.borrow_mut();
            let v = groups[gi].remove(vi);
            groups.push(vec![v]);
        }
        self.chosen.borrow_mut().clear();
        let last = self.groups.borrow().len() - 1;
        self.current.set(Some((last, None)));
        self.fill();
    }

    /// 複製群（一行一群：群名、各檔名，tab 分隔）。
    #[must_use]
    pub fn groups_text(&self) -> String {
        let versions = self.versions.borrow();
        self.groups
            .borrow()
            .iter()
            .map(|g| {
                std::iter::once(self.group_name(g))
                    .chain(g.iter().map(|&i| versions[i].name()))
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn copy(&self, text: &str) {
        let _ = crate::shell::set_clipboard_text(text);
        println!("對齊：複製「{}」", text.replace('\n', "⏎"));
    }

    // ------------------------------------------------------------------ 差異表（D12）

    fn group_versions_of(&self, gi: usize) -> Vec<Version> {
        let versions = self.versions.borrow();
        self.groups.borrow()[gi]
            .iter()
            .map(|&i| versions[i].clone())
            .collect()
    }

    fn click_cell(&self, r: i32, c: i32) {
        if let (Ok(r), Ok(c)) = (usize::try_from(r), usize::try_from(c)) {
            self.cell.set(Some((r, c)));
            self.fill();
        }
    }

    /// 有衝突的一欄選第 `i` 個值。
    pub fn pick(&self, r: i32, i: i32) {
        let Some((gi, _)) = self.current.get() else {
            return;
        };
        let rows = self.rows.borrow().clone();
        let (Some(row), Some(i)) = (
            usize::try_from(r).ok().and_then(|r| rows.get(r)),
            usize::try_from(i).ok(),
        ) else {
            return;
        };
        if let Some(v) = row.distinct.get(i) {
            self.chosen
                .borrow_mut()
                .entry(gi)
                .or_default()
                .insert(row.field.clone(), v.clone());
            self.fill();
        }
    }

    /// 選到的格子的值當成採用的值。
    pub fn adopt_current(&self) {
        let (Some((gi, _)), Some((r, c))) = (self.current.get(), self.cell.get()) else {
            return;
        };
        let rows = self.rows.borrow().clone();
        if let Some(Some(v)) = rows.get(r).and_then(|row| row.values.get(c)) {
            self.chosen
                .borrow_mut()
                .entry(gi)
                .or_default()
                .insert(rows[r].field.clone(), v.clone());
            self.fill();
        }
    }

    fn cell_text(&self) -> String {
        let rows = self.rows.borrow();
        match self.cell.get() {
            Some((r, c)) => rows.get(r).map_or(String::new(), |row| {
                if c < row.values.len() {
                    value_text(row.values[c].as_ref())
                } else {
                    value_text(Some(&row.pick))
                }
            }),
            None => String::new(),
        }
    }

    // ------------------------------------------------------------------ 套用

    /// 要另存的：[(版本, 新的曲目資訊)]。
    #[must_use]
    pub fn plans(&self) -> Vec<(Version, MetaSpec)> {
        let mut out = Vec::new();
        let chosen = self.chosen.borrow();
        let empty = BTreeMap::new();
        for gi in 0..self.groups.borrow().len() {
            let g = self.group_versions_of(gi);
            if g.len() < 2 {
                continue;
            }
            let refs: Vec<&Version> = g.iter().collect();
            let rows = plan_group(&refs, chosen.get(&gi).unwrap_or(&empty));
            for v in &g {
                if let Some(spec) = new_spec(v, &rows) {
                    out.push((v.clone(), spec));
                }
            }
        }
        out
    }

    /// 套用：各版本改好曲目資訊、照原格式寫到輸出資料夾（同名加編號）。在背景做，顯示進度。
    pub fn apply(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        let out = (self.host.workdir)()
            .and_then(|wd| crate::studio_batch::out_dir(&wd, &self.win.get_folder()));
        let (Some(folder), Some(workdir)) = (out, (self.host.workdir)()) else {
            self.win.set_status(
                ta("請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」），輸出位置必須位於工作目錄內。")
                    .into(),
            );
            return;
        };
        let todo = self.plans();
        if todo.is_empty() {
            return;
        }
        self.win.set_applying(true);
        self.win.set_can_cancel_apply(true);
        self.win.set_progress(0);
        self.win
            .set_progress_max(i32::try_from(todo.len()).unwrap_or(i32::MAX));
        *self.folder.borrow_mut() = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let to = Target {
            settings: (self.host.settings)(),
            config_dir: (self.host.config_dir)(),
            join: (self.host.join)(),
            folder,
            workdir,
        };
        *self.target.borrow_mut() = Some(to.clone());
        *self.applying.borrow_mut() = Some(Later::spawn(move |out| {
            let mut made = Vec::with_capacity(todo.len());
            for (v, spec) in &todo {
                if out.stopped() {
                    return;
                }
                match to.make(v, spec) {
                    Ok(x) => made.push(x),
                    Err(e) => return out.send(Applied::End(0, Err(e))),
                }
                out.send(Applied::Made(made.len()));
            }
            out.send(Applied::Ready(made));
        }));
        self.update();
        self.watch();
    }

    /// 套用做完了：寫了幾個、哪裡沒做成或沒寫成。
    fn applied(&self, written: usize, r: Result<(), String>) {
        self.win.set_can_cancel_apply(false);
        self.win.set_applying(false);
        let text = crate::tn(
            "Align",
            "已另存 %n 個檔案至「{0}」。",
            i64::try_from(written).unwrap_or(i64::MAX),
        )
        .replace("{0}", &self.folder.borrow());
        if let Err(e) = r {
            let why = crate::tf("Align", "未能套用：{0}", &[&e]);
            // 寫到一半才失敗：前面幾個已經在輸出資料夾裡
            self.win.set_status(
                if written > 0 {
                    format!("{text} {why}")
                } else {
                    why
                }
                .into(),
            );
            self.update();
            return;
        }
        self.win.set_status(text.clone().into());
        (self.host.status)(&text);
        self.update();
    }

    // ------------------------------------------------------------------ 畫面

    fn fill(&self) {
        let versions = self.versions.borrow();
        let groups = self.groups.borrow();
        let cur = self.current.get();
        let rows: Vec<crate::AlignGroupRow> = self
            .group_rows()
            .into_iter()
            .map(|(gi, vi)| {
                let text = match vi {
                    None => crate::tf(
                        "Align",
                        "{0}（{1} 個版本）",
                        &[&self.group_name(&groups[gi]), &groups[gi].len().to_string()],
                    ),
                    Some(vi) => versions[groups[gi][vi]].name(),
                };
                crate::AlignGroupRow {
                    text: text.into(),
                    tip: vi
                        .map(|vi| versions[groups[gi][vi]].path.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                    child: vi.is_some(),
                    selected: cur == Some((gi, vi)),
                }
            })
            .collect();
        drop((versions, groups));
        self.win.set_group_rows(ModelRc::new(VecModel::from(rows)));
        let others: Vec<SharedString> = self
            .others()
            .iter()
            .map(|&g| self.group_name(&self.groups.borrow()[g]).into())
            .collect();
        self.win
            .set_other_groups(ModelRc::new(VecModel::from(others)));
        // 差異表
        let (headers, table) = match cur {
            Some((gi, _)) if gi < self.groups.borrow().len() => {
                let g = self.group_versions_of(gi);
                let refs: Vec<&Version> = g.iter().collect();
                let empty = BTreeMap::new();
                let chosen = self.chosen.borrow();
                let rows = plan_group(&refs, chosen.get(&gi).unwrap_or(&empty));
                let headers: Vec<SharedString> = g
                    .iter()
                    .map(|v| v.name().into())
                    .chain(std::iter::once(ta("採用").into()))
                    .collect();
                let cell = self.cell.get();
                let table: Vec<crate::AlignTableRow> = rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| crate::AlignTableRow {
                        field: field_name(&row.field).into(),
                        cells: ModelRc::new(VecModel::from(
                            row.values
                                .iter()
                                .map(|v| SharedString::from(value_text(v.as_ref())))
                                .collect::<Vec<_>>(),
                        )),
                        missing: ModelRc::new(VecModel::from(
                            row.values.iter().map(Option::is_none).collect::<Vec<_>>(),
                        )),
                        conflict: row.conflict,
                        choices: ModelRc::new(VecModel::from(
                            row.distinct
                                .iter()
                                .map(|v| SharedString::from(value_text(Some(v))))
                                .collect::<Vec<_>>(),
                        )),
                        pick_index: i32::try_from(
                            row.distinct
                                .iter()
                                .position(|v| *v == row.pick)
                                .unwrap_or(0),
                        )
                        .unwrap_or(0),
                        pick_text: value_text(Some(&row.pick)).into(),
                        selected_cell: match cell {
                            Some((cr, cc)) if cr == r => i32::try_from(cc).unwrap_or(-1),
                            _ => -1,
                        },
                    })
                    .collect();
                drop(chosen);
                *self.rows.borrow_mut() = rows;
                (headers, table)
            }
            _ => {
                self.rows.borrow_mut().clear();
                (Vec::new(), Vec::new())
            }
        };
        self.win.set_headers(ModelRc::new(VecModel::from(headers)));
        self.win.set_table(ModelRc::new(VecModel::from(table)));
        self.update();
    }

    fn update(&self) {
        let scanning = self.win.get_scanning();
        let n = if scanning { 0 } else { self.plans().len() };
        let w = &self.win;
        w.set_apply_text(
            crate::plain(&crate::tn(
                "Align",
                "套用（另存 %n 個檔案）(&A)",
                i64::try_from(n).unwrap_or(i64::MAX),
            ))
            .into(),
        );
        w.set_can_apply(n > 0 && !scanning && self.applying.borrow().is_none());
        let cur = self.current.get();
        let is_file = matches!(cur, Some((_, Some(_))));
        w.set_can_move(is_file && self.groups.borrow().len() > 1);
        w.set_can_split(
            is_file
                && cur.is_some_and(|(gi, _)| {
                    self.groups.borrow().get(gi).is_some_and(|g| g.len() > 1)
                }),
        );
        let ok = self.cell.get().is_some_and(|(r, c)| {
            self.rows
                .borrow()
                .get(r)
                .and_then(|row| row.values.get(c))
                .is_some_and(Option::is_some)
        });
        w.set_can_adopt(ok);
        w.set_can_copy_cell(self.cell.get().is_some());
        w.set_can_copy_groups(!self.groups.borrow().is_empty());
    }

    /// 測試用：等背景的工作做完。
    fn wait(self: &Rc<Self>) {
        while self.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.poll();
        }
    }

    /// 測試用的指令（studio --command align.*）：`align.add:<檔或資料夾>`（同步掃完）、`align.subfolders:on|off`、
    /// `align.row:<i>`（群清單第 i 列）、`align.move:<k>`、`align.split`、`align.cell:<r>:<c>`、`align.adopt`、
    /// `align.pick:<r>:<i>`、`align.folder:<名稱>`、`align.apply`、`align.dump`、`align.copyGroups`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) {
        let two = |v: &str| -> Option<(i32, i32)> {
            let (a, b) = v.split_once(':')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        };
        if let Some(p) = cmd.strip_prefix("align.add:") {
            let p = PathBuf::from(p);
            if p.is_dir() {
                self.add_folder_path(&p);
            } else {
                self.scan(vec![p]);
            }
            self.wait();
        } else if let Some(v) = cmd.strip_prefix("align.subfolders:") {
            self.win.set_subfolders(v == "on");
        } else if let Some(v) = cmd.strip_prefix("align.row:") {
            self.click_group_row(v.parse().unwrap_or(-1));
        } else if let Some(v) = cmd.strip_prefix("align.move:") {
            self.move_current(v.parse().unwrap_or(-1));
        } else if cmd == "align.split" {
            self.split_current();
        } else if let Some((r, c)) = cmd.strip_prefix("align.cell:").and_then(two) {
            self.click_cell(r, c);
        } else if cmd == "align.adopt" {
            self.adopt_current();
        } else if let Some((r, i)) = cmd.strip_prefix("align.pick:").and_then(two) {
            self.pick(r, i);
        } else if let Some(v) = cmd.strip_prefix("align.folder:") {
            self.win.set_folder(v.into());
        } else if cmd == "align.apply" {
            self.apply();
            self.wait();
        } else if cmd == "align.applyCancel" {
            self.apply();
            self.cancel_apply();
            self.wait();
        } else if cmd == "align.copyGroups" {
            self.copy(&self.groups_text());
        } else if cmd == "align.dump" {
            let versions = self.versions.borrow();
            for (gi, g) in self.groups.borrow().iter().enumerate() {
                let names: Vec<String> = g.iter().map(|&i| versions[i].name()).collect();
                println!("測試：對齊 群 {gi}｜{}", names.join("、"));
            }
            for r in self.rows.borrow().iter() {
                let vals: Vec<String> = r.values.iter().map(|v| value_text(v.as_ref())).collect();
                println!(
                    "測試：對齊 欄 {}｜{}｜採用 {}｜{}",
                    r.field,
                    vals.join("、"),
                    value_text(Some(&r.pick)),
                    if r.conflict { "衝突" } else { "一致" }
                );
            }
            println!(
                "測試：對齊 要另存 {} 個｜狀態「{}」",
                self.plans().len(),
                self.win.get_status()
            );
        }
    }
}

/// 對話框上固定的字（三語；Qt 版 align.py 同一批句子）。
fn texts(w: &crate::StudioAlignDialog) {
    let p = crate::plain;
    let s = |x: &str| SharedString::from(p(&ta(x)));
    // 按鈕與勾選框（set_*_text）：助記符留著；欄位標籤（set_*_label）照 s 拿掉
    let k = |x: &str| SharedString::from(ta(x));
    w.set_window_title(ta("同曲多版本對齊").into());
    w.set_source_label(s("來源（唯讀讀取）："));
    w.set_add_files_text(k("加入檔案…(&F)"));
    w.set_add_folder_text(k("加入資料夾…(&D)"));
    w.set_subfolders_text(k("含子資料夾(&U)"));
    w.set_cancel_text(k("取消掃描(&X)"));
    w.set_cancel_apply_text(k("取消套用(&X)"));
    w.set_groups_header(s("群與檔案"));
    w.set_move_text(k("移到其他群…(&M)"));
    w.set_split_text(k("拆成新群(&N)"));
    w.set_copy_text(k("複製(&C)"));
    w.set_adopt_text(k("採用這個值(&U)"));
    w.set_missing_tip(s("這個版本沒有：會補上"));
    w.set_folder_label(k("輸出位置(&O)：工作目錄／"));
    w.set_folder(ta("版本對齊").into());
    w.set_close_text(k("關閉(&C)"));
}

/// ui-shots 用的對話框：兩群、第一群三個版本（標題一致、演唱者有衝突、專輯一個版本沒有）。
pub fn shot_dialog() -> Result<crate::StudioAlignDialog, slint::PlatformError> {
    let w = crate::StudioAlignDialog::new()?;
    texts(&w);
    let row = |text: &str, child: bool, sel: bool| crate::AlignGroupRow {
        text: text.into(),
        tip: text.into(),
        child,
        selected: sel,
    };
    let g1 = crate::tf("Align", "{0}（{1} 個版本）", &["Song", "3"]);
    let g2 = crate::tf("Align", "{0}（{1} 個版本）", &["Other", "1"]);
    w.set_group_rows(ModelRc::new(VecModel::from(vec![
        row(&g1, false, true),
        row("song.lrc", true, false),
        row("song (TV size).lrc", true, false),
        row("song_ja.txt", true, false),
        row(&g2, false, false),
        row("other.lrc", true, false),
    ])));
    let list = |v: &[&str]| {
        ModelRc::new(VecModel::from(
            v.iter().map(|x| SharedString::from(*x)).collect::<Vec<_>>(),
        ))
    };
    let bools = |v: &[bool]| ModelRc::new(VecModel::from(v.to_vec()));
    let trow = |f: &str,
                cells: &[&str],
                missing: &[bool],
                choices: &[&str],
                conflict: bool,
                pick: &str| crate::AlignTableRow {
        field: f.into(),
        cells: list(cells),
        missing: bools(missing),
        conflict,
        choices: list(choices),
        pick_index: 0,
        pick_text: pick.into(),
        selected_cell: -1,
    };
    w.set_headers(list(&[
        "song.lrc",
        "song (TV size).lrc",
        "song_ja.txt",
        &ta("採用"),
    ]));
    w.set_table(ModelRc::new(VecModel::from(vec![
        trow(
            &field_name("title"),
            &["Song", "Song", "Song"],
            &[false; 3],
            &["Song"],
            false,
            "Song",
        ),
        trow(
            &field_name("artists"),
            &["A", "A、B", "A"],
            &[false; 3],
            &["A", "A、B"],
            true,
            "A",
        ),
        trow(
            &field_name("album"),
            &["Album", "Album", "—"],
            &[false, false, true],
            &["Album"],
            false,
            "Album",
        ),
        trow(
            &field_name("credit:lyrics"),
            &["X", "—", "X"],
            &[false, true, false],
            &["X"],
            false,
            "X",
        ),
    ])));
    w.set_other_groups(list(&["Other"]));
    w.set_status(crate::tf("Align", "{0} 個檔案、{1} 群。", &["4", "2"]).into());
    w.set_apply_text(crate::plain(&crate::tn("Align", "套用（另存 %n 個檔案）(&A)", 3)).into());
    w.set_can_apply(true);
    w.set_can_move(false);
    w.set_can_copy_groups(true);
    Ok(w)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn spec(title: Option<&str>, artists: &[&str], album: Option<&str>) -> MetaSpec {
        MetaSpec {
            title: title.map(str::to_string),
            artists: artists.iter().map(|s| (*s).to_string()).collect(),
            album: album.map(str::to_string),
            ..MetaSpec::default()
        }
    }

    /// 寫到一半才失敗：前面寫好的留著，回報寫了幾個。
    #[test]
    #[allow(clippy::disallowed_methods, clippy::unwrap_used)]
    fn a_failure_halfway_reports_what_was_already_written() {
        let workdir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/align-halfway");
        let _ = std::fs::remove_dir_all(&workdir);
        std::fs::create_dir_all(&workdir).unwrap();
        let folder = workdir.join("out");
        let to = Target {
            settings: Settings::default(),
            config_dir: None,
            join: "、".into(),
            folder: folder.clone(),
            workdir,
        };
        // 檔名太長的寫不進去（各平台都是）
        let long = format!("{}.lrc", "x".repeat(400));
        let files: Vec<Made> = ["a.lrc", "b.lrc", &long, "c.lrc"]
            .iter()
            .map(|n| (PathBuf::from(n), b"x".to_vec()))
            .collect();
        let (n, r) = to.write_all(&files);
        assert!(n == 2 && r.is_err(), "{n} {r:?}");
        assert!(folder.join("b.lrc").exists() && !folder.join("c.lrc").exists());
    }

    #[test]
    fn title_key_ignores_width_case_spaces_and_bracketed_notes() {
        assert_eq!(
            title_key(Some("Ｓｏｎｇ　Ａ (TV size)")),
            Some("song a".into())
        );
        assert_eq!(
            title_key(Some("song a【Instrumental】")),
            Some("song a".into())
        );
        assert_eq!(title_key(Some("  ")), None);
        assert_eq!(title_key(None), None);
        // 整個標題都在括號裡：用原本的
        assert_eq!(title_key(Some("(Intro)")), Some("(intro)".into()));
    }

    #[test]
    fn stem_key_drops_language_and_version_suffixes() {
        assert_eq!(stem_key(Path::new("x/Song_ja.lrc")), "song");
        assert_eq!(stem_key(Path::new("Song (TV size).txt")), "song");
        assert_eq!(stem_key(Path::new("Song-full-ver.lrc")), "song");
        assert_eq!(stem_key(Path::new("ja.lrc")), "ja");
    }

    #[test]
    fn groups_by_title_then_untitled_by_stem() {
        let vs = vec![
            Version::new("a/Song.lrc".into(), spec(Some("Song"), &[], None)),
            Version::new("b/x.lrc".into(), spec(Some("ＳＯＮＧ (TV)"), &[], None)),
            Version::new("c/Song_ja.lrc".into(), spec(None, &[], None)),
            Version::new("d/Other.lrc".into(), spec(Some("Other"), &[], None)),
        ];
        assert_eq!(group_versions(&vs), vec![vec![0, 1, 2], vec![3]]);
    }

    #[test]
    fn plan_picks_the_majority_and_fills_missing_fields() {
        let a = Version::new("a.lrc".into(), spec(Some("S"), &["A"], Some("Al")));
        let b = Version::new("b.lrc".into(), spec(Some("S"), &["A", "B"], None));
        let c = Version::new("c.lrc".into(), spec(Some("S"), &["A"], Some("Al")));
        let rows = plan_group(&[&a, &b, &c], &BTreeMap::new());
        let artists = rows.iter().find(|r| r.field == "artists").unwrap();
        assert!(artists.conflict);
        assert_eq!(artists.pick, Value::Artists(vec!["A".into()]));
        let spec_b = new_spec(&b, &rows).unwrap();
        assert_eq!(spec_b.artists, vec!["A".to_string()]);
        assert_eq!(spec_b.album.as_deref(), Some("Al"));
        assert!(new_spec(&a, &rows).is_none());
        // 選了另一個值
        let mut chosen = BTreeMap::new();
        chosen.insert(
            "artists".to_string(),
            Value::Artists(vec!["A".into(), "B".into()]),
        );
        let rows = plan_group(&[&a, &b, &c], &chosen);
        assert!(new_spec(&a, &rows).is_some());
    }
}
