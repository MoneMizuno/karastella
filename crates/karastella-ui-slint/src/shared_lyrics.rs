//! 共用空間的歌詞資料夾（Android「所有檔案存取權」開著時直接讀）。
//!
//! 專案改名以前叫 `kotonoha_lyrics`，現在叫 `karastella_lyrics`：舊的還在、新的還沒有時改名一次（PV-489）。
//! 不直接改資料夾的名稱：Android 那樣做時會鎖住整個共用空間，直到裡面每一個檔在媒體庫裡都更新完（三千個檔要二十幾秒），
//! 期間 App 任何地方碰到共用空間都會停住。改成建好新的資料夾，把檔一個一個搬過去（[`carry`]）：
//! - 在背景做（[`Mover::start`]），App 啟動、從系統設定授權回來時就開始；
//! - 不蓋掉、不刪掉任何檔；兩個資料夾都讀（新的在前面），所以搬到一半被關掉、搬不成、或原本就兩個都有時，歌詞都還在；
//! - 搬到一半時檔案的位置一直在變：畫面執行緒先不找這兩個資料夾（[`Mover::busy`]），開的歌照樣播，搬完再重新載入歌詞；
//!   背景執行緒找歌詞以前先等它搬完（[`Mover::wait`]），清單的歌詞狀態在那之前是「還不知道」，不會寫成找不到。

use karastella_core::discovery::Folder;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

pub(crate) const NEW: &str = "/storage/emulated/0/karastella_lyrics";
/// 改名以前的名稱
pub(crate) const OLD: &str = "/storage/emulated/0/kotonoha_lyrics";

/// 為什麼沒有改名
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// 新的資料夾裡有同名的檔
    Taken,
    /// 沒有寫入的權限
    Denied,
    /// 儲存空間不足
    Full,
    Other(String),
}

impl Why {
    fn of(e: &std::io::Error) -> Why {
        use std::io::ErrorKind::{
            AlreadyExists, DirectoryNotEmpty, PermissionDenied, QuotaExceeded, ReadOnlyFilesystem,
            StorageFull,
        };
        match e.kind() {
            AlreadyExists | DirectoryNotEmpty => Why::Taken,
            PermissionDenied | ReadOnlyFilesystem => Why::Denied,
            StorageFull | QuotaExceeded => Why::Full,
            _ => Why::Other(e.to_string()),
        }
    }

    /// 給人看的說明（`tc`：翻譯）
    pub(crate) fn text(&self, tc: &dyn Fn(&str) -> String) -> String {
        let why = match self {
            Why::Taken => tc("已有同名的檔案"),
            Why::Denied => tc("沒有寫入權限"),
            Why::Full => tc("儲存空間不足"),
            Why::Other(e) => e.clone(),
        };
        tc("無法將歌詞資料夾 kotonoha_lyrics 改名為 karastella_lyrics（{0}）。其中的歌詞仍可正常使用。")
            .replace("{0}", &why)
    }
}

/// 舊的還在（是資料夾，不是連結），新的還沒有、或上次搬到一半（`resume`）：要搬。
/// 兩個原本就都有時不動：可能是使用者自己放的。
pub(crate) fn pending(old: &Path, new: &Path, resume: bool) -> bool {
    std::fs::symlink_metadata(old).is_ok_and(|m| m.is_dir())
        && std::fs::symlink_metadata(new).map_or(true, |m| resume && m.is_dir())
}

/// 把 `old` 裡的檔一個一個搬進 `new`（同樣的子資料夾），搬空的資料夾拿掉。新的那邊有同名的檔就留在原處、最後回 [`Why::Taken`]。
/// `each`：搬每一個檔以前叫一次（測試用來模擬中途失敗）。
///
/// 看過沒有同名的檔之後馬上搬。別的程式剛好在這兩步之間放進同名的檔時會被換掉：共用空間沒有「有同名就不搬」的
/// 單一動作可用，這一瞬間擋不掉。
///
/// 這是工作目錄以外的寫入：明文列舉的具名例外，只在這兩個資料夾之間搬檔，不改內容、不刪檔，已經有同名的就不搬。
#[allow(clippy::disallowed_methods)]
fn carry(old: &Path, new: &Path, each: &mut dyn FnMut() -> std::io::Result<()>) -> Result<(), Why> {
    let fail = |e: std::io::Error| Why::of(&e);
    if std::fs::symlink_metadata(new).is_err() {
        std::fs::create_dir(new).map_err(fail)?;
    }
    let mut left = false;
    for entry in std::fs::read_dir(old).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let (from, to) = (entry.path(), new.join(entry.file_name()));
        let there = std::fs::symlink_metadata(&to);
        if entry.file_type().map_err(fail)?.is_dir() {
            if there.is_ok_and(|m| !m.is_dir()) {
                left = true;
                continue;
            }
            match carry(&from, &to, each) {
                Ok(()) => {}
                Err(Why::Taken) => left = true,
                Err(e) => return Err(e),
            }
        } else if there.is_ok() {
            left = true;
        } else {
            each()
                .and_then(|()| std::fs::rename(&from, &to))
                .map_err(fail)?;
        }
    }
    if left {
        return Err(Why::Taken);
    }
    // 只拿得掉空的資料夾：這中間有人放了新的檔就留著，下次再搬
    let _ = std::fs::remove_dir(old);
    Ok(())
}

