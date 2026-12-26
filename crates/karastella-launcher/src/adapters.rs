//! 播放器外掛的安裝輔助程式 `karastella-adapters.exe`。
//!
//! 安裝程式（Inno）在你勾了某個播放器時呼叫它；播放器在 Program Files、需要系統管理員時，**只有這個程式**以提升的
//! 權限再跑一次（安裝程式本身照舊只裝給目前使用者）。
//!
//! - `install <播放器> <播放器資料夾> <程式資料夾>`：把 `<程式資料夾>\adapters\` 裡的外掛複製到播放器的外掛資料夾，
//!   複製後核對雜湊，記進 `<程式資料夾>\installed-adapters.json`。
//! - `verify <播放器> <播放器資料夾> <程式資料夾>`：只檢查外掛是不是已經在、而且和這一版一樣（提升權限的那一次
//!   拿不到結束碼，安裝程式用它確認結果）。不寫任何檔。
//! - `uninstall <程式資料夾>`：照記錄刪掉自己裝的外掛；**只刪檔名對、雜湊是這一版外掛的檔**（被播放器或你換過的不刪），
//!   全部處理完才刪記錄。
//!
//! 防禦（以系統管理員執行時）：
//! - 只寫固定的相對路徑（每個播放器一個檔），而且那個資料夾裡要真的有那個播放器的執行檔。
//! - 發行建置把各外掛的 SHA-256 編進這個程式（`KARASTELLA_ADAPTER_SHA256`）：要複製的來源檔、要刪的檔，雜湊都要對得上；
//!   程式資料夾是你自己可寫的，記錄或來源被換掉時，提升權限的這一次不會把別的檔複製進 Program Files，也不會刪別的檔。
//! - 已經有同名的檔、又不是我們的（雜湊不是這一版、也不是記錄裡我們裝的那一份）：不覆寫，結束碼 6。
//! - 播放器正在執行：不動，結束碼 4（請你先關掉，不強制結束）。
//! - VLC：外掛複製或刪除之後執行 VLC 自帶的 `vlc-cache-gen.exe` 重建 `plugins\plugins.dat`；重建不了時結束碼 10
//!   （外掛已就位，VLC 要等快取更新才會載入它）。播放器資料夾是參數或記錄給的，可能指到一般使用者
//!   寫得到的地方，所以以系統管理員執行時只執行 Program Files 底下的那一份；其他位置不執行，當作重建不了。

// 這是安裝程式的一部分，不是 Studio、桌面歌詞的執行期：它的工作就是寫播放器的外掛資料夾（下面列的
// 固定路徑）與程式資料夾裡的記錄，產品的沙箱閘門（sandbox-paths）管不到、也不該管這裡。可寫的範圍照上面的防禦規則。
#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

/// 結束碼（安裝程式照這些顯示訊息）。
pub mod code {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const NOT_PLAYER: i32 = 3;
    pub const RUNNING: i32 = 4;
    pub const ACCESS_DENIED: i32 = 5;
    pub const CONFLICT: i32 = 6;
    pub const UNSUPPORTED: i32 = 7;
    pub const HASH_MISMATCH: i32 = 8;
    pub const NOT_INSTALLED: i32 = 9;
    /// 外掛裝好了，但播放器的外掛快取沒有更新（VLC 的 plugins.dat）：播放器還不會載入它
    pub const CACHE_STALE: i32 = 10;
}

/// 一個播放器的外掛放在哪裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player {
    pub id: &'static str,
    /// 播放器資料夾裡要有的執行檔（確認你指的真的是那個播放器）。
    pub exe: &'static str,
    /// 外掛在播放器資料夾裡的位置。
    pub dest: &'static [&'static str],
    /// 外掛在 `<程式資料夾>\adapters\` 裡的位置。
    pub src: &'static [&'static str],
}

