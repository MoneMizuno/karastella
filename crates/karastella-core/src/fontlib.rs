//! 字型資料夾的掃描（docs/design/font-library.md §1～§3）。
//!
//! 掃過的字型記著，檔案沒變就不再讀（[`crate::facts`]）：一套字型包一百多 MB，每次開程式都整個讀一遍太久。
//!
//! 唯讀：每個資料夾只看最上層、不遞迴、不跟連結；讀檔一律經沙箱的 [`crate::sandbox::read_any`]。每個字型僅讀取表格目錄、
//! `name`、`OS/2`、`fvar`、`cmap`（`read-fonts` 解析，純 Rust）；字型合集（ttc／otc）逐個字面讀。
//! 壞檔不會讓掃描失敗：那個檔標「無法讀取」並略過（防禦性處理；模糊測試目標 `font_scan`）。
//!
//! 上限（§2）：一個檔 ≤ [`MAX_FILE_BYTES`]、一個資料夾最多 [`MAX_FILES_PER_DIR`] 個字型檔、全部合計 ≤ [`MAX_TOTAL_BYTES`]；
//! 超過的標 `over_limit`（不讀）。

use std::path::{Path, PathBuf};

use serde::Serialize;

/// 一個字型檔最大 64 MiB（§2；和 Android 現行的值一樣）。
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// 一個資料夾最多幾個字型檔（§2）。
pub const MAX_FILES_PER_DIR: usize = 300;
/// 全部來源合計最多幾個位元組（§2）。
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 一個字型合集最多讀幾個字面（正常的合集十幾個）。
const MAX_FACES: u32 = 64;
/// 一個字型最多幾張表（正常的二、三十張；和樣式包的檢查一樣）。
const MAX_TABLES: usize = 256;
/// 字型家族名稱最多幾個字元（畫面用；清掉控制字元與雙向控制字元）。
const MAX_NAME_CHARS: usize = 200;

/// 認得的副檔名（小寫比對）。
const EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
/// 看起來是字型、但不支援的副檔名：列「不支援的格式」；其他檔（授權、說明…）不列（PV-184）。
const FONT_LIKE: [&str; 13] = [
    "woff", "woff2", "eot", "fon", "fnt", "bdf", "pcf", "pfa", "pfb", "dfont", "otb", "pfm", "afm",
];

/// 一個字面。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Face {
    /// 字型家族名稱（排版用的家族名 16，沒有才用 1；平台 3 英文優先）——Qt、Slint 註冊時用的那個
    pub family: String,
    /// 用它自己的語言寫的家族名稱（繁中、日、韓、簡中、港的名稱記錄；沒有是 `None`），清單照它自己的字形顯示
    pub local: Option<String>,
    /// 各語言的家族名稱（`zh-Hant`、`zh-HK`、`ja`、`ko`、`zh-Hans`、`en`；名稱表有的才有），介面照目前語言挑（PV-187）
    pub names: std::collections::BTreeMap<&'static str, String>,
    /// 字重（`OS/2` 的 usWeightClass）；可變字型是 `wght` 軸的（最小, 最大）
    pub weight: (u16, u16),
    pub italic: bool,
    /// 涵蓋的文字系統（照字元表查代表字；`ja` あア、`zh-Hant` 這體、`zh-Hans` 这体、`ko` 한、`latin` A）
    pub scripts: Vec<&'static str>,
}

/// 一個檔的狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Ok,
    /// 讀不到、或不是合格的字型（標「無法讀取」）
    Unreadable,
    /// 超過一個檔的上限
    TooLarge,
    /// 不支援的格式（副檔名不是 ttf、otf、ttc、otc）
    Unsupported,
    /// 超過一個資料夾的個數或全部合計的上限（沒有讀）
    OverLimit,
}

/// 一個檔。
#[derive(Clone, Debug, Serialize)]
pub struct FontFile {
    pub path: PathBuf,
    pub size: u64,
    /// 修改時間（Unix 秒；拿不到是 `None`）——給快取比對
    pub mtime: Option<i64>,
    pub status: FileStatus,
    pub faces: Vec<Face>,
}

