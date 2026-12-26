//! 備份與還原（docs/spec/backup-format.md）：把 App 自己記的東西存成一個 `.ksbackup`，之後放回來。
//!
//! - [`collect`]：看有哪些東西可以備份（每一項幾個、多大）；[`write`]：寫成備份檔。
//! - [`open`]：核對一份備份檔；[`plan`]：會怎麼放回來（給人確認用，不寫檔）；[`restore`]：放回來。
//! - 做到一半失敗會退回；程式被關掉時，下次啟動呼叫 [`recover`]。[`undo`]：復原上次的還原。
//!
//! 讀的檔都當成外部資料：名稱照固定的清單對、邊解邊數、內容照平常讀那種檔的規則檢查。寫檔一律經過沙箱。

mod collect;
mod read;
mod restore;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::sandbox::{ConfigDir, IoError, ReadFailure, Sandbox};
use crate::settings::store::SaveError;

pub use collect::{Collected, Counted, Skipped, Written, collect, write};
pub use read::{ItemState, Limits, Opened, Problem, open};
pub use restore::{ItemPlan, Journal, Plan, Restored, journal, plan, recover, restore, undo};

/// 備份檔的副檔名。
pub const EXTENSION: &str = "ksbackup";
pub const FORMAT: &str = "karastella-backup";
pub const FORMAT_VERSION: i64 = 1;
/// 清單的檔名。
pub const MANIFEST: &str = "backup.json";

/// 系統授權的歌詞資料夾（Android）：授權不能帶走，網址又帶著儲存裝置的代號，備份裡只留名稱。
const TREE_KEY: &[&str] = &["overlay", "android_lyrics_tree"];
/// 照輸出裝置、手把記的延遲校正：兩台裝置的輸出名稱可能相同、延遲卻不同，換過去之後打點會整批偏掉。
const CALIBRATION: [&[&str]; 2] = [&["audio", "calibration"], &["tap", "gamepad_calibration"]];
/// 一律留這台的：系統授權的資料夾、音訊的輸出裝置，以及工作資料夾——還原的歌詞放在現在的工作資料夾，換掉設定的話
/// 畫面會改看別的地方，剛還原的（與原本就有的）看起來都不見了。格式外掛不在備份裡，找外掛的位置也不跟著換：
/// 不然備份檔就能讓程式載入別處的外掛。
const MINE: [&[&str]; 4] = [
    TREE_KEY,
    WORKDIR,
    &["audio", "output_device"],
    &["plugins", "search_paths"],
];
/// 寫著路徑的設定：不同的作業系統上沒有意義。
const PATHS: [&[&str]; 2] = [&["discovery", "lyric_folders"], &["fonts", "extra_dirs"]];
const WORKDIR: &[&str] = &["general", "workdir"];
/// 播放器的紀錄（清單位置、資訊欄位、加入的資料夾）。
const PLAYER_FILE: &str = "records/player.json";
const PLAYER_MAX: u64 = 1024 * 1024;
const UI_FILE: &str = "state/ui.json";
/// 介面狀態裡這一台自己的紀錄（上次備份、看過「開始使用」）：不算有內容，也不放進備份。
const UI_OWN: [&str; 2] = ["backup", "started"];
/// 使用者加入的字型在設定資料夾的哪裡。
const FONT_DIR: &str = "fonts";

/// 備份裡的一項。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    Settings,
    Lyrics,
    Unsaved,
    Records,
    Playlists,
    Readings,
    Skins,
    Fonts,
}

impl Item {
    /// 畫面上的順序。
    pub const ALL: [Item; 8] = [
        Item::Settings,
        Item::Lyrics,
        Item::Unsaved,
        Item::Records,
        Item::Playlists,
        Item::Readings,
        Item::Skins,
        Item::Fonts,
    ];

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Item::Settings => "settings",
            Item::Lyrics => "lyrics",
            Item::Unsaved => "unsaved",
            Item::Records => "records",
            Item::Playlists => "playlists",
            Item::Readings => "readings",
            Item::Skins => "skins",
            Item::Fonts => "fonts",
        }
    }

    #[must_use]
    pub fn parse(id: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.id() == id)
    }

    /// 建立備份時預設勾著嗎（字型大、又牽涉授權，預設不放）。
    #[must_use]
    pub fn default_on(self) -> bool {
        self != Item::Fonts
    }
}

/// 一個可以寫的資料夾：沙箱與裡面的相對路徑（空字串＝沙箱的最上層）。
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub sandbox: &'a Sandbox,
    pub dir: &'a str,
}

impl Place<'_> {
    fn rel(&self, name: &str) -> PathBuf {
        if self.dir.is_empty() {
            PathBuf::from(name)
        } else {
            PathBuf::from(self.dir).join(name)
        }
    }

    fn abs(&self) -> PathBuf {
        if self.dir.is_empty() {
            self.sandbox.workdir().to_path_buf()
        } else {
            self.sandbox.workdir().join(self.dir)
        }
    }
}

