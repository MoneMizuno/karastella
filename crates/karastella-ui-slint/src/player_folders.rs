//! 選歌「你加入的資料夾」（android-flows §4.1；A-5 第三步②）。
//!
//! 用系統的選資料夾畫面給的授權（content:// 網址）讀，所以不需要「音樂與音訊」或「所有檔案存取權」。打開時走訪一次
//! （`listTree`）：歌詞檔（4 MB 以內）複製、音檔放 0 位元組的佔位檔，到 App 資料夾的 `folders/<槽>/`（保留子資料夾；
//! 每一段名稱換成沙箱接受的字，[`local_name`]），走訪結果記在 `folders/<槽>.tsv`（本機的相對路徑、大小、網址；重開 App
//! 之後播之前也找得到網址）。要播那一首時才把音檔整個複製過來（[`materialize`]；Java 開讀取串流、一段一段讀，經沙箱寫）；
//! 複製過的音檔合計超過 [`CACHE_LIMIT`] 時，最久沒改過的變回佔位檔（PV-454）。
//! 槽名＝授權的資料夾（含儲存位置的代號）換成安全的字＋網址的雜湊（[`slot_of`]）：不同儲存位置上同名的資料夾不共用。
//! 錯誤回種類（[`FolderError`]），由主執行緒翻譯（翻譯表每個執行緒各一份）。

// 桌面版只用得到名稱與本機路徑；其他是 Android 與測試用的
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// App 資料夾底下放加入的資料夾的地方。
pub(crate) const DIR: &str = "folders";
/// 複製過的音檔合計上限（和專案檔的音檔上限一樣是 2 GiB）。
pub(crate) const CACHE_LIMIT: u64 = 2 << 30;
/// 歌詞檔複製的上限（同歌詞資料夾的同步）。
const LYRIC_MAX: i64 = 4 << 20;
/// 走訪清單最大讀多少（每個檔一行約 250 位元組：放得下一百萬個檔）。
const LISTING_MAX: u64 = 256 << 20;
/// 一次從 Java 讀多少（複製音檔時）。
#[cfg(target_os = "android")]
const CHUNK: usize = 1 << 20;

/// 做不了的原因（由主執行緒照 [`FolderError::text`] 翻譯）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FolderError {
    /// 授權讀不了（收回了、資料夾不在了）
    Unreadable,
    /// 這首在加入的資料夾裡已經找不到（走訪清單沒有它）
    Gone,
    /// 這首讀不了或存不下（授權、空間）
    Copy,
    /// App 資料夾寫不了（沙箱的代碼，例：空間不夠）
    Io(&'static str),
    /// 這個資料夾還在讀（第一次走訪還沒寫完走訪清單）
    Pending,
}

impl FolderError {
    /// 寫給使用者看的那一句（在主執行緒呼叫）。
    pub(crate) fn text(&self) -> String {
        match self {
            FolderError::Unreadable => crate::tc(
                "Player",
                "",
                "無法讀取這個資料夾（存取權限可能已失效，請重新加入）。",
            ),
            FolderError::Gone => crate::tc("Player", "", "在您加入的資料夾中找不到此歌曲。"),
            FolderError::Copy => crate::tc(
                "Player",
                "",
                "無法讀取這首歌曲（存取權限可能已失效，請重新加入資料夾）。",
            ),
            FolderError::Io(code) => crate::tf("Player", "無法寫入 App 資料夾：{0}", &[*code]),
            FolderError::Pending => {
                crate::tc("Player", "", "仍在讀取您加入的資料夾，請稍後再播放。")
            }
        }
    }
}

/// 授權網址最後一段解碼（`…/tree/primary%3AMusic%2FAnime` → `primary:Music/Anime`）。
fn tree_text(tree: &str) -> String {
    let last = tree.rsplit('/').next().unwrap_or(tree);
    String::from_utf8_lossy(&crate::uri::percent_decode(last)).into_owned()
}