pub const PLAYERS: [Player; 3] = [
    Player {
        id: "winamp",
        exe: "winamp.exe",
        dest: &["Plugins", "gen_karastella.dll"],
        src: &["winamp", "gen_karastella.dll"],
    },
    Player {
        id: "vlc",
        exe: "vlc.exe",
        dest: &["plugins", "control", "libkarastella_plugin.dll"],
        src: &["vlc", "libkarastella_plugin.dll"],
    },
    Player {
        id: "aimp",
        exe: "AIMP.exe",
        dest: &["Plugins", "aimp_karastella", "aimp_karastella.dll"],
        src: &["aimp", "aimp_karastella", "aimp_karastella.dll"],
    },
];

pub const RECORD: &str = "installed-adapters.json";

/// 改名前（開發代號時期）的外掛檔名（docs/design/branding.md §3）。
/// 安裝新版時，記錄上是我們裝的、內容沒被換過的舊檔一併移除，免得播放器同時載入新舊兩份
/// （舊的連不上改名後的桌面歌詞，會一直重試）；解除安裝也認得它們。
pub fn legacy_dest(id: &str) -> Option<&'static [&'static str]> {
    match id {
        "winamp" => Some(&["Plugins", "gen_kotonoha.dll"]),
        "vlc" => Some(&["plugins", "control", "libkotonoha_plugin.dll"]),
        "aimp" => Some(&["Plugins", "aimp_kotonoha", "aimp_kotonoha.dll"]),
        _ => None,
    }
}

/// 舊檔名（解除安裝比對記錄用）。
pub fn legacy_name(id: &str) -> Option<&'static str> {
    legacy_dest(id).and_then(|d| d.last().copied())
}

fn file_is(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
}

/// 路徑的尾端正好是外掛該在的位置（`parts`），而且播放器資料夾以下沒有經過連結。記錄檔放在一般使用者改得到的地方，
/// 以系統管理員執行時不能照它去刪別處的檔。
fn in_place(path: &Path, parts: &[&str]) -> bool {
    let mut p = path.to_path_buf();
    for part in parts.iter().rev() {
        let link = std::fs::symlink_metadata(&p).map_or(true, |m| m.file_type().is_symlink());
        if link || !file_is(&p, part) || !p.pop() {
            return false;
        }
    }
    p.is_absolute()
}

/// 記錄裡、這個播放器資料夾裡的舊檔名外掛：路徑必須正好是舊版放的位置，內容和記錄一樣才刪
/// （被換過的不刪、也不再記；刪不掉的留在記錄裡）。記錄被改成指向別處的不碰。
fn remove_legacy(p: Player, dir: &Path, record: &mut Vec<Entry>) {
    let Some(parts) = legacy_dest(p.id) else {
        return;
    };
    let old = join(dir, parts);
    record.retain(|e| {
        if e.player != p.id || e.path != old {
            return true;
        }
        match sha256_file(&e.path) {
            Ok(have) if have == e.sha256 => {
                if std::fs::remove_file(&e.path).is_err() {
                    return true;
                }
                // AIMP 的外掛自己一個資料夾：空了就一起刪
                if p.dest.len() > 2
                    && let Some(parent) = e.path.parent()
                {
                    let _ = std::fs::remove_dir(parent);
                }
                false
            }
            _ => false,
        }
    });
}

pub fn player(id: &str) -> Option<Player> {
    PLAYERS.iter().copied().find(|p| p.id == id)
}

fn join(base: &Path, parts: &[&str]) -> PathBuf {
    parts.iter().fold(base.to_path_buf(), |p, s| p.join(s))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path)?;
    Ok(hex(&Sha256::digest(&bytes)))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// 發行建置編進來的「這一版外掛」的雜湊：`檔名=hex;檔名=hex`。開發版沒有時是空的（不檢查）。
pub fn known_hashes(spec: Option<&str>) -> Vec<(String, String)> {
    spec.unwrap_or("")
        .split(';')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase()))
        .filter(|(k, v)| !k.is_empty() && v.len() == 64)
        .collect()
}

/// 一筆記錄。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub player: String,
    pub path: PathBuf,
    pub sha256: String,
}

