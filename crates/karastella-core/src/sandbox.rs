//! 沙箱閘門：所有檔案 I/O 的唯一入口（`docs/spec/sandbox-paths.md`）。
//!
//! - **讀**：任何可讀的路徑；先打開再判斷類型、最多讀上限＋1 個位元組（§2）。
//! - **寫**：只限工作目錄內；以打開的工作目錄為根（cap-std）逐層解析，連結解析後出界就拒（§3.1）。
//!   一律「同一資料夾的暫存檔（只能新建）→ fsync → 改名取代」，不就地覆寫（§3.2）。
//! - **刪除**：只有具名的操作（§3.6）。
//! - 錯誤碼照 diagnostics §5.8（`io.*`）與 formats/README §5.3（`limit.file_size`）。
//!
//! 這個模組是核心裡唯一可以直接碰檔案系統的地方（clippy.toml 的禁令在這裡開例外）。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};

/// 讀寫失敗（diagnostics §5.8 的 `io.*`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoError {
    /// `io.not_found` 之類的代碼。
    pub code: &'static str,
    /// 出錯的路徑（顯示用）。
    pub path: PathBuf,
    /// 英文說明，給 CLI 與記錄檔。
    pub detail: String,
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} ({})",
            self.code,
            self.path.display(),
            self.detail
        )
    }
}

impl std::error::Error for IoError {}

impl IoError {
    pub(crate) fn new(code: &'static str, path: &Path, detail: impl Into<String>) -> IoError {
        IoError {
            code,
            path: path.to_path_buf(),
            detail: detail.into(),
        }
    }

    fn from_io(e: &io::Error, path: &Path, writing: bool) -> IoError {
        #[cfg(windows)]
        if matches!(e.raw_os_error(), Some(32 | 33)) {
            // ERROR_SHARING_VIOLATION、ERROR_LOCK_VIOLATION
            return IoError::new("io.locked", path, e.to_string());
        }
        // Windows：ERROR_FILENAME_EXCED_RANGE；Unix：ENAMETOOLONG
        let too_long = if cfg!(windows) {
            206
        } else if cfg!(target_vendor = "apple") {
            63
        } else {
            36
        };
        if e.raw_os_error() == Some(too_long) {
            return IoError::new("io.path_too_long", path, e.to_string());
        }
        let code = match e.kind() {
            io::ErrorKind::NotFound => "io.not_found",
            io::ErrorKind::PermissionDenied => "io.permission_denied",
            io::ErrorKind::IsADirectory => "io.is_directory",
            io::ErrorKind::StorageFull => "io.disk_full",
            io::ErrorKind::InvalidFilename => "io.invalid_name",
            io::ErrorKind::ResourceBusy => "io.locked",
            _ if writing => "io.write_failed",
            _ => "io.read_failed",
        };
        IoError::new(code, path, e.to_string())
    }
}

/// 讀取失敗：檔案太大（ReadError `limit.file_size`）或讀寫錯誤。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadFailure {
    /// `limit.file_size`：上限與實際大小（讀到超過時 actual 是「至少」的值）。
    TooLarge {
        limit: u64,
        actual: u64,
    },
    Io(IoError),
}

/// 寫入的附帶說明：原本的目標是不是連結（存檔時提示一次，§3.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteNote {
    pub replaced_link: bool,
}

/// 具名的刪除操作（§3.6）；路徑都是相對於工作目錄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveOp {
    /// 自動存檔的舊份：`autosave/` 底下的一個檔。
    AutosaveFile(PathBuf),
    /// 記錄檔輪替：`logs/` 底下的一個檔。
    LogFile(PathBuf),
    /// 刪除樣式包：`skins/<名稱>/` 整個資料夾。
    Skin(String),
    /// Android 選檔時複製進來的舊檔：`opened/` 底下的一個檔，或裡面以數字命名的資料夾（同名的檔）裡的一個（只留最近幾首；PV-319）。
    OpenedFile(PathBuf),
    /// 播放器的清單：`playlists/` 底下的一個 `.m3u8`（刪除清單、改名時拿掉舊檔；design/player §5.9）。
    Playlist(PathBuf),
    /// Android 選歌「你加入的資料夾」的本機複本：`folders/<槽>/` 整個資料夾與 `folders/<槽>.tsv`（從來源拿掉時；
    /// android-flows §4.1）。兩個都不在也算成功。
    AddedFolder(String),
    /// 還原備份時新增的檔（退回、復原上次的還原；backup-format §6.1）：內容和當時記下的雜湊（SHA-256，小寫十六進位）
    /// 相同才刪——之後改過的是使用者的檔，回 `io.sandbox_denied`、不動。
    Restored { path: PathBuf, sha256: String },
    /// 還原備份時新建的資料夾（退回、復原上次的還原）：空的才刪；裡面有東西、不在了、換成連結了都不動，算成功。
    EmptyFolder(PathBuf),
}

/// 工作目錄的限制要用到的位置與確認（§3.5）。
#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// 程式的設定資料夾。
    pub config_dir: Option<PathBuf>,
    /// 程式資料夾。
    pub program_dir: Option<PathBuf>,
    /// 外掛搜尋路徑。
    pub plugin_dirs: Vec<PathBuf>,
    /// 你已經確認可以用根目錄、家目錄或系統資料夾當工作目錄（CLI 的 `--allow-broad-workdir`）。
    pub broad_confirmed: bool,
}

/// 沙箱：打開的工作目錄。
pub struct Sandbox {
    root: Dir,
    /// 工作目錄的實際路徑（正規化後）。
    real: PathBuf,
}

impl fmt::Debug for Sandbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sandbox")
            .field("workdir", &self.real)
            .finish()
    }
}

/// 暫存檔名的固定部分（design/dialogs §1）。
const TMP_MARK: &str = ".kotonoha-tmp";
/// 開鎖檔遇到「不存在」時重試幾次（見 `ConfigDir::lock`）。
const LOCK_OPEN_RETRIES: u32 = 20;

impl Sandbox {
    /// 打開工作目錄，並檢查 §3.5 的限制。
    pub fn open(workdir: &Path, policy: &Policy) -> Result<Sandbox, IoError> {
        let real =
            std::fs::canonicalize(workdir).map_err(|e| IoError::from_io(&e, workdir, false))?;
        let meta = std::fs::metadata(&real).map_err(|e| IoError::from_io(&e, workdir, false))?;
        if !meta.is_dir() {
            return Err(IoError::new(
                "io.not_regular_file",
                workdir,
                "workdir is not a directory",
            ));
        }
        check_workdir_policy(&real, policy)?;
        let root = Dir::open_ambient_dir(&real, ambient_authority())
            .map_err(|e| IoError::from_io(&e, workdir, false))?;
        Ok(Sandbox { root, real })
    }

    /// 工作目錄的實際路徑。
    pub fn workdir(&self) -> &Path {
        &self.real
    }

    /// 實際寫一個暫存檔再刪掉，確認工作目錄寫得進去（design/dialogs §1「工作目錄無法使用時」）。
    pub fn probe_writable(&self) -> Result<(), IoError> {
        let shown = self.real.join("probe");
        let (tmp, mut file) = create_temp_in(&self.root, Path::new(""), "probe", &shown)?;
        let written = file.write_all(b"kotonoha").and_then(|()| file.sync_all());
        drop(file);
        let removed = self.root.remove_file(&tmp);
        written.map_err(|e| map_write(&e, &shown))?;
        removed.map_err(|e| map_write(&e, &shown))
    }

