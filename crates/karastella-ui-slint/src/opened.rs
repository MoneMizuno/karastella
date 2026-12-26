//! 別的 App 交來的檔（分享、選檔畫面）複製進 App 資料夾的 `opened/`：放在哪裡、舊的什麼時候刪（PV-319）。
//! 這裡只決定，不碰檔案；讀寫在 `intent.rs`。
//!
//! 檔名照原本的，歌詞才找得到同名的音檔、存檔時也是原本的名稱。檔名相同、來源不同的（每張專輯都有「01」）放進
//! `opened/2/`、`opened/3/`…，不蓋掉前一個。
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

/// 最多找到第幾個資料夾；都滿了就用最後一個。
const FOLDERS: usize = 99;

/// 紀錄的一行：第幾次選的、在 `opened/` 裡的位置（`01.wav`、`2/01.wav`）、來源的網址（舊的紀錄沒有）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub round: u128,
    pub at: String,
    pub from: String,
}

/// 讀紀錄（看不懂的行略過）。
pub(crate) fn read(record: &str) -> Vec<Line> {
    let line = |l: &str| {
        let mut p = l.splitn(3, '\t');
        Some(Line {
            round: p.next()?.parse().ok()?,
            at: p.next().filter(|s| !s.is_empty())?.to_string(),
            from: p.next().unwrap_or_default().to_string(),
        })
    };
    record.lines().filter_map(line).collect()
}

/// 寫成紀錄。
pub(crate) fn write(lines: &[Line]) -> String {
    let clean = |s: &str| s.replace(|c: char| c.is_control(), " ");
    lines
        .iter()
        .map(|l| format!("{}\t{}\t{}\n", l.round, l.at, clean(&l.from)))
        .collect()
}

