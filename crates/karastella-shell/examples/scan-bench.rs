//! 走訪資料夾的量測（docs/spec/folder-scan.md §8）：依序讀、平行讀、記得而且沒變。唯讀。
//!
//! `cargo run --release -p karastella-shell --example scan-bench -- <資料夾> [次數]`
use std::path::{Path, PathBuf};
use std::time::Instant;

use karastella_core::discovery::{Folder, Index};
use karastella_core::scan::Scanner;

/// 舊的做法：一條執行緒、一個資料夾一個資料夾讀。
fn one_by_one(root: &Path) -> (usize, usize) {
    let (mut dirs, mut files) = (0, 0);
    let mut todo: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(l) = karastella_core::sandbox::list_any(&d) else {
            continue;
        };
        dirs += 1;
        for e in l.iter().filter(|e| !e.is_link) {
            if e.is_dir {
                todo.push(d.join(&e.name));
            } else {
                files += 1;
            }
        }
    }
    (dirs, files)
}

fn median(what: &str, times: usize, mut work: impl FnMut() -> String) {
    let mut ms = Vec::new();
    let mut note = String::new();
    for _ in 0..times {
        let t = Instant::now();
        note = work();
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let first = ms[0];
    ms.sort_by(f64::total_cmp);
    println!(
        "{what}：第一次 {first:.1}、中位數 {:.1} 毫秒　{note}",
        ms[ms.len() / 2]
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let times = args.next().and_then(|n| n.parse().ok()).unwrap_or(5);
    #[cfg(windows)]
    karastella_core::scan::set_stamp_of(|dir| {
        karastella_shell::volume::stamp(dir)
            .map(|(changed_ns, id)| karastella_core::scan::Stamp { changed_ns, id })
    });
    let walk = |s: &Scanner| {
        let t = s.walk(&root, true, &|_| true, &|| false);
        let Ok(Some(t)) = t else {
            return "讀不了".into();
        };
        let files: usize = t.levels.iter().map(|(_, l)| l.files.len()).sum();
        let (read, reused) = s.counts();
        format!(
            "{} 層、{files} 個檔（累計重讀 {read}、沿用 {reused}）",
            t.levels.len()
        )
    };
    // 平行的先量：作業系統自己的快取這時最冷，對新做法不利，比較才公平
    median("平行讀", times, || walk(&Scanner::default()));
    median("依序讀", times, || format!("{:?}", one_by_one(&root)));
    let kept = Scanner::default();
    walk(&kept);
    median("記得而且沒變", times, || walk(&kept));
    let folders = [Folder {
        path: root.clone(),
        recursive: true,
    }];
    median("歌詞索引", times, || {
        format!("{} 份歌詞", Index::build(&folders, &[]).len())
    });
}
