//! 我的讀音表（design/auto-reading §2.5；PV-459、PV-461～PV-464）：設定資料夾的 `dictionary/readings.json`。
//!
//! 鍵是漢字塊的寫法（NFC），一個寫法最多 8 個讀音；每個讀音記怎麼來的、用在幾首、最後一次。
//! 寫法比照記住的紀錄（settings §9.1）：寫入一律加鎖、重讀、暫存檔改名；檔是外部資料，讀的時候驗證，
//! 看不懂的那一筆略過；整份看不懂當作空的、不覆寫（清除時先把壞檔改名保留）。

use std::time::SystemTime;

use serde_json::{Value as Json, json};
use unicode_normalization::UnicodeNormalization;

use crate::chars::{self, Class, Letter};
use crate::diag::Diagnostic;
use crate::sandbox::ConfigDir;
use crate::settings::files::{invalid, keep_broken, lock_name, read_json, rfc3339, write_json};
use crate::settings::store::{LOCK_WAIT, SaveError};

/// 檔名（設定資料夾裡）。
pub const FILE: &str = "dictionary/readings.json";
/// 檔案格式的版本。
pub const VERSION: i64 = 1;
/// 讀音總數上限。
pub const MAX_ENTRIES: usize = 20_000;
/// 一個寫法最多幾個讀音。
pub const MAX_PER_SURFACE: usize = 8;
/// 寫法的字數上限。
pub const MAX_SURFACE: usize = 32;
/// 讀音的字數上限。
pub const MAX_READING: usize = 64;
/// 一個漢字最多幾個假名（§2.3）。
pub const PER_KANJI: usize = 6;
/// 整檔大小上限。
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// 每個讀音記住最近幾首（算「用在幾首」用；超過的只加計數）。
const RECENT_SONGS: usize = 8;

/// 怎麼來的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// 你在預覽裡改的。
    Edited,
    /// 從候選挑了第一個以外的。
    Picked,
    /// 你在讀音表裡新增的。
    Added,
    /// 匯入的。
    Imported,
}

impl How {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            How::Edited => "edited",
            How::Picked => "picked",
            How::Added => "added",
            How::Imported => "imported",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<How> {
        Some(match s {
            "edited" => How::Edited,
            "picked" => How::Picked,
            "added" => How::Added,
            "imported" => How::Imported,
            _ => return None,
        })
    }
}

/// 一個讀音。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub surface: String,
    pub reading: String,
    pub how: How,
    /// 用在幾首。
    pub songs: u32,
    /// 最近用到的幾首（這首記住的設定認歌的鑰匙；最多 8 個）。
    pub recent: Vec<String>,
    /// 最後一次（`rfc3339`）。
    pub last: String,
}

/// 讀進來的讀音表。
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub entries: Vec<Entry>,
    /// 整份看不懂（當作空的、不覆寫）。
    pub corrupt: bool,
    /// 較新版本的程式存的（不寫回）。
    pub newer: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl Table {
    /// 這個寫法的讀音，最後一次用到的排前面。
    #[must_use]
    pub fn lookup(&self, surface: &str) -> Vec<&Entry> {
        let key = norm(surface);
        let mut v: Vec<&Entry> = self.entries.iter().filter(|e| e.surface == key).collect();
        v.sort_by(|a, b| b.last.cmp(&a.last));
        v
    }

    fn find(&self, surface: &str, reading: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.surface == surface && e.reading == reading)
    }
}

/// 讀音不能用的原因（§2.3 輸入的規則；PV-459）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 寫法沒有漢字、太長、或有控制字元與空白。
    BadSurface,
    Empty,
    /// 有假名以外的字。
    NotKana,
    /// 和原文相同（會變成看不見的只存時間讀音）。
    SameAsSurface,
    /// 每個漢字最多 6 個假名、整個最多 64 字。
    TooLong,
}

fn norm(s: &str) -> String {
    s.nfc().collect()
}

