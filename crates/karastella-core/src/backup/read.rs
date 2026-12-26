//! 打開、核對一份備份檔（backup-format §1、§2、§4、§5）。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek};

use serde_json::Value as Json;
use unicode_normalization::UnicodeNormalization;
use zip::CompressionMethod;

use super::collect::json_object;
use super::{
    AppInfo, Error, FORMAT, FORMAT_VERSION, FileInfo, Item, MANIFEST, Manifest, PLAYER_MAX,
    PluginNote, Progress, sha256,
};
use crate::autoread::table;
use crate::project::{autosave, container};
use crate::settings::{self, files};

/// 上限（backup-format §4）。
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    pub manifest: u64,
    pub lyrics: u64,
    pub project: u64,
    pub font: u64,
    pub total: u64,
    pub ratio: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            entries: 20_000,
            manifest: 8 * 1024 * 1024,
            lyrics: crate::formats::limits::FILE_BYTES,
            project: 256 * 1024 * 1024,
            font: crate::fontlib::MAX_FILE_BYTES,
            // 加上檔頭仍在不用 ZIP64 的範圍裡
            total: 3_584 * 1024 * 1024,
            ratio: 200,
        }
    }
}

impl Limits {
    /// 這一個檔最大多大。
    pub(super) fn of(&self, item: Item, name: &str) -> u64 {
        match item {
            Item::Settings => match name {
                "settings/karastella.toml" => settings::MAX_BYTES,
                "settings/ui.json" => files::MAX_UI_STATE,
                _ => PLAYER_MAX,
            },
            Item::Records => files::MAX_RECORDS_FILE,
            Item::Readings => table::MAX_FILE,
            Item::Fonts => self.font,
            Item::Skins => crate::skin::MAX_TOTAL_BYTES,
            Item::Lyrics | Item::Unsaved | Item::Playlists => {
                let lower = name.to_lowercase();
                if lower.ends_with(".kstproj") || lower.ends_with(".ktnproj") {
                    self.project
                } else {
                    self.lyrics
                }
            }
        }
    }
}

/// 一個檔不能還原的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// 清單列了、備份檔裡沒有
    Missing,
    /// 內容和清單記的不同，或解不開
    Damaged,
    TooLarge,
    /// 看不懂：不是那一種檔
    Invalid,
    /// 較新版本的程式存的
    Newer,
    /// 系統會特別處理的檔（捷徑、執行檔、指令碼…）：不放
    Blocked,
}

/// 一項的狀況。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemState {
    /// 可以還原的檔
    pub files: Vec<FileInfo>,
    /// 不能還原的檔與原因
    pub bad: Vec<(String, Problem)>,
    /// 給人看的數量（檔案數；記住的設定與讀音是筆數；樣式包是資料夾數）
    pub count: usize,
}