/// 一個資料夾。
#[derive(Clone, Debug, Serialize)]
pub struct FontDir {
    /// 來源（呼叫端給的：`user`、`extra`、`program`…，照原樣帶回）
    pub source: String,
    pub path: PathBuf,
    /// `ok`／`missing`（找不到、不是資料夾、是連結）
    pub status: &'static str,
    pub files: Vec<FontFile>,
}

/// 掃描幾個資料夾（照給的順序；全部合計的上限照這個順序算）。
#[must_use]
pub fn scan(dirs: &[(String, PathBuf)]) -> Vec<FontDir> {
    let mut total: u64 = 0;
    dirs.iter()
        .map(|(source, path)| scan_dir(source, path, &mut total))
        .collect()
}

fn scan_dir(source: &str, path: &Path, total: &mut u64) -> FontDir {
    let missing = || FontDir {
        source: source.to_owned(),
        path: path.to_path_buf(),
        status: "missing",
        files: Vec::new(),
    };
    if crate::sandbox::is_link_any(path) || !path.is_dir() {
        return missing();
    }
    let Ok(rd) = std::fs::read_dir(path) else {
        return missing();
    };
    // 只看最上層的一般檔（連結、資料夾不看）；照檔名排序，結果穩定
    let mut entries: Vec<(PathBuf, std::fs::Metadata)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let m = std::fs::symlink_metadata(e.path()).ok()?;
            m.is_file().then(|| (e.path(), m))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut fonts = 0usize;
    let mut files = Vec::new();
    // 要讀的（在 `files` 的位置, 路徑）
    let mut wanted: Vec<(usize, PathBuf)> = Vec::new();
    for (p, m) in entries {
        let size = m.len();
        let mtime = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let mut f = FontFile {
            path: p.clone(),
            size,
            mtime,
            status: FileStatus::Ok,
            faces: Vec::new(),
        };
        if !EXTENSIONS.contains(&ext.as_str()) {
            if !FONT_LIKE.contains(&ext.as_str()) {
                continue;
            }
            f.status = FileStatus::Unsupported;
        } else if size > MAX_FILE_BYTES {
            f.status = FileStatus::TooLarge;
        } else if fonts >= MAX_FILES_PER_DIR || total.saturating_add(size) > MAX_TOTAL_BYTES {
            f.status = FileStatus::OverLimit;
        } else {
            fonts += 1;
            *total = total.saturating_add(size);
            wanted.push((files.len(), p));
        }
        files.push(f);
    }
    let read = std::sync::Mutex::new(Vec::new());
    crate::scan::each_in(READERS, &wanted, &|| false, &|(at, p)| {
        let got = faces_of(p);
        read.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((*at, got));
    });
    for (at, got) in read
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        match got {
            Ok(v) => files[at].faces = v,
            Err(s) => files[at].status = s,
        }
    }
    FontDir {
        source: source.to_owned(),
        path: path.to_path_buf(),
        status: "ok",
        files,
    }
}

/// 同時讀幾個字型檔（一個最大 64 MiB，整個讀進記憶體）。
const READERS: usize = if cfg!(target_os = "android") { 2 } else { 4 };

/// 一個檔的字面；沒變過的用記得的，不重讀。
fn faces_of(p: &Path) -> Result<Vec<Face>, FileStatus> {
    let read = || match crate::sandbox::read_any(p, MAX_FILE_BYTES) {
        Ok(bytes) => match faces(&bytes) {
            Ok(v) => serde_json::to_string(&v).unwrap_or_default(),
            Err(_) => String::new(),
        },
        Err(crate::sandbox::ReadFailure::TooLarge { .. }) => "large".to_string(),
        Err(_) => String::new(),
    };
    let kept = crate::facts::shared().get_or("font-faces-1", p, read);
    if kept == "large" {
        return Err(FileStatus::TooLarge);
    }
    serde_json::from_str::<serde_json::Value>(&kept)
        .ok()
        .and_then(|v| v.as_array()?.iter().map(face_from).collect())
        .ok_or(FileStatus::Unreadable)
}