    /// 讀任何可讀的檔（§2）：最多 `max_bytes` 位元組，超過回 `TooLarge`。
    pub fn read(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, ReadFailure> {
        read_any(path, max_bytes)
    }

    /// 把路徑轉成相對於工作目錄的路徑（§3.1 第 1～3 步）；不在工作目錄內時回 `io.sandbox_denied`。
    pub fn to_workdir_relative(&self, path: &Path) -> Result<PathBuf, IoError> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.real.join(path)
        };
        if same_dir(&abs, &self.real) {
            return Ok(PathBuf::new());
        }
        // 最後一段不解析：它若是連結，取代的是連結本身（§3.2）；出界與否由 cap-std 在打開時判斷
        let Some(last) = abs.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return Err(IoError::new(
                "io.invalid_name",
                path,
                "path has no final name",
            ));
        };
        check_name(&last).map_err(|d| IoError::new("io.invalid_name", path, d))?;
        // 父資料夾往上找最深的已存在祖先
        let mut existing = abs.parent().ok_or_else(|| {
            IoError::new("io.sandbox_denied", path, "outside the working directory")
        })?;
        let mut rest: Vec<String> = vec![last];
        loop {
            if std::fs::symlink_metadata(existing).is_ok() {
                break;
            }
            let Some(name) = existing.file_name() else {
                return Err(IoError::new(
                    "io.sandbox_denied",
                    path,
                    "no existing ancestor, so not inside the working directory",
                ));
            };
            rest.push(name.to_string_lossy().into_owned());
            existing = existing.parent().ok_or_else(|| {
                IoError::new(
                    "io.sandbox_denied",
                    path,
                    "no existing ancestor, so not inside the working directory",
                )
            })?;
        }
        rest.reverse();
        for name in &rest {
            check_name(name).map_err(|d| IoError::new("io.invalid_name", path, d))?;
        }
        let real_ancestor =
            std::fs::canonicalize(existing).map_err(|e| IoError::from_io(&e, path, false))?;
        let inside = ancestor_matching(&real_ancestor, &self.real).ok_or_else(|| {
            IoError::new("io.sandbox_denied", path, "outside the working directory")
        })?;
        let mut rel = real_ancestor
            .strip_prefix(&inside)
            .map(Path::to_path_buf)
            .map_err(|_| {
                IoError::new("io.sandbox_denied", path, "outside the working directory")
            })?;
        for name in rest {
            rel.push(name);
        }
        Ok(rel)
    }

    /// 建立資料夾（含中間層；只限工作目錄內）。
    pub fn create_dir_all(&self, path: &Path) -> Result<(), IoError> {
        let rel = self.to_workdir_relative(path)?;
        if rel.as_os_str().is_empty() {
            return Ok(());
        }
        self.root
            .create_dir_all(&rel)
            .map_err(|e| self.map_write(&e, path))
    }

    /// 原子寫入（§3.2）：暫存檔只能新建 → 寫完、fsync → 改名取代。
    pub fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<WriteNote, IoError> {
        let mut src = bytes;
        self.write_atomic_from(path, &mut src)
    }

    /// 同 [`Sandbox::write_atomic`]，內容從 `src` 一路讀到底再寫（大檔不必整個放進記憶體；例：Android 從系統授權的
    /// 資料夾複製音檔）。讀到一半失敗時暫存檔刪掉、目標不動。
    pub fn write_atomic_from(
        &self,
        path: &Path,
        src: &mut dyn std::io::Read,
    ) -> Result<WriteNote, IoError> {
        self.write_atomic_with(path, |file| {
            std::io::copy(src, file)
                .map(|_| ())
                .map_err(|e| self.map_write(&e, path))
        })
    }

    /// 同 [`Sandbox::write_atomic`]，內容由 `fill` 寫（可以往回跳：zip 之類）。`fill` 失敗時暫存檔刪掉、目標不動。
    pub fn write_atomic_with<E: From<IoError>>(
        &self,
        path: &Path,
        fill: impl FnOnce(&mut cap_std::fs::File) -> Result<(), E>,
    ) -> Result<WriteNote, E> {
        let rel = self.to_workdir_relative(path)?;
        let Some(name) = rel.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return Err(IoError::new("io.invalid_name", path, "no file name").into());
        };
        check_name(&name).map_err(|d| IoError::new("io.invalid_name", path, d))?;
        check_new_name(&name).map_err(|d| IoError::new("io.invalid_name", path, d))?;
        let parent = rel.parent().map(Path::to_path_buf).unwrap_or_default();
        let replaced_link = self
            .root
            .symlink_metadata(&rel)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if self.root.symlink_metadata(&rel).is_ok_and(|m| m.is_dir()) {
            return Err(IoError::new("io.is_directory", path, "target is a directory").into());
        }

        let (tmp_rel, mut file) = self.create_temp(&parent, &name, path)?;
        keep_mode(&self.root, &rel, &file);
        let written = fill(&mut file).and_then(|()| {
            file.sync_all()
                .map_err(|e| E::from(self.map_write(&e, path)))
        });
        drop(file);
        if let Err(e) = written {
            let _ = self.root.remove_file(&tmp_rel);
            return Err(e);
        }
        if let Err(e) = patient(|| self.root.rename(&tmp_rel, &self.root, &rel)) {
            let _ = self.root.remove_file(&tmp_rel);
            return Err(self.map_write(&e, path).into());
        }
        Ok(WriteNote { replaced_link })
    }

    /// 記錄檔的附加寫入（§3.6 的具名例外）：只限 `logs/` 底下單一層、副檔名 `.log` 的檔；
    /// 只附加、不截斷，目標是連結或資料夾時拒絕。寫之前超過 `max_bytes` 就先輪替：`<名>.log` → `<名>.1.log` →
    /// … → `<名>.<keep-1>.log`，最舊的刪掉（`keep` 含目前這個檔）。
    pub fn append_log(
        &self,
        name: &str,
        bytes: &[u8],
        max_bytes: u64,
        keep: u32,
    ) -> Result<(), IoError> {
        let shown = Path::new("logs").join(name);
        check_name(name).map_err(|d| IoError::new("io.invalid_name", &shown, d))?;
        let Some(stem) = name
            .strip_suffix(".log")
            .filter(|s| !s.is_empty() && !s.contains('.'))
        else {
            return Err(IoError::new(
                "io.invalid_name",
                &shown,
                "log files are <name>.log",
            ));
        };
        let dir = Path::new("logs");
        if let Ok(m) = self.root.symlink_metadata(dir)
            && !m.is_dir()
        {
            return Err(IoError::new(
                "io.sandbox_denied",
                &shown,
                "logs is not a folder",
            ));
        }
        self.root
            .create_dir_all(dir)
            .map_err(|e| map_write(&e, &shown))?;
        let rel = dir.join(name);
        let size = match self.root.symlink_metadata(&rel) {
            Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
                return Err(IoError::new(
                    "io.sandbox_denied",
                    &shown,
                    "the log file is a link or not a regular file",
                ));
            }
            Ok(m) => m.len(),
            Err(_) => 0,
        };
        let incoming = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > 0 && size.saturating_add(incoming) > max_bytes {
            let keep = keep.max(1);
            let numbered = |i: u32| dir.join(format!("{stem}.{i}.log"));
            if keep == 1 {
                let _ = self.root.remove_file(&rel);
            } else {
                let _ = self.root.remove_file(numbered(keep - 1));
                for i in (1..keep - 1).rev() {
                    let _ = self.root.rename(numbered(i), &self.root, numbered(i + 1));
                }
                self.root
                    .rename(&rel, &self.root, numbered(1))
                    .map_err(|e| map_write(&e, &shown))?;
            }
        }
        let mut opts = OpenOptions::new();
        opts.append(true).create(true);
        let mut file = self
            .root
            .open_with(&rel, &opts)
            .map_err(|e| map_write(&e, &shown))?;
        file.write_all(bytes).map_err(|e| map_write(&e, &shown))
    }

    /// 建立暫存檔：只能新建、不跟隨連結；名稱含程式名、行程 ID 與 8 個亂數字元（§3.2）。
    fn create_temp(
        &self,
        parent: &Path,
        name: &str,
        shown: &Path,
    ) -> Result<(PathBuf, cap_std::fs::File), IoError> {
        create_temp_in(&self.root, parent, name, shown)
    }

    /// 列出工作目錄內一個資料夾（不跟隨連結；連結照連結列出）。
    pub fn list_dir(&self, path: &Path) -> Result<Vec<DirEntryInfo>, IoError> {
        let rel = self.to_workdir_relative(path)?;
        let iter = if rel.as_os_str().is_empty() {
            self.root.entries()
        } else {
            self.root.read_dir(&rel)
        }
        .map_err(|e| IoError::from_io(&e, path, false))?;
        let mut out = Vec::new();
        for entry in iter {
            let entry = entry.map_err(|e| IoError::from_io(&e, path, false))?;
            let ft = entry
                .file_type()
                .map_err(|e| IoError::from_io(&e, path, false))?;
            out.push(DirEntryInfo {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_dir: ft.is_dir(),
                is_link: ft.is_symlink(),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// 具名的刪除（§3.6）。遇到連結只刪連結本身。
    pub fn remove(&self, op: &RemoveOp) -> Result<(), IoError> {
        if let RemoveOp::Restored { path, sha256 } = op {
            return self.remove_restored(path, sha256);
        }
        if let RemoveOp::EmptyFolder(path) = op {
            return self.remove_empty(path);
        }
        if let RemoveOp::AddedFolder(slot) = op {
            check_name(slot).map_err(|d| IoError::new("io.invalid_name", Path::new(slot), d))?;
            let gone = |r: Result<(), IoError>| match r {
                Err(e) if e.code == "io.not_found" => Ok(()),
                other => other,
            };
            gone(self.remove_in("folders", PathBuf::from(slot), true))?;
            return gone(self.remove_in("folders", PathBuf::from(format!("{slot}.tsv")), false));
        }
        // 同名的檔放在 `opened/<數字>/`
        if let RemoveOp::OpenedFile(p) = op
            && let Some(dir) = p.parent().and_then(Path::to_str).filter(|d| !d.is_empty())
            && dir.bytes().all(|b| b.is_ascii_digit())
            && let Some(name) = p.file_name()
        {
            return self.remove_in(&format!("opened/{dir}"), PathBuf::from(name), false);
        }
        let (area, rel, whole_dir) = match op {
            RemoveOp::AutosaveFile(p) => ("autosave", p.clone(), false),
            RemoveOp::LogFile(p) => ("logs", p.clone(), false),
            RemoveOp::OpenedFile(p) => ("opened", p.clone(), false),
            RemoveOp::Playlist(p) => {
                // 只准清單檔（副檔名 .m3u8，不分大小寫）
                if !p
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("m3u8"))
                {
                    return Err(IoError::new(
                        "io.sandbox_denied",
                        &Path::new("playlists").join(p),
                        "only a .m3u8 playlist may be removed",
                    ));
                }
                ("playlists", p.clone(), false)
            }
            RemoveOp::Skin(name) => {
                check_name(name)
                    .map_err(|d| IoError::new("io.invalid_name", Path::new(name), d))?;
                ("skins", PathBuf::from(name), true)
            }
            RemoveOp::AddedFolder(_) | RemoveOp::Restored { .. } | RemoveOp::EmptyFolder(_) => {
                unreachable!("上面先處理了")
            }
        };
        self.remove_in(area, rel, whole_dir)
    }

    /// [`RemoveOp::EmptyFolder`]。
    fn remove_empty(&self, path: &Path) -> Result<(), IoError> {
        let rel = self.to_workdir_relative(path)?;
        let empty = self.root.symlink_metadata(&rel).is_ok_and(|m| m.is_dir())
            && self
                .root
                .read_dir(&rel)
                .is_ok_and(|mut d| d.next().is_none());
        if rel.as_os_str().is_empty() || !empty {
            return Ok(());
        }
        match patient(|| self.root.remove_dir(&rel)) {
            // 這段時間裡又有東西放進來了
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => Ok(()),
            r => r.map_err(|e| self.map_write(&e, path)),
        }
    }

    /// [`RemoveOp::Restored`]：一般檔案（不是連結）、內容的雜湊相同才刪。
    fn remove_restored(&self, path: &Path, sha256: &str) -> Result<(), IoError> {
        use sha2::{Digest, Sha256};
        let rel = self.to_workdir_relative(path)?;
        let meta = self
            .root
            .symlink_metadata(&rel)
            .map_err(|e| self.map_write(&e, path))?;
        if !meta.is_file() {
            return Err(IoError::new(
                "io.sandbox_denied",
                path,
                "not a regular file any more",
            ));
        }
        let mut file = self.root.open(&rel).map_err(|e| self.map_write(&e, path))?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => hash.update(&buf[..n]),
                Err(e) => return Err(self.map_write(&e, path)),
            }
        }
        drop(file);
        if format!("{:x}", hash.finalize()) != sha256 {
            return Err(IoError::new(
                "io.sandbox_denied",
                path,
                "changed after it was restored",
            ));
        }
        patient(|| self.root.remove_file(&rel)).map_err(|e| self.map_write(&e, path))
    }

    /// `area` 底下單一層的 `rel`：資料夾（`whole_dir`）整個刪、或刪一個檔；連結只刪連結本身。
    fn remove_in(&self, area: &str, rel: PathBuf, whole_dir: bool) -> Result<(), IoError> {
        let shown = Path::new(area).join(&rel);
        // 只准 area 底下的一層名稱（不准 .. 或多層）
        let mut comps = rel.components();
        let single = matches!(
            (comps.next(), comps.next()),
            (Some(Component::Normal(_)), None)
        );
        if !single {
            return Err(IoError::new(
                "io.sandbox_denied",
                &shown,
                "only a direct child of the area may be removed",
            ));
        }
        let target = Path::new(area).join(&rel);
        let link = |p: &Path| {
            self.root
                .symlink_metadata(p)
                .is_ok_and(|m| m.file_type().is_symlink())
        };
        let mut above = Path::new(area).ancestors();
        if above.any(|p| !p.as_os_str().is_empty() && link(p)) {
            return Err(IoError::new(
                "io.sandbox_denied",
                &shown,
                "the area folder itself is a link",
            ));
        }
        let meta = self
            .root
            .symlink_metadata(&target)
            .map_err(|e| IoError::from_io(&e, &shown, true))?;
        if whole_dir && meta.file_type().is_symlink() {
            // 資料夾本身是 junction 或符號連結：只刪連結本身（Windows 上目錄連結要用刪資料夾的呼叫）
            return remove_link(&self.root, &target).map_err(|e| self.map_write(&e, &shown));
        }
        if whole_dir && meta.is_dir() {
            self.root
                .remove_dir_all(&target)
                .map_err(|e| self.map_write(&e, &shown))
        } else if meta.is_dir() {
            Err(IoError::new("io.is_directory", &shown, "expected a file"))
        } else {
            self.root
                .remove_file(&target)
                .map_err(|e| self.map_write(&e, &shown))
        }
    }

    fn map_write(&self, e: &io::Error, shown: &Path) -> IoError {
        map_write(e, shown)
    }

    /// 安裝樣式包（sandbox-paths §3.6 的具名操作）：`files`（相對路徑 → 位元組，已經驗證過的那一份）先寫進
    /// `skins/.importing-<亂數>/`（每個檔只能新建、寫完 fsync），全部寫完才改名成 `skins/<name>`。
    /// `replace`：目標已經在時先把舊的改名移開（`.replaced-<亂數>`）→ 新的改名就位 → 刪掉舊的；
    /// 不取代時目標已經在就回 `io.exists`。失敗時刪掉暫存資料夾，原本的樣式包不動。
    /// `skins/` 本身是連結時拒絕（工作目錄裡的連結 cap-std 會跟隨，樣式包要更嚴）。
    pub fn install_skin(
        &self,
        name: &str,
        files: &std::collections::BTreeMap<String, Vec<u8>>,
        replace: bool,
    ) -> Result<(), IoError> {
        let shown = Path::new("skins").join(name);
        check_name(name)
            .and_then(|()| check_new_name(name))
            .map_err(|d| IoError::new("io.invalid_name", &shown, d))?;
        if name.starts_with('.') {
            return Err(IoError::new(
                "io.invalid_name",
                &shown,
                "skin folder names may not start with a dot",
            ));
        }
        let area = Path::new("skins");
        match self.root.symlink_metadata(area) {
            Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                return Err(IoError::new(
                    "io.sandbox_denied",
                    area,
                    "skins is a link or not a folder",
                ));
            }
            Ok(_) => {}
            Err(_) => self
                .root
                .create_dir(area)
                .map_err(|e| self.map_write(&e, area))?,
        }
        let target = area.join(name);
        let exists = self.root.symlink_metadata(&target).is_ok();
        if exists && !replace {
            return Err(IoError::new(
                "io.exists",
                &shown,
                "a skin with this folder name exists",
            ));
        }
        let tmp = area.join(format!(".importing-{}", random_suffix()?));
        self.root
            .create_dir(&tmp)
            .map_err(|e| self.map_write(&e, &shown))?;
        if let Err(e) = self.write_skin_files(&tmp, files, &shown) {
            let _ = self.root.remove_dir_all(&tmp);
            return Err(e);
        }
        if !exists {
            // 目標不存在才改（Unix 的 rename 會蓋掉空資料夾：改之前再看一次）
            if self.root.symlink_metadata(&target).is_ok() {
                let _ = self.root.remove_dir_all(&tmp);
                return Err(IoError::new(
                    "io.exists",
                    &shown,
                    "a skin with this folder name exists",
                ));
            }
            return patient(|| self.root.rename(&tmp, &self.root, &target)).map_err(|e| {
                let _ = self.root.remove_dir_all(&tmp);
                self.map_write(&e, &shown)
            });
        }
        let old = area.join(format!(".replaced-{}", random_suffix()?));
        if let Err(e) = patient(|| self.root.rename(&target, &self.root, &old)) {
            let _ = self.root.remove_dir_all(&tmp);
            return Err(self.map_write(&e, &shown));
        }
        if let Err(e) = patient(|| self.root.rename(&tmp, &self.root, &target)) {
            // 放回舊的
            let _ = patient(|| self.root.rename(&old, &self.root, &target));
            let _ = self.root.remove_dir_all(&tmp);
            return Err(self.map_write(&e, &shown));
        }
        let old_name = old
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // 舊的刪不掉（例：被別的程式開著）就留著，下次啟動清掉
        let _ = self.remove(&RemoveOp::Skin(old_name));
        Ok(())
    }

    fn write_skin_files(
        &self,
        tmp: &Path,
        files: &std::collections::BTreeMap<String, Vec<u8>>,
        shown: &Path,
    ) -> Result<(), IoError> {
        for (rel, bytes) in files {
            let mut path = tmp.to_path_buf();
            let parts: Vec<&str> = rel.split('/').collect();
            for (i, part) in parts.iter().enumerate() {
                check_name(part)
                    .and_then(|()| check_new_name(part))
                    .map_err(|d| IoError::new("io.invalid_name", &shown.join(rel), d))?;
                path.push(part);
                if i + 1 < parts.len() && self.root.symlink_metadata(&path).is_err() {
                    self.root
                        .create_dir(&path)
                        .map_err(|e| self.map_write(&e, shown))?;
                }
            }
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            let mut file = self
                .root
                .open_with(&path, &opts)
                .map_err(|e| self.map_write(&e, &shown.join(rel)))?;
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|e| self.map_write(&e, &shown.join(rel)))?;
        }
        Ok(())
    }

    /// 清掉 `skins/` 底下上次沒做完的暫存資料夾（`.importing-*`、`.replaced-*`；啟動時）。回清掉的個數。
    pub fn clean_skin_temps(&self) -> usize {
        let Ok(entries) = self.root.read_dir("skins") else {
            return 0;
        };
        let names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".importing-") || n.starts_with(".replaced-"))
            .collect();
        names
            .into_iter()
            .filter(|n| self.remove(&RemoveOp::Skin(n.clone())).is_ok())
            .count()
    }
}