impl ItemState {
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

/// 打開、核對過的備份檔。
pub struct Opened<R> {
    zip: zip::ZipArchive<R>,
    index: HashMap<String, usize>,
    limits: Limits,
    pub manifest: Manifest,
    pub items: BTreeMap<Item, ItemState>,
}

/// 不分大小寫比對用的鍵（NFC 後轉小寫）。
pub(super) fn fold(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

fn bad(why: impl Into<String>) -> Error {
    Error::NotBackup(why.into())
}

/// 打開並從頭核對一次。整份看不懂回錯誤；個別的檔有問題記在那一項的 `bad`。
pub fn open<R: Read + Seek>(
    source: R,
    limits: Limits,
    progress: Progress<'_>,
) -> Result<Opened<R>, Error> {
    let mut zip = zip::ZipArchive::new(source).map_err(|e| bad(format!("not a zip: {e}")))?;
    if zip.len() > limits.entries {
        return Err(Error::TooLarge("entries"));
    }
    let mut index = HashMap::new();
    let mut folded = BTreeSet::new();
    for i in 0..zip.len() {
        let f = zip
            .by_index_raw(i)
            .map_err(|e| bad(format!("entry {i}: {e}")))?;
        let name = std::str::from_utf8(f.name_raw())
            .map_err(|_| bad(format!("entry {i}: name is not UTF-8")))?
            .to_string();
        container::check_entry_name(&name).map_err(bad)?;
        if !folded.insert(fold(name.trim_end_matches('/'))) {
            return Err(bad("two entries differ only in case or normalization"));
        }
        if !f.is_dir() {
            index.insert(name, i);
        }
    }
    let text = entry(&mut zip, &index, MANIFEST, limits.manifest, limits.ratio).map_err(|p| {
        if p == Problem::TooLarge {
            Error::TooLarge("manifest")
        } else {
            bad(format!("no usable {MANIFEST}"))
        }
    })?;
    let manifest = parse_manifest(&text)?;
    let total: u64 = manifest
        .items
        .values()
        .flatten()
        .fold(0, |n, f| n.saturating_add(f.bytes));
    if total > limits.total {
        return Err(Error::TooLarge("total"));
    }
    let mut out = Opened {
        zip,
        index,
        limits,
        manifest,
        items: BTreeMap::new(),
    };
    out.check(total, progress)?;
    Ok(out)
}

/// 解開一個項目：邊解邊數，不相信標頭寫的大小。
fn entry<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    index: &HashMap<String, usize>,
    name: &str,
    max: u64,
    ratio: u64,
) -> Result<Vec<u8>, Problem> {
    let &i = index.get(name).ok_or(Problem::Missing)?;
    let packed = {
        let f = zip.by_index_raw(i).map_err(|_| Problem::Damaged)?;
        if f.encrypted()
            || !matches!(
                f.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(Problem::Damaged);
        }
        f.compressed_size()
    };
    let f = zip.by_index(i).map_err(|_| Problem::Damaged)?;
    let mut data = Vec::new();
    f.take(max.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| Problem::Damaged)?;
    let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
    if size > max || (size > container::SMALL && size / packed.max(1) > ratio) {
        return Err(Problem::TooLarge);
    }
    Ok(data)
}

impl<R: Read + Seek> Opened<R> {
    /// 清單裡的一個檔的內容；大小與雜湊要符合。
    pub(super) fn data(&mut self, item: Item, f: &FileInfo) -> Result<Vec<u8>, Problem> {
        let max = self.limits.of(item, &f.name);
        if f.bytes > max {
            return Err(Problem::TooLarge);
        }
        let data = entry(
            &mut self.zip,
            &self.index,
            &f.name,
            f.bytes,
            self.limits.ratio,
        )
        .map_err(|p| {
            // 比清單寫的大＝內容和清單不同
            if p == Problem::TooLarge {
                Problem::Damaged
            } else {
                p
            }
        })?;
        if u64::try_from(data.len()).unwrap_or(u64::MAX) != f.bytes || sha256(&data) != f.sha256 {
            return Err(Problem::Damaged);
        }
        Ok(data)
    }

    fn check(&mut self, total: u64, progress: Progress<'_>) -> Result<(), Error> {
        let mut done = 0u64;
        for (item, list) in self.manifest.items.clone() {
            if item == Item::Skins {
                self.check_skins(list, &mut done, total, progress)?;
                continue;
            }
            let mut state = ItemState::default();
            for f in list {
                if !progress(done, total) {
                    return Err(Error::Canceled);
                }
                done += f.bytes;
                if matches!(item, Item::Lyrics | Item::Unsaved) && super::blocked(&f.name) {
                    state.bad.push((f.name, Problem::Blocked));
                    continue;
                }
                match self
                    .data(item, &f)
                    .and_then(|d| count_of(item, &f.name, &d))
                {
                    Ok(n) => {
                        state.count += n;
                        state.files.push(f);
                    }
                    Err(p) => state.bad.push((f.name, p)),
                }
            }
            self.items.insert(item, state);
        }
        if !progress(total, total) {
            return Err(Error::Canceled);
        }
        Ok(())
    }

