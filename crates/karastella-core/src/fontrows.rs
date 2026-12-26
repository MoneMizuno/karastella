//! 字型管理庫的規則（docs/design/font-library.md §1～§3）：同名的字型家族用哪一份、停用、改用、清單的排序。
//!
//! 純計算：掃描（[`crate::fontlib::scan`]）的結果＋系統的字型家族＋設定的 `[fonts]` → 清單的列，以及要載入哪幾個檔。
//! 規則和 Qt 版 `apps/karastella_qt/fontlib.py` 相同。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::fontlib::{FileStatus, FontDir};
use crate::settings::{Layer, Value};

/// 來源，照優先順序（前面的蓋過後面的）。
pub const SOURCES: [&str; 5] = ["skin", "user", "extra", "program", "system"];
/// 額外資料夾最多幾個（settings §8.11a）。
pub const MAX_EXTRA_DIRS: usize = 16;

fn rank(source: &str) -> usize {
    SOURCES
        .iter()
        .position(|s| *s == source)
        .unwrap_or(SOURCES.len())
}

/// 設定的 `[fonts]`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub extra_dirs: Vec<String>,
    pub disabled: BTreeSet<String>,
    /// 字型家族 → 來源：同名時改用哪一份
    pub prefer: BTreeMap<String, String>,
}

impl Choice {
    #[must_use]
    pub fn from_layer(layer: Option<&Layer>) -> Choice {
        let get = |k: &str| -> Option<&Value> {
            let l = layer?;
            l.get(&["fonts", k]).or_else(|| match l.get(&["fonts"]) {
                Some(Value::Table(t)) => t.get(k),
                _ => None,
            })
        };
        let texts = |v: Option<&Value>| -> Vec<String> {
            match v {
                Some(Value::List(items)) => items
                    .iter()
                    .filter_map(|x| match x {
                        Value::Str(s) if !s.trim().is_empty() => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            }
        };
        let mut extra_dirs: Vec<String> = Vec::new();
        for p in texts(get("extra_dirs")) {
            if !extra_dirs.contains(&p) && extra_dirs.len() < MAX_EXTRA_DIRS {
                extra_dirs.push(p);
            }
        }
        let prefer = match get("prefer") {
            Some(Value::Table(t)) => t
                .iter()
                .filter_map(|(k, v)| match v {
                    Value::Str(s) if SOURCES.contains(&s.as_str()) => Some((k.clone(), s.clone())),
                    _ => None,
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        Choice {
            extra_dirs,
            disabled: texts(get("disabled")).into_iter().collect(),
            prefer,
        }
    }

    /// 要掃的資料夾（照優先順序）。`config`＝設定資料夾；相對路徑的額外資料夾從它起算。
    #[must_use]
    pub fn scan_dirs(
        &self,
        config: Option<&Path>,
        program: Option<&Path>,
    ) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        if let Some(c) = config {
            out.push(("user".to_string(), c.join("fonts")));
        }
        for p in &self.extra_dirs {
            let q = Path::new(p);
            let full = match config {
                Some(c) if !q.is_absolute() => c.join(q),
                _ => q.to_path_buf(),
            };
            out.push(("extra".to_string(), full));
        }
        if let Some(p) = program {
            out.push(("program".to_string(), p.to_path_buf()));
        }
        out
    }
}

/// 一列的狀態。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// 可以用、目前沒用到
    #[default]
    Idle,
    /// 使用中：用在哪些文字系統
    Active(Vec<String>),
    /// 被同名的另一份蓋過（那一份的來源）
    Shadowed(String),
    Disabled,
    /// 一個檔太大
    TooLarge,
    /// 超過一個資料夾的個數或合計的上限
    OverLimit,
    Unreadable,
    Unsupported,
    /// 額外資料夾找不到
    Missing,
}

/// 系統裝了的一個字型家族。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemFamily {
    pub family: String,
    pub weights: Vec<u16>,
    pub scripts: BTreeSet<&'static str>,
}

/// 管理庫的一列：一個字型家族的一份（同名的另一份是另一列），或一個略過的檔、找不到的資料夾。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// 字型家族名稱；有問題的列是檔名或資料夾
    pub family: String,
    pub local: Option<String>,
    /// 各語言的名稱（`zh-Hant`、`ja`…）
    pub names: BTreeMap<String, String>,
    pub source: String,
    pub weights: Vec<u16>,
    /// 可變字型：`weights` 是（最小, 最大）
    pub variable: bool,
    pub scripts: BTreeSet<&'static str>,
    pub state: State,
    pub paths: Vec<PathBuf>,
}

impl Row {
    /// 是一個字型家族（不是有問題的檔或資料夾）。
    #[must_use]
    pub fn usable(&self) -> bool {
        matches!(
            self.state,
            State::Idle | State::Active(_) | State::Shadowed(_) | State::Disabled
        )
    }