/// Unix：取代既有的檔時沿用它的權限位元（新檔照系統的預設）；設不了就照預設。
fn keep_mode(root: &Dir, rel: &Path, file: &cap_std::fs::File) {
    #[cfg(unix)]
    if let Ok(m) = root.symlink_metadata(rel)
        && m.is_file()
    {
        let _ = file.set_permissions(m.permissions());
    }
    #[cfg(not(unix))]
    let _ = (root, rel, file);
}

/// 沒寫完就中斷（當掉、斷電）留下的暫存檔放多久才清：比最久的一次寫入長得多，別的程式正在寫的不會誤刪。
const STALE_TEMP: std::time::Duration = std::time::Duration::from_secs(3600);

/// 清掉一個資料夾裡中斷留下的暫存檔：不往下找，只刪名稱符合樣式、是一般檔案、超過 [`STALE_TEMP`] 沒動的。
pub(crate) fn sweep_temps_in(dir: &Dir, now: std::time::SystemTime) -> usize {
    let Ok(entries) = dir.entries() else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            name.to_str().is_some_and(is_temp_name)
                && e.metadata().is_ok_and(|m| {
                    m.is_file()
                        && m.modified().is_ok_and(|t| {
                            now.duration_since(t.into_std())
                                .is_ok_and(|age| age > STALE_TEMP)
                        })
                })
                && dir.remove_file(&name).is_ok()
        })
        .count()
}

