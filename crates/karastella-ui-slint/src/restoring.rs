//! 正在還原備份，或復原上次的還原（docs/design/backup-restore.md §3）：一次只能一個。
//!
//! 播放器每隔一段時間把記憶體裡的播放清單寫回紀錄檔；還原期間照寫，會蓋掉剛放回來的那一份。所以從開始還原到
//! 重新讀進記憶體為止都不寫。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// 開始；已經有一個在做時回 false，這次不可以做。
#[must_use]
pub(crate) fn start() -> bool {
    !ON.replace(true)
}

/// 做完、放回來的都讀進記憶體了（或失敗、已經退回）。
pub(crate) fn end() {
    ON.set(false);
}

pub(crate) fn on() -> bool {
    ON.get()
}

/// 背景改檔的那一段拿著它。關掉 App 再打開時行程可能還在、上一次的還原還在做：啟動時的退回要等它，
/// 不然兩邊同時改同一份紀錄。
pub(crate) fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 復原上次的還原時，`id` 那一種的沙箱開在哪裡（`roots`：紀錄裡各種東西的資料夾）：平常是上一層；
/// 歌詞就是整個工作資料夾時（快速打點的自動存檔也直接在它底下）是它自己，第二個值是 true。
pub(crate) fn last_place<'a>(
    roots: &'a BTreeMap<String, PathBuf>,
    id: &str,
) -> Option<(&'a Path, bool)> {
    let at = roots.get(id)?.as_path();
    if id == "lyrics" && roots.get("tap").and_then(|t| t.parent()) == Some(at) {
        return Some((at, true));
    }
    Some((at.parent()?, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_restore_is_undone_where_it_was_put() {
        let roots = |v: [(&str, &str); 4]| -> BTreeMap<String, PathBuf> {
            v.iter().map(|(k, p)| ((*k).into(), p.into())).collect()
        };
        let place = |r: &BTreeMap<String, PathBuf>, id| {
            last_place(r, id).map(|(p, whole)| (p.display().to_string(), whole))
        };
        let at = |p: &str, whole| Some((p.to_string(), whole));
        // 沒有設定工作資料夾
        let r = roots([
            ("lyrics", "/app/saved"),
            ("studio", "/app/saved/autosave"),
            ("tap", "/app/autosave"),
            ("playlists", "/app/playlists"),
        ]);
        assert_eq!(place(&r, "lyrics"), at("/app", false));
        assert_eq!(place(&r, "studio"), at("/app/saved", false));
        assert_eq!(place(&r, "tap"), at("/app", false));
        // 工作資料夾：歌詞是整個資料夾，清單在 App 資料夾
        let r = roots([
            ("lyrics", "/music/work"),
            ("studio", "/music/work/autosave"),
            ("tap", "/music/work/autosave"),
            ("playlists", "/app/playlists"),
        ]);
        assert_eq!(place(&r, "lyrics"), at("/music/work", true));
        assert_eq!(place(&r, "studio"), at("/music/work", false));
        assert_eq!(place(&r, "playlists"), at("/app", false));
        // 較舊的版本：歌詞只收 `saved/`，清單跟著工作資料夾
        let r = roots([
            ("lyrics", "/music/work/saved"),
            ("studio", "/music/work/autosave"),
            ("tap", "/music/work/autosave"),
            ("playlists", "/music/work/playlists"),
        ]);
        assert_eq!(place(&r, "lyrics"), at("/music/work", false));
        assert_eq!(place(&r, "playlists"), at("/music/work", false));
        assert_eq!(place(&r, "skins"), None);
    }

    #[test]
    fn only_one_restore_at_a_time() {
        assert!(!on());
        assert!(start() && on());
        assert!(!start(), "前一個還沒做完");
        assert!(on(), "被擋下來的那一次不影響前一個");
        end();
        assert!(start(), "做完之後可以再做");
        end();
    }
}
