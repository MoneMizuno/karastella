//! 走訪資料夾的共用做法（docs/spec/folder-scan.md）：
//!
//! - **一起讀**：好幾條執行緒同時讀不同的資料夾（[`Scanner::walk`]）；
//! - **記下來**：讀過的一層（有哪些檔、哪些子資料夾）留著，程式關掉也留著（[`Scanner::load`]、[`Scanner::save`]）；
//! - **先核對再用**：每一層拿出來用之前都先問檔案系統「這個資料夾變過沒有」（[`Stamp`]），只有確定沒變才沿用，
//!   否則重讀。核對不了的磁碟（記憶卡、網路磁碟…）一律重讀——所以不會列出舊的內容。
//!
//! 只列名稱，不讀檔案內容；不跟隨連結與 junction。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::sandbox::{self, ConfigDir, IoError};

/// 同時讀幾個資料夾（實際的核心數更少時照核心數）。
const THREADS: usize = 8;
/// 讀的時候，資料夾上一次變動要在這麼久以前才沿用：剛變過的，同一個時刻（檔案系統的時間沒有那麼細）可能又變一次。
const SETTLE_NS: i64 = 3_000_000_000;
/// 記在設定資料夾的哪個檔（隨時可以刪；看不懂就當沒有）。
pub const STORE: &str = "cache/folders.txt";
const STORE_MAX: u64 = 64 << 20;
const STORE_HEAD: &str = "karastella-folders 1";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 資料夾變過沒有的憑據：任何一項不同＝變過。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// 上一次變動的時刻（1970 年起的奈秒）：檔案系統自己記的那一個，一般程式改不了；裡面新增、刪除、改名都會更新
    pub changed_ns: i64,
    /// 檔案識別碼：同一個路徑換成另一個資料夾時不同
    pub id: u64,
}

/// 問一個資料夾的憑據；核對不了的磁碟回 `None`。
pub type StampOf = fn(&Path) -> Option<Stamp>;

static STAMP_OF: OnceLock<StampOf> = OnceLock::new();

/// Windows 的憑據要用系統函式拿（`karastella_shell::volume`）：程式啟動時設一次。沒設時每次都重讀。
pub fn set_stamp_of(f: StampOf) {
    let _ = STAMP_OF.set(f);
}

/// 沒有另外設時用的那一種憑據（[`set_stamp_of`] 設的函式要在它上面再加條件時用）。
#[must_use]
pub fn native_stamp(dir: &Path) -> Option<Stamp> {
    native::stamp(dir)
}

fn stamp_of(dir: &Path) -> Option<Stamp> {
    match STAMP_OF.get() {
        Some(f) => f(dir),
        None => native::stamp(dir),
    }
}

/// 一個資料夾的這一層（名稱照順序排）。
#[derive(Debug, Default)]
pub struct Level {
    pub files: Vec<String>,
    pub dirs: Vec<String>,
    /// 連結與 junction（不跟隨）
    pub links: Vec<String>,
    /// 這一層的檔名整理成找歌詞用的鍵（用到才算）
    pub(crate) lyrics: OnceLock<crate::discovery::Names>,
}

impl Level {
    /// 名稱裡有換行、或不是正規的文字：不記（寫不進清單檔）。
    fn plain(&self) -> bool {
        self.files
            .iter()
            .chain(&self.dirs)
            .chain(&self.links)
            .all(|n| !n.contains(['\n', '\r', '\u{FFFD}']))
    }
}

#[derive(Clone, Debug)]
struct Known {
    stamp: Stamp,
    /// 什麼時候讀的（1970 年起的奈秒）
    read_ns: i64,
    level: Arc<Level>,
}

impl Known {
    /// 讀的時候已經安定了（見 [`SETTLE_NS`]）。
    fn settled(&self) -> bool {
        self.read_ns.saturating_sub(self.stamp.changed_ns) >= SETTLE_NS
    }
}

fn now_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

/// 走訪的結果（照路徑排）。
#[derive(Debug, Default)]
pub struct Tree {
    pub levels: Vec<(PathBuf, Arc<Level>)>,
    /// 讀不了而略過的子資料夾有幾個
    pub skipped: usize,
}