/// 是不是這個程式的暫存檔（`.<名>.kotonoha-<行程>-<8 位十六進位>.kotonoha-tmp`）。
fn is_temp_name(name: &str) -> bool {
    let parts = name
        .strip_prefix('.')
        .and_then(|s| s.strip_suffix(TMP_MARK))
        .and_then(|s| s.rsplit_once('-'))
        .and_then(|(head, random)| Some((head.rsplit_once(".kotonoha-")?.1, random)));
    parts.is_some_and(|(pid, random)| {
        !pid.is_empty()
            && pid.bytes().all(|b| b.is_ascii_digit())
            && random.len() == 8
            && random.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// 開程式時清掉工作目錄裡中斷留下的暫存檔（§3.2）：最上層、`autosave/`、`logs/`，以及 `dirs`（最近存過檔的資料夾；
/// 不在工作目錄裡的不看）。每個資料夾都不往下找。回傳刪了幾個。
pub fn sweep_temps(workdir: &Path, policy: &Policy, dirs: &[PathBuf]) -> usize {
    let Ok(sandbox) = Sandbox::open(workdir, policy) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut seen = std::collections::BTreeSet::new();
    let mut n = sweep_temps_in(&sandbox.root, now);
    for d in [PathBuf::from("autosave"), PathBuf::from("logs")]
        .iter()
        .chain(dirs)
    {
        let Ok(rel) = sandbox.to_workdir_relative(d) else {
            continue;
        };
        if !rel.as_os_str().is_empty()
            && seen.insert(rel.clone())
            && let Ok(sub) = sandbox.root.open_dir(&rel)
        {
            n += sweep_temps_in(&sub, now);
        }
    }
    n
}

/// 刪掉連結本身（不碰它指的地方）。Windows 上指向資料夾的連結（junction、目錄符號連結）要用刪資料夾的呼叫。
fn remove_link(root: &Dir, rel: &Path) -> io::Result<()> {
    match root.remove_file(rel) {
        Ok(()) => Ok(()),
        Err(first) => root.remove_dir(rel).map_err(|_| first),
    }
}

/// 在打開的資料夾裡建立暫存檔（§3.2）。
fn create_temp_in(
    root: &Dir,
    parent: &Path,
    name: &str,
    shown: &Path,
) -> Result<(PathBuf, cap_std::fs::File), IoError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    for _ in 0..8 {
        let tmp_name = format!(
            ".{name}.kotonoha-{}-{}{TMP_MARK}",
            std::process::id(),
            random_suffix()?
        );
        let tmp_rel = parent.join(tmp_name);
        match root.open_with(&tmp_rel, &opts) {
            Ok(f) => return Ok((tmp_rel, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(map_write(&e, shown)),
        }
    }
    Err(IoError::new(
        "io.write_failed",
        shown,
        "could not create a unique temporary file",
    ))
}

/// cap-std 拒絕出界時回 PermissionDenied 之類；連結出界、`..` 越界都在這裡變成 sandbox_denied。
/// 改名的時候檔案一時被別的程式開著（防毒掃描、索引、正在讀歌詞的播放器）：稍等再試，總共約 0.3 秒，還是不行才回
/// 錯誤（sandbox-paths §3.2）。
fn patient(mut run: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for ms in [10, 20, 40, 80, 160] {
        match run() {
            Err(e) if is_busy(&e) => std::thread::sleep(std::time::Duration::from_millis(ms)),
            r => return r,
        }
    }
    run()
}

/// 只有 Windows 會擋：5＝拒絕存取、32＝共用違規、33＝檔案被鎖住。
fn is_busy(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

fn map_write(e: &io::Error, shown: &Path) -> IoError {
    if is_escape(e) {
        return IoError::new("io.sandbox_denied", shown, e.to_string());
    }
    IoError::from_io(e, shown, true)
}

fn map_read(e: &io::Error, shown: &Path) -> IoError {
    if is_escape(e) {
        return IoError::new("io.sandbox_denied", shown, e.to_string());
    }
    IoError::from_io(e, shown, false)
}

fn is_escape(e: &io::Error) -> bool {
    let msg = e.to_string();
    msg.contains("outside of the filesystem sandbox") || msg.contains("a path led outside")
}

/// 程式設定資料夾的寫入能力（sandbox-paths §4；settings §2、§6）：只給設定模組。
///
/// 以設定資料夾為根（cap-std），連結出界就拒；寫入一律「暫存檔 → fsync → 改名取代」；
/// 目標本身是連結時不寫（settings §6）。名稱最多兩層（例：`records/audio.json`）。
pub struct ConfigDir {
    root: Dir,
    real: PathBuf,
}

impl fmt::Debug for ConfigDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfigDir")
            .field("dir", &self.real)
            .finish()
    }
}

/// 設定資料夾裡的檔案鎖（作業系統的檔案鎖）；放掉這個值就解鎖。
#[derive(Debug)]
pub struct ConfigLock {
    _file: std::fs::File,
}

impl ConfigDir {
    /// 打開設定資料夾；`create` 時先建立（含中間層）。
    pub fn open(path: &Path, create: bool) -> Result<ConfigDir, IoError> {
        if create {
            std::fs::create_dir_all(path).map_err(|e| IoError::from_io(&e, path, true))?;
        }
        let real = std::fs::canonicalize(path).map_err(|e| IoError::from_io(&e, path, false))?;
        let meta = std::fs::metadata(&real).map_err(|e| IoError::from_io(&e, path, false))?;
        if !meta.is_dir() {
            return Err(IoError::new(
                "io.not_regular_file",
                path,
                "settings folder is not a directory",
            ));
        }
        let root = Dir::open_ambient_dir(&real, ambient_authority())
            .map_err(|e| IoError::from_io(&e, path, false))?;
        Ok(ConfigDir { root, real })
    }

    /// 設定資料夾的實際路徑。
    pub fn path(&self) -> &Path {
        &self.real
    }

    /// 清掉中斷留下的暫存檔（同 [`sweep_temps`]）：設定資料夾本身與它的下一層。回傳刪了幾個。
    pub fn sweep_temps(&self) -> usize {
        let now = std::time::SystemTime::now();
        let mut n = sweep_temps_in(&self.root, now);
        if let Ok(entries) = self.root.entries() {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir())
                    && let Ok(sub) = self.root.open_dir(e.file_name())
                {
                    n += sweep_temps_in(&sub, now);
                }
            }
        }
        n
    }

    fn rel(&self, name: &str) -> Result<PathBuf, IoError> {
        let shown = self.real.join(name);
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() > 2 {
            return Err(IoError::new("io.invalid_name", &shown, "too many levels"));
        }
        let mut rel = PathBuf::new();
        for part in parts {
            check_name(part).map_err(|d| IoError::new("io.invalid_name", &shown, d))?;
            rel.push(part);
        }
        Ok(rel)
    }

    /// 讀設定資料夾裡的一個檔：最多 `max_bytes` 位元組。
    pub fn read(&self, name: &str, max_bytes: u64) -> Result<Vec<u8>, ReadFailure> {
        let rel = self.rel(name).map_err(ReadFailure::Io)?;
        let shown = self.real.join(&rel);
        let file = self
            .root
            .open(&rel)
            .map_err(|e| ReadFailure::Io(map_read(&e, &shown)))?;
        let meta = file
            .metadata()
            .map_err(|e| ReadFailure::Io(IoError::from_io(&e, &shown, false)))?;
        if !meta.is_file() {
            return Err(ReadFailure::Io(IoError::new(
                "io.not_regular_file",
                &shown,
                "not a regular file",
            )));
        }
        if meta.len() > max_bytes {
            return Err(ReadFailure::TooLarge {
                limit: max_bytes,
                actual: meta.len(),
            });
        }
        let mut buf = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| ReadFailure::Io(IoError::from_io(&e, &shown, false)))?;
        let got = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if got > max_bytes {
            return Err(ReadFailure::TooLarge {
                limit: max_bytes,
                actual: got,
            });
        }
        Ok(buf)
    }

    /// 這個名稱是不是連結（settings §6：連結不寫）。
    pub fn is_link(&self, name: &str) -> Result<bool, IoError> {
        let rel = self.rel(name)?;
        Ok(self
            .root
            .symlink_metadata(&rel)
            .is_ok_and(|m| m.file_type().is_symlink()))
    }

    /// 原子寫入：暫存檔只能新建 → 寫完、fsync → 改名取代。目標是連結或資料夾時拒絕。
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<(), IoError> {
        let rel = self.rel(name)?;
        let shown = self.real.join(&rel);
        let Some(file_name) = rel.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return Err(IoError::new("io.invalid_name", &shown, "no file name"));
        };
        check_new_name(&file_name).map_err(|d| IoError::new("io.invalid_name", &shown, d))?;
        if let Ok(m) = self.root.symlink_metadata(&rel) {
            if m.file_type().is_symlink() {
                return Err(IoError::new(
                    "io.sandbox_denied",
                    &shown,
                    "the target is a link; it is not written",
                ));
            }
            if m.is_dir() {
                return Err(IoError::new(
                    "io.is_directory",
                    &shown,
                    "target is a directory",
                ));
            }
        }
        let parent = rel.parent().map(Path::to_path_buf).unwrap_or_default();
        if !parent.as_os_str().is_empty() {
            self.root
                .create_dir_all(&parent)
                .map_err(|e| map_write(&e, &shown))?;
        }
        let (tmp_rel, mut file) = create_temp_in(&self.root, &parent, &file_name, &shown)?;
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(e) = written {
            let _ = self.root.remove_file(&tmp_rel);
            return Err(map_write(&e, &shown));
        }
        if let Err(e) = patient(|| self.root.rename(&tmp_rel, &self.root, &rel)) {
            let _ = self.root.remove_file(&tmp_rel);
            return Err(map_write(&e, &shown));
        }
        Ok(())
    }

    /// 改名（壞掉的設定檔改名保留，settings §5）；`to` 已存在時失敗，不覆寫。
    pub fn rename_new(&self, from: &str, to: &str) -> Result<(), IoError> {
        let from_rel = self.rel(from)?;
        let to_rel = self.rel(to)?;
        let shown = self.real.join(&to_rel);
        if self.root.symlink_metadata(&to_rel).is_ok() {
            return Err(IoError::new(
                "io.write_failed",
                &shown,
                "target already exists",
            ));
        }
        self.root
            .rename(&from_rel, &self.root, &to_rel)
            .map_err(|e| map_write(&e, &shown))
    }

    /// 刪掉設定資料夾裡的一個檔（「執行中」記號，dialogs §3.2）。資料夾不刪；連結只刪連結本身、不跟過去。
    pub fn remove(&self, name: &str) -> Result<(), IoError> {
        let rel = self.rel(name)?;
        let shown = self.real.join(&rel);
        let meta = self
            .root
            .symlink_metadata(&rel)
            .map_err(|e| IoError::from_io(&e, &shown, false))?;
        if meta.is_dir() {
            return Err(IoError::new(
                "io.is_directory",
                &shown,
                "target is a directory",
            ));
        }
        self.root
            .remove_file(&rel)
            .map_err(|e| map_write(&e, &shown))
    }

    /// 拿檔案鎖（settings §6）：最多等 `wait`，拿不到回 `io.locked`。
    pub fn lock(&self, name: &str, wait: std::time::Duration) -> Result<ConfigLock, IoError> {
        let rel = self.rel(name)?;
        let shown = self.real.join(&rel);
        if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.root
                .create_dir_all(parent)
                .map_err(|e| map_write(&e, &shown))?;
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true);
        // 「沒有就建」在兩個行程同時建同一個鎖檔時，macOS 上偶爾回「不存在」（那裡 cap-std 沒有核心的路徑限制可用，
        // 自己一段一段開；例：兩個程式同時存設定，一邊拿到 io.not_found）→ 短暫重試；其他錯誤照舊回報
        let mut tries = 0;
        let file = loop {
            match self.root.open_with(&rel, &opts) {
                Ok(f) => break f.into_std(),
                Err(e) if e.kind() == io::ErrorKind::NotFound && tries < LOCK_OPEN_RETRIES => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(map_write(&e, &shown)),
            }
        };
        let start = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(ConfigLock { _file: file }),
                // 看得勤一點：另一個程式連續寫好幾次時，中間放開的空檔很短
                Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < wait => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(IoError::new(
                        "io.locked",
                        &shown,
                        "locked by another program",
                    ));
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(IoError::from_io(&e, &shown, true));
                }
            }
        }
    }
}

