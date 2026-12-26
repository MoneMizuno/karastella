//! 還原、退回、復原（backup-format §6）。
//!
//! 順序：決定每個檔放哪裡 → 會換掉的設定類先複製到 `restore/` → 寫 `restore/journal.json`（進行中）→ 逐一放 → 改成完成。
//! 途中失敗就照紀錄退回；程式被關掉時，下次啟動由 [`recover`] 退回。退回可以重做，做幾次結果都相同。
//!
//! 備份檔可能是別人給的：裡面寫的路徑只有不在網路上的才去問檔案系統（[`super::remote`]、[`ask`]）。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value as Json, json};

use super::collect::json_object;
use super::read::{fold, skin_parts};
use super::{
    AppInfo, CALIBRATION, Error, FONT_DIR, FileInfo, Item, MINE, Opened, PATHS, PLAYER_FILE,
    PLAYER_MAX, Place, Places, Problem, Progress, Root, UI_FILE, UI_OWN, WORKDIR, remote,
    safe_name, sha256, value_of,
};
use crate::autoread::table;
use crate::project::{autosave, container};
use crate::sandbox::{self, ConfigDir, ReadFailure, RemoveOp};
use crate::settings::files::{self, RecordKind};
use crate::settings::store::{self, LOCK_NAME, LOCK_WAIT};
use crate::settings::{self, edit};

/// 記住的紀錄：種類與備份裡的名稱。
pub(super) const RECORDS: [(RecordKind, &str); 3] = [
    (RecordKind::Lyrics, "records/lyrics.json"),
    (RecordKind::Encoding, "records/encoding.json"),
    (RecordKind::Audio, "records/audio.json"),
];

const JOURNAL: &str = "restore/journal.json";
const JOURNAL_MAX: u64 = 16 * 1024 * 1024;
/// 查「檔案在不在這台裝置上」最多查幾筆（網路磁碟上很慢）。
const LOOK_MAX: usize = 5_000;

/// 換掉、合併的設定類：檔名、複本的名稱、大小上限。
const REPLACED: [(&str, &str, u64); 7] = [
    (
        settings::FILE_NAME,
        "restore/karastella.toml",
        settings::MAX_BYTES,
    ),
    (UI_FILE, "restore/ui.json", files::MAX_UI_STATE),
    (PLAYER_FILE, "restore/player.json", PLAYER_MAX),
    (
        "records/lyrics.json",
        "restore/records-lyrics.json",
        files::MAX_RECORDS_FILE,
    ),
    (
        "records/encoding.json",
        "restore/records-encoding.json",
        files::MAX_RECORDS_FILE,
    ),
    (
        "records/audio.json",
        "restore/records-audio.json",
        files::MAX_RECORDS_FILE,
    ),
    (table::FILE, "restore/readings.json", table::MAX_FILE),
];

/// 一項會怎麼放回來。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemPlan {
    /// 會新增幾個檔（樣式包是幾包）
    pub added: usize,
    /// 內容相同、不必放的
    pub same: usize,
    /// 和現有的同名但內容不同，兩份都留的（含在 `added` 裡）
    pub renamed: usize,
    /// 換掉或合併現有的設定類
    pub merged: usize,
    /// 照路徑對應、但檔案不在這台裝置上的筆數
    pub missing: usize,
    /// 這台裝置上放不了、不會還原的檔（名稱在 [`Plan::blocked`]）
    pub blocked: usize,
}

/// 還原會做的事（給人確認用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub items: BTreeMap<Item, ItemPlan>,
    /// 檔名有這個系統（或別的系統）不能用的字、換過的：（原本的檔名, 換成的）
    pub names: Vec<(String, String)>,
    /// 備份裡的延遲校正不是這台裝置的，沒有換上：要請使用者重新做一次
    pub recalibrate: bool,
    /// 備份的設定裡沒有換上的資料夾（網路上的）：要用時得重新選一次
    pub folders: Vec<String>,
    /// 備份的工作資料夾，和這台現在的不同：沒有換上
    pub workdir: Option<String>,
    /// 這台裝置上放不了的（備份裡的名稱）：那裡讀不了、上一層是個檔，或這台自己的那一份毀損、是較新的版本存的而不能合併
    pub blocked: Vec<String>,
}

/// 還原做完了。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub plan: Plan,
}

enum Step {
    /// 設定類：備份裡的名稱
    Config {
        item: Item,
        from: FileInfo,
    },
    File {
        item: Item,
        root: Root,
        to: String,
        from: FileInfo,
        /// 要改寫過的內容（工作階段的代號換了）；其餘從備份檔讀
        data: Option<Vec<u8>>,
    },
    Font {
        to: String,
        from: FileInfo,
    },
    Skin {
        to: String,
        files: Vec<(String, FileInfo)>,
    },
}

/// 在副檔名前面加字：`歌.lrc` → `歌 (2).lrc`。太長時把主檔名縮短。
pub(super) fn numbered(name: &str, add: &str) -> String {
    let (dir, file) = name.rsplit_once('/').map_or(("", name), |(d, f)| (d, f));
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 => (&file[..i], &file[i..]),
        _ => (file, ""),
    };
    let file = shortened(&format!("{stem} {add}{ext}"), add);
    if dir.is_empty() {
        file
    } else {
        format!("{dir}/{file}")
    }
}

