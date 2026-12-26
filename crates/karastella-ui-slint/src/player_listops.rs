//! 清單的其餘操作（design/player §5.9）：長按（或右鍵）的選單卡、多選、排序、手動排序、
//! 改名與新清單的輸入框。播放器模組（`player_ui`）的子模組：用它的狀態（`ST`）與畫面推送函式。
//!
//! - 清單分頁 0＝播放中（播放清單本身），其他＝工作資料夾 `playlists/` 的清單檔（改了就寫回那個檔）。
//! - 選單卡的項目照順序排（「—」是分隔線、也佔一個序號）；按了哪一項由 [`Sheet`] 決定做什麼。
//! - 會改寫清單的操作（刪除清單、排序）先問；排序要的標籤在背景讀，讀好才排、寫回。

use std::path::{Path, PathBuf};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{ST, push_queue, read_info, refresh_lists, save_queue};
use crate::LyricsView;
use crate::player::{self, SortKey, SortMeta};

/// 開著的選單卡是哪一種。
#[derive(Clone, Debug, Default)]
pub(super) enum Sheet {
    #[default]
    None,
    /// 長按清單分頁（第幾個清單，1 起）
    List(usize),
    /// 長按一首（目前分頁裡的第幾首）
    Song(usize),
    /// 長按「你加入的資料夾」那一格（授權網址）
    Folder(String),
    /// 加到哪個清單（要加的歌）
    AddTo(Vec<PathBuf>),
    /// 排序…
    Sort,
    /// 確認刪除清單（第幾個清單，1 起）
    ConfirmDelete(usize),
    /// 確認照這個鍵重排
    ConfirmSort(SortKey, bool),
    /// 顯示與這首的設定…（songmenu）：第一層、漢字當作、間奏門檻、樣式包（代號）
    #[cfg(target_os = "android")]
    Display(Vec<super::songmenu::Item>),
    #[cfg(target_os = "android")]
    SongCjk,
    #[cfg(target_os = "android")]
    SongGap,
    #[cfg(target_os = "android")]
    Skin(Vec<String>),
}

/// 輸入框是做什麼的。
#[derive(Clone, Debug, Default)]
pub(super) enum Prompt {
    #[default]
    None,
    /// 清單改名（第幾個清單，1 起）
    Rename(usize),
    /// 新清單的名稱（要放進去的歌）
    NewList(Vec<PathBuf>),
}

/// 清單操作的狀態（放在播放器的 `State` 裡）。
#[derive(Clone, Debug, Default)]
pub(super) struct ListOps {
    pub sheet: Sheet,
    pub prompt: Prompt,
    /// 多選中：每一首勾了沒（和目前分頁的歌同序）
    pub selecting: bool,
    pub checked: Vec<bool>,
    pub manual_sort: bool,
    /// 上一次照哪個鍵排（再點同一個＝反過來）
    pub last_sort: Option<(SortKey, bool)>,
}

const SORT_KEYS: [(SortKey, &str); 6] = [
    (SortKey::Title, "曲名"),
    (SortKey::Artist, "演出者"),
    (SortKey::Album, "專輯"),
    (SortKey::Path, "路徑"),
    (SortKey::Length, "長度"),
    (SortKey::Sync, "歌詞狀態"),
];

fn tr(s: &str) -> String {
    crate::tc("Player", "", s)
}

/// 目前分頁的歌（播放中＝播放清單；其他＝那個清單檔的內容）。
fn current_items() -> Vec<PathBuf> {
    ST.with(|st| {
        let st = st.borrow();
        if st.list_index == 0 {
            st.queue.items.clone()
        } else {
            st.list_items.clone()
        }
    })
}

/// 目前分頁是哪個清單（播放中＝None）。
fn current_list_name() -> Option<String> {
    ST.with(|st| {
        let st = st.borrow();
        st.list_index
            .checked_sub(1)
            .and_then(|k| st.lists.get(k))
            .map(|l| l.0.clone())
    })
}