/// 讀任何可讀的檔（§2）：最多 `max_bytes` 位元組，超過回 `TooLarge`。
pub fn read_any(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ReadFailure> {
    check_read_path(path).map_err(ReadFailure::Io)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc_o_nonblock());
    }
    let file = opts
        .open(path)
        .map_err(|e| ReadFailure::Io(IoError::from_io(&e, path, false)))?;
    let meta = file
        .metadata()
        .map_err(|e| ReadFailure::Io(IoError::from_io(&e, path, false)))?;
    if meta.is_dir() {
        return Err(ReadFailure::Io(IoError::new(
            "io.is_directory",
            path,
            "path is a directory",
        )));
    }
    if !meta.is_file() {
        return Err(ReadFailure::Io(IoError::new(
            "io.not_regular_file",
            path,
            "not a regular file",
        )));
    }
    if meta.len() > max_bytes {
        return Err(ReadFailure::TooLarge {
            limit: max_bytes,
            actual: meta.len(),
        });
    }
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| ReadFailure::Io(IoError::from_io(&e, path, false)))?;
    let got = u64::try_from(buf.len()).unwrap_or(u64::MAX);
    if got > max_bytes {
        return Err(ReadFailure::TooLarge {
            limit: max_bytes,
            actual: got,
        });
    }
    Ok(buf)
}