fn is_han(c: char) -> bool {
    matches!(chars::class_of(c), Some(Class::Letter(Letter::Han)))
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x3096 | 0x309D..=0x309F | 0x30A1..=0x30FA | 0x30FC..=0x30FF | 0x31F0..=0x31FF)
}

/// 檢查寫法（NFC 之後）。
pub fn check_surface(surface: &str) -> Result<String, Refusal> {
    let s = norm(surface);
    let n = s.chars().count();
    if n == 0
        || n > MAX_SURFACE
        || !s.chars().any(is_han)
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Refusal::BadSurface);
    }
    Ok(s)
}

/// 檢查讀音（照你打的存，不轉換）。`surface` 已經是 [`check_surface`] 過的。
pub fn check_reading(surface: &str, reading: &str) -> Result<String, Refusal> {
    let r = norm(reading);
    if r.is_empty() {
        return Err(Refusal::Empty);
    }
    if !r.chars().all(is_kana) {
        return Err(Refusal::NotKana);
    }
    if r == surface {
        return Err(Refusal::SameAsSurface);
    }
    let total = surface.chars().count();
    let kanji = surface.chars().filter(|c| is_han(*c)).count();
    let n = r.chars().count();
    if n > MAX_READING || n > kanji * PER_KANJI + (total - kanji) {
        return Err(Refusal::TooLong);
    }
    Ok(r)
}

fn parse_entry(v: &Json) -> Option<Entry> {
    let o = v.as_object()?;
    let surface = check_surface(o.get("surface")?.as_str()?).ok()?;
    let reading = check_reading(&surface, o.get("reading")?.as_str()?).ok()?;
    let how = How::parse(o.get("how")?.as_str()?)?;
    let songs = u32::try_from(o.get("songs").and_then(Json::as_u64).unwrap_or(0)).ok()?;
    let recent: Vec<String> = o
        .get("recent")
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Json::as_str)
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .take(RECENT_SONGS)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let last = o
        .get("last")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    if last.len() > 32 {
        return None;
    }
    Some(Entry {
        surface,
        reading,
        how,
        songs,
        recent,
        last,
    })
}

/// 讀讀音表。
#[must_use]
pub fn load(dir: &ConfigDir) -> Table {
    match read_json(dir, FILE, MAX_FILE) {
        Ok(None) => Table::default(),
        Ok(Some(d)) => parse(&d),
        Err(d) => Table {
            corrupt: true,
            diagnostics: vec![*d],
            ..Table::default()
        },
    }
}

/// 從位元組讀讀音表（備份檔裡的那一份）；規則同 [`load`]。
#[must_use]
pub fn parse_bytes(bytes: &[u8]) -> Table {
    serde_json::from_slice(bytes).map_or_else(
        |_| Table {
            corrupt: true,
            ..Table::default()
        },
        |d| parse(&d),
    )
}

fn parse(doc: &Json) -> Table {
    let mut t = Table::default();
    let Some(o) = doc.as_object() else {
        t.corrupt = true;
        return t;
    };
    match o.get("version").and_then(Json::as_i64) {
        Some(v) if v > VERSION => {
            t.newer = true;
            return t;
        }
        Some(_) => {}
        None => {
            t.corrupt = true;
            return t;
        }
    }
    for v in o
        .get("entries")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        match parse_entry(v) {
            Some(e)
                if t.find(&e.surface, &e.reading).is_none()
                    && t.entries.len() < MAX_ENTRIES
                    && t.lookup(&e.surface).len() < MAX_PER_SURFACE =>
            {
                t.entries.push(e);
            }
            _ => t
                .diagnostics
                .push(invalid(FILE, "an entry could not be read")),
        }
    }
    t
}

fn doc(entries: &[Entry]) -> Json {
    json!({
        "version": VERSION,
        "entries": entries.iter().map(|e| json!({
            "surface": e.surface,
            "reading": e.reading,
            "how": e.how.as_str(),
            "songs": e.songs,
            "recent": e.recent,
            "last": e.last,
        })).collect::<Vec<_>>(),
    })
}

