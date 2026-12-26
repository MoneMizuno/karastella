//! 字型管理庫的執行端（docs/design/font-library.md；Qt 版 `apps/karastella_qt/fontlib.py` 的 `Library`）：整個行程共用一份。
//!
//! - 掃描：使用者字型資料夾、額外資料夾、程式附的（核心的 `fontlib::scan`）；同名用哪一份、停用、改用照核心的 `fontrows`。
//! - 載入：贏的那一份登記進 Slint 的字型集合；程式附的只載入字型包裡用得到的字型家族與管理庫預覽選到的。
//!   設定改了（停用、改用、額外資料夾）就登記新的、拿掉不用的，不必重新啟動。
//! - 停用的字型家族不列入字型選單、也不給字型表用（[`crate::installed_families`]）；不刪檔。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use karastella_core::fontlib::{FileStatus, FontDir, scan};
use karastella_core::fontrows::{Choice, Row, SystemFamily, load_plan, rows};
use karastella_core::settings::Layer;
use slint::fontique_012::fontique::{
    Blob, Collection, FamilyId, FontStyle, FontWeight, FontWidth, SourceKind,
};

/// 登記進字型集合的一個字面（拿掉時要用）。
type Face = (FamilyId, FontWidth, FontStyle, FontWeight);

#[derive(Default)]
struct Lib {
    config: Option<PathBuf>,
    program: Option<PathBuf>,
    choice: Choice,
    dirs: Vec<FontDir>,
    /// 檔案 → 登記了哪些字面（讀不了的是空的，不再試）
    loaded: BTreeMap<PathBuf, Vec<Face>>,
    /// 系統裝了的字型家族（登記我們的之前抄下；名稱照原樣）
    system: BTreeSet<String>,
    /// 它們的字重與文字系統（[`read_system`] 讀好才有）
    families: Option<Vec<SystemFamily>>,
    /// 目前樣式包附的字型家族（[`set_skin`]）
    skin: Vec<String>,
    /// 程式附的字型家族裡除了字型包還要載入的（管理庫預覽選到的；小寫）
    wanted: BTreeSet<String>,
    /// 登記過的字型家族（小寫 → 名稱）。字型集合移除字面之後會留下空的同名家族、還擋住系統的那一份：
    /// 清單要濾掉它（[`hidden`]），系統有同名的就改登記系統的檔（`system_files`）
    ever: BTreeMap<String, String>,
    /// 和我們登記的同名的系統字型的檔（小寫 → 檔案；登記之前抄下）
    system_files: BTreeMap<String, Vec<PathBuf>>,
    ready: bool,
    /// 登記在哪個執行緒的字型集合（[`start`] 記）
    thread: Option<std::thread::ThreadId>,
}

static LIB: Mutex<Option<Lib>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Lib) -> R) -> R {
    f(LIB
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(Lib::default))
}

/// 字型包（明體包、黑體包）裡用得到的字型家族。
fn in_packs(family: &str) -> bool {
    use karastella_core::fontrun::Font;
    use karastella_view::fonts::{Style, pack_families};
    [Style::Mincho, Style::Gothic].into_iter().any(|s| {
        [Font::Ja, Font::ZhHant, Font::ZhHans, Font::Ko, Font::Latin]
            .into_iter()
            .any(|f| pack_families(s, f).contains(&family))
    })
}