/// [`Face`] 寫成 JSON 再讀回來（語言與文字系統的代號只認固定的幾個）。
fn face_from(v: &serde_json::Value) -> Option<Face> {
    fn known(s: &str) -> Option<&'static str> {
        const ALL: [&str; 7] = ["zh-Hant", "zh-HK", "zh-Hans", "ja", "ko", "en", "latin"];
        ALL.into_iter().find(|x| *x == s)
    }
    let text = |k: &str| v.get(k)?.as_str().map(str::to_string);
    let weight = v.get("weight")?.as_array()?;
    let at = |i: usize| u16::try_from(weight.get(i)?.as_u64()?).ok();
    Some(Face {
        family: text("family")?,
        local: text("local"),
        names: v
            .get("names")?
            .as_object()?
            .iter()
            .map(|(k, n)| Some((known(k)?, n.as_str()?.to_string())))
            .collect::<Option<_>>()?,
        weight: (at(0)?, at(1)?),
        italic: v.get("italic")?.as_bool()?,
        scripts: v
            .get("scripts")?
            .as_array()?
            .iter()
            .map(|s| known(s.as_str()?))
            .collect::<Option<_>>()?,
    })
}

/// 系統字型宣稱涵蓋的文字系統（`OS/2` 的 ulCodePageRange1；代號同 [`Face::scripts`]）。
/// 系統常有幾百個字型、一個可能上百 MB，所以只讀表格目錄與 `OS/2` 那一小段，不讀整個檔；讀不出來回空的。
#[must_use]
pub fn declared_scripts(path: &Path, index: u32) -> Vec<&'static str> {
    use std::io::{Read, Seek, SeekFrom};
    fn at(f: &mut (impl Read + Seek), off: u64, len: usize) -> Option<Vec<u8>> {
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut b = vec![0u8; len];
        f.read_exact(&mut b).ok()?;
        Some(b)
    }
    fn u32_at(b: &[u8], i: usize) -> Option<u32> {
        Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
    }
    let read = || -> Option<u32> {
        let mut f = crate::sandbox::open_read_any(path).ok()?;
        let head = at(&mut f, 0, 12)?;
        let base = if head.starts_with(b"ttcf") {
            if index >= u32_at(&head, 8)? {
                return None;
            }
            u64::from(u32_at(&at(&mut f, 12 + 4 * u64::from(index), 4)?, 0)?)
        } else {
            0
        };
        let dir = at(&mut f, base, 12)?;
        let n = usize::from(u16::from_be_bytes([dir[4], dir[5]]));
        if n == 0 || n > MAX_TABLES {
            return None;
        }
        let records = at(&mut f, base + 12, n * 16)?;
        let rec = records
            .as_chunks::<16>()
            .0
            .iter()
            .find(|r| r.starts_with(b"OS/2"))?;
        // 版本 0 的表沒有這一欄（表比較短）
        if u32_at(rec, 12)? < 82 {
            return None;
        }
        u32_at(&at(&mut f, u64::from(u32_at(rec, 8)?) + 78, 4)?, 0)
    };
    let bits = read().unwrap_or(0);
    [
        ("ja", 1 << 17),
        ("zh-Hant", 1 << 20),
        ("zh-Hans", 1 << 18),
        ("ko", (1 << 19) | (1 << 21)),
        ("latin", 1),
    ]
    .into_iter()
    .filter(|(_, mask)| bits & mask != 0)
    .map(|(code, _)| code)
    .collect()
}