/// 讀任何可讀的檔、**不跟隨連結**（樣式包）：路徑本身是符號連結、目錄連結（junction）或其他重新
/// 剖析點時回 `io.link`，不讀它指到的東西。開檔與檢查是同一個控制代碼（開了才看它是什麼），沒有「先看再開」的空檔。
pub fn read_nofollow_any(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ReadFailure> {
    check_read_path(path).map_err(ReadFailure::Io)?;
    let file = open_nofollow(path).map_err(ReadFailure::Io)?;
    let meta = file
        .metadata()
        .map_err(|e| ReadFailure::Io(IoError::from_io(&e, path, false)))?;
    if meta.len() > max_bytes {
        return Err(ReadFailure::TooLarge {
            limit: max_bytes,
            actual: meta.len(),
        });
    }
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| ReadFailure::Io(IoError::from_io(&e, path, false)))?;
    let got = u64::try_from(buf.len()).unwrap_or(u64::MAX);
    if got > max_bytes {
        return Err(ReadFailure::TooLarge {
            limit: max_bytes,
            actual: got,
        });
    }
    Ok(buf)
}

/// 打開一般檔案、不跟隨連結（見 [`read_nofollow_any`]）。
fn open_nofollow(path: &Path) -> Result<std::fs::File, IoError> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT：打開連結本身、不走到它指的地方
        opts.custom_flags(0x0020_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW：路徑最後一段是連結時開檔失敗（ELOOP）。值照平台（見 O_NOFOLLOW）
        opts.custom_flags(libc_o_nonblock() | O_NOFOLLOW);
    }
    let link = || IoError::new("io.link", path, "path is a link");
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(_) if is_link_any(path) => return Err(link()),
        // Windows 上資料夾用一般的開檔會被拒（沒有 FILE_FLAG_BACKUP_SEMANTICS）
        Err(_) if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) => {
            return Err(IoError::new("io.is_directory", path, "path is a directory"));
        }
        Err(e) => return Err(IoError::from_io(&e, path, false)),
    };
    let meta = file
        .metadata()
        .map_err(|e| IoError::from_io(&e, path, false))?;
    if meta.file_type().is_symlink() || is_reparse_point(&meta) {
        return Err(link());
    }
    if meta.is_dir() {
        return Err(IoError::new("io.is_directory", path, "path is a directory"));
    }
    if !meta.is_file() {
        return Err(IoError::new(
            "io.not_regular_file",
            path,
            "not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_REPARSE_POINT
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

/// 打開任何可讀的一般檔案、唯讀：給要邊讀邊走的讀取器用（例：用音訊程式庫讀內嵌歌詞的標籤）。
/// 路徑照 [`read_any`] 同一套檢查；資料夾、管道等不是一般檔案的拒絕。
pub fn open_read_any(path: &Path) -> Result<std::fs::File, IoError> {
    check_read_path(path)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc_o_nonblock());
    }
    let file = opts
        .open(path)
        .map_err(|e| IoError::from_io(&e, path, false))?;
    let meta = file
        .metadata()
        .map_err(|e| IoError::from_io(&e, path, false))?;
    if meta.is_dir() {
        return Err(IoError::new("io.is_directory", path, "path is a directory"));
    }
    if !meta.is_file() {
        return Err(IoError::new(
            "io.not_regular_file",
            path,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// 讀任何可讀的一般檔案的開頭最多 `max_bytes` 位元組（比較長的不算錯；例：只看 ID3v2 標籤）。
pub fn read_head_any(path: &Path, max_bytes: u64) -> Result<Vec<u8>, IoError> {
    let file = open_read_any(path)?;
    let mut buf = Vec::new();
    file.take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| IoError::from_io(&e, path, false))?;
    Ok(buf)
}

/// 列出任何可讀的資料夾（唯讀；外掛的搜尋路徑用，extension-and-abi §2.1）。不跟隨連結，連結照連結列出。
pub fn list_any(path: &Path) -> Result<Vec<DirEntryInfo>, IoError> {
    check_read_path(path)?;
    let iter = std::fs::read_dir(path).map_err(|e| IoError::from_io(&e, path, false))?;
    let mut out = Vec::new();
    for entry in iter {
        let entry = entry.map_err(|e| IoError::from_io(&e, path, false))?;
        let ft = entry
            .file_type()
            .map_err(|e| IoError::from_io(&e, path, false))?;
        out.push(DirEntryInfo {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: ft.is_dir(),
            is_link: ft.is_symlink(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// 路徑本身是不是連結（不跟隨）。不存在時回 `false`。
pub fn is_link_any(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// 路徑本身是不是一般的檔（不跟隨連結）。不存在時回 `false`。
pub fn is_file_any(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// 這個路徑是資料夾嗎（不跟隨連結）。
pub fn is_dir_any(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// 這個路徑有東西嗎（檔案、資料夾、連結都算；不跟隨連結）。
pub fn exists_any(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// 一般檔案有多大（不跟隨連結；不是一般檔案時回錯誤）。
pub fn file_size_any(path: &Path) -> Result<u64, IoError> {
    let m = std::fs::symlink_metadata(path).map_err(|e| IoError::from_io(&e, path, false))?;
    if m.file_type().is_file() {
        Ok(m.len())
    } else {
        Err(IoError::new(
            "io.not_regular_file",
            path,
            "not a regular file",
        ))
    }
}

/// 寫入時的系統錯誤 → [`IoError`]（自己拿著檔案寫的地方用；見 [`Sandbox::write_atomic_with`]）。
pub(crate) fn write_error(e: &io::Error, shown: &Path) -> IoError {
    map_write(e, shown)
}

/// 列目錄的一項。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
}

/// O_NOFOLLOW 與 O_NONBLOCK 的值（核心不直接依賴 libc；照 libc 0.2.191 的各平台定義）。值由**作業系統家族與架構**
/// 一起決定：Linux／Android 的 arm、aarch64 的 O_NOFOLLOW 是 0o100000，x86、x86_64、riscv64 是 0o400000（arm 那邊的
/// 0o400000 是 O_LARGEFILE——開檔照樣成功、連結照樣跟，保護會靜默失效）；macOS 與其他 BSD 是 0x100、O_NONBLOCK 0x4；
/// Solaris 系的 O_NONBLOCK 又不一樣。只列核對過的組合，其他 Unix 一律編不過，不讓它拿別家的值。
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "aarch64", target_arch = "arm")
))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86", target_arch = "x86_64", target_arch = "riscv64")
))]
const O_NOFOLLOW: i32 = 0o400_000;
#[cfg(all(
    unix,
    not(target_os = "macos"),
    not(all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv64"
        )
    ))
))]
compile_error!("這個平台的 O_NOFOLLOW、O_NONBLOCK 還沒核對（sandbox.rs），請照 libc 的定義補上");

/// O_NONBLOCK：打開管道時不卡住（§2）。Linux／Android 上面列的架構都是 0o4000；macOS 是 0x4。
#[cfg(unix)]
fn libc_o_nonblock() -> i32 {
    if cfg!(target_os = "macos") {
        0x0004
    } else {
        0o4000
    }
}

fn random_suffix() -> Result<String, IoError> {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b)
        .map_err(|e| IoError::new("io.write_failed", Path::new(""), e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// 從 `path` 往上找，回傳第一個和 `target` 是同一個資料夾（檔案識別碼相同）的祖先。
fn ancestor_matching(path: &Path, target: &Path) -> Option<PathBuf> {
    let target_id = same_file::Handle::from_path(target).ok()?;
    path.ancestors()
        .find(|a| same_file::Handle::from_path(a).is_ok_and(|h| h == target_id))
        .map(Path::to_path_buf)
}

/// `a` 在 `b` 之內（含相等）？兩者都要存在。
fn is_within(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => ancestor_matching(&a, &b).is_some(),
        _ => false,
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (
        same_file::Handle::from_path(a),
        same_file::Handle::from_path(b),
    ) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// 選工作目錄之前的檢查（design/dialogs §3「選擇／變更工作目錄」；`settings.workdir_unavailable`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkdirCheck {
    /// 可以用（已實際建一個暫存檔再刪掉，確認寫得進去）。
    Ok,
    /// 不存在（例：外接碟拔掉）。
    Missing,
    /// 不是資料夾。
    NotDirectory,
    /// 擋下：等於、包含或位於程式設定資料夾（`settings_folder`）、程式資料夾（`program_folder`）之內，
    /// 或和外掛搜尋路徑互相包含（`plugin_path`）。
    Denied(&'static str),
    /// 磁碟根目錄、家目錄、系統資料夾：要你確認（確認後帶 `broad_confirmed` 再檢查一次）。
    NeedsConfirm,
    /// 寫不進去（唯讀、權限）；附細節。
    ReadOnly(String),
}

/// 檢查一個資料夾能不能當工作目錄；只建立再刪掉一個暫存檔，不留下任何東西。
pub fn check_workdir(path: &Path, policy: &Policy) -> WorkdirCheck {
    let Ok(real) = std::fs::canonicalize(path) else {
        return WorkdirCheck::Missing;
    };
    if !std::fs::metadata(&real).is_ok_and(|m| m.is_dir()) {
        return WorkdirCheck::NotDirectory;
    }
    if let Some(d) = &policy.config_dir
        && overlaps_settings(&real, d, cfg!(target_os = "android"))
    {
        return WorkdirCheck::Denied("settings_folder");
    }
    if let Some(d) = &policy.program_dir
        && (is_within(&real, d) || is_within(d, &real))
    {
        return WorkdirCheck::Denied("program_folder");
    }
    if policy
        .plugin_dirs
        .iter()
        .any(|p| is_within(&real, p) || is_within(p, &real))
    {
        return WorkdirCheck::Denied("plugin_path");
    }
    if !policy.broad_confirmed && is_broad(&real) {
        return WorkdirCheck::NeedsConfirm;
    }
    match Sandbox::open(&real, policy).and_then(|sb| sb.probe_writable()) {
        Ok(()) => WorkdirCheck::Ok,
        Err(e) => WorkdirCheck::ReadOnly(e.to_string()),
    }
}

/// 工作目錄和設定資料夾重疊嗎。`app`：Android——App 資料夾同時是設定資料夾，你存的檔放在底下的 [`APP_SAVED`]，
/// 只有它（和它裡面）可以：設定檔都不在那裡。
fn overlaps_settings(real: &Path, config: &Path, app: bool) -> bool {
    // 包含設定資料夾（或就是它）一律不行；`saved/` 是連到別處的連結時也在這裡擋下
    if is_within(config, real) {
        return true;
    }
    is_within(real, config) && !(app && is_within(real, &config.join(APP_SAVED)))
}

/// Android 沒有另外設定工作目錄時，你存的檔放在 App 資料夾的哪個子資料夾（PV-316）。
pub const APP_SAVED: &str = "saved";

/// §3.5：工作目錄的限制。
fn check_workdir_policy(real: &Path, policy: &Policy) -> Result<(), IoError> {
    let denied = |why: &str| Err(IoError::new("io.sandbox_denied", real, why.to_string()));
    if let Some(d) = &policy.config_dir
        && overlaps_settings(real, d, cfg!(target_os = "android"))
    {
        return denied("workdir must not equal, contain or be inside the settings folder");
    }
    if let Some(d) = &policy.program_dir
        && (is_within(real, d) || is_within(d, real))
    {
        return denied("workdir must not equal, contain or be inside the program folder");
    }
    for p in &policy.plugin_dirs {
        if is_within(real, p) || is_within(p, real) {
            return denied("workdir must not contain or be inside a plugin search path");
        }
    }
    if !policy.broad_confirmed && is_broad(real) {
        return denied(
            "workdir is a drive root, home folder or system folder; confirmation required",
        );
    }
    Ok(())
}

/// 根目錄、家目錄、系統資料夾（或在系統資料夾之內）。
fn is_broad(real: &Path) -> bool {
    if real.parent().is_none() {
        return true;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if home.is_some_and(|h| same_dir(real, Path::new(&h))) {
        return true;
    }
    system_dirs().iter().any(|s| is_within(real, s))
}

fn system_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        ["WINDIR", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .iter()
            .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
            .collect()
    } else {
        [
            "/usr",
            "/etc",
            "/bin",
            "/sbin",
            "/lib",
            "/System",
            "/Library",
            "/Applications",
            "/var",
            "/opt",
        ]
        .iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// 讀取端的路徑檢查：Windows 的裝置路徑與保留名稱（§2）。
fn check_read_path(path: &Path) -> Result<(), IoError> {
    let s = path.to_string_lossy();
    if cfg!(windows)
        && (s.starts_with(r"\\.\") || s.to_ascii_uppercase().starts_with(r"\\?\GLOBALROOT"))
    {
        return Err(IoError::new("io.invalid_name", path, "device path"));
    }
    if cfg!(windows) {
        for c in path.components() {
            if let Component::Normal(n) = c
                && is_reserved(&n.to_string_lossy())
            {
                return Err(IoError::new(
                    "io.invalid_name",
                    path,
                    "reserved device name",
                ));
            }
        }
    }
    Ok(())
}

/// 一個路徑元件（檔名或資料夾名）的檢查（§3.3）。所有平台都套用 Windows 的規則：
/// 寫出的檔在 Windows 上也要打得開。
pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." {
        return Err("empty, '.' or '..'".into());
    }
    if let Some(c) = name.chars().find(|c| {
        matches!(c, '\\' | '/' | ':' | '<' | '>' | '"' | '|' | '?' | '*') || (*c as u32) < 0x20
    }) {
        return Err(format!("forbidden character U+{:04X}", c as u32));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("ends with a dot or space".into());
    }
    if is_reserved(name) {
        return Err("reserved device name".into());
    }
    // 檔案系統的上限：Windows 是 255 個 UTF-16 碼元，其他系統是 255 個位元組
    let len = if cfg!(windows) {
        name.encode_utf16().count()
    } else {
        name.len()
    };
    if len > 255 {
        return Err("name too long".into());
    }
    Ok(())
}

/// 新建的檔名不能像 8.3 短名（主檔名含 `~` 加數字），免得撞到既有長檔名的別名（§3.3）。
pub fn check_new_name(name: &str) -> Result<(), String> {
    let stem = name.split('.').next().unwrap_or(name);
    if let Some(pos) = stem.find('~')
        && stem[pos + 1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    {
        return Err("looks like an 8.3 short name".into());
    }
    Ok(())
}

fn is_reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_uppercase();
    const FIXED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if FIXED.contains(&stem.as_str()) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = stem.strip_prefix(prefix)
            && matches!(
                rest,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return true;
        }
    }
    false
}

/// 改名前的設定資料夾整個複製到新位置的結果（[`copy_config_tree`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeCopy {
    /// 複製並核對過的檔數。
    pub files: usize,
    /// 合計位元組。
    pub bytes: u64,
    /// 沒複製的項目：連結、特殊檔、檔案鎖（`*.lock`）。
    pub skipped: usize,
    /// 其中的連結（檔案鎖本來就不必搬，連結要告訴使用者）。
    pub links: usize,
}

/// 搬移時的上限：檔數、合計大小、資料夾深度（使用者字型資料夾 `fonts/` 也在裡面）。
const TREE_MAX_FILES: usize = 20_000;
const TREE_MAX_BYTES: u64 = 4 << 30;
const TREE_MAX_DEPTH: usize = 16;

/// 程式設定資料夾的改名搬移（docs/design/branding.md §4；沙箱的具名例外「程式自己的設定資料夾」，由設定模組呼叫）：
/// 把舊的設定資料夾 `old` 整個**複製**到還不存在的 `new`。
///
/// - 先複製到同一層的暫存資料夾 `<new 的名稱>.migrating`，逐檔核對內容和來源相同後才改名成 `new`；
///   中途失敗就刪掉暫存資料夾、回錯誤，`new` 不會出現半套。
/// - `old` 唯讀不改；連結（含 Windows 的連接點）不跟、特殊檔與檔案鎖不複製（記在 `skipped`）。
/// - `new` 已經存在時拒絕（不覆寫）。
/// - 另一個程式正在搬時等它做完（同一層的 `<new 的名稱>.migrating.lock`；搬好就刪）：不等的話會刪掉它的暫存資料夾，
///   兩邊都失敗。等超過 [`TURN_MAX`] 就不等了，回錯誤（它可能卡住；這一次照舊用原本的資料夾）。
#[allow(clippy::disallowed_methods)]
pub fn copy_config_tree(old: &Path, new: &Path) -> Result<TreeCopy, IoError> {
    let (Some(parent), Some(name)) = (new.parent(), new.file_name()) else {
        return Err(IoError::new("io.invalid_name", new, "no folder name"));
    };
    let queue = parent.join(format!("{}.migrating.lock", name.to_string_lossy()));
    let turn = wait_turn(&queue, new, TURN_MAX)?;
    let done = copy_config_tree_alone(old, new, parent, name);
    // 沒搬成時留著：別人還在等這一個，刪掉的話後來的會另外開一個、和等著的同時搬
    let over = std::fs::symlink_metadata(new).is_ok();
    if turn.is_some() {
        drop(turn);
        if over {
            let _ = std::fs::remove_file(&queue);
        }
    }
    done
}

/// 另一個程式正在搬設定資料夾時最多等多久。
const TURN_MAX: std::time::Duration = std::time::Duration::from_secs(30);

/// 排隊用的檔案鎖。建不了、不支援檔案鎖的地方回 None：照樣搬，只是不排隊。等超過 `most` 回錯誤。
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn wait_turn(
    queue: &Path,
    new: &Path,
    most: std::time::Duration,
) -> Result<Option<std::fs::File>, IoError> {
    if is_link_any(queue) {
        return Ok(None);
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(queue)
    else {
        return Ok(None);
    };
    let start = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < most => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(IoError::new(
                    "io.write_failed",
                    new,
                    "another program is still moving the settings folder",
                ));
            }
            Err(std::fs::TryLockError::Error(_)) => {
                drop(file);
                let _ = std::fs::remove_file(queue);
                return Ok(None);
            }
        }
    }
}

/// [`copy_config_tree`] 輪到自己之後做的事。
#[allow(clippy::disallowed_methods)]
fn copy_config_tree_alone(
    old: &Path,
    new: &Path,
    parent: &Path,
    name: &std::ffi::OsStr,
) -> Result<TreeCopy, IoError> {
    if std::fs::symlink_metadata(new).is_ok() {
        return Err(IoError::new(
            "io.write_failed",
            new,
            "target already exists",
        ));
    }
    let meta = std::fs::symlink_metadata(old).map_err(|e| IoError::from_io(&e, old, false))?;
    if !meta.is_dir() {
        return Err(IoError::new(
            "io.not_regular_file",
            old,
            "the old settings folder is not a directory",
        ));
    }
    let tmp = parent.join(format!("{}.migrating", name.to_string_lossy()));
    // 上一次中斷留下的暫存資料夾：是真的資料夾才清掉（連結不碰）
    if let Ok(m) = std::fs::symlink_metadata(&tmp) {
        if !m.is_dir() {
            return Err(IoError::new(
                "io.write_failed",
                &tmp,
                "a leftover temporary item is not a directory",
            ));
        }
        std::fs::remove_dir_all(&tmp).map_err(|e| IoError::from_io(&e, &tmp, true))?;
    }
    std::fs::create_dir(&tmp).map_err(|e| IoError::from_io(&e, &tmp, true))?;
    let mut report = TreeCopy::default();
    let mut room = TREE_MAX_FILES;
    let done = copy_tree(old, &tmp, 0, &mut report, &mut room)
        .and_then(|()| same_tree(old, &tmp, 0))
        .and_then(|()| {
            patient(|| std::fs::rename(&tmp, new)).map_err(|e| IoError::from_io(&e, new, true))
        });
    if let Err(e) = done {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(report)
}

/// 照名稱排序的目錄項目（不跟連結）。
fn sorted_entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>, IoError> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| IoError::from_io(&e, dir, false))? {
        v.push(e.map_err(|e| IoError::from_io(&e, dir, false))?);
        if v.len() > TREE_MAX_FILES {
            return Err(IoError::new("io.write_failed", dir, "too many files"));
        }
    }
    v.sort_by_key(std::fs::DirEntry::file_name);
    Ok(v)
}

fn skip_in_tree(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".lock")
}