impl Lib {
    /// 照目前的掃描結果與設定登記字型；回有沒有變。
    fn apply(&mut self) -> bool {
        let mut plan = load_plan(
            &self.dirs,
            &self.choice,
            &|f| {
                self.system
                    .iter()
                    .any(|s| s.to_lowercase() == f.to_lowercase())
            },
            &|family, source| {
                source != "program"
                    || in_packs(family)
                    || self.wanted.contains(&family.to_lowercase())
            },
        );
        let covered = self.names_in(&plan);
        for (key, files) in &self.system_files {
            // 改用系統的那一份：我們登記過的已經拿掉，把系統的檔登記回同一個名稱
            if self.ever.contains_key(key) && !covered.contains(key) {
                plan.extend(files.iter().cloned());
            }
        }
        let mut c = slint::fontique_012::shared_collection();
        for key in &covered {
            if self.ever.contains_key(key) || self.system_files.contains_key(key) {
                continue;
            }
            let Some(name) = self.system.iter().find(|s| s.to_lowercase() == *key) else {
                continue;
            };
            let mut files: Vec<PathBuf> = c
                .family_by_name(name)
                .iter()
                .flat_map(|f| f.fonts())
                .filter_map(|f| match f.source().kind() {
                    SourceKind::Path(p) => Some(p.to_path_buf()),
                    SourceKind::Memory(_) => None,
                })
                .collect();
            files.sort();
            files.dedup();
            self.system_files.insert(key.clone(), files);
        }
        let mut changed = false;
        let gone: Vec<PathBuf> = self
            .loaded
            .keys()
            .filter(|p| !plan.contains(p))
            .cloned()
            .collect();
        for p in gone {
            for (family, width, style, weight) in self.loaded.remove(&p).unwrap_or_default() {
                changed |= c.unregister_font(family, width, style, weight);
            }
        }
        for p in plan {
            if self.loaded.contains_key(&p) {
                continue;
            }
            let faces: Vec<Face> = match karastella_core::fontlib::font_bytes(&p) {
                Ok(bytes) => c
                    .register_fonts(Blob::new(std::sync::Arc::new(bytes)), None)
                    .into_iter()
                    .flat_map(|(id, fonts)| {
                        fonts
                            .into_iter()
                            .map(move |f| (id, f.width(), f.style(), f.weight()))
                    })
                    .collect(),
                Err(e) => {
                    crate::say!("字型讀不了：{}（{e}）", p.display());
                    Vec::new()
                }
            };
            changed |= !faces.is_empty();
            for f in &faces {
                if let Some(name) = c.family_name(f.0) {
                    self.ever.insert(name.to_lowercase(), name.to_string());
                }
            }
            self.loaded.insert(p, faces);
        }
        changed
    }

    /// 這幾個檔裡的字型家族（小寫）。
    fn names_in(&self, files: &[PathBuf]) -> BTreeSet<String> {
        self.dirs
            .iter()
            .flat_map(|d| &d.files)
            .filter(|f| files.contains(&f.path))
            .flat_map(|f| &f.faces)
            .map(|x| x.family.to_lowercase())
            .collect()
    }

    fn scan_dirs(&self) -> Vec<(String, PathBuf)> {
        self.choice
            .scan_dirs(self.config.as_deref(), self.program.as_deref())
    }

    fn own(&self) -> BTreeSet<String> {
        let mut c = slint::fontique_012::shared_collection();
        self.loaded
            .values()
            .flatten()
            .filter_map(|f| c.family_name(f.0).map(str::to_string))
            .collect()
    }
}

/// 第一次載入（選好後端之後、第一次建字型表之前叫；當場掃描）。回登記了的字型家族。
pub fn start(
    config: Option<&Path>,
    program: Option<PathBuf>,
    layer: Option<&Layer>,
) -> Vec<String> {
    with(|l| {
        // 字型集合是每個畫面執行緒各一份，管理庫是整個行程一份。Android 關掉 App 再打開時行程還在、畫面是新的執行緒：
        // 記著的都登記在舊的那一份裡，要整個重來（不然以為都登記過了，歌詞退回系統字型）
        let here = std::thread::current().id();
        if l.thread != Some(here) {
            *l = Lib {
                thread: Some(here),
                ..Lib::default()
            };
        }
        if !l.ready {
            let mut c = slint::fontique_012::shared_collection();
            l.system = c.family_names().map(str::to_string).collect();
            l.ready = true;
        }
        l.config = config.map(Path::to_path_buf);
        l.program = program;
        l.choice = Choice::from_layer(layer);
        l.dirs = scan(&l.scan_dirs());
        l.apply();
        l.own().into_iter().collect()
    })
}