    /// 樣式包以資料夾為準：每個檔都對、整包通過樣式包的檢查才算。
    fn check_skins(
        &mut self,
        list: Vec<FileInfo>,
        done: &mut u64,
        total: u64,
        progress: Progress<'_>,
    ) -> Result<(), Error> {
        let mut state = ItemState::default();
        let mut folders: BTreeMap<String, Vec<FileInfo>> = BTreeMap::new();
        for f in list {
            if let Some((folder, _)) = skin_parts(&f.name) {
                folders.entry(folder.to_string()).or_default().push(f);
            }
        }
        for (folder, list) in folders {
            let mut parts = BTreeMap::new();
            let mut problem = None;
            let mut size = 0u64;
            for f in &list {
                if !progress(*done, total) {
                    return Err(Error::Canceled);
                }
                *done += f.bytes;
                size = size.saturating_add(f.bytes);
                if size > crate::skin::MAX_TOTAL_BYTES || list.len() > crate::skin::MAX_FILES {
                    problem = Some(Problem::TooLarge);
                    break;
                }
                match (self.data(Item::Skins, f), skin_parts(&f.name)) {
                    (Ok(d), Some((_, rel))) => {
                        parts.insert(rel.to_string(), d);
                    }
                    (Err(p), _) => problem = Some(p),
                    _ => problem = Some(Problem::Invalid),
                }
            }
            if problem.is_none() && crate::skin::parse(&parts, &[]).is_err() {
                problem = Some(Problem::Invalid);
            }
            match problem {
                Some(p) => state.bad.push((format!("skins/{folder}"), p)),
                None => {
                    state.count += 1;
                    state.files.extend(list);
                }
            }
        }
        self.items.insert(Item::Skins, state);
        Ok(())
    }
}

/// `skins/<資料夾>/<裡面的路徑>`。
pub(super) fn skin_parts(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("skins/")?.split_once('/')
}

/// 內容看得懂嗎（照平常讀那種檔的規則）；回傳算幾個。
fn count_of(item: Item, name: &str, data: &[u8]) -> Result<usize, Problem> {
    let newer_or = |corrupt: bool, newer: bool, n: usize| match (corrupt, newer) {
        (true, _) => Err(Problem::Invalid),
        (_, true) => Err(Problem::Newer),
        _ => Ok(n),
    };
    match item {
        Item::Settings if name == "settings/karastella.toml" => {
            match settings::parse_global(data).state {
                settings::FileState::Ok => Ok(1),
                settings::FileState::Newer => Err(Problem::Newer),
                settings::FileState::Corrupt => Err(Problem::Invalid),
            }
        }
        Item::Settings => {
            let o = json(data).ok_or(Problem::Invalid)?;
            let version = o.get("ui_version").and_then(Json::as_i64);
            if name == "settings/ui.json" {
                newer_or(
                    version.is_none(),
                    version.is_some_and(|v| v > files::UI_VERSION),
                    1,
                )
            } else {
                Ok(1)
            }
        }
        Item::Records => {
            let kind = super::restore::RECORDS
                .iter()
                .find(|(_, n)| *n == name)
                .map(|(k, _)| *k)
                .ok_or(Problem::Invalid)?;
            json(data).ok_or(Problem::Invalid)?;
            let r = files::parse_records_bytes(kind, data);
            newer_or(r.corrupt, r.newer, r.entries.len())
        }
        Item::Readings => {
            json(data).ok_or(Problem::Invalid)?;
            let t = table::parse_bytes(data);
            newer_or(t.corrupt, t.newer, t.entries.len())
        }
        Item::Unsaved if name.starts_with("unsaved/studio/") => {
            match autosave::peek(data, &container::Limits::default()) {
                Ok(Some(_)) => Ok(1),
                _ => Err(Problem::Invalid),
            }
        }
        Item::Fonts => crate::fontlib::faces(data)
            .map(|_| 1)
            .map_err(|_| Problem::Invalid),
        Item::Lyrics | Item::Unsaved | Item::Playlists | Item::Skins => Ok(1),
    }
}

/// JSON 物件；巢狀太深的當作看不懂。
fn json(data: &[u8]) -> Option<serde_json::Map<String, Json>> {
    container::json_depth(data, 32)?;
    json_object(data)
}

fn text(v: Option<&Json>, max: usize) -> String {
    v.and_then(Json::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, Error> {
    let o = json(bytes).ok_or_else(|| bad(format!("{MANIFEST} is not readable")))?;
    if o.get("format").and_then(Json::as_str) != Some(FORMAT) {
        return Err(bad("not a Karastella backup"));
    }
    match o.get("format_version").and_then(Json::as_i64) {
        Some(v) if v > FORMAT_VERSION => return Err(Error::Newer(v)),
        Some(v) if v >= 1 => {}
        _ => return Err(bad("no format_version")),
    }
    let created_at = text(o.get("created_at"), 32);
    if !files::is_stamp(&created_at) {
        return Err(bad("no created_at"));
    }
    let app = o.get("app");
    let mut m = Manifest {
        created_at,
        app: AppInfo {
            version: text(app.and_then(|a| a.get("version")), 64),
            platform: text(app.and_then(|a| a.get("platform")), 32),
            device: text(app.and_then(|a| a.get("device")), 128),
        },
        items: BTreeMap::new(),
        unknown: Vec::new(),
        folders: Vec::new(),
        plugins: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    for v in array(&o, "items") {
        let id = text(v.get("id"), 64);
        let Some(item) = Item::parse(&id) else {
            m.unknown.push(id);
            continue;
        };
        for f in v
            .get("files")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let info = file_info(f).ok_or_else(|| bad("a file entry is not readable"))?;
            container::check_entry_name(&info.name).map_err(bad)?;
            if !belongs(item, &info.name) || !seen.insert(fold(&info.name)) {
                return Err(bad("a file is listed in the wrong place or twice"));
            }
            m.items.entry(item).or_default().push(info);
        }
    }
    m.folders = array(&o, "folders")
        .iter()
        .map(|v| text(Some(v), 128))
        .filter(|s| !s.is_empty())
        .take(1_000)
        .collect();
    m.plugins = array(&o, "plugins")
        .iter()
        .map(|v| PluginNote {
            id: text(v.get("id"), 128),
            name: text(v.get("name"), 128),
            version: text(v.get("version"), 64),
        })
        .take(1_000)
        .collect();
    Ok(m)
}

fn array<'a>(o: &'a serde_json::Map<String, Json>, key: &str) -> &'a [Json] {
    o.get(key)
        .and_then(Json::as_array)
        .map_or(&[], Vec::as_slice)
}

fn file_info(v: &Json) -> Option<FileInfo> {
    let sha = v.get("sha256")?.as_str()?;
    (sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(())?;
    Some(FileInfo {
        name: v.get("name")?.as_str()?.to_string(),
        original: Some(text(v.get("original"), 1_024)).filter(|s| !s.is_empty()),
        bytes: v.get("bytes")?.as_u64()?,
        sha256: sha.to_string(),
    })
}

/// 這個名稱是不是那一項該有的（backup-format §3）。
fn belongs(item: Item, name: &str) -> bool {
    // 一層、不是隱藏檔
    let single = |rest: Option<&str>| rest.is_some_and(|r| !r.contains('/') && !r.starts_with('.'));
    let lower = name.to_lowercase();
    let ends = |list: &[&str]| list.iter().any(|e| lower.ends_with(e));
    match item {
        Item::Settings => matches!(
            name,
            "settings/karastella.toml" | "settings/ui.json" | "settings/player.json"
        ),
        Item::Lyrics => name.strip_prefix("lyrics/").is_some_and(|r| {
            let parts: Vec<&str> = r.split('/').collect();
            parts.len() <= super::collect::MAX_DEPTH + 1
                && parts.iter().all(|p| !p.starts_with('.'))
                && (parts.len() == 1 || !super::collect::not_lyrics(parts[0]))
        }),
        Item::Unsaved => {
            single(name.strip_prefix("unsaved/tap/"))
                || name
                    .strip_prefix("unsaved/studio/")
                    .and_then(|r| r.strip_suffix(".kstproj"))
                    .is_some_and(autosave::valid_session_id)
        }
        Item::Records => super::restore::RECORDS.iter().any(|(_, n)| *n == name),
        Item::Playlists => single(name.strip_prefix("playlists/")) && ends(&[".m3u8"]),
        Item::Readings => name == "readings/readings.json",
        Item::Skins => skin_parts(name).is_some_and(|(d, r)| {
            name.split('/').all(|p| super::safe_name(p) == p)
                && !d.starts_with('.')
                && !r.is_empty()
                && r.split('/').count() <= crate::skin::MAX_DEPTH + 1
        }),
        Item::Fonts => {
            single(name.strip_prefix("fonts/")) && ends(&[".ttf", ".otf", ".ttc", ".otc"])
        }
    }
}