/// 加鎖 → 重讀 → `change` → 寫回。壞檔、較新版本不寫。
fn update<T>(
    dir: &ConfigDir,
    change: impl FnOnce(&mut Table) -> Result<T, SaveError>,
) -> Result<T, SaveError> {
    let _lock = dir
        .lock(&lock_name(FILE), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let mut t = load(dir);
    if t.corrupt {
        return Err(SaveError::Corrupt);
    }
    if t.newer {
        return Err(SaveError::Newer);
    }
    let out = change(&mut t)?;
    write_json(dir, FILE, &doc(&t.entries), MAX_FILE)?;
    Ok(out)
}

/// 學一個讀音（預覽套用時；§2.5「學什麼」）。回傳套用前那一筆（沒有＝None），復原時交給 [`restore`]。
/// 滿了（總數或這個寫法）不加：[`SaveError::Invalid`]（畫面告知「我的讀音表滿了」）。
pub fn learn(
    dir: &ConfigDir,
    surface: &str,
    reading: &str,
    how: How,
    song: Option<&str>,
    now: SystemTime,
) -> Result<Option<Entry>, SaveError> {
    let surface = check_surface(surface).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let reading = check_reading(&surface, reading).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let stamp = rfc3339(now);
    update(dir, |t| {
        if let Some(i) = t.find(&surface, &reading) {
            let before = t.entries[i].clone();
            touch(&mut t.entries[i], song, &stamp);
            return Ok(Some(before));
        }
        if t.entries.len() >= MAX_ENTRIES || t.lookup(&surface).len() >= MAX_PER_SURFACE {
            return Err(SaveError::Invalid(FILE.into()));
        }
        let mut e = Entry {
            surface: surface.clone(),
            reading: reading.clone(),
            how,
            songs: 0,
            recent: Vec::new(),
            last: stamp.clone(),
        };
        touch(&mut e, song, &stamp);
        t.entries.push(e);
        Ok(None)
    })
}

/// 用了一次：更新「最後一次」，新的歌加計「用在幾首」。
fn touch(e: &mut Entry, song: Option<&str>, stamp: &str) {
    e.last = stamp.to_string();
    if let Some(s) = song.filter(|s| !s.is_empty() && s.len() <= 128)
        && !e.recent.iter().any(|r| r == s)
    {
        e.songs = e.songs.saturating_add(1);
        e.recent.insert(0, s.to_string());
        e.recent.truncate(RECENT_SONGS);
    }
}

/// 復原：把 (`surface`, `reading`) 放回套用前的值（`before` 是 [`learn`] 回傳的；None＝原本沒有、刪掉）。
pub fn restore(
    dir: &ConfigDir,
    surface: &str,
    reading: &str,
    before: Option<Entry>,
) -> Result<(), SaveError> {
    let surface = norm(surface);
    let reading = norm(reading);
    update(dir, |t| {
        let at = t.find(&surface, &reading);
        match (at, before) {
            (Some(i), Some(b)) => t.entries[i] = b,
            (Some(i), None) => {
                t.entries.remove(i);
            }
            (None, Some(b)) => t.entries.push(b),
            (None, None) => {}
        }
        Ok(())
    })
}

/// 在管理對話框裡新增一個讀音（怎麼來的＝你加的）。已經有同一組時不變、回 false。
pub fn add(
    dir: &ConfigDir,
    surface: &str,
    reading: &str,
    now: SystemTime,
) -> Result<bool, SaveError> {
    let surface = check_surface(surface).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let reading = check_reading(&surface, reading).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let stamp = rfc3339(now);
    update(dir, |t| {
        if t.find(&surface, &reading).is_some() {
            return Ok(false);
        }
        if t.entries.len() >= MAX_ENTRIES || t.lookup(&surface).len() >= MAX_PER_SURFACE {
            return Err(SaveError::Invalid(FILE.into()));
        }
        t.entries.push(Entry {
            surface,
            reading,
            how: How::Added,
            songs: 0,
            recent: Vec::new(),
            last: stamp,
        });
        Ok(true)
    })
}

/// 在管理對話框裡改一個讀音：怎麼來的、用在幾首、最後一次照舊。新的讀音和同寫法的另一筆相同時，兩筆併成一筆（留原本這筆的紀錄）。
/// 原本那一筆不見了＝回 false（別的視窗剛刪掉）。
pub fn replace(dir: &ConfigDir, surface: &str, old: &str, new: &str) -> Result<bool, SaveError> {
    let surface = check_surface(surface).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let new = check_reading(&surface, new).map_err(|_| SaveError::Invalid(FILE.into()))?;
    let old = norm(old);
    update(dir, |t| {
        let Some(i) = t.find(&surface, &old) else {
            return Ok(false);
        };
        if let Some(j) = t.find(&surface, &new)
            && j != i
        {
            t.entries.remove(j);
        }
        let i = t.find(&surface, &old).unwrap_or(i);
        t.entries[i].reading = new;
        Ok(true)
    })
}

/// 刪一個讀音（管理對話框；沒有也算成功）。
pub fn remove(dir: &ConfigDir, surface: &str, reading: &str) -> Result<(), SaveError> {
    let surface = norm(surface);
    let reading = norm(reading);
    update(dir, |t| {
        t.entries
            .retain(|e| !(e.surface == surface && e.reading == reading));
        Ok(())
    })
}

/// 清除整份；壞檔先改名保留，回傳改名後的名稱。
pub fn clear(dir: &ConfigDir, now: SystemTime) -> Result<Option<String>, SaveError> {
    let _lock = dir
        .lock(&lock_name(FILE), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let t = load(dir);
    if t.newer {
        return Err(SaveError::Newer);
    }
    let kept = if t.corrupt {
        Some(keep_broken(dir, FILE, now)?)
    } else {
        None
    };
    write_json(dir, FILE, &doc(&[]), MAX_FILE)?;
    Ok(kept)
}

/// 併進另一份讀音表（還原備份；backup-format §6）：同一組留用在較多首的，最後一次取較新的。滿了就不再加。
/// 回傳加了、改了幾個。
pub fn merge(dir: &ConfigDir, incoming: &Table) -> Result<usize, SaveError> {
    update(dir, |t| {
        let mut n = 0;
        for e in &incoming.entries {
            match t.find(&e.surface, &e.reading) {
                Some(i) => {
                    let old = t.entries[i].clone();
                    let mut new = if e.songs > old.songs {
                        e.clone()
                    } else {
                        old.clone()
                    };
                    new.last = old.last.clone().max(e.last.clone());
                    n += usize::from(new != old);
                    t.entries[i] = new;
                }
                None if t.entries.len() < MAX_ENTRIES
                    && t.lookup(&e.surface).len() < MAX_PER_SURFACE =>
                {
                    t.entries.push(e.clone());
                    n += 1;
                }
                None => {}
            }
        }
        Ok(n)
    })
}

// ───────────────────────── 匯入、匯出（PV-464）

/// 匯出：UTF-8 的 TSV，一行「寫法<Tab>讀音」，照寫法排序。
#[must_use]
pub fn export_tsv(t: &Table) -> String {
    let mut v: Vec<&Entry> = t.entries.iter().collect();
    v.sort_by(|a, b| (&a.surface, &a.reading).cmp(&(&b.surface, &b.reading)));
    v.iter()
        .map(|e| format!("{}\t{}\n", e.surface, e.reading))
        .collect()
}

/// 匯入的檔讀出來的結果：合格的列，與不合的行號（從 1 起）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub rows: Vec<(String, String)>,
    pub bad_lines: Vec<usize>,
}

/// 解析匯入的 TSV（開頭的 BOM、空行、`#` 開頭的註解略過）。最多看 [`MAX_ENTRIES`] × 2 行。
#[must_use]
pub fn parse_tsv(text: &str) -> Parsed {
    let mut p = Parsed::default();
    for (i, line) in text
        .trim_start_matches('\u{feff}')
        .lines()
        .enumerate()
        .take(MAX_ENTRIES * 2)
    {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let ok = line.split_once('\t').and_then(|(s, r)| {
            let s = check_surface(s.trim()).ok()?;
            let r = check_reading(&s, r.trim()).ok()?;
            Some((s, r))
        });
        match ok {
            Some(row) => p.rows.push(row),
            None => p.bad_lines.push(i + 1),
        }
    }
    p
}

/// 匯入的預覽與結果：新增、已有、因為滿了略過的列數。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCount {
    pub added: usize,
    pub existing: usize,
    pub full: usize,
}