/// 一段名稱換成沙箱接受的字（`check_name`、`check_new_name`）：不能用的字元換成 `_`、結尾的點與空白換掉、
/// 保留名稱前面加 `_`；換完還是不行就用雜湊。
pub(crate) fn local_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '~'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
        s.push('_');
        if s.chars().all(|c| c == '_') {
            break;
        }
    }
    if s.is_empty() {
        s.push('_');
    }
    let ok = |x: &str| {
        karastella_core::sandbox::check_name(x).is_ok()
            && karastella_core::sandbox::check_new_name(x).is_ok()
    };
    if !ok(&s) {
        s.insert(0, '_');
    }
    if ok(&s) {
        return s;
    }
    // 保底：主檔名換成雜湊、副檔名保留（音檔照樣是音檔；同一首的歌詞與音檔主檔名相同）
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() && b.chars().all(|c| c.is_ascii_alphanumeric()) => {
            (a, Some(b))
        }
        _ => (name, None),
    };
    match ext {
        Some(e) => format!("_{:08x}.{e}", fnv(stem)),
        None => format!("_{:08x}", fnv(stem)),
    }
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// 這個授權的槽名：資料夾（含儲存位置的代號）換成安全的字＋網址的雜湊。
pub(crate) fn slot_of(tree: &str) -> String {
    let base: String = local_name(&tree_text(tree).replace(['/', ':'], "_"))
        .chars()
        .take(48)
        .collect();
    format!("{base}-{:08x}", fnv(tree))
}

/// 這個授權在 App 資料夾裡的本機資料夾。
pub(crate) fn root_of(workdir: &Path, tree: &str) -> PathBuf {
    workdir.join(DIR).join(slot_of(tree))
}

/// 走訪清單 `folders/<槽>.tsv`。
fn tsv_of(workdir: &Path, slot: &str) -> PathBuf {
    workdir.join(DIR).join(format!("{slot}.tsv"))
}

/// 來源格子上的名稱：授權的最後一段資料夾名（`primary:Music/Anime` → Anime；整個儲存位置＝代號）。
pub(crate) fn name_of(tree: &str) -> String {
    let text = tree_text(tree);
    text.rsplit(['/', ':'])
        .find(|s| !s.is_empty())
        .map_or(text.clone(), str::to_string)
}

/// `listTree` 的結果 → （相對路徑, 大小, 網址）；相對路徑只收一般的名字（不跟 ..、不帶根目錄）。
pub(crate) fn parse_listing(s: &str) -> Vec<(String, i64, String)> {
    s.lines()
        .filter_map(|line| {
            let mut f = line.splitn(3, '\t');
            let (rel, size, uri) = (f.next()?, f.next()?, f.next()?);
            let safe = rel
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'));
            (safe && !uri.is_empty())
                .then(|| (rel.to_string(), size.parse().unwrap_or(-1), uri.to_string()))
        })
        .collect()
}

/// 來源的相對路徑 → 本機的相對路徑（每一段照 [`local_name`]）。
pub(crate) fn local_rel(rel: &str) -> String {
    rel.split('/').map(local_name).collect::<Vec<_>>().join("/")
}

/// 同 [`local_rel`]，但不同的原檔名換成同一個本機名時（`What?.flac` 與 `What*.flac`），後來的主檔名加上原名的短雜湊。
/// 同一首的歌詞與音檔照樣同一個主檔名（雜湊照原名的主檔名算）。
pub(crate) fn unique_rel(rel: &str, seen: &mut std::collections::HashSet<String>) -> String {
    let local = local_rel(rel);
    if seen.insert(local.clone()) {
        return local;
    }
    let stem_of = |s: &str| {
        s.rsplit_once('.')
            .map_or(s.to_string(), |(a, _)| a.to_string())
    };
    let tag = format!("{:04x}", fnv(&stem_of(rel)) & 0xffff);
    let out = match local.rsplit_once('.') {
        Some((a, e)) => format!("{a}~{tag}.{e}").replace('~', "_"),
        None => format!("{local}_{tag}"),
    };
    seen.insert(out.clone());
    out
}

/// 走訪的一項要怎麼放。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// 歌詞檔：複製
    Lyric,
    /// 音檔：佔位，播之前才複製
    Audio,
    /// 其他：不放
    Skip,
}

pub(crate) fn kind_of(rel: &str, size: i64) -> Kind {
    if crate::player::is_audio(Path::new(rel)) {
        return Kind::Audio;
    }
    let ext = rel.rsplit_once('.').map_or("", |(_, e)| e);
    if karastella_core::discovery::ext_rank(&ext.to_ascii_lowercase(), &[]).is_some()
        && (0..=LYRIC_MAX).contains(&size)
    {
        Kind::Lyric
    } else {
        Kind::Skip
    }
}