/// 目前分頁的歌換成 `items`（播放中＝播放清單照新的順序，目前那首跟著它走；清單＝寫回清單檔）。
fn store_items(
    items: Vec<PathBuf>,
    workdir: Option<&Path>,
    cfg: Option<&Path>,
) -> Result<(), String> {
    match current_list_name() {
        None => {
            ST.with(|st| st.borrow_mut().queue.arrange(items));
            save_queue(cfg, 0);
            Ok(())
        }
        Some(name) => {
            let d = workdir.ok_or_else(|| "no-workdir".to_string())?;
            player::save_m3u8(d, &name, &items, &|_| None)?;
            ST.with(|st| st.borrow_mut().list_items = items);
            Ok(())
        }
    }
}

thread_local! {
    /// 遙控器打開選單卡之前框在哪（關掉後放回去；design/player §6）
    static SHEET_FROM: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

pub(super) fn open_sheet(u: &LyricsView, kind: Sheet, title: &str, items: &[String]) {
    let g = u.global::<crate::Player>();
    ST.with(|st| st.borrow_mut().ops.sheet = kind);
    g.set_sheet_title(title.into());
    g.set_sheet(ModelRc::new(VecModel::from(
        items
            .iter()
            .map(|s| SharedString::from(s.as_str()))
            .collect::<Vec<_>>(),
    )));
    // 置中（觸控：手指在哪都好按）
    let size = u.window().size().to_logical(u.window().scale_factor());
    let rows = items.len() as f32 + 1.0;
    g.set_sheet_x(((size.width - 280.0) / 2.0).max(8.0));
    g.set_sheet_y(((size.height - rows * 44.0) / 2.0).max(8.0));
    // 遙控器開的：框直接落在第一項（分隔線跳過），關掉後回到原本那一格
    if g.get_keys_shown() {
        if g.get_focus_block() != crate::player_focus::id::SHEET {
            SHEET_FROM.with(|c| c.set(Some((g.get_focus_block(), g.get_focus_i()))));
        }
        let first = items.iter().position(|s| s != "—").unwrap_or(0);
        g.set_focus_block(crate::player_focus::id::SHEET);
        g.set_focus_i(i32::try_from(first).unwrap_or(0));
    }
    g.set_sheet_open(true);
}

fn close_sheet(u: &LyricsView) {
    ST.with(|st| st.borrow_mut().ops.sheet = Sheet::None);
    let g = u.global::<crate::Player>();
    g.set_sheet_open(false);
    if let Some((b, i)) = SHEET_FROM.with(std::cell::Cell::take)
        && g.get_keys_shown()
        && g.get_focus_block() == crate::player_focus::id::SHEET
    {
        g.set_focus_block(b);
        g.set_focus_i(i);
    }
}

/// 多選與手動排序的畫面狀態。
fn push_ops(u: &LyricsView) {
    let g = u.global::<crate::Player>();
    let (sel, checked, manual) = ST.with(|st| {
        let st = st.borrow();
        (st.ops.selecting, st.ops.checked.clone(), st.ops.manual_sort)
    });
    let n = checked.iter().filter(|c| **c).count();
    g.set_selecting(sel);
    g.set_checked(ModelRc::new(VecModel::from(checked)));
    g.set_selected_count(crate::tf("Player", "已選 {0} 首", &[&n.to_string()]).into());
    g.set_manual_sort(manual);
}

fn say(u: &LyricsView, msg: &str) {
    u.global::<crate::Player>().set_status(msg.into());
}

/// 「加到清單…」的選單：其他清單＋「新清單…」。
fn open_add_to(u: &LyricsView, items: Vec<PathBuf>) {
    let lists: Vec<String> = ST.with(|st| st.borrow().lists.iter().map(|l| l.0.clone()).collect());
    let mut names = lists;
    names.push("—".into());
    names.push(tr("新清單…"));
    let title = crate::tf("Player", "加到清單（{0} 首）", &[&items.len().to_string()]);
    open_sheet(u, Sheet::AddTo(items), &title, &names);
}

fn open_prompt(u: &LyricsView, kind: Prompt, title: &str, text: &str, ok: &str) {
    let g = u.global::<crate::Player>();
    ST.with(|st| st.borrow_mut().ops.prompt = kind);
    g.set_prompt_title(title.into());
    g.set_prompt_text(text.into());
    g.set_prompt_ok(ok.into());
    g.set_prompt_open(true);
}

/// 移除目前分頁的這幾首（序號由大到小移，序號不會亂）。
fn remove_indexes(u: &LyricsView, mut idx: Vec<usize>, workdir: Option<&Path>, cfg: Option<&Path>) {
    idx.sort_unstable();
    idx.dedup();
    if current_list_name().is_none() {
        ST.with(|st| {
            let mut st = st.borrow_mut();
            for i in idx.into_iter().rev() {
                st.queue.remove(i);
            }
        });
        save_queue(cfg, 0);
    } else {
        let mut items = current_items();
        for i in idx.into_iter().rev() {
            if i < items.len() {
                items.remove(i);
            }
        }
        if let Err(e) = store_items(items, workdir, cfg) {
            say(u, &crate::tf("Player", "無法儲存清單：{0}", &[&e]));
        }
    }
    push_queue(u);
}

/// 歌曲資訊：讀那一首的標籤，放進資訊分頁（換歌時照舊換成新的那首）。
fn show_info(u: &LyricsView, p: PathBuf) {
    let g = u.global::<crate::Player>();
    g.set_side_tab(1);
    g.invoke_set_queue(true);
    let (w, wd, texts) = (
        u.as_weak(),
        std::env::current_dir().ok(),
        crate::tr_snapshot(),
    );
    let wanted = super::INFO_TURN.begin();
    let spawned = std::thread::Builder::new()
        .name("song-info".into())
        .spawn(move || {
            crate::use_tr_snapshot(texts);
            let (lyric, from, file) = super::LyricOf::new(wd).find(&p);
            let sync = lyric.as_ref().map_or(player::Sync::Missing, |l| l.sync);
            let input = read_info(&p, Some(sync), from, lyric, file, 0);
            let _ = slint::invoke_from_event_loop(move || {
                if !wanted() {
                    return;
                }
                ST.with(|st| st.borrow_mut().info = Some(input));
                if let Some(u) = w.upgrade() {
                    super::push_info(&u);
                }
            });
        });
    if let Err(e) = spawned {
        crate::say!("播放器：歌曲資訊讀不了（{e}）");
    }
}

/// 排序要的標籤（曲名、演出者、專輯、長度）；檔案沒變就用記得的。
fn tags_of(p: &std::path::Path) -> SortMeta {
    let read = || {
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        let t = karastella_core::sandbox::open_read_any(p)
            .map(|f| {
                karastella_audio::tags::song_info(
                    Box::new(f),
                    ext.as_deref(),
                    crate::song::TAG_BYTES,
                )
            })
            .unwrap_or_default();
        serde_json::json!([
            t.title.join("、"),
            t.artist.join("、"),
            t.album.join("、"),
            t.duration_ms
        ])
        .to_string()
    };
    let v = karastella_core::facts::shared().get_or("sort-tags-1", p, read);
    let (title, artist, album, length_ms) = serde_json::from_str(&v).unwrap_or_default();
    SortMeta {
        title,
        artist,
        album,
        length_ms,
        ..SortMeta::default()
    }
}

/// 排好的寫回去（`from`、`before`：開始讀標籤時在哪個分頁、有哪些歌）。讀的這段時間換了分頁、清單多了少了歌時不寫、
/// 回 false：排好的是舊的內容，寫下去會蓋掉別的清單檔。
fn store_sorted(
    from: Option<&str>,
    before: &[PathBuf],
    sorted: Vec<PathBuf>,
    workdir: Option<&Path>,
    cfg: Option<&Path>,
) -> Result<bool, String> {
    if current_list_name().as_deref() != from || current_items() != before {
        return Ok(false);
    }
    store_items(sorted, workdir, cfg).map(|()| true)
}

/// 照鍵重排：標籤在背景讀，讀好才排、寫回。
fn sort_now(
    u: &LyricsView,
    key: SortKey,
    reverse: bool,
    workdir: Option<PathBuf>,
    cfg: Option<PathBuf>,
) {
    let (items, from) = (current_items(), current_list_name());
    let syncs: std::collections::HashMap<PathBuf, player::Sync> =
        ST.with(|st| st.borrow().sync.clone());
    let w = u.as_weak();
    say(u, &tr("正在讀取標籤…"));
    let spawned = std::thread::Builder::new()
        .name("list-sort".into())
        .spawn(move || {
            let need_tags = matches!(
                key,
                SortKey::Title | SortKey::Artist | SortKey::Album | SortKey::Length
            );
            // 好幾首一起讀；讀過而檔案沒變的直接用記得的
            let metas = std::sync::Mutex::new(std::collections::HashMap::new());
            karastella_core::scan::each(&items, &|| false, &|p| {
                let mut m = if need_tags {
                    tags_of(p)
                } else {
                    SortMeta::default()
                };
                m.sync = syncs.get(p).copied();
                metas
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(p.clone(), m);
            });
            let metas: std::collections::HashMap<PathBuf, SortMeta> = metas
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut sorted = items.clone();
            player::sort_items(&mut sorted, key, reverse, &|p| {
                metas.get(p).cloned().unwrap_or_default()
            });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(u) = w.upgrade() else {
                    return;
                };
                let (wd, cf) = (workdir.as_deref(), cfg.as_deref());
                match store_sorted(from.as_deref(), &items, sorted, wd, cf) {
                    Ok(true) => say(&u, &tr("已重新排序")),
                    Ok(false) => say(&u, &tr("讀取標籤期間清單已變更，未重新排序。")),
                    Err(e) => say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e])),
                }
                push_queue(&u);
            });
        });
    if let Err(e) = spawned {
        crate::say!("播放器：排序開不起來（{e}）");
    }
}

