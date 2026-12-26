//! 歌詞資料夾的索引，同一個行程共用一份。
//!
//! 歌詞資料夾沒有個數與層數的上限，建一次索引可能要好幾秒，所以不能每一首、每一個地方都在畫面執行緒重建：
//! - [`fresh`]：剛建不久的直接用，否則重建——只在背景執行緒叫；
//! - [`latest`]：有現成的（資料夾設定一樣）就用，不管多舊；換歌這種不能等的地方用它，找不到歌詞時再用 [`fresh`] 找一次。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use karastella_core::discovery::{Folder, Index, Options};

/// 多久以內建的算剛建的（新放進資料夾的歌詞最多晚這麼久才找得到）。
const FRESH: Duration = Duration::from_secs(5);

struct Built {
    folders: Vec<Folder>,
    exts: Vec<String>,
    at: Instant,
    index: Arc<Index>,
}

static SHELF: Mutex<Option<Built>> = Mutex::new(None);
/// 同時只建一份（建的時候 [`latest`] 照樣拿得到舊的）。
static BUILDING: Mutex<()> = Mutex::new(());

/// 現成的那一份；`within`：只要這麼久以內建的。
fn ready(o: &Options, within: Option<Duration>) -> Option<Arc<Index>> {
    let g = SHELF
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    g.as_ref()
        .filter(|b| b.folders == o.folders && b.exts == o.plugin_exts)
        .filter(|b| within.is_none_or(|w| b.at.elapsed() < w))
        .map(|b| b.index.clone())
}

/// 剛建不久的索引；沒有就在這裡建（要在背景執行緒叫）。
pub(crate) fn fresh(o: &Options) -> Arc<Index> {
    if let Some(i) = ready(o, Some(FRESH)) {
        return i;
    }
    let _one = BUILDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // 等的時候別人剛好建完了
    if let Some(i) = ready(o, Some(FRESH)) {
        return i;
    }
    let index = Arc::new(Index::build(&o.folders, &o.plugin_exts));
    *SHELF
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Built {
        folders: o.folders.clone(),
        exts: o.plugin_exts.clone(),
        at: Instant::now(),
        index: index.clone(),
    });
    index
}

/// 最近建的索引，不管多舊；資料夾設定改了、或還沒建過才在這裡建。
pub(crate) fn latest(o: &Options) -> Arc<Index> {
    ready(o, None).unwrap_or_else(|| fresh(o))
}

/// 歌詞資料夾的內容剛變了（同步完）：下一次重建。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn forget() {
    *SHELF
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// 背景找歌詞時用哪一份索引（[`crate::songlyrics::spawn_lyrics`]）。
#[derive(Clone)]
pub(crate) enum IndexFrom {
    /// 呼叫端自己管的（桌面：設定改了、按「重新搜尋歌詞」才重建）
    #[cfg_attr(target_os = "android", allow(dead_code))]
    This(Arc<Index>),
    /// [`fresh`]：在那條背景執行緒建
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Fresh,
    /// [`latest`]
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Latest,
}

impl IndexFrom {
    pub(crate) fn get(self, o: &Options) -> Arc<Index> {
        match self {
            IndexFrom::This(i) => i,
            IndexFrom::Fresh => fresh(o),
            IndexFrom::Latest => latest(o),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_index_is_reused_until_the_folders_change() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("lyric-index-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("1.lrc"), "").unwrap();
        let of = |p: &std::path::Path| Options {
            folders: vec![Folder {
                path: p.to_path_buf(),
                recursive: true,
            }],
            ..Options::default()
        };
        let first = latest(&of(&a));
        assert_eq!(first.len(), 1);
        // 剛建的：新加的檔還看不到（不重建）；同步完叫 forget 之後才重建
        std::fs::write(a.join("2.lrc"), "").unwrap();
        assert!(Arc::ptr_eq(&first, &fresh(&of(&a))) && Arc::ptr_eq(&first, &latest(&of(&a))));
        forget();
        assert_eq!(latest(&of(&a)).len(), 2);
        // 換了資料夾：不能拿到別的資料夾的索引
        assert_eq!(latest(&of(&b)).len(), 0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