/// 本機的路徑是哪個加入的資料夾的哪一個檔：（`folders/<槽>.tsv` 的路徑, 本機的相對路徑）。
pub(crate) fn locate(workdir: &Path, local: &Path) -> Option<(PathBuf, String)> {
    let rel = local.strip_prefix(workdir.join(DIR)).ok()?;
    let mut parts = rel.components();
    let slot = parts.next()?.as_os_str().to_string_lossy().into_owned();
    let inner: Vec<String> = parts
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if inner.is_empty() {
        return None;
    }
    Some((tsv_of(workdir, &slot), inner.join("/")))
}

/// 走訪清單裡這個本機相對路徑的（大小, 網址）。
pub(crate) fn lookup(listing: &str, rel: &str) -> Option<(i64, String)> {
    parse_listing(listing)
        .into_iter()
        .find(|(r, _, _)| r == rel)
        .map(|(_, size, uri)| (size, uri))
}

/// 本機的檔是不是還要從授權複製（佔位檔、或大小和來源不同）。
pub(crate) fn stale(have: u64, size: i64) -> bool {
    have == 0 || u64::try_from(size).is_ok_and(|s| s != have)
}

/// 合計超過上限時要變回佔位檔的：照修改時間由舊到新，`keep` 不算。`files`：（路徑, 大小, 修改時間）。
pub(crate) fn to_evict(
    mut files: Vec<(PathBuf, u64, std::time::SystemTime)>,
    keep: &Path,
    limit: u64,
) -> Vec<PathBuf> {
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.2);
    let mut out = Vec::new();
    for (p, len, _) in files {
        if total <= limit {
            break;
        }
        if p == keep {
            continue;
        }
        total -= len;
        out.push(p);
    }
    out
}

/// 走訪的結果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Refreshed {
    /// 音檔幾首
    pub songs: usize,
    /// 歌詞複製了幾個
    pub lyrics: usize,
    /// 放不進來的（本機寫不了）
    pub skipped: usize,
}

/// 打開「你加入的資料夾」時：走訪授權、照結果更新本機（歌詞複製、音檔佔位）、寫走訪清單。可以在背景執行緒叫。
#[cfg(target_os = "android")]
pub(crate) fn refresh(workdir: &Path, tree: &str) -> Result<Refreshed, FolderError> {
    let listing = crate::intent::list_tree(tree).ok_or(FolderError::Unreadable)?;
    let sandbox = karastella_core::sandbox::Sandbox::open(workdir, &Default::default())
        .map_err(|e| FolderError::Io(e.code))?;
    let slot = slot_of(tree);
    let root = workdir.join(DIR).join(&slot);
    // 空的資料夾也要有槽（打開時是正常的空白頁），走訪清單才寫得進去（write_atomic 不建上層）
    sandbox
        .create_dir_all(&root)
        .map_err(|e| FolderError::Io(e.code))?;
    let mut out = Refreshed::default();
    let mut kept = String::new();
    let mut seen = std::collections::HashSet::new();
    for (rel, size, uri) in parse_listing(&listing) {
        let kind = kind_of(&rel, size);
        if kind == Kind::Skip {
            continue;
        }
        let local = unique_rel(&rel, &mut seen);
        let target = local.split('/').fold(root.clone(), |p, c| p.join(c));
        if let Some(parent) = target.parent()
            && sandbox.create_dir_all(parent).is_err()
        {
            out.skipped += 1;
            continue;
        }
        let have = std::fs::metadata(&target).ok().map(|m| m.len());
        match kind {
            Kind::Lyric => {
                if have.is_some_and(|h| !stale(h, size)) {
                    continue;
                }
                match crate::intent::read_document(&uri, LYRIC_MAX as usize) {
                    Some(bytes) if sandbox.write_atomic(&target, &bytes).is_ok() => out.lyrics += 1,
                    _ => out.skipped += 1,
                }
            }
            Kind::Audio => {
                if have.is_none() && sandbox.write_atomic(&target, &[]).is_err() {
                    out.skipped += 1;
                    continue;
                }
                out.songs += 1;
                kept.push_str(&format!("{local}\t{size}\t{uri}\n"));
            }
            Kind::Skip => {}
        }
    }
    sandbox
        .write_atomic(&tsv_of(workdir, &slot), kept.as_bytes())
        .map_err(|e| FolderError::Io(e.code))?;
    Ok(out)
}