pub fn read_record(app: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(app.join(RECORD)) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    v.get("entries")
        .and_then(|e| e.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some(Entry {
                        player: e.get("player")?.as_str()?.to_owned(),
                        path: PathBuf::from(e.get("path")?.as_str()?),
                        sha256: e.get("sha256")?.as_str()?.to_ascii_lowercase(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 暫存檔寫好再改名（寫到一半斷掉不會留下壞的記錄）。記錄是一行的 JSON，安裝程式用字串比對找播放器。
fn write_record(app: &Path, entries: &[Entry]) -> std::io::Result<()> {
    let list: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({"player": e.player, "path": e.path.display().to_string(), "sha256": e.sha256})
        })
        .collect();
    let text = serde_json::to_string(&serde_json::json!({"version": 1, "entries": list}))
        .map_err(std::io::Error::other)?;
    let tmp = app.join(format!("{RECORD}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, app.join(RECORD))
}

fn io_code(e: &std::io::Error) -> i32 {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        code::ACCESS_DENIED
    } else {
        code::FAILED
    }
}

/// 環境：播放器有沒有在執行、播放器的版本（測試時換掉）。
pub trait Env {
    fn running(&self, exe: &Path) -> bool;
    /// 執行檔的主要版本號（讀不到＝None）。
    fn major_version(&self, exe: &Path) -> Option<u16>;
    /// 播放器的外掛快取重建（VLC 3 照 `plugins\plugins.dat` 載入外掛，只複製 DLL 不會被載入）。
    /// 沒有快取的播放器回 true。
    fn refresh_cache(&self, p: Player, dir: &Path) -> bool {
        let _ = (p, dir);
        true
    }
}

/// VLC 的外掛快取有沒有涵蓋 `plugin`：沒有 plugins.dat（VLC 自己掃全部）或快取裡記著這個外掛的檔名。
/// 不比修改時間：複製會保留原檔的時間，先裝 Karastella、後裝 VLC 時快取比外掛「新」卻沒有它。
pub fn cache_covers(p: Player, dir: &Path, plugin: &Path) -> bool {
    if p.id != "vlc" {
        return true;
    }
    let Ok(cache) = std::fs::read(dir.join("plugins").join("plugins.dat")) else {
        return true;
    };
    let Some(name) = plugin.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return false;
    };
    let needle = name.as_bytes();
    !needle.is_empty()
        && cache
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

/// `dir` 解開連結之後在 `roots` 其中一個底下時，回解開後的路徑；之後只用這個路徑，不再走原本的（連結可能被換掉）。
pub fn inside_any(dir: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|r| dir != r && dir.starts_with(&r))
        .then(|| plain_drive_path(&dir))
}

/// 解開連結得到的 `\\?\C:\…` 換回一般寫法 `C:\…`（有的程式不收前一種參數）；其他的不變。
fn plain_drive_path(p: &Path) -> PathBuf {
    p.to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .filter(|s| s.as_bytes().get(1) == Some(&b':') && s.len() < 260)
        .map_or_else(|| p.to_path_buf(), PathBuf::from)
}

pub struct System;

impl Env for System {
    fn running(&self, exe: &Path) -> bool {
        #[cfg(windows)]
        {
            crate::win::running(exe)
        }
        #[cfg(not(windows))]
        {
            let _ = exe;
            false
        }
    }
    fn major_version(&self, exe: &Path) -> Option<u16> {
        #[cfg(windows)]
        {
            crate::win::major_version(exe)
        }
        #[cfg(not(windows))]
        {
            let _ = exe;
            None
        }
    }
    fn refresh_cache(&self, p: Player, dir: &Path) -> bool {
        if p.id != "vlc" {
            return true;
        }
        #[cfg(windows)]
        let trusted = if crate::win::elevated_by_uac() {
            let Some(d) = inside_any(dir, &crate::win::program_files()) else {
                return false;
            };
            Some(d)
        } else {
            None
        };
        #[cfg(windows)]
        let dir = trusted.as_deref().unwrap_or(dir);
        // VLC 自帶的 vlc-cache-gen.exe（和 vlc.exe 同一個資料夾）；最多等 120 秒
        let tool = dir.join("vlc-cache-gen.exe");
        if !tool.is_file() {
            return false;
        }
        let mut cmd = std::process::Command::new(&tool);
        cmd.arg(dir.join("plugins"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) => return st.success(),
                Ok(None) if start.elapsed() < std::time::Duration::from_secs(120) => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }
}

fn check_player(env: &dyn Env, p: Player, dir: &Path) -> Result<PathBuf, i32> {
    let exe = dir.join(p.exe);
    if !exe.is_file() {
        return Err(code::NOT_PLAYER);
    }
    // VLC 4 的模組介面不相容（偵測到時不裝、寫明不支援）
    if p.id == "vlc" && env.major_version(&exe).is_some_and(|m| m >= 4) {
        return Err(code::UNSUPPORTED);
    }
    Ok(exe)
}

fn source_hash(
    p: Player,
    app: &Path,
    known: &[(String, String)],
) -> Result<(PathBuf, String), i32> {
    let src = join(&app.join("adapters"), p.src);
    let hash = sha256_file(&src).map_err(|_| code::FAILED)?;
    let name = p
        .src
        .last()
        .copied()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !known.is_empty() && !known.iter().any(|(k, v)| *k == name && *v == hash) {
        return Err(code::HASH_MISMATCH);
    }
    Ok((src, hash))
}

pub fn install(env: &dyn Env, id: &str, dir: &Path, app: &Path, known: &[(String, String)]) -> i32 {
    let Some(p) = player(id) else {
        return code::USAGE;
    };
    let exe = match check_player(env, p, dir) {
        Ok(e) => e,
        Err(c) => return c,
    };
    let (src, hash) = match source_hash(p, app, known) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let dest = join(dir, p.dest);
    let mut record = read_record(app);
    if dest.is_file() {
        let have = match sha256_file(&dest) {
            Ok(h) => h,
            Err(e) => return io_code(&e),
        };
        if have == hash {
            // 已經是這一版：只補記錄（順便移除改名前的舊檔）
            remove_legacy(p, dir, &mut record);
            record.retain(|e| e.path != dest);
            record.push(Entry {
                player: p.id.into(),
                path: dest.clone(),
                sha256: hash,
            });
            if let Err(e) = write_record(app, &record) {
                return io_code(&e);
            }
            return after_copy(env, p, dir, &dest);
        }
        let ours = record.iter().any(|e| e.path == dest && e.sha256 == have);
        if !ours {
            return code::CONFLICT;
        }
    }
    if env.running(&exe) {
        return code::RUNNING;
    }
    if let Some(parent) = dest.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return io_code(&e);
    }
    let tmp = dest.with_extension("karastella-new");
    if let Err(e) = std::fs::copy(&src, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return io_code(&e);
    }
    if sha256_file(&tmp).ok().as_deref() != Some(hash.as_str()) {
        let _ = std::fs::remove_file(&tmp);
        return code::HASH_MISMATCH;
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return io_code(&e);
    }
    remove_legacy(p, dir, &mut record);
    record.retain(|e| e.path != dest);
    record.push(Entry {
        player: p.id.into(),
        path: dest.clone(),
        sha256: hash,
    });
    if let Err(e) = write_record(app, &record) {
        return io_code(&e);
    }
    after_copy(env, p, dir, &dest)
}

/// 外掛就位之後：重建播放器的外掛快取；快取還是沒涵蓋外掛時回 CACHE_STALE（外掛與記錄都留著）。
fn after_copy(env: &dyn Env, p: Player, dir: &Path, dest: &Path) -> i32 {
    if cache_covers(p, dir, dest) && p.id != "vlc" {
        return code::OK;
    }
    if env.refresh_cache(p, dir) && cache_covers(p, dir, dest) {
        code::OK
    } else {
        code::CACHE_STALE
    }
}

pub fn verify(env: &dyn Env, id: &str, dir: &Path, app: &Path) -> i32 {
    let Some(p) = player(id) else {
        return code::USAGE;
    };
    if let Err(c) = check_player(env, p, dir) {
        return c;
    }
    let Ok((_, hash)) = source_hash(p, app, &[]) else {
        return code::FAILED;
    };
    let dest = join(dir, p.dest);
    match sha256_file(&dest) {
        Ok(h) if h == hash && cache_covers(p, dir, &dest) => code::OK,
        Ok(h) if h == hash => code::CACHE_STALE,
        Ok(_) => code::CONFLICT,
        Err(_) => code::NOT_INSTALLED,
    }
}

/// 照記錄刪。回傳結束碼與沒刪掉的筆數（被換過、播放器在執行、沒有權限）。
pub fn uninstall(env: &dyn Env, app: &Path, known: &[(String, String)]) -> (i32, usize) {
    let record = read_record(app);
    let mut kept = Vec::new();
    let mut denied = false;
    let mut running = false;
    for e in record {
        let Some(p) = player(&e.player) else {
            continue;
        };
        let name = p.dest.last().copied().unwrap_or_default();
        // 改名前的舊檔名也認（記錄是舊版寫的）；它的雜湊不在這一版的清單裡，只比對記錄
        let legacy = legacy_name(p.id).is_some_and(|old| file_is(&e.path, old));
        if !file_is(&e.path, name) && !legacy {
            continue;
        }
        let parts = if legacy {
            legacy_dest(p.id).unwrap_or(p.dest)
        } else {
            p.dest
        };
        if !in_place(&e.path, parts) {
            continue; // 不在該在的位置、經過連結，或已經不在
        }
        let Ok(have) = sha256_file(&e.path) else {
            continue; // 已經不在
        };
        let ours = have == e.sha256
            && (known.is_empty()
                || legacy
                || known
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case(name) && *v == have));
        if !ours {
            continue; // 被換過：不刪、也不再記
        }
        let Some(dir) = player_dir(p, &e.path) else {
            continue;
        };
        if env.running(&dir.join(p.exe)) {
            running = true;
            kept.push(e);
            continue;
        }
        match std::fs::remove_file(&e.path) {
            Ok(()) => {
                let _ = env.refresh_cache(p, &dir);
                // AIMP 的外掛自己一個資料夾：空了就一起刪
                if p.dest.len() > 2
                    && let Some(parent) = e.path.parent()
                {
                    let _ = std::fs::remove_dir(parent);
                }
            }
            Err(err) => {
                denied |= err.kind() == std::io::ErrorKind::PermissionDenied;
                kept.push(e);
            }
        }
    }
    let left = kept.len();
    let result = if left == 0 {
        match std::fs::remove_file(app.join(RECORD)) {
            Ok(()) => code::OK,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => code::OK,
            Err(e) => io_code(&e),
        }
    } else {
        let _ = write_record(app, &kept);
        if denied {
            code::ACCESS_DENIED
        } else if running {
            code::RUNNING
        } else {
            code::FAILED
        }
    };
    (result, left)
}

/// 從外掛的位置回推播放器資料夾（dest 的層數）。
fn player_dir(p: Player, path: &Path) -> Option<PathBuf> {
    let mut d = path.to_path_buf();
    for _ in 0..p.dest.len() {
        d = d.parent()?.to_path_buf();
    }
    Some(d)
}

/// 命令列的進入點。
pub fn main_with(args: &[String], known_spec: Option<&str>) -> i32 {
    let known = known_hashes(known_spec);
    let env = System;
    match args {
        [cmd, id, dir, app] if cmd == "install" => {
            install(&env, id, Path::new(dir), Path::new(app), &known)
        }
        [cmd, id, dir, app] if cmd == "verify" => verify(&env, id, Path::new(dir), Path::new(app)),
        [cmd, app] if cmd == "uninstall" => uninstall(&env, Path::new(app), &known).0,
        _ => code::USAGE,
    }
}