/// 一個字型檔（單一字型或字型合集）裡的字面；不是合格的字型回錯誤（說明是英文，只寫進記錄）。
pub fn faces(bytes: &[u8]) -> Result<Vec<Face>, String> {
    use read_fonts::FileRef;
    let file = FileRef::new(bytes).map_err(|e| format!("not a font ({e})"))?;
    let mut out = Vec::new();
    match file {
        FileRef::Font(font) => out.push(face(bytes, &font)?),
        FileRef::Collection(c) => {
            if c.is_empty() || c.len() > MAX_FACES {
                return Err("bad collection size".into());
            }
            for i in 0..c.len() {
                let font = c.get(i).map_err(|e| format!("bad face {i} ({e})"))?;
                out.push(face(bytes, &font)?);
            }
        }
    }
    Ok(out)
}

fn face(bytes: &[u8], font: &read_fonts::FontRef<'_>) -> Result<Face, String> {
    use read_fonts::TableProvider;
    let records = font.table_directory().table_records();
    if records.is_empty() || records.len() > MAX_TABLES {
        return Err("bad table count".into());
    }
    for rec in records {
        let off = usize::try_from(rec.offset()).unwrap_or(usize::MAX);
        let len = usize::try_from(rec.length()).unwrap_or(usize::MAX);
        if off.checked_add(len).is_none_or(|e| e > bytes.len()) {
            return Err("a table is outside the file".into());
        }
    }
    let name = font.name().map_err(|_| "no name table")?;
    let family = clean(&name_of(&name, &[]).ok_or("no family name")?);
    if family.is_empty() {
        return Err("empty family name".into());
    }
    // 自己語言的名稱：繁中（台灣）、日、韓、簡中、繁中（香港）
    let local = name_of(&name, &[0x0404, 0x0411, 0x0412, 0x0804, 0x0C04])
        .map(|s| clean(&s))
        .filter(|s| !s.is_empty() && *s != family);
    let names = [
        ("zh-Hant", 0x0404u16),
        ("zh-HK", 0x0C04),
        ("ja", 0x0411),
        ("ko", 0x0412),
        ("zh-Hans", 0x0804),
        ("en", 0x0409),
    ]
    .into_iter()
    .filter_map(|(code, lang)| {
        let n = clean(&name_of(&name, &[lang])?);
        (!n.is_empty()).then_some((code, n))
    })
    .collect();
    let os2 = font.os2().ok();
    let w = os2
        .as_ref()
        .map_or(400, |o| o.us_weight_class().clamp(1, 1000));
    let mut weight = (w, w);
    if let Ok(fvar) = font.fvar()
        && let Ok(axes) = fvar.axes()
        && let Some(a) = axes
            .iter()
            .find(|a| a.axis_tag() == read_fonts::types::Tag::new(b"wght"))
    {
        let lo = a.min_value().to_f64().clamp(1.0, 1000.0) as u16;
        let hi = a.max_value().to_f64().clamp(1.0, 1000.0) as u16;
        weight = (lo.min(hi), lo.max(hi));
    }
    let italic = os2
        .as_ref()
        .is_some_and(|o| o.fs_selection().bits() & 1 != 0)
        || font.head().is_ok_and(|h| h.mac_style().bits() & 2 != 0);
    let cmap = font.cmap().map_err(|_| "bad cmap table")?;
    let has = |s: &str| {
        s.chars()
            .all(|c| cmap.map_codepoint(c).is_some_and(|g| g.to_u32() != 0))
    };
    let scripts = [
        ("ja", "あア"),
        ("zh-Hant", "這體"),
        ("zh-Hans", "这体"),
        ("ko", "한"),
        ("latin", "A"),
    ]
    .into_iter()
    .filter(|(_, sample)| has(sample))
    .map(|(code, _)| code)
    .collect();
    Ok(Face {
        family,
        local,
        names,
        weight,
        italic,
        scripts,
    })
}