/// 設定改了：停用、改用、額外資料夾照新的，馬上生效。回還要不要 [`rescan`]（多了要掃的資料夾、或空出了讀取的上限）。
#[must_use]
pub fn set_choice(layer: Option<&Layer>) -> bool {
    let new = Choice::from_layer(layer);
    with(|l| {
        if !l.ready || new == l.choice {
            return false;
        }
        let before = l.scan_dirs();
        l.choice = new;
        let dirs = l.scan_dirs();
        if dirs == before {
            l.apply();
            return false;
        }
        // 還列著的先照新的順序用
        let mut have = std::mem::take(&mut l.dirs);
        let mut more = false;
        for (source, path) in dirs {
            match have
                .iter()
                .position(|d| d.source == source && d.path == path)
            {
                Some(i) => l.dirs.push(have.swap_remove(i)),
                None => more = true,
            }
        }
        l.apply();
        more || l
            .dirs
            .iter()
            .flat_map(|d| &d.files)
            .any(|f| f.status == FileStatus::OverLimit)
    })
}

/// [`set_choice`]，要重新掃描時在背景掃、掃好叫 `done`。
pub fn choose(layer: Option<&Layer>, done: impl FnOnce() + 'static) {
    if set_choice(layer) {
        rescan(done);
    }
}

/// 字型集合裡有名字、但不能用的字型家族：停用的，與我們拿掉之後只剩空殼的。
pub fn hidden() -> BTreeSet<String> {
    with(|l| {
        let own = l.own();
        let mut out = l.choice.disabled.clone();
        out.extend(
            l.ever
                .values()
                .filter(|n| !own.contains(*n) && !l.system.contains(*n))
                .cloned(),
        );
        out
    })
}

/// 這個字型家族有裝嗎：你停用的也算（只是不用它，不是沒裝）。判斷字型包有沒有裝時用——
/// 停用其中一個，不該讓整包都當成沒裝、全部退回系統字型。
#[must_use]
pub fn present(family: &str) -> bool {
    use karastella_core::fontrows::State;
    with(|l| l.system.contains(family))
        || list(&BTreeMap::new()).iter().any(|r| {
            r.family == family
                && matches!(r.state, State::Idle | State::Active(_) | State::Disabled)
        })
}

/// 使用者字型資料夾與額外資料夾裡、現在用得到的字型家族（照名稱排；Android 的字型選單用）。
#[must_use]
pub fn user_families() -> Vec<String> {
    with(|l| {
        let mut v: Vec<String> = l
            .dirs
            .iter()
            .filter(|d| d.source != "program")
            .flat_map(|d| &d.files)
            .filter(|f| l.loaded.get(&f.path).is_some_and(|x| !x.is_empty()))
            .flat_map(|f| f.faces.iter().map(|x| x.family.clone()))
            .collect();
        v.sort();
        v.dedup();
        v
    })
}

/// 在背景重新掃描，做完在畫面執行緒叫 `done`（很快就好時當場叫）。
pub fn rescan(done: impl FnOnce() + 'static) {
    let dirs = with(|l| l.scan_dirs());
    crate::later::run_then(
        move || {
            let found = scan(&dirs);
            (dirs, found)
        },
        || {},
        move |(dirs, found)| {
            with(|l| {
                // 掃描的時候設定又改了：這一份過期
                if l.scan_dirs() == dirs {
                    // 換過內容的檔要重新讀
                    l.dirs = found;
                    l.apply();
                }
            });
            done();
        },
    );
}

/// 讀系統字型家族的字重與文字系統（管理庫的清單要用）：幾百個、每個都要開檔看，所以回傳的那件事要在背景做；讀過就不再讀。
/// 這個函式本身在畫面執行緒叫：字型集合跟著那個執行緒的 Slint 走，在別的執行緒上拿會當掉，所以先拿好再帶過去。
#[must_use = "回傳的那件事才是真的去讀"]
pub fn read_system() -> impl FnOnce() + Send + 'static {
    let collection = Mutex::new(slint::fontique_012::shared_collection());
    move || read_system_from(&collection)
}

