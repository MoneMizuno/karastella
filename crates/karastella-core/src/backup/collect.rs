//! 找出可以備份的東西、寫成備份檔（backup-format §1～§3）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value as Json, json};
use unicode_normalization::UnicodeNormalization;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use super::{
    AppInfo, Error, FONT_DIR, FORMAT, FORMAT_VERSION, FileInfo, Item, Limits, MANIFEST,
    PLAYER_FILE, PLAYER_MAX, Place, Places, PluginNote, Progress, TREE_KEY, UI_FILE, UI_OWN,
    safe_name, sha256, tree_name, value_of,
};
use crate::autoread::table;
use crate::discovery::ext_rank;
use crate::project::autosave;
use crate::project::container::repetitive;
use crate::sandbox;
use crate::settings::{self, Value, edit, files};

/// 資料夾最多往下走幾層。
pub(super) const MAX_DEPTH: usize = 8;
/// 存好的歌詞裡不算歌詞的資料夾（最上層）。
const NOT_LYRICS: [&str; 6] = [
    "autosave",
    "logs",
    "skins",
    "playlists",
    "opened",
    "folders",
];

/// 這個資料夾裡的不算存好的歌詞。
pub(super) fn not_lyrics(folder: &str) -> bool {
    NOT_LYRICS.contains(&folder.to_lowercase().as_str())
}

enum Source {
    File(PathBuf),
    Memory(Vec<u8>),
}

struct Entry {
    item: Item,
    name: String,
    original: Option<String>,
    bytes: u64,
    source: Source,
}

/// 一項有幾個、多大。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// 給人看的數量：檔案數；記住的設定與讀音是筆數；樣式包是資料夾數
    pub count: usize,
    pub bytes: u64,
}

/// 沒有放進去的檔與原因（英文，給記錄檔）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub item: Item,
    pub name: String,
    pub why: String,
}

/// 可以備份的東西。
pub struct Collected {
    entries: Vec<Entry>,
    counts: BTreeMap<Item, Counted>,
    /// 系統授權過的資料夾的名稱
    pub folders: Vec<String>,
    pub plugins: Vec<PluginNote>,
    pub skipped: Vec<Skipped>,
}

impl Collected {
    /// 這一項有多少；沒有內容時都是 0。
    #[must_use]
    pub fn counted(&self, item: Item) -> Counted {
        self.counts.get(&item).copied().unwrap_or_default()
    }

    fn add(&mut self, item: Item, name: &str, bytes: u64, source: Source) {
        self.counts.entry(item).or_default().bytes += bytes;
        // 每一段都換成各系統都能用的名稱；原本的檔名記在清單裡
        let safe: Vec<String> = name.split('/').map(safe_name).collect();
        let original = name
            .rsplit('/')
            .next()
            .filter(|o| safe.last().is_none_or(|s| s != &nfc(o)))
            .map(str::to_owned);
        self.entries.push(Entry {
            item,
            name: safe.join("/"),
            original,
            bytes,
            source,
        });
    }

    fn memory(&mut self, item: Item, name: &str, data: Vec<u8>) {
        self.add(
            item,
            name,
            u64::try_from(data.len()).unwrap_or(u64::MAX),
            Source::Memory(data),
        );
    }

    fn count(&mut self, item: Item, n: usize) {
        self.counts.entry(item).or_default().count += n;
    }

    fn skip(&mut self, item: Item, name: &str, why: impl Into<String>) {
        self.skipped.push(Skipped {
            item,
            name: name.into(),
            why: why.into(),
        });
    }

    /// 一般檔案：大小沒超過才列入。回 true＝列入了。
    fn file(&mut self, item: Item, name: &str, path: PathBuf, max: u64) -> bool {
        match sandbox::file_size_any(&path) {
            Ok(n) if n > max => {
                self.skip(item, name, format!("larger than {max} bytes"));
                false
            }
            Ok(n) => {
                self.add(item, name, n, Source::File(path));
                true
            }
            Err(e) => {
                self.skip(item, name, e.to_string());
                false
            }
        }
    }
}