/// 讀過的資料夾；整個行程共用一份（[`shared`]）。
#[derive(Debug, Default)]
pub struct Scanner {
    known: Mutex<HashMap<PathBuf, Known>>,
    changed: AtomicBool,
    read: AtomicU64,
    reused: AtomicU64,
}

/// 整個行程共用的那一份。
pub fn shared() -> &'static Scanner {
    static SHARED: LazyLock<Scanner> = LazyLock::new(Scanner::default);
    &SHARED
}

struct Queue {
    todo: Vec<PathBuf>,
    /// 正在讀的有幾個
    busy: usize,
    stopped: bool,
    out: Tree,
}

/// 讀完（或中途出錯）時把「正在讀」減掉、叫醒其他人。
struct Busy<'a>(&'a Mutex<Queue>, &'a Condvar);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(self.0).busy -= 1;
        self.1.notify_all();
    }
}

impl Scanner {
    /// 一個資料夾的這一層：確定沒變就用記得的，否則重讀。
    pub fn level(&self, dir: &Path) -> Result<Arc<Level>, IoError> {
        wait_loaded();
        let stamp = stamp_of(dir);
        if let Some(s) = stamp
            && let Some(k) = lock(&self.known).get(dir)
            && k.stamp == s
            && k.settled()
        {
            self.reused.fetch_add(1, Ordering::Relaxed);
            return Ok(k.level.clone());
        }
        // 憑據在讀之前就拿了：讀的時候才變的話，下次核對會不同、重讀
        let read_ns = now_ns();
        let level = Arc::new(read_level(dir)?);
        self.read.fetch_add(1, Ordering::Relaxed);
        let mut known = lock(&self.known);
        match stamp {
            Some(stamp) if level.plain() => {
                let k = Known {
                    stamp,
                    read_ns,
                    level: level.clone(),
                };
                // 第一個還沒寫的：叫醒寫檔的執行緒
                if k.settled() && !self.changed.swap(true, Ordering::Relaxed) {
                    wake_saver();
                }
                known.insert(dir.to_path_buf(), k);
            }
            _ => {
                known.remove(dir);
            }
        }
        Ok(level)
    }