/// 搬的狀態：同一個行程一份（[`SHARED`]）。
pub(crate) struct Mover {
    busy: Mutex<bool>,
    done: Condvar,
    /// 搬的時候有人來找過歌詞、跳過了這兩個資料夾：搬完要重新載入
    missed: AtomicBool,
}

pub(crate) static SHARED: Mover = Mover::new();

impl Mover {
    const fn new() -> Mover {
        Mover {
            busy: Mutex::new(false),
            done: Condvar::new(),
            missed: AtomicBool::new(false),
        }
    }

    /// 需要的話在背景搬，搬完（或搬不成）叫 `then`。`resume`：上次搬到一半。回有沒有開始；已經在搬、或不必搬時不做事。
    pub(crate) fn start(
        &'static self,
        old: &Path,
        new: &Path,
        resume: bool,
        then: impl FnOnce(Result<(), Why>) + Send + 'static,
    ) -> bool {
        self.start_with(old, new, resume, |o, n| carry(o, n, &mut || Ok(())), then)
    }

    fn start_with(
        &'static self,
        old: &Path,
        new: &Path,
        resume: bool,
        carry: impl FnOnce(&Path, &Path) -> Result<(), Why> + Send + 'static,
        then: impl FnOnce(Result<(), Why>) + Send + 'static,
    ) -> bool {
        {
            let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
            if *busy || !pending(old, new, resume) {
                return false;
            }
            *busy = true;
        }
        self.missed.store(false, Ordering::SeqCst);
        let (old, new) = (old.to_path_buf(), new.to_path_buf());
        let spawned = std::thread::Builder::new()
            .name("lyrics-move".into())
            .spawn(move || {
                // 中途 panic 也要放行：等的人不能等到永遠
                let free = Free(self);
                let r = carry(&old, &new);
                // 記住的檔案位置是舊的
                crate::lyric_index::forget();
                drop(free);
                then(r);
            });
        if spawned.is_err() {
            drop(Free(self));
        }
        spawned.is_ok()
    }