/// `name` 表的家族名（排版用的 16 優先、沒有才用 1；只看 Unicode 編碼的記錄）。
/// `langs` 空的＝平台 3 英文優先、其次平台 3 其他語言、再其次平台 0；不空＝只找平台 3 的這幾種語言（照給的順序）。
fn name_of(name: &read_fonts::tables::name::Name<'_>, langs: &[u16]) -> Option<String> {
    let mut best: [Option<(usize, String)>; 2] = [None, None];
    for rec in name.name_record() {
        let slot = match rec.name_id().to_u16() {
            16 => 0,
            1 => 1,
            _ => continue,
        };
        let (platform, encoding, lang) = (rec.platform_id(), rec.encoding_id(), rec.language_id());
        if !(platform == 0 || (platform == 3 && matches!(encoding, 1 | 10))) {
            continue;
        }
        let rank = if langs.is_empty() {
            match (platform, lang) {
                (3, 0x409) => 3,
                (3, _) => 2,
                _ => 1,
            }
        } else if platform == 3 {
            match langs.iter().position(|l| *l == lang) {
                Some(i) => langs.len() - i,
                None => continue,
            }
        } else {
            continue;
        };
        let Ok(text) = rec.string(name.string_data()) else {
            continue;
        };
        let text: String = text.chars().collect();
        if best[slot].as_ref().is_none_or(|(r, _)| rank > *r) {
            best[slot] = Some((rank, text));
        }
    }
    let [typographic, family] = best;
    typographic.or(family).map(|(_, s)| s)
}

/// 清掉控制字元與雙向控制字元、限制長度、去頭尾空白。
fn clean(raw: &str) -> String {
    raw.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// 讀一個字型檔給介面註冊（Qt 的 `addApplicationFontFromData`）：經沙箱、≤ [`MAX_FILE_BYTES`]，而且要是合格的字型。
pub fn font_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = crate::sandbox::read_any(path, MAX_FILE_BYTES).map_err(|e| format!("{e:?}"))?;
    faces(&bytes)?;
    Ok(bytes)
}

/// 「加入字型…」放進使用者字型資料夾時的檔名：原檔名（去掉資料夾），已經有同名的就加「 (2)」「 (3)」…（`exists` 查設定資料夾的
/// `fonts/` 裡有沒有）。副檔名不是字型時是 `None`。
#[must_use]
pub fn add_name(src: &Path, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let stem = src.file_stem()?.to_string_lossy().into_owned();
    let ext = src.extension()?.to_string_lossy().to_ascii_lowercase();
    if !EXTENSIONS.contains(&ext.as_str()) || stem.trim().is_empty() {
        return None;
    }
    let first = format!("{stem}.{ext}");
    if !exists(&first) {
        return Some(first);
    }
    (2..=MAX_FILES_PER_DIR + 1)
        .map(|n| format!("{stem} ({n}).{ext}"))
        .find(|n| !exists(n))
}

/// 設定資料夾的 `fonts/` 裡有幾個字型檔（加入前檢查 [`MAX_FILES_PER_DIR`]）。
#[must_use]
pub fn count_fonts(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |rd| {
        rd.filter_map(Result::ok)
            .filter(|e| {
                e.path().extension().is_some_and(|x| {
                    EXTENSIONS.contains(&x.to_string_lossy().to_ascii_lowercase().as_str())
                })
            })
            .count()
    })
}