/// 這一首是不是加入的資料夾裡、還沒複製過來的（佔位檔）。
pub(crate) fn needs_copy(workdir: &Path, audio: &Path) -> bool {
    locate(workdir, audio).is_some() && std::fs::metadata(audio).map(|m| m.len()).unwrap_or(0) == 0
}

/// 播之前：`audio` 是加入的資料夾裡的佔位檔（或大小和來源不同）就整個複製過來。回 Ok(true)＝複製了；
/// 不在加入的資料夾裡、或已經是最新的回 Ok(false)。佔位檔卻在走訪清單找不到、或讀不了時回 Err。
#[cfg(target_os = "android")]
pub(crate) fn materialize(workdir: &Path, audio: &Path) -> Result<bool, FolderError> {
    let Some((tsv, rel)) = locate(workdir, audio) else {
        return Ok(false);
    };
    let have = std::fs::metadata(audio).map_or(0, |m| m.len());
    let found = karastella_core::sandbox::read_any(&tsv, LISTING_MAX)
        .ok()
        .and_then(|b| lookup(&String::from_utf8_lossy(&b), &rel));
    let Some((size, uri)) = found else {
        // 已經複製過的照樣播；佔位檔：走訪清單還沒寫好＝還在讀，有清單卻沒有它＝來源那一首已經不在了
        return if have > 0 {
            Ok(false)
        } else if !tsv.exists() {
            Err(FolderError::Pending)
        } else {
            Err(FolderError::Gone)
        };
    };
    if !stale(have, size) {
        return Ok(false);
    }
    let src = crate::intent::DocStream::open(&uri, CHUNK).ok_or(FolderError::Copy)?;
    let sandbox = karastella_core::sandbox::Sandbox::open(workdir, &Default::default())
        .map_err(|e| FolderError::Io(e.code))?;
    // io::copy 每次只給 8 KiB 的緩衝：包一層 1 MiB 的，一次經 JNI 讀滿
    let mut buf = std::io::BufReader::with_capacity(CHUNK, src);
    if let Err(e) = sandbox.write_atomic_from(audio, &mut buf) {
        // 讀串流失敗＝授權的問題；否則是寫的這一邊（例：空間不夠）
        return Err(if buf.get_ref().failed() {
            FolderError::Copy
        } else {
            FolderError::Io(e.code)
        });
    }
    if std::fs::metadata(audio).map_or(0, |m| m.len()) == 0 {
        return Err(FolderError::Copy);
    }
    crate::say!("加入的資料夾：複製了 {}", audio.display());
    evict(workdir, audio);
    Ok(true)
}