    /// 正在搬：畫面執行緒先不要找這兩個資料夾。
    pub(crate) fn busy(&self) -> bool {
        *self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 等搬完（只在背景執行緒叫）；沒有在搬就馬上回來。
    pub(crate) fn wait(&self) {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        while *busy {
            busy = self.done.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// 搬的時候找歌詞跳過了這兩個資料夾（問過就清掉）。
    pub(crate) fn take_missed(&self) -> bool {
        self.missed.swap(false, Ordering::SeqCst)
    }

    /// 現在可以找的歌詞資料夾：新的、舊的都放進去（沒有的那一個找的時候會略過），搬到一半停下來也都找得到。正在搬時是空的。
    pub(crate) fn folders(&self, old: &str, new: &str) -> Vec<Folder> {
        if self.busy() {
            self.missed.store(true, Ordering::SeqCst);
            return Vec::new();
        }
        [new, old]
            .into_iter()
            .map(|p| Folder {
                path: PathBuf::from(p),
                recursive: true,
            })
            .collect()
    }

    /// 記住的歌詞檔（「改選歌詞」）現在在哪裡：記的是舊名稱、已經搬走時換成新的。正在搬時回 None（先不要找）。
    pub(crate) fn now_at(&self, path: &Path, old: &str, new: &str) -> Option<PathBuf> {
        let in_old = path.strip_prefix(old);
        if in_old.is_err() && !path.starts_with(new) {
            return Some(path.to_path_buf());
        }
        if self.busy() {
            self.missed.store(true, Ordering::SeqCst);
            return None;
        }
        Some(match in_old {
            Ok(rest) if !path.exists() && Path::new(new).join(rest).exists() => {
                Path::new(new).join(rest)
            }
            _ => path.to_path_buf(),
        })
    }
}

/// 不管怎麼結束都放行
struct Free(&'static Mover);
impl Drop for Free {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.done.notify_all();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    const LONG: Duration = Duration::from_secs(20);

    struct Dirs {
        base: PathBuf,
        old: PathBuf,
        new: PathBuf,
    }
    impl Dirs {
        /// 舊的資料夾裡有兩層、三個歌詞檔
        fn new(name: &str) -> Dirs {
            let base = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/tmp")
                .join(format!("shared-lyrics-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let d = Dirs {
                old: base.join("old_lyrics"),
                new: base.join("new_lyrics"),
                base,
            };
            std::fs::create_dir_all(d.old.join("a/b")).unwrap();
            for (p, t) in [("1.lrc", "一"), ("a/2.lrc", "二"), ("a/b/3.lrc", "三")] {
                std::fs::write(d.old.join(p), t).unwrap();
            }
            d
        }
        fn text(p: &Path) -> &str {
            p.to_str().unwrap()
        }
        fn folders(&self, m: &Mover) -> Vec<Folder> {
            m.folders(Self::text(&self.old), Self::text(&self.new))
        }
        fn audio(&self, name: &str) -> Option<String> {
            // 旁邊沒有同名的歌詞；`..` 拿掉才算本機的路徑
            let base = std::path::absolute(&self.base).ok()?;
            Some(
                base.join(format!("{name}.mp3"))
                    .to_string_lossy()
                    .into_owned(),
            )
        }
        /// 找得到幾個歌詞檔，每一個都讀得出來
        fn found(&self, m: &Mover) -> usize {
            let i = karastella_core::discovery::Index::build(&self.folders(m), &[]);
            let song = |n: &str| karastella_core::discovery::Song {
                path: self.audio(n),
                ..karastella_core::discovery::Song::default()
            };
            let o = karastella_core::discovery::Options {
                folders: self.folders(m),
                ..karastella_core::discovery::Options::default()
            };
            ["1", "2", "3"]
                .iter()
                .filter(|n| {
                    crate::song::candidates(&song(n), &o, &i, None)
                        .iter()
                        .find_map(crate::song::read_candidate)
                        .is_some()
                })
                .count()
        }
    }
    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn mover() -> &'static Mover {
        Box::leak(Box::new(Mover::new()))
    }

    #[test]
    fn moves_once_in_the_background_and_keeps_every_file() {
        let (d, m) = (Dirs::new("once"), mover());
        std::fs::create_dir_all(d.old.join("空的")).unwrap();
        assert_eq!(d.found(m), 3, "搬以前讀舊的");
        let (tx, rx) = channel();
        assert!(m.start(&d.old, &d.new, false, move |r| tx.send(r).unwrap()));
        assert_eq!(rx.recv_timeout(LONG).unwrap(), Ok(()));
        assert!(!m.busy() && !d.old.exists() && d.new.join("空的").is_dir());
        assert_eq!(d.found(m), 3);
        // 沒有要搬的了
        assert!(!m.start(&d.old, &d.new, false, |_| panic!("不必再搬")));
        // 改選歌詞記的是舊的位置：換成新的
        let (old, new) = (Dirs::text(&d.old), Dirs::text(&d.new));
        assert_eq!(
            m.now_at(&d.old.join("a/2.lrc"), old, new),
            Some(d.new.join("a/2.lrc"))
        );
        // 不在這個資料夾裡的、已經不見了的照原樣
        for p in [d.base.join("x.lrc"), d.old.join("沒有.lrc")] {
            assert_eq!(m.now_at(&p, old, new), Some(p));
        }
    }

    #[test]
    fn opening_songs_while_moving_never_waits_and_never_says_missing() {
        let (d, m) = (Dirs::new("open"), mover());
        let ((go, gate), (tx, rx)) = (channel::<()>(), channel());
        let slow = move |o: &Path, n: &Path| {
            gate.recv_timeout(LONG).unwrap();
            carry(o, n, &mut || Ok(()))
        };
        assert!(m.start_with(&d.old, &d.new, false, slow, move |r| tx.send(r).unwrap()));
        // 畫面執行緒：馬上回來、記下要重新載入；正在搬的時候再叫一次不會搬兩次
        assert!(m.busy());
        assert!(d.folders(m).is_empty());
        let (old, new) = (Dirs::text(&d.old), Dirs::text(&d.new));
        assert_eq!(m.now_at(&d.old.join("1.lrc"), old, new), None);
        assert!(!m.start(&d.old, &d.new, true, |_| panic!("搬兩次")));
        // 背景執行緒（清單的歌詞狀態）：等到搬完才回答，答案是找得到
        let (state, states) = channel();
        let (o, n) = (old.to_string(), new.to_string());
        let list = std::thread::spawn(move || {
            m.wait();
            state.send(m.folders(&o, &n).len()).unwrap();
        });
        assert!(states.recv_timeout(Duration::from_millis(200)).is_err());
        go.send(()).unwrap();
        assert_eq!(rx.recv_timeout(LONG).unwrap(), Ok(()));
        assert_eq!(states.recv_timeout(LONG).unwrap(), 2);
        list.join().unwrap();
        assert!(m.take_missed() && !m.take_missed(), "重新載入一次就好");
        assert_eq!(d.found(m), 3);
    }

    #[test]
    fn stopping_half_way_loses_nothing_and_the_next_start_goes_on() {
        // 搬了幾個檔之後停下來（App 被關掉、空間不足）：歌詞都還找得到，下次接著搬
        for done in 0..3 {
            let d = Dirs::new(&format!("half{done}"));
            let mut n = 0;
            let r = carry(&d.old, &d.new, &mut || {
                n += 1;
                if n > done {
                    return Err(std::io::ErrorKind::StorageFull.into());
                }
                Ok(())
            });
            assert_eq!(r, Err(Why::Full));
            let next = mover();
            assert_eq!(d.found(next), 3, "搬了 {done} 個");
            // 沒有記號（使用者自己放的兩個資料夾）：不動
            assert!(!next.start(&d.old, &d.new, false, |_| panic!("不該搬")));
            let (tx, rx) = channel();
            assert!(next.start(&d.old, &d.new, true, move |r| tx.send(r).unwrap()));
            assert_eq!(rx.recv_timeout(LONG).unwrap(), Ok(()));
            assert!(!d.old.exists());
            assert_eq!(d.found(next), 3);
        }
    }

    #[test]
    fn nothing_is_overwritten_and_a_failure_says_why() {
        // 兩邊有同名的檔：兩個都留著，其他的照搬；找的時候新的優先
        let (d, m) = (Dirs::new("taken"), mover());
        std::fs::create_dir_all(d.new.join("a")).unwrap();
        std::fs::write(d.new.join("a/2.lrc"), "新").unwrap();
        assert_eq!(carry(&d.old, &d.new, &mut || Ok(())), Err(Why::Taken));
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(d.new.join("a/2.lrc")), "新");
        assert_eq!(read(d.old.join("a/2.lrc")), "二");
        assert!(d.new.join("1.lrc").is_file() && d.new.join("a/b/3.lrc").is_file());
        assert_eq!(d.found(m), 3);
        assert_eq!(d.folders(m)[0].path, d.new);

        // 搬不成：放行、說得出原因、舊的照舊
        let d = Dirs::new("failed");
        for (kind, why) in [
            (std::io::ErrorKind::PermissionDenied, "沒有寫入權限"),
            (std::io::ErrorKind::StorageFull, "儲存空間不足"),
            (std::io::ErrorKind::AlreadyExists, "已有同名的檔案"),
        ] {
            let (tx, rx) = channel();
            assert!(m.start_with(
                &d.old,
                &d.new,
                false,
                move |_, _| Err(Why::of(&kind.into())),
                move |r| tx.send(r).unwrap()
            ));
            let text = rx
                .recv_timeout(LONG)
                .unwrap()
                .unwrap_err()
                .text(&|s: &str| s.to_string());
            assert!(text.contains(why) && !text.contains("{0}"), "{text}");
            assert!(!m.busy());
            assert_eq!(d.found(m), 3);
        }
        // 搬的程式自己當掉：等的人不會等到永遠
        assert!(m.start_with(&d.old, &d.new, false, |_, _| panic!("測試"), |_| {}));
        m.wait();
        assert_eq!(d.found(m), 3);
    }
}