/// 檔名太長（超過 240 個位元組）時縮短主檔名；`add`（後面加的字）與副檔名留著。
pub(super) fn shortened(file: &str, add: &str) -> String {
    const MAX: usize = 240;
    if file.len() <= MAX {
        return file.to_string();
    }
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 && file.len() - i <= 32 => (&file[..i], &file[i..]),
        _ => (file, ""),
    };
    let mut stem = stem
        .strip_suffix(add)
        .unwrap_or(stem)
        .trim_end()
        .to_string();
    let tail = if add.is_empty() {
        ext.to_string()
    } else {
        format!(" {add}{ext}")
    };
    while !stem.is_empty() && stem.len() + tail.len() > MAX {
        stem.pop();
    }
    format!("{}{tail}", stem.trim_end())
}

/// 這個名稱現在的內容：沒有、相同、不同、看不了（換個名稱也一樣）。
#[derive(PartialEq, Eq)]
enum There {
    No,
    Same,
    Other,
    Blocked,
}

fn there(dir: &Path, name: &str, f: &FileInfo) -> There {
    // 上一層是個檔（或連結）：這底下什麼都放不了
    let mut up = Path::new(name).ancestors().skip(1);
    if up.any(|d| {
        let p = dir.join(d);
        sandbox::exists_any(&p) && !sandbox::is_dir_any(&p)
    }) {
        return There::Blocked;
    }
    let path = dir.join(name);
    match sandbox::read_nofollow_any(&path, f.bytes) {
        Ok(b) if sha256(&b) == f.sha256 => There::Same,
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => There::No,
        // 有東西、只是讀不了（資料夾、連結、沒有權限）：換個名稱放
        Err(_) if !sandbox::exists_any(&path) => There::Blocked,
        _ => There::Other,
    }
}

/// 不必放、或放不了。
enum Not {
    Same,
    Blocked,
}

/// 找一個能用的名稱來放；已經有相同的、或這裡放不了時沒有。
fn free_name(
    name: &str,
    date: &str,
    taken: &mut BTreeSet<String>,
    look: impl Fn(&str) -> There,
) -> Result<String, Not> {
    let mut to = name.to_string();
    for n in 1..=1_000 {
        if n > 1 {
            let add = if n == 2 {
                format!("({date})")
            } else {
                format!("({date} {})", n - 1)
            };
            to = numbered(name, &add);
        }
        if taken.contains(&fold(&to)) {
            continue;
        }
        match look(&to) {
            There::No => {
                taken.insert(fold(&to));
                return Ok(to);
            }
            There::Same => return Err(Not::Same),
            There::Blocked => return Err(Not::Blocked),
            There::Other => {}
        }
    }
    Err(Not::Blocked)
}

fn changed(name: &str) -> impl Fn(Problem) -> Error + '_ {
    move |_| Error::Changed(name.to_string())
}

/// 換掉自動存檔裡的工作階段代號（檔名與內容要一致）。
fn with_session(bytes: &[u8], id: &str) -> Option<Vec<u8>> {
    let limits = container::Limits::default();
    let mut c = container::read(bytes, &limits).ok()?;
    let mut v: Json = serde_json::from_slice(&c.project_json).ok()?;
    *v.get_mut("work")?
        .get_mut("autosave")?
        .get_mut("session_id")? = Json::from(id);
    c.project_json = serde_json::to_vec(&v).ok()?;
    container::write(&c, &limits).ok()
}