/// 「加入字型…」被拒或寫不進去。
#[derive(Debug)]
pub enum AddError {
    /// `font.rejected` 的原因：`bad_font`、`unsupported`、`too_large`、`too_many`（diagnostics §5.11）
    Rejected(&'static str),
    /// 讀不到原檔
    Read(crate::sandbox::ReadFailure),
    /// 寫不進設定資料夾（沙箱的 IoError）
    Io(crate::sandbox::IoError),
}

/// 設定資料夾裡的使用者字型資料夾（font-library §1：`fonts/`，一律小寫）。
#[must_use]
pub fn user_dir(cfg: &crate::sandbox::ConfigDir) -> PathBuf {
    cfg.path().join("fonts")
}

/// 「加入字型…」（font-library §3，FL-3）：讀原檔（經沙箱、≤ 64 MiB）、確認是合格的字型、複製進使用者字型資料夾
/// （設定資料夾的 `fonts/`，經設定資料夾的寫入能力原子寫入；同名不覆蓋，改成「名字 (2).ttf」）。回新的檔名。
pub fn add_font(cfg: &crate::sandbox::ConfigDir, src: &Path) -> Result<String, AddError> {
    let dir = user_dir(cfg);
    let ext_ok = src
        .extension()
        .is_some_and(|e| EXTENSIONS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()));
    if !ext_ok {
        return Err(AddError::Rejected("unsupported"));
    }
    if count_fonts(&dir) >= MAX_FILES_PER_DIR {
        return Err(AddError::Rejected("too_many"));
    }
    let bytes = match crate::sandbox::read_any(src, MAX_FILE_BYTES) {
        Ok(b) => b,
        Err(crate::sandbox::ReadFailure::TooLarge { .. }) => {
            return Err(AddError::Rejected("too_large"));
        }
        Err(e) => return Err(AddError::Read(e)),
    };
    if faces(&bytes).is_err() {
        return Err(AddError::Rejected("bad_font"));
    }
    let exists = |n: &str| std::fs::symlink_metadata(dir.join(n)).is_ok();
    let name = add_name(src, &exists).ok_or(AddError::Rejected("too_many"))?;
    cfg.write_atomic(&format!("fonts/{name}"), &bytes)
        .map_err(AddError::Io)?;
    Ok(name)
}