/// 接上清單操作的回呼（`attach` 每一輪呼叫）。
pub(super) fn wire(ui: &LyricsView, workdir: Option<PathBuf>, cfg: Option<PathBuf>) {
    let g = ui.global::<crate::Player>();
    // 新版一律有：排序…、清單來源那一列（藍圖的 list-ops-ready 同一個開關）
    g.set_list_ops_ready(true);
    // 換了分頁或清單內容：多選與手動排序收起來
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.ops.selecting = false;
        st.ops.manual_sort = false;
        st.ops.checked.clear();
    });
    push_ops(ui);

    let w = ui.as_weak();
    g.on_list_hold(move |i| {
        let Some(u) = w.upgrade() else { return };
        let k = usize::try_from(i).unwrap_or(0);
        // 「播放中」沒有這個選單
        let Some(name) = (k > 0)
            .then(|| ST.with(|st| st.borrow().lists.get(k - 1).map(|l| l.0.clone())))
            .flatten()
        else {
            return;
        };
        open_sheet(
            &u,
            Sheet::List(k),
            &name,
            &[tr("改名…"), tr("複製"), "—".into(), tr("刪除…")],
        );
    });

    let w = ui.as_weak();
    g.on_song_hold(move |i| {
        let Some(u) = w.upgrade() else { return };
        let Ok(k) = usize::try_from(i) else { return };
        let items = current_items();
        let Some(p) = items.get(k) else { return };
        let title = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let remove = if current_list_name().is_some() {
            tr("從這個清單移除")
        } else {
            tr("從播放中移除")
        };
        open_sheet(
            &u,
            Sheet::Song(k),
            &title,
            &[
                tr("下一首播放"),
                tr("加到清單…"),
                remove,
                "—".into(),
                tr("選取多首"),
                tr("歌曲資訊"),
            ],
        );
    });

    // 長按來源格子：你加入的資料夾才有選單（android-flows §4.1）
    let w = ui.as_weak();
    g.on_source_hold(move |i| {
        let Some(u) = w.upgrade() else { return };
        let Some((tree, name)) = usize::try_from(i)
            .ok()
            .and_then(|i| ST.with(|st| super::folder_at(&st.borrow(), i)))
        else {
            return;
        };
        open_sheet(&u, Sheet::Folder(tree), &name, &[tr("從來源移除")]);
    });

    let w = ui.as_weak();
    g.on_sheet_dismiss(move || {
        if let Some(u) = w.upgrade() {
            close_sheet(&u);
        }
    });

    let (w, wd, cf) = (ui.as_weak(), workdir.clone(), cfg.clone());
    g.on_sheet_picked(move |i| {
        let Some(u) = w.upgrade() else { return };
        let k = usize::try_from(i).unwrap_or(usize::MAX);
        let sheet = ST.with(|st| st.borrow().ops.sheet.clone());
        close_sheet(&u);
        match sheet {
            Sheet::None => {}
            #[cfg(target_os = "android")]
            Sheet::Display(items) => {
                if let (Some(d), Some(i)) = (cf.as_deref(), items.get(k)) {
                    super::songmenu::picked(&u, d, *i);
                }
            }
            #[cfg(target_os = "android")]
            Sheet::SongCjk => {
                if let Some(d) = cf.as_deref() {
                    super::songmenu::pick_song(&u, d, Some(k), None);
                }
            }
            #[cfg(target_os = "android")]
            Sheet::SongGap => {
                if let Some(d) = cf.as_deref() {
                    super::songmenu::pick_song(&u, d, None, Some(k));
                }
            }
            #[cfg(target_os = "android")]
            Sheet::Skin(ids) => {
                if let (Some(d), Some(id)) = (cf.as_deref(), ids.get(k)) {
                    super::songmenu::pick_skin(&u, d, id);
                }
            }
            Sheet::Folder(tree) => {
                if k == 0 {
                    super::remove_folder(&u, &tree, wd.clone(), cf.clone());
                }
            }
            Sheet::Song(s) => {
                let items = current_items();
                let Some(p) = items.get(s).cloned() else {
                    return;
                };
                match k {
                    0 => {
                        ST.with(|st| st.borrow_mut().queue.insert_next(std::slice::from_ref(&p)));
                        save_queue(cf.as_deref(), 0);
                        push_queue(&u);
                        say(&u, &tr("排在目前這首後面"));
                    }
                    1 => open_add_to(&u, vec![p]),
                    2 => remove_indexes(&u, vec![s], wd.as_deref(), cf.as_deref()),
                    4 => {
                        ST.with(|st| {
                            let mut st = st.borrow_mut();
                            st.ops.selecting = true;
                            st.ops.manual_sort = false;
                            st.ops.checked = vec![false; items.len()];
                            st.ops.checked[s] = true;
                        });
                        push_ops(&u);
                    }
                    5 => show_info(&u, p),
                    _ => {}
                }
            }
            Sheet::List(l) => {
                let Some(d) = wd.as_deref() else { return };
                let Some(name) = ST.with(|st| st.borrow().lists.get(l - 1).map(|x| x.0.clone()))
                else {
                    return;
                };
                match k {
                    0 => open_prompt(
                        &u,
                        Prompt::Rename(l),
                        &crate::tf("Player", "「{0}」改名", &[&name]),
                        &name,
                        &tr("改名"),
                    ),
                    1 => match player::copy_list(d, &name) {
                        Ok(new) => {
                            refresh_lists(d, Some(&new));
                            push_queue(&u);
                        }
                        Err(e) => say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e])),
                    },
                    3 => open_sheet(
                        &u,
                        Sheet::ConfirmDelete(l),
                        &crate::tf(
                            "Player",
                            "要刪除清單「{0}」嗎？清單中的歌曲不會刪除。",
                            &[&name],
                        ),
                        &[tr("刪除"), tr("取消")],
                    ),
                    _ => {}
                }
            }
            Sheet::ConfirmDelete(l) => {
                let Some(d) = wd.as_deref() else { return };
                if k != 0 {
                    return;
                }
                let Some(name) = ST.with(|st| st.borrow().lists.get(l - 1).map(|x| x.0.clone()))
                else {
                    return;
                };
                match player::delete_list(d, &name) {
                    Ok(()) => {
                        ST.with(|st| st.borrow_mut().list_index = 0);
                        refresh_lists(d, None);
                        push_queue(&u);
                        say(&u, &crate::tf("Player", "已刪除清單「{0}」", &[&name]));
                    }
                    Err(e) => say(&u, &crate::tf("Player", "無法刪除清單：{0}", &[&e])),
                }
            }
            Sheet::AddTo(items) => {
                let lists: Vec<String> =
                    ST.with(|st| st.borrow().lists.iter().map(|l| l.0.clone()).collect());
                if k < lists.len() {
                    let Some(d) = wd.as_deref() else { return };
                    match player::append_to_list(d, &lists[k], &items) {
                        Ok(n) => {
                            refresh_lists(d, None);
                            push_queue(&u);
                            say(
                                &u,
                                &crate::tf(
                                    "Player",
                                    "加到「{0}」：{1} 首",
                                    &[&lists[k], &n.to_string()],
                                ),
                            );
                        }
                        Err(e) => say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e])),
                    }
                    end_selecting(&u);
                } else if k == lists.len() + 1 {
                    open_prompt(
                        &u,
                        Prompt::NewList(items),
                        &tr("新清單的名稱"),
                        "",
                        &tr("建立"),
                    );
                }
            }
            Sheet::Sort => {
                if let Some((key, _)) = SORT_KEYS.get(k) {
                    let reverse = ST
                        .with(|st| st.borrow().ops.last_sort)
                        .is_some_and(|(kk, r)| kk == *key && !r);
                    let what = tr(SORT_KEYS[k].1);
                    open_sheet(
                        &u,
                        Sheet::ConfirmSort(*key, reverse),
                        &crate::tf("Player", "依「{0}」重新排列這個清單的順序？", &[&what]),
                        &[tr("重新排列"), tr("取消")],
                    );
                } else if k == SORT_KEYS.len() + 1 {
                    ST.with(|st| {
                        let mut st = st.borrow_mut();
                        st.ops.manual_sort = !st.ops.manual_sort;
                        st.ops.selecting = false;
                    });
                    push_ops(&u);
                }
            }
            Sheet::ConfirmSort(key, reverse) => {
                if k == 0 {
                    ST.with(|st| st.borrow_mut().ops.last_sort = Some((key, reverse)));
                    sort_now(&u, key, reverse, wd.clone(), cf.clone());
                }
            }
        }
    });

    // 「排序…」走選單指令（player.slint 的 Player.menu("list-sort")）：在 attach 的 on_menu 裡呼叫 open_sort

    let (w, wd, cf) = (ui.as_weak(), workdir.clone(), cfg.clone());
    g.on_select_action(move |what| {
        let Some(u) = w.upgrade() else { return };
        let (items, checked) = (
            current_items(),
            ST.with(|st| st.borrow().ops.checked.clone()),
        );
        let picked: Vec<usize> = checked
            .iter()
            .enumerate()
            .filter(|(_, c)| **c)
            .map(|(i, _)| i)
            .filter(|i| *i < items.len())
            .collect();
        match what.as_str() {
            "add" if !picked.is_empty() => {
                open_add_to(&u, picked.iter().map(|i| items[*i].clone()).collect());
            }
            "remove" if !picked.is_empty() => {
                remove_indexes(&u, picked, wd.as_deref(), cf.as_deref());
                end_selecting(&u);
            }
            "all" => {
                ST.with(|st| st.borrow_mut().ops.checked = vec![true; items.len()]);
                push_ops(&u);
            }
            "cancel" => end_selecting(&u),
            _ => {}
        }
    });

    let (w, wd, cf) = (ui.as_weak(), workdir.clone(), cfg.clone());
    g.on_drag_move(move |from, to| {
        let Some(u) = w.upgrade() else { return };
        let mut items = current_items();
        let n = items.len();
        let (Ok(f), Ok(t)) = (usize::try_from(from), usize::try_from(to.max(0))) else {
            return;
        };
        let t = t.min(n.saturating_sub(1));
        if f >= n || f == t {
            return;
        }
        if current_list_name().is_none() {
            ST.with(|st| st.borrow_mut().queue.move_item(f, t));
            save_queue(cf.as_deref(), 0);
        } else {
            let p = items.remove(f);
            items.insert(t, p);
            if let Err(e) = store_items(items, wd.as_deref(), cf.as_deref()) {
                say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e]));
            }
        }
        push_queue(&u);
    });

    let (w, wd) = (ui.as_weak(), workdir);
    g.on_prompt_done(move |ok| {
        let Some(u) = w.upgrade() else { return };
        let g = u.global::<crate::Player>();
        let kind = ST.with(|st| std::mem::take(&mut st.borrow_mut().ops.prompt));
        let text = g.get_prompt_text().to_string();
        g.set_prompt_open(false);
        if !ok {
            return;
        }
        let Some(d) = wd.as_deref() else {
            say(&u, &tr("無法儲存清單：沒有工作資料夾"));
            return;
        };
        match kind {
            Prompt::None => {}
            Prompt::Rename(l) => {
                let Some(old) = ST.with(|st| st.borrow().lists.get(l - 1).map(|x| x.0.clone()))
                else {
                    return;
                };
                match player::rename_list(d, &old, &text) {
                    Ok(new) => {
                        // 正在播的是從這個清單來的：來源跟著改名
                        ST.with(|st| {
                            let mut st = st.borrow_mut();
                            if st.source.as_deref() == Some(old.as_str()) {
                                st.source = Some(new.clone());
                            }
                        });
                        refresh_lists(d, Some(&new));
                        push_queue(&u);
                    }
                    Err(e) if e == "exists" => say(&u, &tr("已經有同名的清單")),
                    Err(e) => say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e])),
                }
            }
            Prompt::NewList(items) => {
                let Some(clean) = player::clean_list_name(&text) else {
                    return;
                };
                let name = player::unique_list_name(d, &clean);
                match player::append_to_list(d, &name, &items) {
                    Ok(n) => {
                        refresh_lists(d, None);
                        push_queue(&u);
                        say(
                            &u,
                            &crate::tf("Player", "加到「{0}」：{1} 首", &[&name, &n.to_string()]),
                        );
                    }
                    Err(e) => say(&u, &crate::tf("Player", "無法儲存清單：{0}", &[&e])),
                }
                end_selecting(&u);
            }
        }
    });
}