fn plan(t: &mut Table, rows: &[(String, String)], stamp: &str) -> ImportCount {
    let mut c = ImportCount::default();
    for (s, r) in rows {
        if t.find(s, r).is_some() {
            c.existing += 1;
        } else if t.entries.len() >= MAX_ENTRIES || t.lookup(s).len() >= MAX_PER_SURFACE {
            c.full += 1;
        } else {
            t.entries.push(Entry {
                surface: s.clone(),
                reading: r.clone(),
                how: How::Imported,
                songs: 0,
                recent: Vec::new(),
                last: stamp.to_string(),
            });
            c.added += 1;
        }
    }
    c
}

/// 先算不寫（匯入前的預覽）。
#[must_use]
pub fn preview_import(t: &Table, rows: &[(String, String)]) -> ImportCount {
    let mut copy = t.clone();
    plan(&mut copy, rows, "")
}

/// 匯入（已有的寫法加成另一個讀音，同讀音不重複；滿了只加到上限）。
pub fn import(
    dir: &ConfigDir,
    rows: &[(String, String)],
    now: SystemTime,
) -> Result<ImportCount, SaveError> {
    let stamp = rfc3339(now);
    update(dir, |t| Ok(plan(t, rows, &stamp)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_rules() {
        let s = check_surface("宇宙").unwrap_or_default();
        assert_eq!(check_reading(&s, "そら"), Ok("そら".into()));
        assert_eq!(check_reading(&s, "ソラ"), Ok("ソラ".into()));
        assert_eq!(check_reading(&s, ""), Err(Refusal::Empty));
        assert_eq!(check_reading(&s, "sora"), Err(Refusal::NotKana));
        assert_eq!(check_reading(&s, "そ ら"), Err(Refusal::NotKana));
        assert_eq!(check_reading(&s, &"あ".repeat(13)), Err(Refusal::TooLong));
        assert_eq!(check_surface("あいう"), Err(Refusal::BadSurface));
        assert_eq!(check_surface("宇 宙"), Err(Refusal::BadSurface));
    }

    #[test]
    fn tsv_round_trip_and_bad_lines() {
        let p = parse_tsv("\u{feff}# 註解\n宇宙\tそら\n\n壞行\n運命\tさだめ\r\n海\tumi\n");
        assert_eq!(
            p.rows,
            vec![
                ("宇宙".into(), "そら".into()),
                ("運命".into(), "さだめ".into())
            ]
        );
        assert_eq!(p.bad_lines, vec![4, 6]);
        let mut t = Table::default();
        let c = preview_import(&t, &p.rows);
        assert_eq!(
            c,
            ImportCount {
                added: 2,
                existing: 0,
                full: 0
            }
        );
        plan(&mut t, &p.rows, "x");
        assert_eq!(export_tsv(&t), "宇宙\tそら\n運命\tさだめ\n");
        let c = preview_import(
            &t,
            &[
                ("宇宙".into(), "そら".into()),
                ("宇宙".into(), "うちゅう".into()),
            ],
        );
        assert_eq!(
            c,
            ImportCount {
                added: 1,
                existing: 1,
                full: 0
            }
        );
    }
}