    /// 給人看的名稱：照介面語言挑字型自己的名稱，沒有時用它自己語言的，再沒有用字型家族名（PV-187）。
    #[must_use]
    pub fn display(&self, lang: &str) -> &str {
        let order: &[&str] = match lang {
            "zh-Hant-TW" | "zh-TW" | "zh-Hant" | "zh" => &["zh-Hant", "zh-HK"],
            "zh-Hans" | "zh-CN" => &["zh-Hans"],
            "ja" => &["ja"],
            "ko" => &["ko"],
            _ => &["en"],
        };
        order
            .iter()
            .find_map(|l| self.names.get(*l))
            .or(self.local.as_ref())
            .unwrap_or(&self.family)
    }

    /// 搜尋（不分大小寫；字型家族名與各語言的名稱）。
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty()
            || std::iter::once(&self.family)
                .chain(self.local.as_ref())
                .chain(self.names.values())
                .any(|n| n.to_lowercase().contains(&q))
    }
}

/// 同名的幾份裡用哪一份（`have`：有哪些來源）；`prefer` 指定的那一份還在就用它，否則照優先順序。
fn winner<'a>(
    family: &str,
    have: impl Iterator<Item = &'a str> + Clone,
    c: &Choice,
) -> Option<&'a str> {
    let want = c.prefer.get(family);
    have.clone()
        .find(|s| want.is_some_and(|w| w == s))
        .or_else(|| have.min_by_key(|s| rank(s)))
}