/// `room`：還能再走幾項。檔案、資料夾、略過的都算——大量空的子資料夾一樣會跑很久。
#[allow(clippy::disallowed_methods)]
fn copy_tree(
    src: &Path,
    dst: &Path,
    depth: usize,
    report: &mut TreeCopy,
    room: &mut usize,
) -> Result<(), IoError> {
    if depth > TREE_MAX_DEPTH {
        return Err(IoError::new(
            "io.write_failed",
            src,
            "folders are nested too deeply",
        ));
    }
    for entry in sorted_entries(src)? {
        *room = room
            .checked_sub(1)
            .ok_or_else(|| IoError::new("io.write_failed", src, "too many files"))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| IoError::from_io(&e, &from, false))?;
        if ft.is_symlink() || skip_in_tree(&entry.file_name()) {
            report.skipped += 1;
            report.links += usize::from(ft.is_symlink());
        } else if ft.is_dir() {
            std::fs::create_dir(&to).map_err(|e| IoError::from_io(&e, &to, true))?;
            copy_tree(&from, &to, depth + 1, report, room)?;
        } else if ft.is_file() {
            // 先看大小再複製：超過上限的不先寫一份出來
            let size = entry
                .metadata()
                .map_err(|e| IoError::from_io(&e, &from, false))?
                .len();
            if report.bytes.saturating_add(size) > TREE_MAX_BYTES {
                return Err(IoError::new(
                    "io.write_failed",
                    src,
                    "the folder is too large",
                ));
            }
            // 看過大小之後檔案又變大了：最多寫到上限再多一個位元組，不會一直寫下去
            let room = TREE_MAX_BYTES - report.bytes;
            let n = match copy_up_to(&from, &to, room.saturating_add(1)) {
                // 看的時候是檔案、開的時候是連結：和其他連結一樣不複製
                Err(e) if e.code == "io.link" => {
                    report.skipped += 1;
                    report.links += 1;
                    continue;
                }
                r => r?,
            };
            report.files += 1;
            report.bytes = report.bytes.saturating_add(n);
            if report.bytes > TREE_MAX_BYTES {
                return Err(IoError::new(
                    "io.write_failed",
                    src,
                    "the folder is too large",
                ));
            }
        } else {
            report.skipped += 1;
        }
    }
    Ok(())
}

