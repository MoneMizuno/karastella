//! Studio 的「檔案 ▸ 最近開啟」（studio-ui §2.2；settings §9.2：介面狀態 `state/ui.json` 的 `recent`，最多 20 個；
//! Qt 版 `apps/karastella_studio/recent.py`，兩版共用同一份清單）。
//!
//! - 開檔成功、存檔（含另存）之後，把那個檔放到最前面（同一個檔只留一次；Windows 上不分大小寫）。
//! - `&1`～`&9`、`1&0` 之後不帶助記符；檔名的 `&` 寫成 `&&`（studio-ui §1.6 的動態選單規則）。沒有的時候一列停用的
//!   「（沒有）」；最後是「清除清單」（build.rs 排在分隔線之後，按了送第「清單長度」項）。
//! - 選了不存在的檔：狀態列寫明，並從清單拿掉。
//! - 沒有設定資料夾時只記在這次執行裡。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::files::{load_ui_state, save_ui_state};

use crate::DynItem;

/// 子選單的 ID。
pub const MENU: &str = "menu.file.recent";
const LIMIT: usize = 20;

fn t(s: &str) -> String {
    crate::tc("Recent", "", s)
}

/// 同一個檔：Windows 上不分大小寫、斜線的方向不算。
fn same(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        let full = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
        let s = full.to_string_lossy().into_owned();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

/// 按了選單的哪一項。
#[derive(Debug, PartialEq, Eq)]
pub enum Pick {
    Open(PathBuf),
    /// 清掉了：狀態列寫這一句
    Cleared(String),
}

pub struct Recent {
    dir: Option<Rc<ConfigDir>>,
    items: RefCell<Vec<String>>,
}

impl Recent {
    #[must_use]
    pub fn new(dir: Option<Rc<ConfigDir>>) -> Self {
        let state = dir
            .as_deref()
            .map(|d| load_ui_state(d, SystemTime::now()).state)
            .unwrap_or_default();
        let items = state
            .get("recent")
            .and_then(|v| v.as_array())
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str())
                    .filter(|x| !x.is_empty())
                    .take(LIMIT)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Recent {
            dir,
            items: RefCell::new(items),
        }
    }

    /// 換成這一份、寫回介面狀態（別的欄位照留）。存不進去時回狀態列要寫的一句。
    fn store(&self, mut items: Vec<String>) -> Option<String> {
        items.truncate(LIMIT);
        let saved = self.dir.as_deref().map(|d| {
            let mut state = load_ui_state(d, SystemTime::now()).state;
            state.insert("recent".into(), serde_json::json!(items));
            save_ui_state(d, &state)
        });
        *self.items.borrow_mut() = items;
        match saved {
            Some(Err(e)) => {
                Some(t("最近開啟的清單未能儲存（{0}）。").replace("{0}", &e.diagnostic().code))
            }
            _ => None,
        }
    }

    /// 開好、存好的那個檔放到最前面（不是檔案的不記，例：音檔的內嵌歌詞）。回同 [`Recent::remove`]。
    pub fn add(&self, path: &Path) -> Option<String> {
        if !path.is_file() {
            return None;
        }
        let p = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let p = p.to_str()?.to_string();
        let mut items = self.items.borrow().clone();
        if items.first() == Some(&p) {
            return None;
        }
        items.retain(|x| !same(x, &p));
        items.insert(0, p);
        self.store(items)
    }

    /// 找不到的那個檔拿掉；回狀態列要寫的一句（存不進去時沒有說明就是 `None`）。
    pub fn remove(&self, path: &Path) -> Option<String> {
        let p = path.to_string_lossy();
        let mut items = self.items.borrow().clone();
        items.retain(|x| !same(x, &p));
        self.store(items)
    }

    /// 找不到的那個檔：從清單拿掉，回狀態列要寫的一句。
    pub fn gone(&self, path: &Path) -> String {
        let failed = self.remove(path);
        failed.unwrap_or_else(|| {
            t("找不到 {0}，已從清單移除。").replace("{0}", &path.to_string_lossy())
        })
    }

    /// 清單上的檔放在哪些資料夾（不重複）。
    #[must_use]
    pub fn folders(&self) -> Vec<PathBuf> {
        let dirs: std::collections::BTreeSet<PathBuf> = self
            .items
            .borrow()
            .iter()
            .filter_map(|p| Path::new(p).parent().map(Path::to_path_buf))
            .collect();
        dirs.into_iter().collect()
    }

    /// 選單的內容。
    #[must_use]
    pub fn menu_items(&self) -> Vec<DynItem> {
        let row = |title: String, enabled: bool| DynItem {
            title: title.into(),
            enabled,
            checkable: false,
            checked: false,
        };
        let items = self.items.borrow();
        if items.is_empty() {
            return vec![row(t("（沒有）"), false)];
        }
        items
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = karastella_view::idle::file_label(Path::new(p)).replace('&', "&&");
                let title = match i + 1 {
                    n @ 1..=9 => format!("&{n} {name}"),
                    10 => format!("1&0 {name}"),
                    n => format!("{n} {name}"),
                };
                row(title, true)
            })
            .collect()
    }

    /// 選單按了第 `j` 項（清單之後的那一項是「清除清單」）。
    pub fn pick(&self, j: usize) -> Option<Pick> {
        let at = self.items.borrow().get(j).cloned();
        match at {
            Some(p) => Some(Pick::Open(p.into())),
            None if j > 0 && j == self.items.borrow().len() => {
                let failed = self.store(Vec::new());
                Some(Pick::Cleared(
                    failed.unwrap_or_else(|| t("已清除最近開啟的清單。")),
                ))
            }
            None => None,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("recent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_newest_file_comes_first_and_is_kept_for_next_time() {
        let d = dir("order");
        let cfg = Rc::new(ConfigDir::open(&d, true).unwrap());
        let mut state = load_ui_state(&cfg, SystemTime::now()).state;
        state.insert("other".into(), serde_json::json!(1));
        save_ui_state(&cfg, &state).unwrap();
        let file = |n: &str| {
            let p = std::path::absolute(d.join(n)).unwrap();
            std::fs::write(&p, "").unwrap();
            p
        };
        let (a, b) = (file("a & b.lrc"), file("b.kstproj"));
        let r = Recent::new(Some(cfg.clone()));
        assert_eq!(r.menu_items().len(), 1);
        assert!(!r.menu_items()[0].enabled, "（沒有）按不下去");
        assert_eq!(r.pick(0), None);
        for p in [&a, &b, &a] {
            assert_eq!(r.add(p), None);
        }
        // 不是檔案的（內嵌歌詞的名稱）不記
        assert_eq!(r.add(&d.join("沒有這個檔.lrc")), None);
        let titles = |r: &Recent| -> Vec<String> {
            r.menu_items().iter().map(|x| x.title.to_string()).collect()
        };
        assert_eq!(titles(&r), ["&1 a && b.lrc", "&2 b.kstproj"]);
        // 關掉再開還在；別的介面狀態不動
        let again = Recent::new(Some(cfg.clone()));
        assert_eq!(titles(&again), titles(&r));
        assert_eq!(again.pick(1), Some(Pick::Open(b.clone())));
        let kept = load_ui_state(&cfg, SystemTime::now()).state;
        assert_eq!(kept.get("other"), Some(&serde_json::json!(1)));
        // 找不到的拿掉；最後一項是清除
        assert!(again.gone(&b).contains("b.kstproj"));
        assert_eq!(titles(&again), ["&1 a && b.lrc"]);
        assert!(matches!(again.pick(1), Some(Pick::Cleared(_))));
        assert!(!again.menu_items()[0].enabled);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_twenty_are_kept_and_ten_have_a_mnemonic() {
        let d = dir("limit");
        let r = Recent::new(None);
        for i in 0..25 {
            let p = d.join(format!("{i:02}.lrc"));
            std::fs::write(&p, "").unwrap();
            assert_eq!(r.add(&p), None);
        }
        let v = r.menu_items();
        assert_eq!(v.len(), LIMIT);
        assert_eq!(v[0].title, "&1 24.lrc");
        assert_eq!(v[9].title, "1&0 15.lrc");
        assert_eq!(v[10].title, "11 14.lrc");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn the_same_file_in_another_case_is_one_entry() {
        assert!(same("C:/A/B.lrc", "c:\\a\\b.LRC"));
        assert!(!same("C:/A/B.lrc", "C:/A/C.lrc"));
    }
}