/// 看有哪些東西可以備份。讀不了的檔略過並記下來，不當作失敗。`formats`：安裝著的格式外掛讀得懂的副檔名
/// （存好的歌詞只收歌詞檔與專案檔：電腦上的工作資料夾裡還有使用者自己的文件、圖片）。
#[must_use]
pub fn collect(places: &Places<'_>, plugins: Vec<PluginNote>, formats: &[String]) -> Collected {
    let mut c = Collected {
        entries: Vec::new(),
        counts: BTreeMap::new(),
        folders: Vec::new(),
        plugins,
        skipped: Vec::new(),
    };
    let limits = Limits::default();
    collect_settings(places, &mut c);
    if let Some(p) = places.lyrics {
        walk(&p, "", 0, &mut |rel, path| {
            let ext = extension(rel);
            let max = if ext == "kstproj" || ext == "ktnproj" {
                limits.project
            } else if ext_rank(&ext, formats).is_some() {
                limits.lyrics
            } else {
                return;
            };
            if c.file(Item::Lyrics, &format!("lyrics/{rel}"), path, max) {
                c.count(Item::Lyrics, 1);
            }
        });
    }
    collect_unsaved(places, &limits, &mut c);
    collect_records(places, &mut c);
    if let Some(p) = places.playlists {
        for (name, path) in plain_files(&p.abs()) {
            if extension(&name) == "m3u8"
                && c.file(
                    Item::Playlists,
                    &format!("playlists/{name}"),
                    path,
                    limits.lyrics,
                )
            {
                c.count(Item::Playlists, 1);
            }
        }
    }
    collect_skins(places, &mut c);
    for (name, path) in plain_files(&places.config.path().join(FONT_DIR)) {
        if matches!(extension(&name).as_str(), "ttf" | "otf" | "ttc" | "otc")
            && c.file(Item::Fonts, &format!("fonts/{name}"), path, limits.font)
        {
            c.count(Item::Fonts, 1);
        }
    }
    c
}