#[cfg(test)]
// 測試要在 target/ 底下放字型檔（不經沙箱；只在測試）
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn a_single_font_has_its_name_and_scripts() {
        let bytes = crate::skin::tests::test_font("My Font", &[]);
        let v = faces(&bytes).expect("合格");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].family, "My Font");
        assert_eq!(v[0].local, None);
        assert_eq!(v[0].weight, (400, 400), "沒有 OS/2 當 400");
        assert!(!v[0].italic);
    }

    #[test]
    fn a_remembered_face_is_the_same_as_the_one_read() {
        let mut f = faces(&crate::skin::tests::test_font("My Font", &[])).expect("合格");
        f.push(Face {
            family: "多語".into(),
            local: Some("多語".into()),
            names: ["zh-Hant", "zh-HK", "ja", "ko", "zh-Hans", "en"]
                .into_iter()
                .map(|k| (k, format!("名稱 {k}")))
                .collect(),
            weight: (200, 900),
            italic: true,
            scripts: vec!["ja", "zh-Hant", "zh-Hans", "ko", "latin"],
        });
        let back: Vec<Face> = serde_json::to_value(&f)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| face_from(v).expect("讀得回來"))
            .collect();
        assert_eq!(back, f);
        // 不認得的代號：整份不用、重讀
        let mut v = serde_json::to_value(&f[1]).unwrap();
        v["scripts"] = serde_json::json!(["ja", "?"]);
        assert_eq!(face_from(&v), None);
    }

    /// 只有一張 `OS/2` 的假字型（`declared_scripts` 只看表格目錄與這張表）。
    fn os2_only(bits: u32) -> Vec<u8> {
        let mut b = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        b.extend(b"OS/2");
        b.extend([0; 4]);
        b.extend(28u32.to_be_bytes());
        b.extend(96u32.to_be_bytes());
        b.extend([0; 78]);
        b.extend(bits.to_be_bytes());
        b.extend([0; 14]);
        b
    }

    /// 測試用的資料夾：只寫 target/。
    fn tmp(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("{name}-{}", std::process::id()))
    }

    #[test]
    fn declared_scripts_reads_only_the_code_page_bits() {
        let dir = tmp("os2");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.ttf");
        std::fs::write(&p, os2_only((1 << 17) | 1)).unwrap();
        assert_eq!(declared_scripts(&p, 0), ["ja", "latin"]);
        // 合集：照索引找那一個字面
        let mut ttc = b"ttcf\0\x01\0\0".to_vec();
        ttc.extend(1u32.to_be_bytes());
        ttc.extend(16u32.to_be_bytes());
        let mut one = os2_only((1 << 20) | (1 << 18));
        one[20..24].copy_from_slice(&44u32.to_be_bytes());
        ttc.extend(one);
        std::fs::write(&p, &ttc).unwrap();
        assert_eq!(declared_scripts(&p, 0), ["zh-Hant", "zh-Hans"]);
        assert!(declared_scripts(&p, 1).is_empty());
        // 壞檔、截斷、不存在：空的，不當掉
        for bad in [&b""[..], b"OTTO", &os2_only(1)[..60]] {
            std::fs::write(&p, bad).unwrap();
            assert!(declared_scripts(&p, 0).is_empty());
        }
        std::fs::remove_file(&p).unwrap();
        assert!(declared_scripts(&p, 0).is_empty());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn junk_is_unreadable_not_a_panic() {
        assert!(faces(b"").is_err());
        assert!(faces(b"not a font at all").is_err());
        let mut bytes = crate::skin::tests::test_font("X", &[]);
        bytes.truncate(40);
        assert!(faces(&bytes).is_err());
    }

    #[test]
    fn scan_marks_each_file() {
        let dir = tmp("fontlib");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.ttf"),
            crate::skin::tests::test_font("Alpha", &[]),
        )
        .unwrap();
        std::fs::write(dir.join("b.TTF"), b"broken").unwrap();
        std::fs::write(dir.join("c.woff2"), b"x").unwrap();
        std::fs::write(dir.join("OFL.txt"), b"license").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(
            dir.join("sub").join("d.ttf"),
            crate::skin::tests::test_font("Deep", &[]),
        )
        .unwrap();
        let out = scan(&[
            ("user".into(), dir.clone()),
            ("extra".into(), dir.join("nope")),
        ]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out[0].status, "ok");
        assert_eq!(out[1].status, "missing");
        let st: Vec<(String, FileStatus)> = out[0]
            .files
            .iter()
            .map(|f| {
                (
                    f.path.file_name().unwrap().to_string_lossy().into_owned(),
                    f.status,
                )
            })
            .collect();
        assert_eq!(
            st,
            [
                ("a.ttf".into(), FileStatus::Ok),
                ("b.TTF".into(), FileStatus::Unreadable),
                ("c.woff2".into(), FileStatus::Unsupported),
            ],
            "不遞迴：sub/d.ttf 不在裡面；OFL.txt 不是字型、不列"
        );
        assert_eq!(out[0].files[0].faces[0].family, "Alpha");
        let json = serde_json::to_string(&out).unwrap();
        assert!(json.contains("\"status\":\"unreadable\""));
    }

    #[test]
    fn add_copies_into_the_user_folder() {
        let root = tmp("fontadd");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("Mine.ttf");
        std::fs::write(&src, crate::skin::tests::test_font("Mine", &[])).unwrap();
        std::fs::write(root.join("bad.ttf"), b"nope").unwrap();
        let cfg = crate::sandbox::ConfigDir::open(&root.join("config"), true).unwrap();
        assert_eq!(add_font(&cfg, &src).unwrap(), "Mine.ttf");
        assert_eq!(add_font(&cfg, &src).unwrap(), "Mine (2).ttf", "同名不覆蓋");
        assert!(matches!(
            add_font(&cfg, &root.join("bad.ttf")),
            Err(AddError::Rejected("bad_font"))
        ));
        assert!(matches!(
            add_font(&cfg, &root.join("x.woff2")),
            Err(AddError::Rejected("unsupported"))
        ));
        let out = scan(&[("user".into(), user_dir(&cfg))]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(out[0].files.len(), 2);
        assert!(out[0].files.iter().all(|f| f.status == FileStatus::Ok));
    }

    #[test]
    fn added_names_never_overwrite() {
        let taken = ["A.ttf", "A (2).ttf"];
        let exists = |n: &str| taken.contains(&n);
        assert_eq!(
            add_name(Path::new("C:/x/A.TTF"), &exists).as_deref(),
            Some("A (3).ttf")
        );
        assert_eq!(
            add_name(Path::new("B.otf"), &exists).as_deref(),
            Some("B.otf")
        );
        assert_eq!(add_name(Path::new("B.woff"), &exists), None);
    }
}