/// 各項放在哪裡；沒有給的那一項不備份、也不還原。
#[derive(Clone, Copy, Debug)]
pub struct Places<'a> {
    pub config: &'a ConfigDir,
    /// 存好的歌詞；它底下的 `autosave`、`logs`、`skins`、`playlists` 不算
    pub lyrics: Option<Place<'a>>,
    /// 編輯器的自動存檔（`<id>.kstproj`）
    pub studio: Option<Place<'a>>,
    /// 快速打點的自動存檔
    pub tap: Option<Place<'a>>,
    pub playlists: Option<Place<'a>>,
    /// 樣式包所在的工作資料夾（裡面的 `skins/`）
    pub skins: Option<&'a Sandbox>,
}

/// 是哪一種資料夾（紀錄裡用的名稱）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Lyrics,
    Studio,
    Tap,
    Playlists,
    Skins,
}

impl Root {
    const ALL: [Root; 5] = [
        Root::Lyrics,
        Root::Studio,
        Root::Tap,
        Root::Playlists,
        Root::Skins,
    ];

    fn id(self) -> &'static str {
        match self {
            Root::Lyrics => "lyrics",
            Root::Studio => "studio",
            Root::Tap => "tap",
            Root::Playlists => "playlists",
            Root::Skins => "skins",
        }
    }
}

impl<'a> Places<'a> {
    fn place(&self, root: Root) -> Option<Place<'a>> {
        match root {
            Root::Lyrics => self.lyrics,
            Root::Studio => self.studio,
            Root::Tap => self.tap,
            Root::Playlists => self.playlists,
            Root::Skins => self.skins.map(|sandbox| Place {
                sandbox,
                dir: "skins",
            }),
        }
    }
}

/// 建立備份的程式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub version: String,
    /// `android`｜`windows`｜`macos`｜`linux`
    pub platform: String,
    /// 裝置的型號（不是識別碼）；不知道時是空的。型號不同（或沒寫）時，延遲校正不跟著換
    pub device: String,
}

/// 安裝著的格式外掛：備份裡只列名稱。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginNote {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// 清單裡的一個檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    /// 備份檔裡的名稱（NFC、各系統都能用的字）
    pub name: String,
    /// 原本的檔名：有的系統不能用的字換過才有（只有最後一段）
    pub original: Option<String>,
    /// 解開後的大小
    pub bytes: u64,
    /// 小寫十六進位
    pub sha256: String,
}

/// 清單（`backup.json`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub created_at: String,
    pub app: AppInfo,
    pub items: BTreeMap<Item, Vec<FileInfo>>,
    /// 看不懂的項目（較新的版本寫的）
    pub unknown: Vec<String>,
    pub folders: Vec<String>,
    pub plugins: Vec<PluginNote>,
}

impl Manifest {
    /// 建立的日期（`YYYY-MM-DD`；同名的檔加在名稱後面）。
    #[must_use]
    pub fn date(&self) -> &str {
        self.created_at.get(..10).unwrap_or("backup")
    }
}

/// 做不下去的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 不是備份檔（不是 zip、沒有清單、清單看不懂）；英文說明給記錄檔
    NotBackup(String),
    /// 較新版本的程式做的
    Newer(i64),
    /// 超過上限（哪一種）
    TooLarge(&'static str),
    /// 取消了
    Canceled,
    /// 沒有選任何東西，或選的都沒有內容
    Nothing,
    /// 備份檔在讀的途中變了
    Changed(String),
    /// 還原的途中，要放的地方冒出了同名的檔（已經退回；不蓋掉它）
    Appeared(String),
    /// 還原做到一半失敗，而且退不回去：下次啟動會再試一次
    Stuck(String),
    Io(IoError),
    Save(SaveError),
}

impl From<IoError> for Error {
    fn from(e: IoError) -> Error {
        Error::Io(e)
    }
}

impl From<SaveError> for Error {
    fn from(e: SaveError) -> Error {
        Error::Save(e)
    }
}