fn steps<R: Read + Seek>(
    b: &mut Opened<R>,
    places: &Places<'_>,
    here: &AppInfo,
    select: &BTreeSet<Item>,
    progress: Progress<'_>,
) -> Result<(Vec<Step>, Plan), Error> {
    let mut out = Vec::new();
    let mut plan = Plan::default();
    let date = b.manifest.date().to_string();
    let mut taken: BTreeMap<Root, BTreeSet<String>> = BTreeMap::new();
    let mut fonts = BTreeSet::new();
    let items = b.items.clone();
    let from = b.manifest.app.clone();
    let mut names = Vec::new();
    let mut blocked = Vec::new();
    let total: u64 = items
        .iter()
        .filter(|(i, _)| select.contains(i))
        .map(|(_, s)| s.bytes())
        .sum();
    for (item, state) in items.iter().filter(|(i, _)| select.contains(i)) {
        let p = plan.items.entry(*item).or_default();
        if *item == Item::Skins {
            skin_steps(places, &state.files, &date, &mut out, p);
            continue;
        }
        for f in &state.files {
            if !progress(0, total) {
                return Err(Error::Canceled);
            }
            let root = match item {
                Item::Settings | Item::Records | Item::Readings => {
                    if !can_merge(places.config, &f.name) {
                        p.blocked += 1;
                        blocked.push(f.name.clone());
                        continue;
                    }
                    let data = b.data(*item, f).map_err(changed(&f.name))?;
                    if f.name == TOML {
                        plan.recalibrate = drops_calibration(&data, &from, here);
                        plan.folders = settings_text(places.config, &data, &from, here)
                            .map(|(_, r)| r)
                            .unwrap_or_default();
                        plan.workdir = other_workdir(places.config, &data);
                    }
                    if merges(places.config, &f.name, &data, &from, here) {
                        p.merged += 1;
                        p.missing += missing_in_config(&f.name, &data);
                        out.push(Step::Config {
                            item: *item,
                            from: f.clone(),
                        });
                    } else {
                        p.same += 1;
                    }
                    continue;
                }
                Item::Fonts => {
                    let name = &safe_name(f.name.strip_prefix("fonts/").unwrap_or(&f.name));
                    let dir = places.config.path().join(FONT_DIR);
                    match free_name(name, &date, &mut fonts, |n| there(&dir, n, f)) {
                        Ok(to) => {
                            renamed(&mut names, f, &to);
                            p.added += 1;
                            p.renamed += usize::from(to != *name);
                            out.push(Step::Font {
                                to,
                                from: f.clone(),
                            });
                        }
                        Err(Not::Same) => p.same += 1,
                        Err(Not::Blocked) => {
                            p.blocked += 1;
                            blocked.push(f.name.clone());
                        }
                    }
                    continue;
                }
                Item::Lyrics => Root::Lyrics,
                Item::Playlists => Root::Playlists,
                Item::Unsaved if f.name.starts_with("unsaved/studio/") => Root::Studio,
                Item::Unsaved => Root::Tap,
                Item::Skins => unreachable!("上面先處理了"),
            };
            let Some(place) = places.place(root) else {
                continue;
            };
            let dir = place.abs();
            let name = inner(&f.name);
            if root == Root::Studio {
                match there(&dir, name, f) {
                    There::Same => p.same += 1,
                    There::Blocked => {
                        p.blocked += 1;
                        blocked.push(f.name.clone());
                    }
                    There::No => {
                        p.added += 1;
                        out.push(Step::File {
                            item: *item,
                            root,
                            to: name.into(),
                            from: f.clone(),
                            data: None,
                        });
                    }
                    There::Other => {
                        let id = autosave::new_session_id();
                        let old = b.data(*item, f).map_err(changed(&f.name))?;
                        let data = with_session(&old, &id)
                            .ok_or_else(|| Error::Changed(f.name.clone()))?;
                        p.added += 1;
                        p.renamed += 1;
                        out.push(Step::File {
                            item: *item,
                            root,
                            to: autosave::file_name(&id),
                            from: f.clone(),
                            data: Some(data),
                        });
                    }
                }
                continue;
            }
            let used = taken.entry(root).or_default();
            // 備份檔不一定是本工具做的：名稱在這裡再換一次，一定寫得進去
            let name = name.split('/').map(safe_name).collect::<Vec<_>>().join("/");
            match free_name(&name, &date, used, |n| there(&dir, n, f)) {
                Ok(to) => {
                    renamed(&mut names, f, &to);
                    p.added += 1;
                    p.renamed += usize::from(to != name);
                    if root == Root::Playlists {
                        let data = b.data(*item, f).map_err(changed(&f.name))?;
                        p.missing += missing_in_list(&dir, &data);
                    }
                    out.push(Step::File {
                        item: *item,
                        root,
                        to,
                        from: f.clone(),
                        data: None,
                    });
                }
                Err(Not::Same) => p.same += 1,
                Err(Not::Blocked) => {
                    p.blocked += 1;
                    blocked.push(f.name.clone());
                }
            }
        }
    }
    plan.names = names;
    plan.blocked = blocked;
    Ok((out, plan))
}

fn renamed(names: &mut Vec<(String, String)>, f: &FileInfo, to: &str) {
    if let Some(old) = &f.original {
        let to = to.rsplit('/').next().unwrap_or(to);
        names.push((old.clone(), to.to_string()));
    }
}

/// 備份裡的設定檔。
const TOML: &str = "settings/karastella.toml";

/// 備份裡有延遲校正，但不是這台裝置的。
fn drops_calibration(data: &[u8], from: &AppInfo, here: &AppInfo) -> bool {
    let layer = settings::parse_global(data).layer;
    !same_device(from, here) && CALIBRATION.iter().any(|k| value_of(&layer, k).is_some())
}

fn same_device(a: &AppInfo, b: &AppInfo) -> bool {
    a.platform == b.platform && !a.device.is_empty() && a.device == b.device
}

/// 備份寫的工作資料夾；沒有寫、或和這台現在的相同時沒有。
fn other_workdir(config: &ConfigDir, data: &[u8]) -> Option<String> {
    let now = config
        .read(settings::FILE_NAME, settings::MAX_BYTES)
        .map(|b| settings::parse_global(&b).layer)
        .unwrap_or_default();
    match value_of(&settings::parse_global(data).layer, WORKDIR)? {
        settings::Value::Str(w)
            if !w.is_empty()
                && value_of(&now, WORKDIR) != Some(settings::Value::Str(w.clone())) =>
        {
            Some(w)
        }
        _ => None,
    }
}