/// 管理庫的清單。`usage`：字型家族 → 用在哪些文字系統（目前的字型表）；`skin`：目前樣式包附的字型家族；
/// `system` 不含我們自己載入的。使用中的排最前，其餘照來源的順序，有問題的在最後。
#[must_use]
pub fn rows(
    dirs: &[FontDir],
    system: &[SystemFamily],
    skin: &[String],
    choice: &Choice,
    usage: &BTreeMap<String, Vec<String>>,
) -> Vec<Row> {
    // 同名（不分大小寫）的收成一組，組照第一次出現的順序、組裡照來源
    let mut order: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    let mut slot = |family: &str, source: &str| -> (String, usize) {
        let key = family.to_lowercase();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        let g = groups.entry(key.clone()).or_default();
        let i = g
            .iter()
            .position(|r| r.source == source)
            .unwrap_or_else(|| {
                g.push(Row {
                    family: family.to_string(),
                    source: source.to_string(),
                    ..Row::default()
                });
                g.len() - 1
            });
        (key, i)
    };
    let mut fill: Vec<((String, usize), Row)> = Vec::new();
    for f in skin {
        slot(f, "skin");
    }
    for d in dirs {
        for f in d.files.iter().filter(|f| f.status == FileStatus::Ok) {
            for face in f.faces.iter().filter(|x| !x.family.is_empty()) {
                let at = slot(&face.family, &d.source);
                let (lo, hi) = face.weight;
                fill.push((
                    at,
                    Row {
                        local: face.local.clone(),
                        names: face
                            .names
                            .iter()
                            .map(|(k, v)| ((*k).to_string(), v.clone()))
                            .collect(),
                        weights: if lo == hi { vec![lo] } else { vec![lo, hi] },
                        variable: lo != hi,
                        scripts: face.scripts.iter().copied().collect(),
                        paths: vec![f.path.clone()],
                        ..Row::default()
                    },
                ));
            }
        }
    }
    for s in system {
        let at = slot(&s.family, "system");
        fill.push((
            at,
            Row {
                weights: s.weights.clone(),
                scripts: s.scripts.clone(),
                ..Row::default()
            },
        ));
    }
    for ((key, i), add) in fill {
        let Some(r) = groups.get_mut(&key).and_then(|g| g.get_mut(i)) else {
            continue;
        };
        r.local = r.local.take().or(add.local);
        for (k, v) in add.names {
            r.names.entry(k).or_insert(v);
        }
        r.weights.extend(add.weights);
        r.weights.sort_unstable();
        r.weights.dedup();
        r.variable |= add.variable;
        r.scripts.extend(add.scripts);
        for p in add.paths {
            if !r.paths.contains(&p) {
                r.paths.push(p);
            }
        }
    }
    let mut out: Vec<Vec<Row>> = Vec::new();
    for key in order {
        let Some(mut g) = groups.remove(&key) else {
            continue;
        };
        g.sort_by_key(|r| rank(&r.source));
        let name = g[0].family.clone();
        let win = winner(&name, g.iter().map(|r| r.source.as_str()), choice)
            .unwrap_or_default()
            .to_string();
        for r in &mut g {
            r.state = if choice.disabled.contains(&r.family) {
                State::Disabled
            } else if r.source != win {
                State::Shadowed(win.clone())
            } else if let Some(u) = usage.get(&r.family) {
                State::Active(u.clone())
            } else {
                State::Idle
            };
        }
        out.push(g);
    }
    out.sort_by_key(|g| {
        (
            !g.iter().any(|r| matches!(r.state, State::Active(_))),
            rank(&g[0].source),
        )
    });
    let mut out: Vec<Row> = out.into_iter().flatten().collect();
    out.extend(problems(dirs));
    out
}

/// 路徑給人看：Windows 的長路徑前綴（`\\\\?\\`、`\\\\?\\UNC\\`）拿掉。
#[must_use]
pub fn plain_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    if let Some(u) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{u}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    }
}

/// 略過的檔與找不到的資料夾。
fn problems(dirs: &[FontDir]) -> Vec<Row> {
    let mut out = Vec::new();
    for d in dirs {
        if d.status == "missing" {
            // 使用者字型資料夾還沒建立（第一次「加入字型…」才建）不算問題
            if d.source != "user" {
                out.push(Row {
                    family: plain_path(&d.path),
                    source: d.source.clone(),
                    state: State::Missing,
                    ..Row::default()
                });
            }
            continue;
        }
        for f in &d.files {
            let state = match f.status {
                FileStatus::Ok => continue,
                FileStatus::Unreadable => State::Unreadable,
                FileStatus::TooLarge => State::TooLarge,
                FileStatus::Unsupported => State::Unsupported,
                FileStatus::OverLimit => State::OverLimit,
            };
            out.push(Row {
                family: f
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                source: d.source.clone(),
                state,
                paths: vec![f.path.clone()],
                ..Row::default()
            });
        }
    }
    out
}