/// 複製一個檔，最多 `most` 個位元組；回寫了幾個。看過之後被換成連結、管道的不跟過去。
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn copy_up_to(from: &Path, to: &Path, most: u64) -> Result<u64, IoError> {
    use std::io::Read as _;
    let src = open_nofollow(from)?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|e| IoError::from_io(&e, to, true))?;
    std::io::copy(&mut src.take(most), &mut dst).map_err(|e| IoError::from_io(&e, to, true))
}

/// 複製出來的每一個檔都和來源一模一樣（逐段比對內容）。
#[allow(clippy::disallowed_types)]
fn same_tree(src: &Path, copy: &Path, depth: usize) -> Result<(), IoError> {
    if depth > TREE_MAX_DEPTH {
        return Err(IoError::new(
            "io.write_failed",
            copy,
            "folders are nested too deeply",
        ));
    }
    for entry in sorted_entries(copy)? {
        let got = entry.path();
        let want = src.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| IoError::from_io(&e, &got, false))?;
        if ft.is_dir() {
            same_tree(&want, &got, depth + 1)?;
            continue;
        }
        let (mut a, mut b) = (open_nofollow(&want)?, open_nofollow(&got)?);
        let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
        loop {
            let n = read_full(&mut a, &mut x).map_err(|e| IoError::from_io(&e, &want, false))?;
            let m = read_full(&mut b, &mut y).map_err(|e| IoError::from_io(&e, &got, false))?;
            if n != m || x[..n] != y[..m] {
                return Err(IoError::new(
                    "io.write_failed",
                    &got,
                    "the copy differs from the original",
                ));
            }
            if n == 0 {
                break;
            }
        }
    }
    Ok(())
}

/// 讀滿緩衝區（或到檔尾）。
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Android 的 App 資料夾同時是設定資料夾：只有底下的 `saved/`（和它裡面）可以當工作目錄；其他平台照舊全部不行。
    #[test]
    fn only_the_saved_folder_of_the_app_may_sit_inside_the_settings_folder() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp/app-saved");
        for d in ["saved/songs", "state"] {
            std::fs::create_dir_all(app.join(d)).expect("建測試資料夾");
        }
        for (sub, on_android) in [
            ("", true),
            ("..", true),
            ("state", true),
            ("saved", false),
            ("saved/songs", false),
        ] {
            let dir = app.join(sub);
            assert_eq!(overlaps_settings(&dir, &app, true), on_android, "{sub:?}");
            assert!(overlaps_settings(&dir, &app, false), "{sub:?}");
        }
    }

    #[test]
    fn names() {
        assert!(check_name("歌詞.lrc").is_ok());
        for bad in [
            "", ".", "..", "a/b", "a:b", "a?", "a.", "a ", "CON", "con.txt", "COM1", "LPT²",
            "CONOUT$", "x\u{1}",
        ] {
            assert!(check_name(bad).is_err(), "{bad:?} 應該被擋");
        }
        assert!(check_name("COM10").is_ok());
        assert!(check_new_name("ABCDEF~1.LRC").is_err());
        assert!(check_new_name("a~b.lrc").is_ok());
    }
}