/// 換上去的設定檔：以備份的為準，只有這台裝置自己的那幾項留著（backup-format §6）。另外回傳沒有換上的資料夾。
fn settings_text(
    config: &ConfigDir,
    data: &[u8],
    from: &AppInfo,
    here: &AppInfo,
) -> Result<(String, Vec<String>), Error> {
    let now = config
        .read(settings::FILE_NAME, settings::MAX_BYTES)
        .map(|b| settings::parse_global(&b).layer)
        .unwrap_or_default();
    let keep = |k: &[&str]| match value_of(&now, k) {
        Some(v) => edit::Change::set(k, v),
        None => edit::Change::reset(k),
    };
    let mut changes: Vec<edit::Change> = MINE.iter().map(|k| keep(k)).collect();
    if !same_device(from, here) {
        changes.extend(CALIBRATION.iter().map(|k| keep(k)));
    }
    if from.platform != here.platform {
        changes.extend(PATHS.iter().map(|k| keep(k)));
    }
    let set = |text: &str, changes: &[edit::Change]| {
        edit::apply_changes(text, changes)
            .map_err(|e| Error::from(store::SaveError::Invalid(e.key)))
    };
    let text = set(&String::from_utf8_lossy(data), &changes)?;
    let new = settings::parse_global(text.as_bytes()).layer;
    let mut changes = Vec::new();
    let mut left = Vec::new();
    // 網路上的資料夾：和這台現在的設定相同才留；不去問它在不在
    for key in PATHS {
        let Some(settings::Value::List(list)) = value_of(&new, key) else {
            continue;
        };
        let mine = match value_of(&now, key) {
            Some(settings::Value::List(l)) => l,
            _ => Vec::new(),
        };
        let (keep, drop): (Vec<_>, Vec<_>) = list.into_iter().partition(|v| {
            folder_of(v).is_none_or(|p| !remote(p) || mine.iter().any(|m| folder_of(m) == Some(p)))
        });
        if !drop.is_empty() {
            left.extend(drop.iter().filter_map(folder_of).map(str::to_owned));
            changes.push(edit::Change::set(key, settings::Value::List(keep)));
        }
    }
    if changes.is_empty() {
        return Ok((text, left));
    }
    Ok((set(&text, &changes)?, left))
}