fn read_system_from(collection: &Mutex<Collection>) {
    let Some((names, replaced)) = with(|l| {
        l.families
            .is_none()
            .then(|| (l.system.clone(), l.system_files.clone()))
    }) else {
        return;
    };
    let names: Vec<String> = names
        .into_iter()
        .filter(|f| !f.starts_with('@') && !f.trim().is_empty())
        .collect();
    let got = Mutex::new(BTreeMap::new());
    karastella_core::scan::each(&names, &|| false, &|f: &String| {
        // 我們也登記了同名的：字型集合查到的是我們的，系統那一份照登記前抄下的檔讀
        let row = match replaced.get(&f.to_lowercase()) {
            Some(files) => system_from_files(f, files),
            None => system_from_collection(f, collection),
        };
        got.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(f.clone(), row);
    });
    let all = got.into_inner().unwrap_or_else(PoisonError::into_inner);
    with(|l| l.families = Some(all.into_values().collect()));
}

/// 系統的字型家族照字型集合的資料；文字系統看第一個字面的檔。
fn system_from_collection(family: &str, collection: &Mutex<Collection>) -> SystemFamily {
    let info = collection
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .family_by_name(family);
    let fonts = info.as_ref().map(|i| i.fonts()).unwrap_or_default();
    let mut weights: Vec<u16> = fonts
        .iter()
        .map(|x| x.weight().value().round().clamp(1.0, 1000.0) as u16)
        .collect();
    weights.sort_unstable();
    weights.dedup();
    let scripts = fonts
        .first()
        .map(|x| match x.source().kind() {
            SourceKind::Path(p) => karastella_core::fontlib::declared_scripts(p, x.index()),
            SourceKind::Memory(_) => Vec::new(),
        })
        .unwrap_or_default();
    SystemFamily {
        family: family.to_string(),
        weights,
        scripts: scripts.into_iter().collect(),
    }
}

/// 預覽用：這個字型家族（檔案來源的）先載入。
pub fn ensure(family: &str) {
    with(|l| {
        if l.wanted.insert(family.to_lowercase()) {
            l.apply();
        }
    });
}

/// 換了樣式包：它附的字型家族（沒有樣式包＝空的）。字型由 [`crate::load_skin`] 登記，這裡只給管理庫列出來。
pub fn set_skin(families: Vec<String>) {
    with(|l| l.skin = families);
}

/// 管理庫的清單；系統的字型家族要先 [`read_system`]。`usage`：字型家族 → 用在哪些文字系統。
#[must_use]
pub fn list(usage: &BTreeMap<String, Vec<String>>) -> Vec<Row> {
    with(|l| {
        let system = l.families.as_deref().unwrap_or_default();
        rows(&l.dirs, system, &l.skin, &l.choice, usage)
    })
}

/// 系統的字型家族照它的檔讀字重與文字系統。
fn system_from_files(family: &str, files: &[PathBuf]) -> SystemFamily {
    let mut out = SystemFamily {
        family: family.to_string(),
        ..SystemFamily::default()
    };
    let faces = files
        .iter()
        .filter_map(|p| karastella_core::fontlib::font_bytes(p).ok())
        .filter_map(|b| karastella_core::fontlib::faces(&b).ok())
        .flatten()
        .filter(|x| x.family.to_lowercase() == family.to_lowercase());
    for x in faces {
        out.weights.extend([x.weight.0, x.weight.1]);
        out.scripts.extend(x.scripts);
    }
    out.weights.sort_unstable();
    out.weights.dedup();
    out
}

/// 使用者字型資料夾（沒有設定資料夾時 None）。
#[must_use]
pub fn user_dir() -> Option<PathBuf> {
    with(|l| l.config.as_ref().map(|c| c.join("fonts")))
}