    /// 走訪 `root`（`recursive` 時含子資料夾；`enter` 回 false 的子資料夾名稱不進去）。不限層數與個數。
    /// `root` 自己讀不了是錯誤，更深的讀不了只計數。`stop` 回 true 就停下來、回 `None`。
    pub fn walk(
        &self,
        root: &Path,
        recursive: bool,
        enter: &(dyn Fn(&str) -> bool + Sync),
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Tree>, IoError> {
        if stop() {
            return Ok(None);
        }
        let below = |dir: &Path, l: &Level| -> Vec<PathBuf> {
            if !recursive {
                return Vec::new();
            }
            let inside = l.dirs.iter().filter(|n| enter(n));
            inside.map(|n| dir.join(n)).collect()
        };
        let top = self.level(root)?;
        let queue = Mutex::new(Queue {
            todo: below(root, &top),
            busy: 0,
            stopped: false,
            out: Tree {
                levels: vec![(root.to_path_buf(), top)],
                skipped: 0,
            },
        });
        let wake = Condvar::new();
        let work = || {
            loop {
                let dir = {
                    let mut q = lock(&queue);
                    loop {
                        if q.stopped {
                            return;
                        }
                        if let Some(d) = q.todo.pop() {
                            q.busy += 1;
                            break d;
                        }
                        if q.busy == 0 {
                            return;
                        }
                        q = wake.wait(q).unwrap_or_else(PoisonError::into_inner);
                    }
                };
                let _busy = Busy(&queue, &wake);
                if stop() {
                    lock(&queue).stopped = true;
                    return;
                }
                match self.level(&dir) {
                    Ok(l) => {
                        let next = below(&dir, &l);
                        let mut q = lock(&queue);
                        q.todo.extend(next);
                        q.out.levels.push((dir, l));
                    }
                    Err(_) => lock(&queue).out.skipped += 1,
                }
            }
        };
        let threads = std::thread::available_parallelism()
            .map_or(2, std::num::NonZeroUsize::get)
            .min(THREADS);
        // 沒有子資料夾就不必開執行緒
        if !lock(&queue).todo.is_empty() {
            std::thread::scope(|s| {
                for _ in 1..threads {
                    s.spawn(work);
                }
                work();
            });
        }
        let q = queue.into_inner().unwrap_or_else(PoisonError::into_inner);
        if q.stopped {
            return Ok(None);
        }
        let mut tree = q.out;
        tree.levels.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(Some(tree))
    }

    /// （重讀了幾層, 沿用了幾層）：量測與測試用。
    pub fn counts(&self) -> (u64, u64) {
        (
            self.read.load(Ordering::Relaxed),
            self.reused.load(Ordering::Relaxed),
        )
    }

    // ───────────────────────── 記在設定資料夾

    /// 讀上次記的（看不懂、不完整就當沒有）。拿出來用之前照樣核對。
    pub fn load(&self, dir: &ConfigDir) {
        let Ok(bytes) = dir.read(STORE, STORE_MAX) else {
            return;
        };
        let Some(loaded) = std::str::from_utf8(&bytes).ok().and_then(parse) else {
            return;
        };
        let mut known = lock(&self.known);
        for (p, k) in loaded {
            known.entry(p).or_insert(k);
        }
    }

    /// 上次寫了之後有沒有變。
    pub fn unsaved(&self) -> bool {
        self.changed.load(Ordering::Relaxed)
    }

    /// 寫回設定資料夾（沒變就不寫）。太大時丟掉最久以前讀的。
    pub fn save(&self, dir: &ConfigDir) -> Result<(), IoError> {
        if !self.changed.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        // 另一個程式（Studio、桌面歌詞共用這個檔）這段時間記的一起留著
        self.load(dir);
        let mut all: Vec<(PathBuf, Known)> = lock(&self.known)
            .iter()
            .filter(|(_, k)| k.settled())
            .map(|(p, k)| (p.clone(), k.clone()))
            .collect();
        all.sort_by_key(|(_, k)| std::cmp::Reverse(k.read_ns));
        let text = render(&all, usize::try_from(STORE_MAX).unwrap_or(usize::MAX));
        dir.write_atomic(STORE, text.as_bytes())
    }
}

/// 讀一層（經沙箱，唯讀；[`sandbox::list_any`] 已經照名稱排好）。
fn read_level(dir: &Path) -> Result<Level, IoError> {
    let mut l = Level::default();
    for e in sandbox::list_any(dir)? {
        let into = if e.is_link {
            &mut l.links
        } else if e.is_dir {
            &mut l.dirs
        } else {
            &mut l.files
        };
        into.push(e.name);
    }
    Ok(l)
}

/// 清單檔：第一行是版本；每一層一行 `D<變動時刻> <識別碼> <讀的時刻> <路徑>`，下面是 `F`（檔）、`S`（子資料夾）、
/// `L`（連結）各一行一個；最後一行 `E<層數>`（少了＝沒寫完，整份不要）。
fn render(all: &[(PathBuf, Known)], max: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::from(STORE_HEAD);
    out.push('\n');
    let mut n = 0;
    for (p, k) in all {
        let Some(path) = p.to_str().filter(|s| !s.contains(['\n', '\r'])) else {
            continue;
        };
        let start = out.len();
        let _ = writeln!(
            out,
            "D{} {} {} {path}",
            k.stamp.changed_ns, k.stamp.id, k.read_ns
        );
        for (mark, names) in [
            ('F', &k.level.files),
            ('S', &k.level.dirs),
            ('L', &k.level.links),
        ] {
            for name in names {
                out.push(mark);
                out.push_str(name);
                out.push('\n');
            }
        }
        // 留一點給最後一行
        if out.len() + 32 > max {
            out.truncate(start);
            break;
        }
        n += 1;
    }
    let _ = writeln!(out, "E{n}");
    out
}

fn parse(text: &str) -> Option<Vec<(PathBuf, Known)>> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    if lines.next()? != STORE_HEAD {
        return None;
    }
    let mut out: Vec<(PathBuf, Stamp, i64, Level)> = Vec::new();
    let mut ended = false;
    for line in lines {
        if ended {
            return None;
        }
        let rest = line.get(1..)?;
        match line.as_bytes().first()? {
            b'D' => {
                let mut f = rest.splitn(4, ' ');
                let stamp = Stamp {
                    changed_ns: f.next()?.parse().ok()?,
                    id: f.next()?.parse().ok()?,
                };
                let read_ns = f.next()?.parse().ok()?;
                out.push((PathBuf::from(f.next()?), stamp, read_ns, Level::default()));
            }
            b'F' => out.last_mut()?.3.files.push(rest.to_string()),
            b'S' => out.last_mut()?.3.dirs.push(rest.to_string()),
            b'L' => out.last_mut()?.3.links.push(rest.to_string()),
            b'E' if rest.parse() == Ok(out.len()) => ended = true,
            _ => return None,
        }
    }
    ended.then(|| {
        out.into_iter()
            .map(|(p, stamp, read_ns, level)| {
                let level = Arc::new(level);
                (
                    p,
                    Known {
                        stamp,
                        read_ns,
                        level,
                    },
                )
            })
            .collect()
    })
}