/// 清單裡的一個資料夾：只寫路徑，或 `{ path = "…", recursive = … }`（settings 的 `discovery.lyric_folders`）。
fn folder_of(v: &settings::Value) -> Option<&str> {
    match v {
        settings::Value::Str(s) => Some(s),
        settings::Value::Table(t) => match t.get("path")? {
            settings::Value::Str(s) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// 拿備份裡寫的路徑去問檔案系統的，全部經過這裡（測試會記下問了哪些）。呼叫前先用 [`remote`] 擋掉網路上的。
mod ask {
    use super::{Path, sandbox};

    #[cfg(test)]
    thread_local! {
        pub(in crate::backup) static ASKED: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn note(p: &Path) {
        #[cfg(test)]
        ASKED.with(|a| a.borrow_mut().push(p.to_string_lossy().into_owned()));
        let _ = p;
    }

    pub(super) fn is_file(p: &Path) -> bool {
        note(p);
        sandbox::is_file_any(p)
    }
}
#[cfg(test)]
pub(super) use ask::ASKED;

/// 備份裡的名稱去掉放哪一項的前綴。
fn inner(name: &str) -> &str {
    ["unsaved/studio/", "unsaved/tap/", "lyrics/", "playlists/"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .unwrap_or(name)
}

fn skin_steps(
    places: &Places<'_>,
    list: &[FileInfo],
    date: &str,
    out: &mut Vec<Step>,
    p: &mut ItemPlan,
) {
    let Some(place) = places.place(Root::Skins) else {
        return;
    };
    let mut folders: BTreeMap<&str, Vec<(String, FileInfo)>> = BTreeMap::new();
    for f in list {
        if let Some((folder, rel)) = skin_parts(&f.name) {
            folders
                .entry(folder)
                .or_default()
                .push((rel.to_string(), f.clone()));
        }
    }
    let dir = place.abs();
    let mut taken = BTreeSet::new();
    for (folder, files) in folders {
        let look = |n: &str| {
            let at = dir.join(n);
            match crate::skin::load_dir(&at, &[]) {
                Ok(s)
                    if s.files.len() == files.len()
                        && files.iter().all(|(rel, f)| {
                            s.files.get(rel).is_some_and(|b| sha256(b) == f.sha256)
                        }) =>
                {
                    There::Same
                }
                Ok(_) => There::Other,
                Err(_) if sandbox::exists_any(&at) => There::Other,
                Err(_) => There::No,
            }
        };
        match free_name(folder, date, &mut taken, look) {
            Ok(to) => {
                p.added += 1;
                p.renamed += usize::from(to != folder);
                out.push(Step::Skin { to, files });
            }
            // 整個資料夾比：不會有放不了的
            Err(_) => p.same += 1,
        }
    }
}

/// 設定類：放了會不會有不同（現有的已經有內容而不放、或內容相同時不會）。
fn merges(config: &ConfigDir, name: &str, data: &[u8], from: &AppInfo, here: &AppInfo) -> bool {
    match name {
        "settings/ui.json" => {
            let now = config
                .read(UI_FILE, files::MAX_UI_STATE)
                .ok()
                .and_then(|b| json_object(&b));
            // 逐鍵合併：這台沒有的才從備份補
            let has = |k: &String| now.as_ref().is_some_and(|o| o.contains_key(k));
            json_object(data).is_some_and(|o| {
                o.keys()
                    .any(|k| k != "ui_version" && !UI_OWN.contains(&k.as_str()) && !has(k))
            })
        }
        "settings/player.json" => {
            let now = config
                .read(PLAYER_FILE, PLAYER_MAX)
                .ok()
                .and_then(|b| json_object(&b));
            now.is_none_or(|o| {
                o.get("items")
                    .and_then(Json::as_array)
                    .is_none_or(Vec::is_empty)
            })
        }
        TOML => {
            let now = config.read(settings::FILE_NAME, settings::MAX_BYTES).ok();
            match settings_text(config, data, from, here) {
                Ok((new, _)) => now.as_deref() != Some(new.as_bytes()),
                Err(_) => true,
            }
        }
        "readings/readings.json" => {
            let now = table::load(config);
            let now: HashMap<(&str, &str), &table::Entry> = now
                .entries
                .iter()
                .map(|e| ((e.surface.as_str(), e.reading.as_str()), e))
                .collect();
            table::parse_bytes(data).entries.iter().any(|e| {
                now.get(&(e.surface.as_str(), e.reading.as_str()))
                    .is_none_or(|n| n.songs < e.songs || n.last < e.last)
            })
        }
        _ => {
            let Some((kind, _)) = RECORDS.iter().find(|(_, n)| *n == name) else {
                return false;
            };
            let now = files::load_records(config, *kind);
            let now: HashMap<String, &str> = now
                .entries
                .iter()
                .map(|r| (files::key_text(&r.key), r.used_at.as_str()))
                .collect();
            files::parse_records_bytes(*kind, data)
                .entries
                .iter()
                .any(|r| {
                    now.get(&files::key_text(&r.key))
                        .is_none_or(|used| *used < r.used_at.as_str())
                })
        }
    }
}

/// 備份裡的名稱 → 複本的名稱。
fn copy_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "settings/karastella.toml" => "restore/karastella.toml",
        "settings/ui.json" => "restore/ui.json",
        "settings/player.json" => "restore/player.json",
        "records/lyrics.json" => "restore/records-lyrics.json",
        "records/encoding.json" => "restore/records-encoding.json",
        "records/audio.json" => "restore/records-audio.json",
        "readings/readings.json" => "restore/readings.json",
        _ => return None,
    })
}

fn missing_in_config(name: &str, data: &[u8]) -> usize {
    let paths: Vec<String> = match name {
        "records/audio.json" => files::parse_records_bytes(RecordKind::Audio, data)
            .entries
            .iter()
            .filter_map(|r| r.key.get("path").and_then(Json::as_str))
            .map(str::to_owned)
            .collect(),
        "settings/player.json" => json_object(data)
            .and_then(|o| o.get("items").and_then(Json::as_array).cloned())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => return 0,
    };
    paths
        .iter()
        .take(LOOK_MAX)
        .filter(|p| !p.contains("://") && (remote(p) || !ask::is_file(Path::new(p))))
        .count()
}

fn missing_in_list(dir: &Path, data: &[u8]) -> usize {
    // `..` 先照字面消掉：剛重裝時放清單的資料夾還沒有，Android、Linux 上經過它就什麼都找不到
    let at = |l: &str| crate::project::audio::normalize(&dir.join(l));
    String::from_utf8_lossy(data)
        .lines()
        .map(|l| l.trim_start_matches('\u{FEFF}').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("://"))
        .take(LOOK_MAX)
        .filter(|l| remote(l) || !ask::is_file(&at(l)))
        .count()
}

/// 這台自己的那一份讀得懂、合併得了嗎：毀損的、較新的版本存的不能動，整份留著，備份的那一份不放。
/// 設定檔不算：以備份的為準整份換上，原來的留了複本。
fn can_merge(config: &ConfigDir, name: &str) -> bool {
    let Some((file, _, max)) = REPLACED.iter().find(|(_, c, _)| copy_of(name) == Some(*c)) else {
        return true;
    };
    match config.read(file, *max) {
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => return true,
        // 連複本都留不了
        Err(_) => return false,
        Ok(bytes) if name == "settings/ui.json" => {
            return json_object(&bytes)
                .and_then(|o| o.get("ui_version").and_then(Json::as_i64))
                .is_none_or(|v| v <= files::UI_VERSION);
        }
        Ok(_) => {}
    }
    if name == "readings/readings.json" {
        let t = table::load(config);
        return !t.corrupt && !t.newer;
    }
    RECORDS
        .iter()
        .find(|(_, n)| *n == name)
        .is_none_or(|(kind, _)| {
            let r = files::load_records(config, *kind);
            !r.corrupt && !r.newer
        })
}

/// 還原會怎麼做；不寫檔。`progress` 只用來問要不要停。
pub fn plan<R: Read + Seek>(
    b: &mut Opened<R>,
    places: &Places<'_>,
    here: &AppInfo,
    select: &BTreeSet<Item>,
    progress: Progress<'_>,
) -> Result<Plan, Error> {
    steps(b, places, here, select, progress).map(|(_, p)| p)
}

/// 還原。失敗或取消時退回原來的樣子，再回傳原因。
pub fn restore<R: Read + Seek>(
    b: &mut Opened<R>,
    places: &Places<'_>,
    here: &AppInfo,
    select: &BTreeSet<Item>,
    now: SystemTime,
    progress: Progress<'_>,
) -> Result<Restored, Error> {
    recover(places)?;
    let (steps, plan) = steps(b, places, here, select, progress)?;
    if steps.is_empty() {
        return Err(Error::Nothing);
    }
    let log = begin(places, &steps, &b.manifest.created_at, now)?;
    let total: u64 = steps.iter().map(Step::bytes).sum();
    // 真的放上去了的：途中失敗只收這些（同名、同內容而不是我們放的不能刪）
    let mut placed = Journal {
        created: Vec::new(),
        skins: Vec::new(),
        ..log.clone()
    };
    let mut run = || -> Result<(), Error> {
        let mut done = 0u64;
        for s in &steps {
            if !progress(done, total) {
                return Err(Error::Canceled);
            }
            apply(b, places, here, s, now)?;
            match s {
                Step::Config { .. } => {}
                Step::File { .. } | Step::Font { .. } => {
                    placed
                        .created
                        .extend(log.created.get(placed.created.len()).cloned());
                }
                Step::Skin { .. } => placed
                    .skins
                    .extend(log.skins.get(placed.skins.len()).cloned()),
            }
            done += s.bytes();
        }
        // 「完成」寫不進去也算失敗：不然畫面說失敗、東西卻都放上去了
        save_journal(
            places.config,
            &Journal {
                done: true,
                ..log.clone()
            },
        )
    };
    if let Err(e) = run() {
        return match roll_back(places, &placed) {
            Ok(_) => Err(e),
            Err(why) => Err(Error::Stuck(format!("{why} (after: {e})"))),
        };
    }
    // 做完了才算數：這裡回 false 也不退回
    let _ = progress(total, total);
    Ok(Restored { plan })
}

impl Step {
    fn bytes(&self) -> u64 {
        match self {
            Step::Config { from, .. } | Step::File { from, .. } | Step::Font { from, .. } => {
                from.bytes
            }
            Step::Skin { files, .. } => files.iter().map(|(_, f)| f.bytes).sum(),
        }
    }
}

fn apply<R: Read + Seek>(
    b: &mut Opened<R>,
    places: &Places<'_>,
    here: &AppInfo,
    step: &Step,
    now: SystemTime,
) -> Result<(), Error> {
    match step {
        Step::Config { item, from } => {
            let data = b.data(*item, from).map_err(changed(&from.name))?;
            let app = b.manifest.app.clone();
            apply_config(places.config, &from.name, &data, &app, here, now)
        }
        Step::File {
            item,
            root,
            to,
            from,
            data,
        } => {
            let place = places.place(*root).ok_or(Error::Nothing)?;
            let read;
            let bytes = match data {
                Some(d) => d,
                None => {
                    read = b.data(*item, from).map_err(changed(&from.name))?;
                    &read
                }
            };
            let at = place.rel(to);
            if let Some(dir) = at.parent().filter(|d| !d.as_os_str().is_empty()) {
                place.sandbox.create_dir_all(dir)?;
            }
            // 決定名稱之後才冒出來的（快速打點剛好自動存檔）：不蓋掉它
            if sandbox::exists_any(&place.abs().join(to)) {
                return Err(Error::Appeared(to.clone()));
            }
            place.sandbox.write_atomic(&at, bytes)?;
            Ok(())
        }
        Step::Font { to, from } => {
            let data = b.data(Item::Fonts, from).map_err(changed(&from.name))?;
            if sandbox::exists_any(&places.config.path().join(FONT_DIR).join(to)) {
                return Err(Error::Appeared(to.clone()));
            }
            places
                .config
                .write_atomic(&format!("{FONT_DIR}/{to}"), &data)?;
            Ok(())
        }
        Step::Skin { to, files } => {
            let place = places.place(Root::Skins).ok_or(Error::Nothing)?;
            let mut map = BTreeMap::new();
            for (rel, f) in files {
                map.insert(
                    rel.clone(),
                    b.data(Item::Skins, f).map_err(changed(&f.name))?,
                );
            }
            place.sandbox.install_skin(to, &map, false)?;
            Ok(())
        }
    }
}

fn apply_config(
    config: &ConfigDir,
    name: &str,
    data: &[u8],
    from: &AppInfo,
    here: &AppInfo,
    now: SystemTime,
) -> Result<(), Error> {
    match name {
        TOML => {
            let _lock = config.lock(LOCK_NAME, LOCK_WAIT)?;
            let (new, _) = settings_text(config, data, from, here)?;
            config.write_atomic(settings::FILE_NAME, new.as_bytes())?;
        }
        "settings/ui.json" => {
            let mut o = json_object(data).ok_or_else(|| Error::Changed(name.into()))?;
            o.retain(|k, _| k != "ui_version" && !UI_OWN.contains(&k.as_str()));
            // 這台有的鍵都用這台的
            o.extend(files::load_ui_state(config, now).state);
            files::save_ui_state(config, &o)?;
        }
        "settings/player.json" => {
            let mut o = json_object(data).ok_or_else(|| Error::Changed(name.into()))?;
            o.remove("folders");
            if let Some(folders) = config
                .read(PLAYER_FILE, PLAYER_MAX)
                .ok()
                .and_then(|b| json_object(&b))
                .and_then(|mut n| n.remove("folders"))
            {
                o.insert("folders".into(), folders);
            }
            config.write_atomic(PLAYER_FILE, Json::Object(o).to_string().as_bytes())?;
        }
        "readings/readings.json" => {
            table::merge(config, &table::parse_bytes(data))?;
        }
        _ => {
            if let Some((kind, _)) = RECORDS.iter().find(|(_, n)| *n == name) {
                let r = files::parse_records_bytes(*kind, data);
                files::merge_records(config, *kind, &r.entries, now)?;
            }
        }
    }
    Ok(())
}

// ───────────────────────── 紀錄（`restore/journal.json`）

/// 上一次還原的紀錄。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    /// 做完了；false＝做到一半（下次啟動要退回）
    pub done: bool,
    /// 什麼時候還原的
    pub at: String,
    /// 那一份備份是什麼時候建立的
    pub backup: String,
    /// 當時各項放在哪裡（名稱 → 完整路徑）：工作資料夾之後換了，要退回時照這個開
    pub roots: BTreeMap<String, PathBuf>,
    /// 新增的檔：（哪一種資料夾, 相對路徑, 雜湊）；字型的資料夾是 `fonts`
    created: Vec<(String, String, String)>,
    /// 新裝的樣式包：（資料夾, 每個檔的雜湊）
    skins: Vec<(String, BTreeMap<String, String>)>,
    /// 換掉的設定類：（檔名, 原本就有嗎）
    replaced: Vec<(String, bool)>,
    /// 為了放檔新建的資料夾：（哪一種資料夾, 沙箱裡的相對路徑），外層在前；退回時空的才刪
    dirs: Vec<(String, String)>,
}

/// 讀上一次還原的紀錄；沒有還原過、看不懂時 None。
#[must_use]
pub fn journal(config: &ConfigDir) -> Option<Journal> {
    let o = json_object(&config.read(JOURNAL, JOURNAL_MAX).ok()?)?;
    let s = |v: &Json, k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
    let list = |k: &str| {
        o.get(k)
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    };
    if o.get("journal_version").and_then(Json::as_i64) != Some(1) {
        return None;
    }
    Some(Journal {
        done: o.get("state").and_then(Json::as_str) == Some("done"),
        at: o.get("at")?.as_str()?.to_string(),
        backup: o.get("backup")?.as_str()?.to_string(),
        roots: o
            .get("roots")?
            .as_object()?
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), PathBuf::from(v.as_str()?))))
            .collect(),
        created: list("created")
            .iter()
            .filter_map(|v| Some((s(v, "root")?, s(v, "path")?, s(v, "sha256")?)))
            .collect(),
        skins: list("skins")
            .iter()
            .filter_map(|v| {
                let files = v
                    .get("files")?
                    .as_object()?
                    .iter()
                    .filter_map(|(k, h)| Some((k.clone(), h.as_str()?.to_string())))
                    .collect();
                Some((s(v, "name")?, files))
            })
            .collect(),
        replaced: list("replaced")
            .iter()
            .filter_map(|v| Some((s(v, "file")?, v.get("existed")?.as_bool()?)))
            .collect(),
        dirs: list("dirs")
            .iter()
            .filter_map(|v| Some((s(v, "root")?, s(v, "path")?)))
            .collect(),
    })
}