fn collect_settings(places: &Places<'_>, c: &mut Collected) {
    let dir = places.config;
    match dir.read(settings::FILE_NAME, settings::MAX_BYTES) {
        Ok(bytes) => {
            let loaded = settings::parse_global(&bytes);
            // 舊的寫法是一個字串，新的是清單
            let found = value_of(&loaded.layer, TREE_KEY);
            let trees: Vec<&str> = match &found {
                Some(Value::Str(s)) => vec![s.as_str()],
                Some(Value::List(l)) => l
                    .iter()
                    .filter_map(|v| match v {
                        Value::Str(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for name in trees.into_iter().filter_map(tree_name) {
                push_unique(&mut c.folders, name);
            }
            let text = String::from_utf8_lossy(&bytes);
            let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
            match edit::apply_changes(text, &[edit::Change::reset(TREE_KEY)]) {
                Ok(clean) if loaded.state == settings::FileState::Ok => {
                    c.memory(
                        Item::Settings,
                        "settings/karastella.toml",
                        clean.into_bytes(),
                    );
                    c.count(Item::Settings, 1);
                }
                _ => c.skip(Item::Settings, settings::FILE_NAME, "damaged or newer"),
            }
        }
        Err(sandbox::ReadFailure::Io(e)) if e.code == "io.not_found" => {}
        Err(e) => c.skip(Item::Settings, settings::FILE_NAME, format!("{e:?}")),
    }
    if let Ok(bytes) = dir.read(UI_FILE, files::MAX_UI_STATE)
        && let Some(mut o) = json_object(&bytes)
    {
        o.retain(|k, _| !UI_OWN.contains(&k.as_str()));
        c.memory(
            Item::Settings,
            "settings/ui.json",
            Json::Object(o).to_string().into_bytes(),
        );
        c.count(Item::Settings, 1);
    }
    if let Ok(bytes) = dir.read(PLAYER_FILE, PLAYER_MAX)
        && let Some(mut o) = json_object(&bytes)
    {
        if let Some(Json::Array(list)) = o.remove("folders") {
            for name in list.iter().filter_map(Json::as_str).filter_map(tree_name) {
                push_unique(&mut c.folders, name);
            }
        }
        c.memory(
            Item::Settings,
            "settings/player.json",
            Json::Object(o).to_string().into_bytes(),
        );
        c.count(Item::Settings, 1);
    }
}

fn collect_unsaved(places: &Places<'_>, limits: &Limits, c: &mut Collected) {
    let mut seen = BTreeSet::new();
    let mut studio: Vec<(String, PathBuf)> = Vec::new();
    if let Some(p) = places.studio {
        studio.extend(plain_files(&p.abs()));
    }
    // 換過工作資料夾、「稍後再決定」的那幾份在別的地方
    for p in files::load_pending(places.config).0 {
        let path = PathBuf::from(p.path);
        if let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned())
            && sandbox::is_file_any(&path)
        {
            studio.push((name, path));
        }
    }
    for (name, path) in studio {
        let Some(id) = session_of(&name) else {
            continue;
        };
        if seen.insert(id.to_string())
            && c.file(
                Item::Unsaved,
                &format!("unsaved/studio/{id}.kstproj"),
                path,
                limits.project,
            )
        {
            c.count(Item::Unsaved, 1);
        }
    }
    if let Some(p) = places.tap {
        for (name, path) in plain_files(&p.abs()) {
            // 和編輯器用同一個資料夾時（使用者自己設定了工作資料夾），編輯器的那些上面已經放了
            if session_of(&name).is_some() {
                continue;
            }
            if c.file(
                Item::Unsaved,
                &format!("unsaved/tap/{name}"),
                path,
                limits.lyrics,
            ) {
                c.count(Item::Unsaved, 1);
            }
        }
    }
}

/// 編輯器自動存檔的檔名 → 工作階段的代號。
fn session_of(name: &str) -> Option<&str> {
    name.strip_suffix(".kstproj")
        .or_else(|| name.strip_suffix(".ktnproj"))
        .filter(|id| autosave::valid_session_id(id))
}

fn collect_records(places: &Places<'_>, c: &mut Collected) {
    for (kind, name) in super::restore::RECORDS {
        let Ok(bytes) = places.config.read(kind.file(), files::MAX_RECORDS_FILE) else {
            continue;
        };
        let r = files::parse_records_bytes(kind, &bytes);
        if r.corrupt {
            c.skip(Item::Records, name, "damaged");
        } else if r.newer {
            c.skip(Item::Records, name, "saved by a newer version");
        } else if !r.entries.is_empty() {
            c.memory(Item::Records, name, bytes);
            c.count(Item::Records, r.entries.len());
        }
    }
    if let Ok(bytes) = places.config.read(table::FILE, table::MAX_FILE) {
        let t = table::parse_bytes(&bytes);
        if t.corrupt {
            c.skip(Item::Readings, table::FILE, "damaged");
        } else if t.newer || !t.entries.is_empty() {
            c.memory(Item::Readings, "readings/readings.json", bytes);
            c.count(Item::Readings, t.entries.len());
        }
    }
}

fn collect_skins(places: &Places<'_>, c: &mut Collected) {
    let Some(p) = places.place(super::Root::Skins) else {
        return;
    };
    let dir = p.abs();
    let Ok(list) = sandbox::list_any(&dir) else {
        return;
    };
    for e in list {
        if !e.is_dir || e.is_link || e.name.starts_with('.') {
            continue;
        }
        // 裝不回去的（壞的、不合規則的）不放
        match crate::skin::load_dir(&dir.join(&e.name), &[]) {
            Ok(skin)
                if safe_name(&e.name) != e.name
                    || skin
                        .files
                        .keys()
                        .any(|f| f.split('/').any(|p| safe_name(p) != p)) =>
            {
                c.skip(Item::Skins, &e.name, "a name that does not work everywhere");
            }
            Ok(skin) => {
                for (rel, bytes) in skin.files {
                    c.memory(Item::Skins, &format!("skins/{}/{rel}", e.name), bytes);
                }
                c.count(Item::Skins, 1);
            }
            Err(r) => c.skip(Item::Skins, &e.name, r.detail),
        }
    }
}

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn push_unique(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

pub(super) fn json_object(bytes: &[u8]) -> Option<serde_json::Map<String, Json>> {
    match serde_json::from_slice(bytes) {
        Ok(Json::Object(o)) => Some(o),
        _ => None,
    }
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// 一個資料夾裡的一般檔案（不含連結、隱藏檔、暫存檔），照名稱排。
fn plain_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = sandbox::list_any(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.is_dir && !e.is_link && !e.name.starts_with('.'))
        .map(|e| {
            let p = dir.join(&e.name);
            (e.name, p)
        })
        .collect();
    out.sort();
    out
}

fn walk(p: &Place<'_>, under: &str, depth: usize, each: &mut dyn FnMut(&str, PathBuf)) {
    let dir = if under.is_empty() {
        p.abs()
    } else {
        p.abs().join(under)
    };
    let join = |name: &str| {
        if under.is_empty() {
            name.to_string()
        } else {
            format!("{under}/{name}")
        }
    };
    for (name, path) in plain_files(&dir) {
        each(&join(&name), path);
    }
    if depth >= MAX_DEPTH {
        return;
    }
    let mut dirs: Vec<String> = sandbox::list_any(&dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir && !e.is_link && !e.name.starts_with('.'))
        .map(|e| e.name)
        .filter(|n| depth > 0 || !not_lyrics(n))
        .collect();
    dirs.sort();
    for d in dirs {
        walk(p, &join(&d), depth + 1, each);
    }
}

/// 寫好的備份。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub items: BTreeMap<Item, Vec<FileInfo>>,
    /// 選了、但沒有放進去的檔：找的時候就讀不了的，加上寫的時候才發現的（剛好被刪掉、換掉）
    pub skipped: Vec<Skipped>,
}

/// 寫備份檔：只寫 `select` 裡的那幾項，一邊讀一邊算雜湊，清單最後寫。讀不到的檔記下來、其他照常。
/// 寫到一半失敗或取消時，`out` 的內容不能用（呼叫端用 [`crate::sandbox::Sandbox::write_atomic_with`] 就不會留下半個檔）。
pub fn write<W: Write + Seek>(
    out: W,
    c: &Collected,
    select: &BTreeSet<Item>,
    app: &AppInfo,
    now: SystemTime,
    progress: Progress<'_>,
) -> Result<Written, Error> {
    let limits = Limits::default();
    let chosen: Vec<&Entry> = c
        .entries
        .iter()
        .filter(|e| select.contains(&e.item))
        .collect();
    if chosen.is_empty() {
        return Err(Error::Nothing);
    }
    if chosen.len() >= limits.entries {
        return Err(Error::TooLarge("entries"));
    }
    let total: u64 = chosen.iter().map(|e| e.bytes).sum();
    if total > limits.total {
        return Err(Error::TooLarge("total"));
    }
    let mut z = zip::ZipWriter::new(out);
    let mut items: BTreeMap<Item, Vec<FileInfo>> = BTreeMap::new();
    let mut skipped: Vec<Skipped> = c
        .skipped
        .iter()
        .filter(|s| select.contains(&s.item))
        .cloned()
        .collect();
    let mut names = BTreeSet::new();
    let mut done = 0u64;
    for e in chosen {
        if !progress(done, total) {
            return Err(Error::Canceled);
        }
        done += e.bytes;
        let read;
        let data: &[u8] = match &e.source {
            Source::Memory(b) => b,
            Source::File(p) => match sandbox::read_nofollow_any(p, limits.of(e.item, &e.name)) {
                Ok(b) => {
                    read = b;
                    &read
                }
                Err(why) => {
                    skipped.push(Skipped {
                        item: e.item,
                        name: e.name.clone(),
                        why: Error::from(why).to_string(),
                    });
                    continue;
                }
            },
        };
        // 兩個名稱只差大小寫（Linux 的資料夾裡可能有）：後面的那一個改名放，兩份都在
        let name = unique(&e.name, &mut names);
        put(&mut z, &name, data)?;
        items.entry(e.item).or_default().push(FileInfo {
            name,
            original: e.original.clone(),
            bytes: u64::try_from(data.len()).unwrap_or(u64::MAX),
            sha256: sha256(data),
        });
    }
    if items.is_empty() {
        return Err(Error::Nothing);
    }
    let doc = json!({
        "format": FORMAT,
        "format_version": FORMAT_VERSION,
        "created_at": files::rfc3339(now),
        "app": { "version": app.version, "platform": app.platform, "device": app.device },
        "items": items.iter().map(|(i, list)| json!({
            "id": i.id(),
            "files": list.iter().map(|f| {
                let mut o = json!({ "name": f.name, "bytes": f.bytes, "sha256": f.sha256 });
                if let Some(n) = &f.original {
                    o["original"] = json!(n);
                }
                o
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "folders": c.folders,
        "plugins": c.plugins.iter().map(|p| json!({
            "id": p.id, "name": p.name, "version": p.version,
        })).collect::<Vec<_>>(),
    });
    let text = serde_json::to_vec_pretty(&doc).map_err(|e| Error::NotBackup(e.to_string()))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > limits.manifest {
        return Err(Error::TooLarge("manifest"));
    }
    put(&mut z, MANIFEST, &text)?;
    let mut out = z.finish().map_err(zip_error)?;
    out.flush().map_err(|e| write_failed(&e))?;
    if !progress(total, total) {
        return Err(Error::Canceled);
    }
    Ok(Written { items, skipped })
}

fn unique(name: &str, seen: &mut BTreeSet<String>) -> String {
    let mut out = name.to_string();
    for n in 2.. {
        if seen.insert(super::read::fold(&out)) {
            break;
        }
        out = super::restore::numbered(name, &format!("({n})"));
    }
    out
}

fn put<W: Write + Seek>(z: &mut zip::ZipWriter<W>, name: &str, data: &[u8]) -> Result<(), Error> {
    // 壓縮比太高的（讀的那一邊會當成炸彈）與已經壓過的不壓
    let squeezed = matches!(extension(name).as_str(), "kstproj" | "ktnproj");
    let method = if squeezed || repetitive(data) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    // 沒有給時間＝1980-01-01
    let opts = SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(zip::DateTime::default());
    z.start_file(name, opts).map_err(zip_error)?;
    z.write_all(data).map_err(|e| write_failed(&e))
}

fn zip_error(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => write_failed(&e),
        e => Error::NotBackup(e.to_string()),
    }
}

fn write_failed(e: &std::io::Error) -> Error {
    Error::Io(sandbox::write_error(e, Path::new(MANIFEST)))
}