/// 對每一項做 `work`，好幾條執行緒一起（一項一項拿，順序不一定）；`stop` 回 true 就不再拿新的。做完才回來。
pub fn each<T: Sync>(items: &[T], stop: &(dyn Fn() -> bool + Sync), work: &(dyn Fn(&T) + Sync)) {
    each_in(THREADS, items, stop, work);
}

/// 同 [`each`]，最多 `most` 條執行緒（每一項都要很多記憶體時用少一點）。
pub fn each_in<T: Sync>(
    most: usize,
    items: &[T],
    stop: &(dyn Fn() -> bool + Sync),
    work: &(dyn Fn(&T) + Sync),
) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        while !stop()
            && let Some(x) = items.get(next.fetch_add(1, Ordering::Relaxed))
        {
            work(x);
        }
    };
    let threads = std::thread::available_parallelism()
        .map_or(2, std::num::NonZeroUsize::get)
        .min(most)
        .min(items.len());
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(run);
        }
        run();
    });
}

/// [`files_with`] 的結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeList {
    /// 照路徑排
    pub files: Vec<PathBuf>,
    /// 讀不了而略過的子資料夾有幾個（系統的資料夾常常沒有讀取權限）
    pub skipped: usize,
}

/// 資料夾裡副檔名在 `exts`（小寫、不含點）的檔（批次轉換、多版本對齊的「加入資料夾」；design/dialogs §9.1）。
/// 走法同 [`Scanner::walk`]：不限層數與個數、不跟隨連結；`stop` 回 true 就回 `None`。
pub fn files_with(
    folder: &Path,
    exts: &[String],
    recursive: bool,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Option<TreeList>, IoError> {
    let Some(tree) = shared().walk(folder, recursive, &|_| true, stop)? else {
        return Ok(None);
    };
    let wanted = |n: &str| {
        Path::new(n)
            .extension()
            .is_some_and(|x| exts.contains(&x.to_string_lossy().to_ascii_lowercase()))
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for (dir, l) in &tree.levels {
        files.extend(l.files.iter().filter(|n| wanted(n)).map(|n| dir.join(n)));
    }
    files.sort();
    Ok(Some(TreeList {
        files,
        skipped: tree.skipped,
    }))
}

/// 上次記的還在讀（[`remember_in`] 剛叫）。
static LOADING: AtomicBool = AtomicBool::new(false);

/// 上次記的還在讀時等它一下：剛開程式就走訪，不等的話整個重讀、白記了。最多一秒。
pub(crate) fn wait_loaded() {
    for _ in 0..500 {
        if !LOADING.load(Ordering::Acquire) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// 有新的內容要寫時叫醒寫檔的執行緒（[`remember_in`] 開的）。
static SAVER: OnceLock<Sender<()>> = OnceLock::new();

pub(crate) fn wake_saver() {
    if let Some(tx) = SAVER.get() {
        let _ = tx.send(());
    }
}

/// 開始把 [`shared`] 與 [`crate::facts::shared`] 記在這個設定資料夾：在背景讀上次的，之後有變就在背景寫回（晚兩秒，
/// 一次走訪只寫一次）。程式啟動時叫一次；沒有事的時候不醒來。
pub fn remember_in(config: &Path) {
    let (tx, rx) = std::sync::mpsc::channel();
    if SAVER.set(tx).is_err() {
        return;
    }
    LOADING.store(true, Ordering::Release);
    let config = config.to_path_buf();
    // 發行版每一版不同：算法可能改了，上一版算的不用
    let version = crate::brand::version_label().0;
    let run = move || {
        if let Ok(dir) = ConfigDir::open(&config, false) {
            shared().load(&dir);
            crate::facts::shared().load(&dir, &version);
        }
        LOADING.store(false, Ordering::Release);
        while rx.recv().is_ok() {
            std::thread::sleep(Duration::from_secs(2));
            // 每次重開：不一直占著設定資料夾
            if let Ok(dir) = ConfigDir::open(&config, false) {
                let _ = shared().save(&dir);
                let _ = crate::facts::shared().save(&dir, &version);
            }
        }
    };
    let started = std::thread::Builder::new()
        .name("folder-cache".into())
        .spawn(run);
    if started.is_err() {
        LOADING.store(false, Ordering::Release);
    }
}

#[cfg(unix)]
mod native {
    use super::Stamp;
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use std::sync::Mutex;

    /// 資料夾內容一變就更新變動時刻、而且只有這台在寫的檔案系統。
    const TRUSTED: &[&str] = &[
        "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "tmpfs",
    ];

    pub(super) fn stamp(dir: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(dir).ok()?;
        if !trusted(m.dev()) {
            return None;
        }
        let changed_ns = m
            .ctime()
            .checked_mul(1_000_000_000)?
            .checked_add(m.ctime_nsec())?;
        Some(Stamp {
            changed_ns,
            id: m.ino(),
        })
    }

    /// 這個裝置的檔案系統信不信得過（每個裝置問一次）。
    fn trusted(dev: u64) -> bool {
        static SEEN: Mutex<Option<HashMap<u64, bool>>> = Mutex::new(None);
        let mut g = super::lock(&SEEN);
        *g.get_or_insert_default().entry(dev).or_insert_with(|| {
            let p = Path::new("/proc/self/mountinfo");
            let text = crate::sandbox::read_any(p, 4 << 20).unwrap_or_default();
            reliable(
                &String::from_utf8_lossy(&text),
                dev,
                cfg!(target_os = "android"),
            )
        })
    }

    /// 這個裝置的任何一個掛載點信得過就算（同一個裝置常常掛在好幾個地方，順序不一定）。
    fn reliable(mountinfo: &str, dev: u64, android: bool) -> bool {
        mounts_of(mountinfo, dev).any(|(kind, at)| {
            // Android 的共用儲存空間（內部的那一個）：經 FUSE 看到的變動時刻就是底下 f2fs／ext4 的；記憶卡不算
            TRUSTED.contains(&kind) || (android && kind == "fuse" && at == "/storage/emulated")
        })
    }

    /// `/proc/self/mountinfo` 裡這個裝置的（檔案系統, 掛在哪裡）：`編號 上層 主:次 根 掛載點 … - 種類 來源 …`。
    fn mounts_of(text: &str, dev: u64) -> impl Iterator<Item = (&str, &str)> {
        let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
        let minor = (dev & 0xff) | ((dev >> 12) & 0xffff_ff00);
        let want = format!("{major}:{minor}");
        text.lines().filter_map(move |l| {
            let (left, right) = l.split_once(" - ")?;
            let left: Vec<&str> = left.split(' ').collect();
            (*left.get(2)? == want).then_some(())?;
            Some((right.split(' ').next()?, *left.get(4)?))
        })
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_file_system_is_read_from_mountinfo() {
            let t = "36 35 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
                     40 36 0:33 / /mnt/nas rw - nfs4 nas:/x rw\n";
            let first = |dev| super::mounts_of(t, dev).next();
            assert_eq!(first((8 << 8) | 1), Some(("ext4", "/")));
            assert_eq!(first(33), Some(("nfs4", "/mnt/nas")));
            assert_eq!(first(99), None);
            assert!(super::reliable(t, (8 << 8) | 1, false));
            assert!(!super::reliable(t, 33, false));
        }

        /// Android 平板的掛載表：同一個共用儲存空間掛在四個地方，認得的那一個排在最後；記憶卡也是 FUSE、但不算。
        #[test]
        fn the_shared_storage_is_found_whatever_the_mount_order() {
            let t = "11 10 0:148 / /mnt/installer/0/emulated rw - fuse /dev/fuse rw\n\
                     12 10 0:148 / /mnt/androidwritable/0/emulated rw - fuse /dev/fuse rw\n\
                     13 10 0:148 / /mnt/user/0/emulated rw - fuse /dev/fuse rw\n\
                     14 10 0:148 / /storage/emulated rw master:51 - fuse /dev/fuse rw\n\
                     15 10 0:345 / /storage/1234-5678 rw master:59 - fuse /dev/fuse rw\n";
            assert!(super::reliable(t, 148, true));
            assert!(!super::reliable(t, 148, false));
            assert!(!super::reliable(t, 345, true));
        }
    }
}

#[cfg(not(unix))]
mod native {
    pub(super) fn stamp(_dir: &std::path::Path) -> Option<super::Stamp> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(changed_ns: i64, read_ns: i64, files: &[&str], dirs: &[&str]) -> Known {
        Known {
            stamp: Stamp { changed_ns, id: 7 },
            read_ns,
            level: Arc::new(Level {
                files: files.iter().map(ToString::to_string).collect(),
                dirs: dirs.iter().map(ToString::to_string).collect(),
                ..Level::default()
            }),
        }
    }

    #[test]
    fn the_store_round_trips_and_rejects_a_cut_file() {
        let all = vec![
            (
                PathBuf::from("C:/歌 曲"),
                known(5, 9, &["a b.lrc", "c.flac"], &["下 層"]),
            ),
            (PathBuf::from("C:/空"), known(-1, 9, &[], &[])),
        ];
        let text = render(&all, 1 << 20);
        let back = parse(&text).expect("讀得回來");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].0, all[0].0);
        assert_eq!(back[0].1.stamp, all[0].1.stamp);
        assert_eq!(back[0].1.level.files, ["a b.lrc", "c.flac"]);
        assert_eq!(back[0].1.level.dirs, ["下 層"]);
        // 沒寫完、多了東西、版本不同、亂寫：整份不要
        for cut in 1..text.len() {
            if text.is_char_boundary(cut) {
                assert!(parse(&text[..cut]).is_none(), "{cut}");
            }
        }
        assert!(parse(&format!("{text}Fx\n")).is_none());
        assert!(parse(&text.replacen(" 1\n", " 2\n", 1)).is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn a_full_store_keeps_the_first_ones() {
        let all: Vec<_> = (0..50)
            .map(|i| {
                (
                    PathBuf::from(format!("C:/{i}")),
                    known(0, 9, &["x.lrc"], &[]),
                )
            })
            .collect();
        let text = render(&all, 200);
        let back = parse(&text).expect("放得下的照樣完整");
        assert!(text.len() <= 200 && !back.is_empty() && back.len() < 50);
        assert_eq!(back[0].0, PathBuf::from("C:/0"));
    }

    #[test]
    fn a_folder_that_just_changed_is_not_trusted() {
        assert!(known(0, SETTLE_NS, &[], &[]).settled());
        assert!(!known(0, SETTLE_NS - 1, &[], &[]).settled());
        // 變動時刻在未來（時鐘被調過）：不信
        assert!(!known(100, 0, &[], &[]).settled());
    }
}