fn save_journal(config: &ConfigDir, j: &Journal) -> Result<(), Error> {
    #[cfg(test)]
    if j.done && FAIL_DONE.with(std::cell::Cell::take) {
        return Err(Error::Nothing);
    }
    let doc = json!({
        "journal_version": 1,
        "state": if j.done { "done" } else { "running" },
        "at": j.at,
        "backup": j.backup,
        "roots": j.roots.iter().map(|(k, v)| (k.clone(), Json::from(v.to_string_lossy().into_owned())))
            .collect::<serde_json::Map<_, _>>(),
        "created": j.created.iter().map(|(root, path, sha)| json!({
            "root": root, "path": path, "sha256": sha,
        })).collect::<Vec<_>>(),
        "skins": j.skins.iter().map(|(name, files)| json!({
            "name": name, "files": files,
        })).collect::<Vec<_>>(),
        "replaced": j.replaced.iter().map(|(file, existed)| json!({
            "file": file, "existed": existed,
        })).collect::<Vec<_>>(),
        "dirs": j.dirs.iter().map(|(root, path)| json!({
            "root": root, "path": path,
        })).collect::<Vec<_>>(),
    });
    config.write_atomic(JOURNAL, doc.to_string().as_bytes())?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// 測試用：下一次寫「完成」時失敗（磁碟滿）
    pub(super) static FAIL_DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 要放 `at`（沙箱裡的相對路徑）得新建哪些資料夾，記下來。
fn new_dirs(place: &Place<'_>, root: Root, at: &Path, out: &mut Vec<(String, String)>) {
    let mut dirs: Vec<&Path> = at
        .ancestors()
        .skip(1)
        .filter(|d| !d.as_os_str().is_empty())
        .collect();
    dirs.reverse();
    for d in dirs {
        let name = d.to_string_lossy().replace('\\', "/");
        let known = out.iter().any(|(r, n)| r == root.id() && *n == name);
        if !known && !sandbox::exists_any(&place.sandbox.workdir().join(d)) {
            out.push((root.id().into(), name));
        }
    }
}

/// 開始之前：留複本、寫紀錄。
fn begin(
    places: &Places<'_>,
    steps: &[Step],
    backup: &str,
    now: SystemTime,
) -> Result<Journal, Error> {
    let config = places.config;
    // 上一次的紀錄先拿掉：複本換成新的之後，舊的紀錄就不能用了
    forget(config)?;
    let mut j = Journal {
        done: false,
        at: files::rfc3339(now),
        backup: backup.to_string(),
        roots: Root::ALL
            .iter()
            .filter_map(|r| Some((r.id().to_string(), places.place(*r)?.abs())))
            .collect(),
        created: Vec::new(),
        skins: Vec::new(),
        replaced: Vec::new(),
        dirs: Vec::new(),
    };
    for s in steps {
        match s {
            Step::Config { from, .. } => {
                let Some((file, copy, max)) = REPLACED
                    .iter()
                    .find(|(_, c, _)| copy_of(&from.name) == Some(*c))
                else {
                    continue;
                };
                let existed = match config.read(file, *max) {
                    Ok(bytes) => {
                        config.write_atomic(copy, &bytes)?;
                        true
                    }
                    Err(ReadFailure::Io(e)) if e.code == "io.not_found" => false,
                    // 讀不了就沒辦法留複本：不換
                    Err(e) => return Err(e.into()),
                };
                j.replaced.push(((*file).to_string(), existed));
            }
            Step::File {
                root,
                to,
                from,
                data,
                ..
            } => {
                if let Some(p) = places.place(*root) {
                    new_dirs(&p, *root, &p.rel(to), &mut j.dirs);
                }
                let sha = data.as_ref().map_or(from.sha256.clone(), |d| sha256(d));
                j.created.push((root.id().into(), to.clone(), sha));
            }
            Step::Font { to, from } => {
                j.created
                    .push((FONT_DIR.into(), to.clone(), from.sha256.clone()));
            }
            Step::Skin { to, files } => {
                if let Some(p) = places.place(Root::Skins) {
                    new_dirs(&p, Root::Skins, &p.rel(to), &mut j.dirs);
                }
                j.skins.push((
                    to.clone(),
                    files
                        .iter()
                        .map(|(rel, f)| (rel.clone(), f.sha256.clone()))
                        .collect(),
                ));
            }
        }
    }
    save_journal(config, &j)?;
    Ok(j)
}

/// 拿掉紀錄與複本。
fn forget(config: &ConfigDir) -> Result<(), Error> {
    for name in std::iter::once(JOURNAL).chain(REPLACED.iter().map(|(_, copy, _)| *copy)) {
        match config.remove(name) {
            Ok(()) => {}
            Err(e) if e.code == "io.not_found" => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// 照紀錄退回。回傳留著沒動的新增檔有幾個（之後改過的）。
fn roll_back(places: &Places<'_>, j: &Journal) -> Result<usize, Error> {
    let config = places.config;
    let mut left = 0;
    let place = |root: &str| -> Option<Place<'_>> {
        let r = Root::ALL.into_iter().find(|r| r.id() == root)?;
        let p = places.place(r)?;
        (j.roots.get(root) == Some(&p.abs())).then_some(p)
    };
    for (root, path, sha) in j.created.iter().rev() {
        if root == FONT_DIR {
            let name = format!("{FONT_DIR}/{path}");
            match config.read(&name, crate::fontlib::MAX_FILE_BYTES) {
                Ok(b) if sha256(&b) == *sha => config.remove(&name)?,
                Err(ReadFailure::Io(e)) if e.code == "io.not_found" => {}
                _ => left += 1,
            }
            continue;
        }
        let Some(p) = place(root) else {
            left += 1;
            continue;
        };
        let op = RemoveOp::Restored {
            path: p.rel(path),
            sha256: sha.clone(),
        };
        match p.sandbox.remove(&op) {
            Ok(()) => {}
            Err(e) if e.code == "io.not_found" => {}
            Err(e) if e.code == "io.sandbox_denied" => left += 1,
            Err(e) => return Err(e.into()),
        }
    }
    for (name, hashes) in &j.skins {
        let Some(p) = place(Root::Skins.id()) else {
            left += 1;
            continue;
        };
        let at = p.abs().join(name);
        match crate::skin::load_dir(&at, &[]) {
            Ok(s)
                if s.files.len() == hashes.len()
                    && s.files
                        .iter()
                        .all(|(rel, b)| hashes.get(rel) == Some(&sha256(b))) =>
            {
                p.sandbox.remove(&RemoveOp::Skin(name.clone()))?;
            }
            Err(_) if !sandbox::exists_any(&at) => {}
            _ => left += 1,
        }
    }
    // 新建的資料夾：裡面的先，空的才刪
    for (root, path) in j.dirs.iter().rev() {
        if let Some(p) = place(root) {
            p.sandbox
                .remove(&RemoveOp::EmptyFolder(PathBuf::from(path)))?;
        }
    }
    for (file, existed) in &j.replaced {
        let Some((_, copy, max)) = REPLACED.iter().find(|(f, _, _)| f == file) else {
            continue;
        };
        let _lock = config.lock(&files::lock_name(file), LOCK_WAIT)?;
        if *existed {
            let bytes = config.read(copy, *max)?;
            config.write_atomic(file, &bytes)?;
        } else {
            match config.remove(file) {
                Ok(()) => {}
                Err(e) if e.code == "io.not_found" => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    forget(config)?;
    Ok(left)
}

/// 啟動時叫：上次還原（或復原）做到一半就退回。回傳留著沒動的檔有幾個（資料夾開不了，或之後改過的）；不必退回時 None。
/// `places` 要照當時的位置（[`Journal::roots`]）開；開不了的那一種資料夾不給，設定照樣退回。
pub fn recover(places: &Places<'_>) -> Result<Option<usize>, Error> {
    match journal(places.config) {
        Some(j) if !j.done => roll_back(places, &j).map(Some),
        _ => Ok(None),
    }
}

/// 復原上次的還原；做到一半被關掉的，下次啟動由 [`recover`] 接著做完。回傳留著沒動的新增檔有幾個（還原之後改過的）；沒有可以復原的時候回 [`Error::Nothing`]。
pub fn undo(places: &Places<'_>) -> Result<usize, Error> {
    let j = Journal {
        done: false,
        ..journal(places.config).ok_or(Error::Nothing)?
    };
    save_journal(places.config, &j)?;
    roll_back(places, &j)
}