/// 要載入的檔：每個字型家族（`want` 收的）贏的那一份；贏的是系統的、停用的不載入。
/// `system`：系統有沒有這個字型家族（`prefer` 指定系統的那一份時要它在）。
#[must_use]
pub fn load_plan(
    dirs: &[FontDir],
    choice: &Choice,
    system: &dyn Fn(&str) -> bool,
    want: &dyn Fn(&str, &str) -> bool,
) -> Vec<PathBuf> {
    let faces = || {
        dirs.iter().flat_map(|d| {
            d.files
                .iter()
                .filter(|f| f.status == FileStatus::Ok)
                .flat_map(move |f| {
                    f.faces
                        .iter()
                        .filter(|x| !x.family.is_empty())
                        .map(move |x| (x.family.as_str(), d.source.as_str(), &f.path))
                })
        })
    };
    let mut have: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (family, source, _) in faces() {
        have.entry(family.to_lowercase())
            .or_default()
            .insert(source);
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for (family, source, path) in faces() {
        if choice.disabled.contains(family) || !want(family, source) {
            continue;
        }
        let Some(all) = have.get(&family.to_lowercase()) else {
            continue;
        };
        let sys = system(family).then_some("system");
        let win = winner(family, all.iter().copied().chain(sys), choice);
        if win == Some(source) && !out.contains(path) {
            out.push(path.clone());
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::fontlib::{Face, FontFile};

    fn file(path: &str, family: &str, weight: (u16, u16)) -> FontFile {
        FontFile {
            path: path.into(),
            size: 1,
            mtime: None,
            status: FileStatus::Ok,
            faces: vec![Face {
                family: family.into(),
                local: None,
                names: BTreeMap::new(),
                weight,
                italic: false,
                scripts: vec!["ja", "latin"],
            }],
        }
    }

    fn dir(source: &str, files: Vec<FontFile>) -> FontDir {
        FontDir {
            source: source.into(),
            path: format!("/{source}").into(),
            status: "ok",
            files,
        }
    }

    fn brief(rows: &[Row]) -> Vec<(&str, &str, State)> {
        rows.iter()
            .map(|r| (r.family.as_str(), r.source.as_str(), r.state.clone()))
            .collect()
    }

    fn sys(family: &str) -> SystemFamily {
        SystemFamily {
            family: family.into(),
            ..SystemFamily::default()
        }
    }

    #[test]
    fn earlier_sources_win_and_active_ones_come_first() {
        let dirs = [
            dir("user", vec![file("/user/a.ttf", "Alpha", (400, 400))]),
            dir(
                "program",
                vec![
                    file("/program/a.ttf", "alpha", (400, 900)),
                    file("/program/b.ttf", "Beta", (400, 400)),
                    file("/program/b7.ttf", "Beta", (700, 700)),
                ],
            ),
        ];
        let usage = BTreeMap::from([("Beta".to_string(), vec!["ja".to_string()])]);
        let r = rows(
            &dirs,
            &[sys("Beta"), sys("Gamma")],
            &[],
            &Choice::default(),
            &usage,
        );
        assert_eq!(
            brief(&r),
            vec![
                ("Beta", "program", State::Active(vec!["ja".into()])),
                ("Beta", "system", State::Shadowed("program".into())),
                ("Alpha", "user", State::Idle),
                ("alpha", "program", State::Shadowed("user".into())),
                ("Gamma", "system", State::Idle),
            ]
        );
        assert_eq!(
            (r[0].weights.clone(), r[0].variable),
            (vec![400, 700], false)
        );
        assert_eq!(
            (r[3].weights.clone(), r[3].variable),
            (vec![400, 900], true)
        );
        assert_eq!(r[0].paths.len(), 2);
    }

    #[test]
    fn prefer_and_disabled_change_who_is_used_and_loaded() {
        let dirs = [
            dir("user", vec![file("/user/a.ttf", "Alpha", (400, 400))]),
            dir(
                "program",
                vec![
                    file("/program/a.ttf", "Alpha", (400, 400)),
                    file("/program/b.ttf", "Beta", (400, 400)),
                ],
            ),
        ];
        let none = |_: &str| false;
        let all = |_: &str, _: &str| true;
        let paths = |c: &Choice, s: &dyn Fn(&str) -> bool| -> Vec<String> {
            load_plan(&dirs, c, s, &all)
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            paths(&Choice::default(), &none),
            ["/user/a.ttf", "/program/b.ttf"]
        );
        let mut c = Choice::default();
        c.prefer.insert("Alpha".into(), "program".into());
        assert_eq!(paths(&c, &none), ["/program/a.ttf", "/program/b.ttf"]);
        let r = rows(&dirs, &[], &[], &c, &BTreeMap::new());
        assert_eq!(r[0].state, State::Shadowed("program".into()));
        assert_eq!(r[1].state, State::Idle);
        // 改用系統的那一份：系統有才算，沒有時照原本的順序
        c.prefer.insert("Alpha".into(), "system".into());
        assert_eq!(paths(&c, &|f| f == "Alpha"), ["/program/b.ttf"]);
        assert_eq!(paths(&c, &none), ["/user/a.ttf", "/program/b.ttf"]);
        // 停用：不載入、每一份都標停用
        c.disabled.insert("Alpha".into());
        assert_eq!(paths(&c, &none), ["/program/b.ttf"]);
        assert!(
            rows(&dirs, &[], &[], &c, &BTreeMap::new())[..2]
                .iter()
                .all(|r| r.state == State::Disabled)
        );
    }

    #[test]
    fn problems_are_listed_last_and_a_new_user_folder_is_not_one() {
        let mut bad = file("/extra/x.woff", "", (400, 400));
        bad.status = FileStatus::Unsupported;
        let missing = |s: &str| FontDir {
            source: s.into(),
            path: "/gone".into(),
            status: "missing",
            files: Vec::new(),
        };
        let dirs = [missing("user"), dir("extra", vec![bad]), missing("extra")];
        let r = rows(
            &dirs,
            &[sys("Gamma")],
            &[],
            &Choice::default(),
            &BTreeMap::new(),
        );
        assert_eq!(
            brief(&r),
            vec![
                ("Gamma", "system", State::Idle),
                ("x.woff", "extra", State::Unsupported),
                ("/gone", "extra", State::Missing),
            ]
        );
        assert!(!r[1].usable() && r[0].usable());
        assert_eq!(plain_path(Path::new(r"\\?\C:\a")), r"C:\a");
        assert_eq!(plain_path(Path::new(r"\\?\UNC\pc\a")), r"\\pc\a");
    }

    #[test]
    fn names_follow_the_interface_language_and_are_searchable() {
        let r = Row {
            family: "My Mincho".into(),
            local: Some("わたしの明朝".into()),
            names: BTreeMap::from([("zh-Hant".to_string(), "我的明體".to_string())]),
            ..Row::default()
        };
        assert_eq!(r.display("zh-Hant-TW"), "我的明體");
        assert_eq!(r.display("ko"), "わたしの明朝");
        assert!(r.matches(" mincho ") && r.matches("明體") && !r.matches("gothic"));
    }

    #[test]
    fn choice_reads_the_settings_and_ignores_junk() {
        let layer = crate::settings::parse_global(
            b"[fonts]\nextra_dirs = [\"a\", \"a\"]\ndisabled = [\"X\"]\n[fonts.prefer]\nAlpha = \"system\"\nBeta = \"moon\"\n",
        )
        .layer;
        let c = Choice::from_layer(Some(&layer));
        assert_eq!(c.extra_dirs, ["a"]);
        assert!(c.disabled.contains("X"));
        assert_eq!(
            c.prefer,
            BTreeMap::from([("Alpha".into(), "system".into())])
        );
        let base = Path::new("conf");
        let dirs = c.scan_dirs(Some(base), Some(Path::new("prog")));
        assert_eq!(
            dirs,
            [
                ("user".to_string(), base.join("fonts")),
                ("extra".to_string(), base.join("a")),
                ("program".to_string(), PathBuf::from("prog")),
            ]
        );
    }
}
