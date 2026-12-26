//! 選歌的搜尋（design/player §5.10）：播放器模組（`player_ui`）的子模組。
//!
//! - 打字停 0.3 秒才搜；範圍跟著路線：資料夾＝音樂資料夾底下全部（含子資料夾）、媒體庫＝全部、清單＝各清單裡的歌。
//! - 比對規則在 `player_search`（全形半形、大小寫、平假名片假名都當一樣；多個詞都要對到）。
//! - 在背景執行緒做（走資料夾、讀歌詞檔）；好了才換上，期間又打了字就丟掉舊的結果。
//! - 結果直接當選歌這一層的列（點了、播放、加到播放清單照常）；副標寫在哪，歌詞對到時寫那一句。
//! - 清除（框右邊的 ×、返回鍵、找不到時的「清除搜尋」）：回到搜尋前那一層。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use slint::ComponentHandle;

use super::{ROOT_NAMES, ST, browse_left, place, push_browse, sync_in_background};
use crate::LyricsView;
use crate::player::{self, Entry};
use crate::player_search::{self, Field, Hit, Query};

/// 搜尋中的狀態（放在播放器的 `State` 裡）。
#[derive(Clone, Debug, Default)]
pub(super) struct Find {
    /// 正在搜的字（空＝沒在搜）
    pub query: String,
    /// 頂端那一行
    pub header: String,
    /// 每一首的副標（在哪、對到的歌詞）
    pub notes: HashMap<PathBuf, String>,
    /// 搜尋前那一層（清除時換回來）
    pub saved: Option<(Vec<Entry>, Vec<super::LibRow>, Option<usize>)>,
    /// 第幾次搜（舊的結果回來時丟掉）
    pub seq: u64,
    /// 第幾次搜尋已經有結果了
    pub done: u64,
}

thread_local! {
    static WAIT: slint::Timer = slint::Timer::default();
}

fn tr(s: &str) -> String {
    crate::tc("Player", "", s)
}

/// 搜尋中嗎。
pub(super) fn active() -> bool {
    ST.with(|st| !st.borrow().find.query.is_empty())
}

/// 歌詞檔：音檔旁同主檔名的 .lrc／.txt（媒體庫、清單的歌用；資料夾的歌在列出時已經找好）。
fn sidecar_of(p: &Path) -> Option<PathBuf> {
    ["lrc", "LRC", "txt"]
        .iter()
        .map(|e| p.with_extension(e))
        .find(|c| c.is_file())
}

/// 一首候選：條目、曲名、演出者、專輯、在哪（副標）、歌詞檔。
struct Cand {
    entry: Entry,
    title: String,
    artist: String,
    album: String,
    place: String,
    lyric: Option<PathBuf>,
}

/// 打了字：0.3 秒後搜（期間再打就重新計時）；清空＝回到搜尋前。
pub(super) fn edited(u: &LyricsView, text: String, workdir: Option<PathBuf>) {
    let w = u.as_weak();
    if text.trim().is_empty() {
        WAIT.with(slint::Timer::stop);
        clear(u);
        return;
    }
    WAIT.with(|t| {
        t.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(300),
            move || {
                if let Some(u) = w.upgrade() {
                    run(&u, text.clone(), workdir.clone());
                }
            },
        );
    });
}

/// 清除搜尋：回到搜尋前那一層。
pub(super) fn clear(u: &LyricsView) {
    let restored = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.find.query.clear();
        st.find.notes.clear();
        st.find.seq += 1;
        CURRENT.store(st.find.seq, std::sync::atomic::Ordering::SeqCst);
        if let Some((entries, lib_rows, selected)) = st.find.saved.take() {
            st.entries = entries;
            st.lib_rows = lib_rows;
            st.selected = selected;
            true
        } else {
            false
        }
    });
    let g = u.global::<crate::Player>();
    g.set_search_text(slint::SharedString::new());
    g.set_browse_empty_text(slint::SharedString::new());
    g.set_browse_empty_action(slint::SharedString::new());
    g.set_browse_loading(false);
    if restored {
        push_browse(u);
    }
}

/// 現在這一次搜尋的編號（和 `st.find.seq` 同步）：背景的那一輪看到換了就停。
static CURRENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 媒體庫查好了、而且正在搜尋：清除搜尋時要回去的那一層換成新的，再照同樣的字重搜。
#[cfg(target_os = "android")]
pub(super) fn library_ready(u: &LyricsView, workdir: Option<PathBuf>, list: impl FnOnce()) {
    let text = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.find.saved = None;
        std::mem::take(&mut st.find.query)
    });
    list();
    run(u, text, workdir);
}