impl From<ReadFailure> for Error {
    fn from(e: ReadFailure) -> Error {
        match e {
            ReadFailure::TooLarge { .. } => Error::TooLarge("file"),
            ReadFailure::Io(e) => Error::Io(e),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotBackup(why) => write!(f, "not a backup file: {why}"),
            Error::Newer(v) => write!(f, "made by a newer version (format {v})"),
            Error::TooLarge(what) => write!(f, "over the `{what}` limit"),
            Error::Canceled => write!(f, "canceled"),
            Error::Nothing => write!(f, "nothing to do"),
            Error::Changed(name) => write!(f, "the backup file changed while reading: {name}"),
            Error::Appeared(name) => write!(f, "a file appeared while restoring: {name}"),
            Error::Stuck(why) => write!(f, "could not be rolled back: {why}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Save(e) => write!(f, "{e:?}"),
        }
    }
}

impl std::error::Error for Error {}

/// 進度：做完多少、全部多少（位元組）；回 false＝取消。
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

/// 設定的一個鍵（兩層）現在的值；有的分區（例：`[overlay]`）是整張表存成一個值。
fn value_of(layer: &crate::settings::Layer, key: &[&str]) -> Option<crate::settings::Value> {
    use crate::settings::Value;
    if let Some(v) = layer.get(key) {
        return Some(v.clone());
    }
    match layer.get(&key[..1])? {
        Value::Table(t) => t.get(*key.get(1)?).cloned(),
        _ => None,
    }
}

/// 各系統都能用的檔名（一段；backup-format §3.1）：不能用的字換成長得像的全形字，控制字元換成 `_`。
fn safe_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out: String = name
        .nfc()
        .map(|c| match c {
            '?' => '？',
            ':' => '：',
            '*' => '＊',
            '"' => '＂',
            '<' => '＜',
            '>' => '＞',
            '|' => '｜',
            '\\' => '＼',
            '/' => '／',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    if crate::sandbox::check_new_name(&out).is_err() {
        // 像 8.3 短名的（主檔名有 `~` 加數字）
        out = out.replace('~', "～");
    }
    if out.ends_with('.') || out.ends_with(' ') || out.is_empty() {
        out.push('_');
    }
    let ok = |s: &str| s.len() <= 255 && crate::sandbox::check_name(s).is_ok();
    if out.len() <= 255 && !ok(&out) {
        // 剩下的只有系統的保留名稱
        out.insert(0, '_');
    }
    restore::shortened(&out, "")
}

/// 網路上（或裝置命名空間裡）的位置：`\\主機\共用`、`//主機/共用`、`\\?\…`、`\\.\…`、`\??\…`。備份檔可能是別人給的，
/// 光是問這種路徑在不在，Windows 就會連過去、還可能帶著登入資訊：備份裡寫的這種路徑一律不去問。
fn remote(path: &str) -> bool {
    let p = path.trim_start().replace('/', "\\");
    p.starts_with("\\\\") || p.starts_with("\\??\\")
}

/// 系統會特別處理的檔（捷徑、資料夾設定、執行檔與指令碼）：備份裡有也不放回來。
fn blocked(name: &str) -> bool {
    const NAMES: [&str; 3] = ["desktop.ini", "autorun.inf", "folder.htt"];
    const EXTS: &[&str] = &[
        "lnk",
        "url",
        "scf",
        "library-ms",
        "search-ms",
        "searchconnector-ms",
        "exe",
        "com",
        "scr",
        "pif",
        "bat",
        "cmd",
        "ps1",
        "psm1",
        "psd1",
        "ps1xml",
        "vb",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "wsc",
        "sct",
        "hta",
        "msi",
        "msp",
        "mst",
        "msc",
        "cpl",
        "dll",
        "ocx",
        "sys",
        "drv",
        "inf",
        "reg",
        "chm",
        "hlp",
        "jar",
        "gadget",
        "application",
        "appref-ms",
        "sh",
        "bash",
        "csh",
        "ksh",
        "zsh",
        "fish",
        "command",
        "tool",
        "workflow",
        "scpt",
        "desktop",
        "py",
        "pyw",
        "pyc",
        "pl",
        "rb",
        "php",
        "apk",
        "app",
        "elf",
        "wasm",
        "so",
        "dylib",
    ];
    let lower = name.to_lowercase();
    lower.split('/').any(|part| {
        // `名稱.{…}`：Windows 當作特殊資料夾
        NAMES.contains(&part) || (part.contains(".{") && part.ends_with('}'))
    }) || lower
        .rsplit_once('.')
        .is_some_and(|(_, e)| EXTS.contains(&e.trim_end()))
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// 系統授權的資料夾的名稱：網址最後一段去掉儲存裝置的代號（`content://…/tree/primary%3AMusic%2FLyrics` → `Lyrics`）。
/// 選的是整個儲存裝置時沒有名稱。
fn tree_name(uri: &str) -> Option<String> {
    let last = uri.trim_end_matches('/').rsplit('/').next()?;
    let mut bytes = Vec::with_capacity(last.len());
    let raw = last.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (raw[i], raw.get(i + 1), raw.get(i + 2)) {
            (b'%', Some(&a), Some(&b)) if hex(a).is_some() && hex(b).is_some() => {
                let v = hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0);
                bytes.push(u8::try_from(v).unwrap_or(b'?'));
                i += 3;
            }
            (c, ..) => {
                bytes.push(c);
                i += 1;
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let path = text.split_once(':').map_or(text.as_str(), |(_, p)| p);
    let name = path.trim_matches('/').rsplit('/').next().unwrap_or("");
    let clean: String = name.chars().filter(|c| !c.is_control()).take(128).collect();
    (!clean.is_empty()).then_some(clean)
}