fn end_selecting(u: &LyricsView) {
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.ops.selecting = false;
        st.ops.checked.clear();
    });
    push_ops(u);
}

/// 「排序…」：曲名、演出者、專輯、路徑、長度、歌詞狀態、手動排序（開著時寫「結束手動排序」）。
pub(super) fn open_sort(u: &LyricsView) {
    let manual = ST.with(|st| st.borrow().ops.manual_sort);
    let mut items: Vec<String> = SORT_KEYS.iter().map(|(_, l)| tr(l)).collect();
    items.push("—".into());
    items.push(if manual {
        tr("結束手動排序")
    } else {
        tr("手動排序（拖拉）")
    });
    open_sheet(u, Sheet::Sort, &tr("排序"), &items);
}

/// 多選中點一首：勾或取消（不播）。回 true＝吃掉這一下。
pub(super) fn toggle_if_selecting(u: &LyricsView, i: i32) -> bool {
    let done = ST.with(|st| {
        let mut st = st.borrow_mut();
        if !st.ops.selecting {
            return false;
        }
        if let Some(c) = usize::try_from(i)
            .ok()
            .and_then(|k| st.ops.checked.get_mut(k))
        {
            *c = !*c;
        }
        true
    });
    if done {
        push_ops(u);
    }
    done
}