fn place(folder: usize, name: &str) -> String {
    if folder == 1 {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// 主檔名（比對時不分大小寫：Android 的共用儲存空間不分）。
fn stem(name: &str) -> String {
    let s = name.rsplit_once('.').map_or(name, |(s, _)| s);
    s.to_lowercase()
}

/// 這一批檔（檔名, 來源）各放在 `opened/` 的哪裡。`there(k)`＝第 k 個資料夾裡有哪些檔。
///
/// - 主檔名相同的（音檔與它的歌詞）放在同一個資料夾；同一批裡檔名重複的，第二個起算另一組。
/// - 這一組裡有檔以前從同一個來源收過：放回原來的地方（更新那一份）。
/// - 不然放在第一個沒有同名檔的資料夾——只有別首歌的歌詞在那裡也不行，會被當成這一首的。
pub(crate) fn places(
    files: &[(String, String)],
    record: &[Line],
    there: impl Fn(usize) -> Vec<String>,
) -> Vec<String> {
    // 每一個檔屬於哪一組：（主檔名, 同一批裡第幾個同名的）
    let key = |i: usize| {
        let name = files[i].0.to_lowercase();
        let nth = files[..i]
            .iter()
            .filter(|f| f.0.to_lowercase() == name)
            .count();
        (stem(&files[i].0), nth)
    };
    let keys: Vec<(String, usize)> = (0..files.len()).map(key).collect();
    let mut folders: Vec<((String, usize), usize)> = Vec::new();
    for k in &keys {
        if folders.iter().any(|f| f.0 == *k) {
            continue;
        }
        let taken = |n: usize| folders.iter().any(|f| f.1 == n && f.0.0 == k.0);
        let group = || files.iter().zip(&keys).filter(|(_, g)| *g == k);
        let ours = (1..=FOLDERS).find(|&n| {
            !taken(n)
                && group().any(|(f, _)| {
                    let at = place(n, &f.0);
                    !f.1.is_empty() && record.iter().any(|l| l.at == at && l.from == f.1)
                })
        });
        let free =
            || (1..=FOLDERS).find(|&n| !taken(n) && there(n).iter().all(|name| stem(name) != k.0));
        folders.push((k.clone(), ours.or_else(free).unwrap_or(FOLDERS)));
    }
    files
        .iter()
        .zip(&keys)
        .map(|(f, k)| {
            let n = folders.iter().find(|x| x.0 == *k).map_or(1, |x| x.1);
            place(n, &f.0)
        })
        .collect()
}

/// 紀錄加上這次的檔（位置, 來源）→（留下的紀錄, 要刪的）。同一個位置又收了一次的算新的；只留最近 `keep` 次，
/// 只刪紀錄裡有的——別人放進來的不碰。
pub(crate) fn plan(
    record: Vec<Line>,
    added: &[(String, String)],
    now: u128,
    keep: usize,
) -> (Vec<Line>, Vec<String>) {
    let mut lines = record;
    lines.retain(|l| !added.iter().any(|a| a.0 == l.at));
    lines.extend(added.iter().map(|(at, from)| Line {
        round: now,
        at: at.clone(),
        from: from.clone(),
    }));
    let mut rounds: Vec<u128> = lines.iter().map(|l| l.round).collect();
    rounds.sort_unstable();
    rounds.dedup();
    let old = rounds[..rounds.len().saturating_sub(keep)].to_vec();
    let (dropped, kept): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| old.contains(&l.round));
    (kept, dropped.into_iter().map(|l| l.at).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(f: &[(&str, &str)]) -> Vec<(String, String)> {
        f.iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect()
    }

    /// 假的 opened/：照位置列出每個資料夾裡的檔。
    fn there(all: &[&str]) -> impl Fn(usize) -> Vec<String> {
        let all: Vec<String> = all.iter().map(|s| (*s).to_string()).collect();
        move |k| {
            let folder = |s: &str| s.split_once('/').map_or(1, |(k, _)| k.parse().unwrap_or(0));
            all.iter()
                .filter(|s| folder(s) == k)
                .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
                .collect()
        }
    }

    #[test]
    fn files_with_the_same_name_keep_apart_and_songs_keep_their_lyrics() {
        // 一次分享兩張專輯的 01：各一個資料夾，歌詞跟著自己的音檔
        let two = files(&[
            ("01.wav", "u:a/w"),
            ("01.lrc", "u:a/l"),
            ("01.wav", "u:b/w"),
            ("01.lrc", "u:b/l"),
            ("02.wav", "u:b/2"),
        ]);
        let at = places(&two, &[], there(&[]));
        assert_eq!(at, ["01.wav", "01.lrc", "2/01.wav", "2/01.lrc", "02.wav"]);

        // 之後又收到別的 01：不蓋掉前兩個
        let have = there(&["01.wav", "01.lrc", "2/01.wav", "2/01.lrc"]);
        let third = files(&[("01.wav", "u:c/w")]);
        assert_eq!(places(&third, &[], &have), ["3/01.wav"]);

        // 同一個來源再收一次：更新原來那一份；一起來的新歌詞也放在它旁邊
        let added: Vec<(String, String)> = at
            .iter()
            .cloned()
            .zip(two.iter().map(|f| f.1.clone()))
            .collect();
        let (record, _) = plan(Vec::new(), &added, 7, 5);
        let again = files(&[("01.lrc", "u:new"), ("01.wav", "u:b/w")]);
        assert_eq!(places(&again, &record, &have), ["2/01.lrc", "2/01.wav"]);
        assert_eq!(read(&write(&record)), record, "寫出去讀得回來");
    }

    #[test]
    fn another_song_s_lyrics_do_not_end_up_beside_this_song() {
        let song = files(&[("01.wav", "u:w")]);
        // 那裡只有別首歌的 01.lrc（大小寫不同也算同名）
        assert_eq!(places(&song, &[], there(&["01.LRC"])), ["2/01.wav"]);
        assert_eq!(places(&song, &[], there(&["010.lrc"])), ["01.wav"]);
        // 舊的紀錄沒有來源：不知道是不是同一個，不蓋
        let old = read("5\t01.wav\n壞的\n6\t\n");
        assert_eq!(old.len(), 1);
        assert_eq!(places(&song, &old, there(&["01.wav"])), ["2/01.wav"]);
    }

    #[test]
    fn only_the_last_rounds_are_kept() {
        let add = |k: usize| files(&[(&format!("{k}.wav"), "u")]);
        let mut record = Vec::new();
        for k in 1..=5 {
            let (keep, drop) = plan(record, &add(k), k as u128, 5);
            assert!(drop.is_empty());
            record = keep;
        }
        // 第 2 次的又收了一次：算新的，不刪
        let (record, drop) = plan(record, &add(2), 6, 5);
        assert!(drop.is_empty(), "還是五次");
        let (record, drop) = plan(record, &files(&[("2/9.wav", "u")]), 7, 5);
        assert_eq!(drop, ["1.wav"]);
        assert_eq!(record.len(), 5);
    }
}