/// 複製過的音檔合計超過 [`CACHE_LIMIT`] 時，最久沒改過的變回佔位檔（`keep` 這首不動）。
#[cfg(target_os = "android")]
fn evict(workdir: &Path, keep: &Path) {
    let mut files = Vec::new();
    let mut todo = vec![workdir.join(DIR)];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else {
                continue;
            };
            let p = e.path();
            if m.is_dir() {
                todo.push(p);
            } else if m.len() > 0 && crate::player::is_audio(&p) {
                files.push((p, m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)));
            }
        }
    }
    let gone = to_evict(files, keep, CACHE_LIMIT);
    if gone.is_empty() {
        return;
    }
    if let Ok(sandbox) = karastella_core::sandbox::Sandbox::open(workdir, &Default::default()) {
        for p in &gone {
            let _ = sandbox.write_atomic(p, &[]);
        }
    }
    crate::say!("加入的資料夾：{} 首變回佔位檔（合計超過上限）", gone.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_kinds_and_lookup() {
        let l = "Anime/a.flac\t300\tcontent://x/1\nAnime/a.lrc\t20\tcontent://x/2\n../bad.mp3\t1\tcontent://x/3\n\
                 cover.jpg\t9\tcontent://x/4\nbroken\n";
        let v = parse_listing(l);
        assert_eq!(v.len(), 3, "不安全的與壞的行略過");
        assert_eq!(kind_of("Anime/a.flac", 300), Kind::Audio);
        assert_eq!(kind_of("Anime/a.lrc", 20), Kind::Lyric);
        assert_eq!(kind_of("Anime/A.LRC", 20), Kind::Lyric);
        assert_eq!(kind_of("big.lrc", 5 << 20), Kind::Skip, "歌詞太大不複製");
        assert_eq!(kind_of("cover.jpg", 9), Kind::Skip);
        assert_eq!(
            lookup(l, "Anime/a.flac"),
            Some((300, "content://x/1".into()))
        );
        assert_eq!(lookup(l, "nope.flac"), None);
    }

    #[test]
    fn locate_and_stale() {
        let w = Path::new("/app");
        assert_eq!(
            locate(w, Path::new("/app/folders/Anime/x/a.flac")),
            Some((
                PathBuf::from("/app/folders/Anime.tsv"),
                "x/a.flac".to_string()
            ))
        );
        assert_eq!(locate(w, Path::new("/app/folders/Anime")), None);
        assert_eq!(locate(w, Path::new("/app/other/a.flac")), None);
        assert!(stale(0, 300));
        assert!(stale(10, 300));
        assert!(!stale(300, 300));
        assert!(!stale(5, -1), "來源大小不明時有內容就不重抄");
    }

    #[test]
    fn evict_oldest_until_under_the_limit() {
        let t = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let f = |n: &str, len: u64, s: u64| (PathBuf::from(n), len, t(s));
        let files = vec![f("new", 50, 3), f("old", 50, 1), f("mid", 50, 2)];
        assert_eq!(
            to_evict(files.clone(), Path::new("x"), 200),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            to_evict(files.clone(), Path::new("x"), 100),
            vec![PathBuf::from("old")]
        );
        assert_eq!(
            to_evict(files, Path::new("old"), 60),
            vec![PathBuf::from("mid"), PathBuf::from("new")],
            "剛複製的那首不動"
        );
    }

    #[test]
    fn same_local_name_gets_a_short_hash() {
        let mut seen = std::collections::HashSet::new();
        let a = unique_rel("What?.flac", &mut seen);
        let b = unique_rel("What*.flac", &mut seen);
        assert_eq!(a, "What_.flac");
        assert_ne!(a, b, "不同的原檔名不共用本機名");
        assert!(b.ends_with(".flac"), "{b}");
        assert!(karastella_core::sandbox::check_name(&b).is_ok(), "{b}");
        let long = "長".repeat(200) + ".flac";
        let n = local_name(&long);
        assert!(n.ends_with(".flac"), "保底也留副檔名：{n}");
    }

    #[test]
    fn names_and_slots_from_the_tree() {
        let internal =
            "content://com.android.externalstorage.documents/tree/primary%3AMusic%2FAnime";
        let sd = "content://com.android.externalstorage.documents/tree/1A2B-3C4D%3AMusic%2FAnime";
        assert_eq!(name_of(internal), "Anime");
        assert_eq!(name_of(sd), "Anime");
        let (a, b) = (slot_of(internal), slot_of(sd));
        assert_ne!(a, b, "不同儲存位置上同名的資料夾不共用槽");
        assert!(a.starts_with("primary_Music_Anime-"), "{a}");
        for s in [&a, &b] {
            assert!(karastella_core::sandbox::check_name(s).is_ok(), "{s}");
        }
        assert_eq!(slot_of(internal), a, "同一個授權每次一樣");
    }

    /// 檔名裡沙箱不接受的字換掉；換過的歌詞與音檔還是同一個主檔名（音檔旁的歌詞照樣找得到）。
    #[test]
    fn local_names_pass_the_sandbox() {
        for raw in [
            "What?.flac",
            "A: B.lrc",
            "CON.mp3",
            "end. ",
            "x*y|z.flac",
            "a~1.lrc",
            "普通的歌.flac",
        ] {
            let n = local_name(raw);
            assert!(
                karastella_core::sandbox::check_name(&n).is_ok(),
                "{raw} → {n}"
            );
            assert!(
                karastella_core::sandbox::check_new_name(&n).is_ok(),
                "{raw} → {n}"
            );
        }
        assert_eq!(
            local_name("普通的歌.flac"),
            "普通的歌.flac",
            "一般的名字不動"
        );
        assert_eq!(local_name("What?.flac"), "What_.flac");
        assert_eq!(local_rel("Album: 1/What?.flac"), "Album_ 1/What_.flac");
        let stem = |p: &str| {
            Path::new(p)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        };
        assert_eq!(
            stem(&local_name("Who?.flac")),
            stem(&local_name("Who?.lrc"))
        );
    }
}