fn run(u: &LyricsView, text: String, workdir: Option<PathBuf>) {
    let Some(q) = Query::new(&text) else {
        clear(u);
        return;
    };
    // 範圍與候選（媒體庫、清單在這裡收；資料夾在背景走）
    let (route, root, lib, lists, seq) = ST.with(|st| {
        let mut st = st.borrow_mut();
        if st.find.saved.is_none() {
            st.find.saved = Some((st.entries.clone(), st.lib_rows.clone(), st.selected));
        }
        st.find.query = text.clone();
        st.find.seq += 1;
        CURRENT.store(st.find.seq, std::sync::atomic::Ordering::SeqCst);
        (
            st.route,
            st.root.clone(),
            st.lib.clone().unwrap_or_default(),
            st.lists.clone(),
            st.find.seq,
        )
    });
    let range = match route {
        1 => tr("媒體庫"),
        2 => tr("清單"),
        _ => crate::tf(
            "Player",
            "{0} 底下",
            &[&root
                .as_deref()
                .map(|r| place(r, root.as_deref()))
                .unwrap_or_default()],
        ),
    };
    u.global::<crate::Player>()
        .set_browse_path(crate::tf("Player", "搜尋「{0}」・{1}…", &[&text, &range]).into());
    // 0.3 秒還沒搜好：清掉舊的那一層、畫讀取中的圖案（快的搜尋不閃一下）
    let w = u.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
        let waiting = ST.with(|st| {
            let mut st = st.borrow_mut();
            let waiting = st.find.seq == seq && st.find.done != seq && !st.find.query.is_empty();
            if waiting {
                st.entries.clear();
                st.lib_rows.clear();
                st.selected = None;
            }
            waiting
        });
        if waiting && let Some(u) = w.upgrade() {
            let path = u.global::<crate::Player>().get_browse_path();
            push_browse(&u);
            let g = u.global::<crate::Player>();
            g.set_browse_path(path);
            g.set_browse_loading(true);
        }
    });
    // 媒體庫還在查：查好時再搜（[`library_ready`]）
    if route == 1 && super::lib_loading() {
        return;
    }
    let w = u.as_weak();
    // 來源的名稱記在畫面的執行緒，帶一份過去（副標的「裝置記憶體 › …」）
    let names = ROOT_NAMES.with(|m| m.borrow().clone());
    let texts = crate::tr_snapshot();
    let wd = workdir.clone();
    let spawned = std::thread::Builder::new()
        .name("player-find".into())
        .spawn(move || {
            crate::use_tr_snapshot(texts);
            ROOT_NAMES.with(|m| *m.borrow_mut() = names);
            let stale = || CURRENT.load(std::sync::atomic::Ordering::SeqCst) != seq;
            let cands: Vec<Cand> = match route {
                1 => lib
                    .iter()
                    .map(|t| Cand {
                        entry: Entry::Song {
                            path: t.path.clone(),
                            lyric: sidecar_of(&t.path),
                        },
                        title: t.title.clone(),
                        artist: t.artist.clone(),
                        album: t.album.clone(),
                        place: [t.artist.as_str(), t.album.as_str()]
                            .iter()
                            .filter(|s| !s.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join("・"),
                        lyric: sidecar_of(&t.path),
                    })
                    .collect(),
                2 => {
                    let mut seen: Vec<PathBuf> = Vec::new();
                    for (_, p) in &lists {
                        for x in player::read_m3u8(p).unwrap_or_default() {
                            if !seen.contains(&x) {
                                seen.push(x);
                            }
                        }
                    }
                    seen.into_iter()
                        .map(|p| Cand {
                            title: stem(&p),
                            artist: String::new(),
                            album: String::new(),
                            place: p
                                .parent()
                                .map(|d| place(d, root.as_deref()))
                                .unwrap_or_default(),
                            lyric: sidecar_of(&p),
                            entry: Entry::Song { path: p, lyric: None },
                        })
                        .collect()
                }
                _ => root
                    .as_deref()
                    .map(|r| player::walk_songs(r, &stale))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| {
                        let (p, lyric) = match &e {
                            Entry::Song { path, lyric } => (path.clone(), lyric.clone()),
                            Entry::LyricOnly { path } => (path.clone(), Some(path.clone())),
                            other => (other.path().to_path_buf(), None),
                        };
                        Cand {
                            title: stem(&p),
                            artist: String::new(),
                            album: String::new(),
                            place: p
                                .parent()
                                .map(|d| place(d, root.as_deref()))
                                .unwrap_or_default(),
                            lyric,
                            entry: e,
                        }
                    })
                    .collect(),
            };
            if stale() {
                return;
            }
            // 和播放時同一份歌詞：照歌詞探索找（改選過的、工作資料夾、音檔旁、歌詞資料夾）。內嵌在音檔裡的不搜——
            // 每一首都要開音檔讀標籤，幾千首要好幾分鐘
            let finder = super::LyricOf::quick(wd);
            // 歌詞要一份一份開檔讀，好幾首一起做；照候選的順序放回去，再排
            let found: std::sync::Mutex<Vec<Hit>> = std::sync::Mutex::default();
            let order: Vec<usize> = (0..cands.len()).collect();
            karastella_core::scan::each(&order, &stale, &|&i| {
                let c = &cands[i];
                let hit = if let Some(field) = q.meta_hit(&c.title, &c.artist, &c.album) {
                    Some((field, None))
                } else {
                    let file = match &c.entry {
                        Entry::Song { path, .. } if finder.chose_embedded(path) => None,
                        Entry::Song { path, .. } => finder.file(path).or_else(|| c.lyric.clone()),
                        _ => c.lyric.clone(),
                    };
                    file.and_then(|l| {
                        let lines = player_search::lyric_lines(&l);
                        let line = q.lyric_hit(lines.iter().map(String::as_str))?;
                        Some((Field::Lyrics, Some(line)))
                    })
                };
                if let Some((field, line)) = hit {
                    found
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(Hit {
                            index: i,
                            field,
                            line,
                        });
                }
            });
            if stale() {
                return;
            }
            let mut hits = found
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            hits.sort_by_key(|h| h.index);
            player_search::sort_hits(&mut hits);
            let (meta, lyr) = player_search::counts(&hits);
            let mut entries: Vec<Entry> = Vec::new();
            let mut notes: HashMap<PathBuf, String> = HashMap::new();
            for h in &hits {
                let c = &cands[h.index];
                let note = match &h.line {
                    Some(line) => {
                        let short: String = line.chars().take(40).collect();
                        if c.place.is_empty() {
                            crate::tf("Player", "歌詞：「{0}」", &[&short])
                        } else {
                            crate::tf("Player", "歌詞：「{0}」・{1}", &[&short, &c.place])
                        }
                    }
                    None => c.place.clone(),
                };
                notes.insert(c.entry.path().to_path_buf(), note);
                entries.push(c.entry.clone());
            }
            let header = if hits.is_empty() {
                crate::tf("Player", "搜尋「{0}」・{1}", &[&text, &range])
            } else {
                crate::tf(
                    "Player",
                    "搜尋「{0}」・{1}：{2} 首（曲名 {3}、歌詞 {4}）",
                    &[&text, &range, &hits.len().to_string(), &meta.to_string(), &lyr.to_string()],
                )
            };
            let todo: Vec<(PathBuf, bool)> = entries
                .iter()
                .filter_map(|e| match e {
                    Entry::Song { path, .. } => Some((path.clone(), true)),
                    Entry::LyricOnly { path } => Some((path.clone(), false)),
                    _ => None,
                })
                .collect();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(u) = w.upgrade() else { return };
                let fresh = ST.with(|st| {
                    let mut st = st.borrow_mut();
                    if st.find.seq != seq || st.find.query.is_empty() {
                        return false;
                    }
                    st.find.done = seq;
                    st.entries = entries;
                    st.lib_rows.clear();
                    st.selected = None;
                    st.find.notes = notes;
                    st.find.header = header;
                    true
                });
                if !fresh {
                    return;
                }
                let g = u.global::<crate::Player>();
                g.set_browse_loading(false);
                if ST.with(|st| st.borrow().entries.is_empty()) {
                    g.set_browse_empty_text(
                        crate::tf(
                            "Player",
                            "找不到「{0}」。搜尋範圍為曲名、演出者、專輯與歌詞內文（歌詞僅搜尋有歌詞檔的歌曲）。",
                            &[&text],
                        )
                        .into(),
                    );
                    g.set_browse_empty_action(tr("清除搜尋").into());
                } else {
                    g.set_browse_empty_text(slint::SharedString::new());
                    g.set_browse_empty_action(slint::SharedString::new());
                }
                push_browse(&u);
                let closed = browse_left();
                sync_in_background(&u, todo, workdir, move || {
                    closed() || CURRENT.load(std::sync::atomic::Ordering::SeqCst) != seq
                });
            });
        });
    if let Err(e) = spawned {
        crate::say!("播放器：搜尋開不起來（{e}）");
    }
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