/// 換了分頁：多選與手動排序收起來。
pub(super) fn reset(u: &LyricsView) {
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.ops.selecting = false;
        st.ops.manual_sort = false;
        st.ops.checked.clear();
    });
    push_ops(u);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 讀標籤時切到別的清單、或清單多了一首：排好的是舊的內容，不寫；沒有變時照寫。
    #[test]
    #[allow(clippy::disallowed_methods, clippy::unwrap_used)]
    fn a_sort_that_comes_back_late_leaves_other_lists_alone() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/list-sort")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = |n: &str| root.join(format!("{n}.mp3"));
        let (a, b) = (vec![file("2"), file("1")], vec![file("9")]);
        let pa = player::save_m3u8(&root, "甲", &a, &|_| None).unwrap();
        let pb = player::save_m3u8(&root, "乙", &b, &|_| None).unwrap();
        let read = |p: &Path| player::read_m3u8(p).unwrap();
        let (a0, b0) = (read(&pa), read(&pb));
        let show = |k: usize, items: &[PathBuf]| {
            ST.with(|st| {
                let mut st = st.borrow_mut();
                st.lists = vec![("甲".into(), pa.clone()), ("乙".into(), pb.clone())];
                st.list_index = k;
                st.list_items = items.to_vec();
            });
        };
        show(1, &a);
        let from = current_list_name();
        let sorted = vec![file("1"), file("2")];
        let store = || store_sorted(from.as_deref(), &a, sorted.clone(), Some(&root), None);
        show(2, &b);
        assert_eq!(store(), Ok(false));
        assert_eq!((read(&pa), read(&pb)), (a0.clone(), b0.clone()));
        show(1, &[file("2"), file("1"), file("3")]);
        assert_eq!(store(), Ok(false));
        assert_eq!(read(&pa), a0);
        show(1, &a);
        assert_eq!(store(), Ok(true));
        let names: Vec<_> = read(&pa)
            .iter()
            .map(|p| p.file_name().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["1.mp3", "2.mp3"]);
        assert_eq!(read(&pb), b0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
