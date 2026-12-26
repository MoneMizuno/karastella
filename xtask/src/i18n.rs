//! 三語的翻譯流程（diagnostics §4、§11）。
//!
//! - `cargo xtask i18n`：
//!   1. 從 `docs/spec/diagnostics.md` 的 §5（全表）與 §6（選句的值）產生 `apps/karastella_qt/codes_table.py`
//!      ——機器可讀的代碼表，外加給 `pyside6-lupdate` 抓翻譯鍵的 `translate("Codes", 鍵)`；
//!   2. 用 `pyside6-lupdate` 更新 `apps/i18n/` 的 `.ts`：介面字串 `ui_<語言>.ts`（原文是繁中，所以只有 ja、en、ko），
//!      代碼 `codes_<語言>.ts`（鍵是代碼，三語都要）；
//!   3. 用 `pyside6-lrelease` 編成 `target/studio/i18n/karastella_<語言>.qm`。
//! - `cargo xtask check` 的 i18n 一項（[`check`]）：代碼表是最新的、`.ts` 跟得上原始碼（在 `target/` 的複本上
//!   重跑 lupdate 比對）、`tools/check_i18n.py` 的完整性檢查（三語齊、參數、助記符）、lrelease 編得過。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// 介面語言（settings §8 `ui_language` 的值）與 Qt 的語言碼。
pub const LANGUAGES: [(&str, &str); 4] = [
    ("zh-Hant-TW", "zh_TW"),
    ("ja", "ja"),
    ("en", "en"),
    // 韓文（PV-118：測試版的翻譯）
    ("ko", "ko"),
];

const TABLE: &str = "apps/karastella_qt/codes_table.py";
/// 同一份代碼表給 Rust 版畫面用（代碼的句子照 `apps/i18n/codes_<語言>.ts`，由 karastella-ui-slint 的 build.rs 讀）
const RUST_TABLE: &str = "crates/karastella-ui-slint/src/codes_data.rs";
const TS_DIR: &str = "apps/i18n";

#[derive(Debug, Clone, PartialEq)]
struct Arg {
    name: String,
    /// 型別（diagnostics §3.3）的英文代號
    kind: &'static str,
    /// 句中參數（每次都有、進句子）；細節、可省略與選句參數都不是
    sentence: bool,
    optional: bool,
}

#[derive(Debug)]
struct Code {
    code: String,
    /// 種類：read、validate、recognize、project、detect、read_error、write_error、io_error、loss、export、runtime
    category: &'static str,
    severity: Option<&'static str>,
    args: Vec<Arg>,
    /// 選句參數（一個代碼最多一個；§3.3）
    select: Option<String>,
    values: Vec<String>,
}

impl Code {
    /// 句子裡有次數參數時，查翻譯要把它當 Qt 的 n（diagnostics §4.2）。
    fn numerus(&self) -> bool {
        self.args.iter().any(|a| a.sentence && a.kind == "count")
    }
}

const TYPES: [(&str, &str); 19] = [
    ("位元組或數量", "bytes_or_count"),
    ("編碼清單", "encodings"),
    ("JSON 指標", "pointer"),
    ("次數", "count"),
    ("整數", "int"),
    ("時間", "time"),
    ("長度", "duration"),
    ("位元組", "bytes"),
    ("編號", "number"),
    ("字串", "string"),
    ("路徑", "path"),
    ("代碼", "code"),
    ("編碼", "encoding"),
    ("格式", "format"),
    ("外掛", "plugin"),
    ("播放器", "player"),
    ("輸出檔", "file"),
    ("選句", "select"),
    ("列舉", "enum"),
];

fn category(section: &str) -> Option<&'static str> {
    Some(match section {
        "5.1" => "read",
        "5.2" => "validate",
        "5.3" => "recognize",
        "5.4" => "project",
        "5.5" => "detect",
        "5.6" => "read_error",
        "5.7" => "write_error",
        "5.8" => "io_error",
        "5.9" => "loss",
        "5.10" => "export",
        "5.11" => "runtime",
        _ => return None,
    })
}

fn severity(cell: &str) -> Result<Option<&'static str>, String> {
    Ok(Some(match cell {
        "錯誤" => "error",
        "警告" => "warning",
        "資訊" => "info",
        "提醒" => "reminder",
        "—" => return Ok(None),
        // ipc.adapter_log：照播放器外掛送來的等級
        c if c.starts_with("錯誤或警告") => "varies",
        c => return Err(format!("看不懂的嚴重度「{c}」")),
    }))
}

/// 以「；」切開，但不切全形括號裡面的（例：「字串（細節；外掛自己的說明）」）。
fn split_args(cell: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for ch in cell.chars() {
        match ch {
            '（' => depth += 1,
            '）' => depth -= 1,
            '；' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).collect()
}

fn parse_args(cell: &str) -> Result<Vec<Arg>, String> {
    let cell = match cell {
        "—" => return Ok(Vec::new()),
        // §5.8：每個 IoError 都有的三個參數
        "共通" => "path：路徑；op：列舉（細節）；os_error?：整數（細節）",
        c => c,
    };
    let mut args = Vec::new();
    for part in split_args(cell) {
        let (name, rest) = part
            .split_once('：')
            .ok_or_else(|| format!("參數「{part}」沒有「名稱：型別」"))?;
        let (name, optional) = match name.strip_suffix('?') {
            Some(n) => (n, true),
            None => (name, false),
        };
        let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            return Err(format!("參數名「{name}」不合 [a-z][a-z0-9_]*"));
        }
        let kind = TYPES
            .iter()
            .find(|(zh, _)| rest.starts_with(zh))
            .map(|(_, en)| *en)
            .ok_or_else(|| format!("參數「{part}」的型別看不懂"))?;
        let detail = rest.contains("（細節");
        args.push(Arg {
            name: name.to_string(),
            kind,
            sentence: !(detail || optional || kind == "select"),
            optional,
        });
    }
    Ok(args)
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|c| c.trim().to_string())
        .collect()
}

fn code_list(cell: &str) -> Vec<String> {
    cell.split('、')
        .map(|c| c.trim().trim_matches('`').to_string())
        .collect()
}

fn parse(md: &str) -> Result<Vec<Code>, String> {
    let mut codes: Vec<Code> = Vec::new();
    let mut section = String::new();
    // §6.1：值 → 有 NS 的格式、有 PM 的格式
    let mut forms_ns = Vec::new();
    let mut forms_pm = Vec::new();
    // §6.2：（代碼, 參數）→ 值
    let mut selects: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (i, line) in md.lines().enumerate() {
        let at = |e: String| format!("diagnostics.md 第 {} 行：{e}", i + 1);
        if let Some(h) = line.strip_prefix("### ") {
            section = h.split_whitespace().next().unwrap_or("").to_string();
            continue;
        }
        if !line.starts_with("| `") {
            continue;
        }
        let c = cells(line);
        if let Some(cat) = category(&section) {
            if c.len() != 6 {
                return Err(at(format!("全表的列要 6 欄，這列 {} 欄", c.len())));
            }
            let code = c[0].trim_matches('`').to_string();
            let args = parse_args(&c[3]).map_err(at)?;
            let selects_in: Vec<&Arg> = args
                .iter()
                .filter(|a| a.kind == "select" && !a.optional)
                .collect();
            if selects_in.len() > 1 {
                return Err(at(format!("{code} 有兩個以上的選句參數（§3.3 最多一個）")));
            }
            codes.push(Code {
                select: selects_in.first().map(|a| a.name.clone()),
                code,
                category: cat,
                severity: severity(&c[1]).map_err(at)?,
                args,
                values: Vec::new(),
            });
        } else if section == "6.1" {
            if c.len() != 6 {
                return Err(at("§6.1 的列要 6 欄".into()));
            }
            let value = c[0].trim_matches('`').to_string();
            if c[2..].iter().any(|x| x.starts_with("NS")) {
                forms_ns.push(value.clone());
            }
            if c[2..].iter().any(|x| x.starts_with("PM")) {
                forms_pm.push(value);
            }
        } else if section == "6.2" {
            if c.len() != 4 {
                return Err(at("§6.2 的列要 4 欄".into()));
            }
            let value = c[2].trim_matches('`').to_string();
            for code in code_list(&c[0]) {
                selects
                    .entry((code, c[1].clone()))
                    .or_default()
                    .push(value.clone());
            }
        }
    }
    selects.insert(("time.nonstandard_tag".into(), "form".into()), forms_ns);
    selects.insert(("time.player_mismatch".into(), "form".into()), forms_pm);

    let mut seen = BTreeSet::new();
    for c in &codes {
        if !seen.insert(c.code.clone()) {
            return Err(format!("代碼 {} 在全表裡出現兩次", c.code));
        }
    }
    for ((code, param), values) in &selects {
        let Some(c) = codes.iter_mut().find(|c| &c.code == code) else {
            return Err(format!("§6 的 {code} 不在全表裡"));
        };
        if !c
            .args
            .iter()
            .any(|a| &a.name == param && a.kind == "select")
        {
            return Err(format!("§6 的 {code} 沒有選句參數 {param}"));
        }
        let mut uniq = BTreeSet::new();
        if let Some(dup) = values.iter().find(|v| !uniq.insert(*v)) {
            return Err(format!("§6 的 {code} {param} 的值 {dup} 重複"));
        }
        // 可以省略的選句參數（例：write.plugin_failed 的 rule）只在細節裡照原樣顯示，不選句子
        if c.select.as_deref() == Some(param.as_str()) {
            c.values = values.clone();
        }
    }
    for c in &codes {
        if c.select.is_some() && c.values.is_empty() {
            return Err(format!("{} 的選句參數在 §6 沒有值", c.code));
        }
    }
    if codes.len() < 100 {
        return Err(format!(
            "僅讀取到 {} 個代碼，diagnostics.md 的格式可能變了",
            codes.len()
        ));
    }
    Ok(codes)
}

fn py_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn render(codes: &[Code]) -> String {
    let mut s = String::new();
    s.push_str(
        "\"\"\"代碼的機器可讀表（diagnostics §5、§6、§11）與給 pyside6-lupdate 抓的翻譯鍵（§4.1）。\n\n\
         由 `cargo xtask i18n` 從 docs/spec/diagnostics.md 產生，不要手改；`cargo xtask check` 會比對。\n\
         \"\"\"\n\n\
         # 代碼 → (種類, 嚴重度, 參數, 選句參數, 選句的值)\n\
         # 參數：(名稱, 型別, 句中, 可省略)；型別照 diagnostics §3.3（count＝次數、duration＝長度…）。\n\
         # 嚴重度：None＝不是診斷（ReadError、WriteError、IoError、會失去的分類）；varies＝照外掛送來的等級。\n\
         CODES = {\n",
    );
    for c in codes {
        let args: Vec<String> = c
            .args
            .iter()
            .map(|a| {
                format!(
                    "({}, {}, {}, {})",
                    py_str(&a.name),
                    py_str(a.kind),
                    if a.sentence { "True" } else { "False" },
                    if a.optional { "True" } else { "False" }
                )
            })
            .collect();
        let args = match args.len() {
            0 => "()".to_string(),
            1 => format!("({},)", args[0]),
            _ => format!("({})", args.join(", ")),
        };
        let values: Vec<String> = c.values.iter().map(|v| py_str(v)).collect();
        let values = match values.len() {
            0 => "()".to_string(),
            1 => format!("({},)", values[0]),
            _ => format!("({})", values.join(", ")),
        };
        let _ = writeln!(
            s,
            "    {}: ({}, {}, {}, {}, {}),",
            py_str(&c.code),
            py_str(c.category),
            c.severity.map_or("None".to_string(), py_str),
            args,
            c.select.as_deref().map_or("None".to_string(), py_str),
            values
        );
    }
    s.push_str(
        "}\n\n\n\
         def _keys(translate):\n    \
         \"\"\"翻譯鍵（diagnostics §4.1）：`代碼`、`代碼#label`、`代碼#選句參數=值`。不會被呼叫，只給 lupdate 抓。\n\n    \
         句子裡有次數參數的鍵多傳一個 n，lupdate 才把它當成要分單複數的訊息（§4.2）。\n    \
         \"\"\"\n",
    );
    for c in codes {
        let n = if c.numerus() { ", None, 1" } else { "" };
        let _ = writeln!(s, "    translate(\"Codes\", {}{n})", py_str(&c.code));
        let _ = writeln!(
            s,
            "    translate(\"Codes\", {})",
            py_str(&format!("{}#label", c.code))
        );
        if let Some(sel) = &c.select {
            for v in &c.values {
                let _ = writeln!(
                    s,
                    "    translate(\"Codes\", {}{n})",
                    py_str(&format!("{}#{sel}={v}", c.code))
                );
            }
        }
    }
    s
}

fn rs_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Rust 版的代碼表：（代碼, 參數〔名稱, 型別, 句中, 可省略〕, 選句參數）。種類、嚴重度、選句的值畫面用不到，不放。
fn render_rust(codes: &[Code]) -> String {
    let mut s = String::from(
        "// 代碼的機器可讀表（diagnostics §5、§6；Rust 版畫面的 code_text 用）。\n\
         // 由 `cargo xtask i18n` 從 docs/spec/diagnostics.md 產生，不要手改；`cargo xtask check` 會比對。\n\
         // 句子在 apps/i18n/codes_<語言>.ts（build.rs 讀）。\n\n\
         /// 一個參數：（名稱, 型別, 句中, 可省略）\n\
         pub type CodeParam = (&'static str, &'static str, bool, bool);\n\n\
         /// （代碼, 參數, 選句參數）\n\
         #[rustfmt::skip]\n\
         pub const CODES: &[(&str, &[CodeParam], Option<&str>)] = &[\n",
    );
    for c in codes {
        let args: Vec<String> = c
            .args
            .iter()
            .map(|a| {
                format!(
                    "({}, {}, {}, {})",
                    rs_str(&a.name),
                    rs_str(a.kind),
                    a.sentence,
                    a.optional
                )
            })
            .collect();
        let _ = writeln!(
            s,
            "    ({}, &[{}], {}),",
            rs_str(&c.code),
            args.join(", "),
            c.select
                .as_deref()
                .map_or("None".to_string(), |x| format!("Some({})", rs_str(x)))
        );
    }
    s.push_str("];\n");
    s
}

fn table_text(root: &Path) -> Result<String, String> {
    Ok(render(&codes_of(root)?))
}

fn codes_of(root: &Path) -> Result<Vec<Code>, String> {
    let md = std::fs::read_to_string(root.join("docs/spec/diagnostics.md"))
        .map_err(|e| format!("讀不到 diagnostics.md：{e}"))?;
    parse(&md)
}

fn rust_table_text(root: &Path) -> Result<String, String> {
    Ok(render_rust(&codes_of(root)?))
}

struct Tools {
    lupdate: PathBuf,
    lrelease: PathBuf,
    python: PathBuf,
}

fn tools(root: &Path) -> Option<Tools> {
    let base = root.join(".toolchain").join("python");
    let (scripts, exe) = if cfg!(windows) {
        (base.join("Scripts"), ".exe")
    } else {
        (base.join("bin"), "")
    };
    let python = if cfg!(windows) {
        base.join("python.exe")
    } else {
        base.join("bin").join("python3")
    };
    let t = Tools {
        lupdate: scripts.join(format!("pyside6-lupdate{exe}")),
        lrelease: scripts.join(format!("pyside6-lrelease{exe}")),
        python,
    };
    for p in [&t.lupdate, &t.lrelease, &t.python] {
        if !p.is_file() {
            eprintln!(
                "✗ 找不到 {}（PySide6-Essentials 在 .toolchain/python/）",
                p.display()
            );
            return None;
        }
    }
    Some(t)
}

fn run_quiet(label: &str, cmd: &mut Command) -> bool {
    match cmd.output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            eprintln!("✗ {label} 失敗（{}）", o.status);
            eprintln!("{}", String::from_utf8_lossy(&o.stdout));
            eprintln!("{}", String::from_utf8_lossy(&o.stderr));
            false
        }
        Err(e) => {
            eprintln!("✗ {label} 無法執行：{e}");
            false
        }
    }
}

/// 在 `ts_dir` 的 `.ts` 上跑 lupdate（`-no-obsolete`：拿掉原始碼裡已經沒有的字串；不寫位置，免得行號變動造成差異）。
/// 介面字串不讓 lupdate 直接掃原始碼：它的 Python 解析會漏抓、判錯單複數（tools/i18n_extract.py 的說明），
/// 先由 `tools/i18n_extract.py` 寫成中介檔 `stub`，再讓 lupdate 讀中介檔。
fn lupdate(root: &Path, t: &Tools, ts_dir: &Path, stub: &Path) -> bool {
    let mut x = Command::new(&t.python);
    x.current_dir(root)
        .args(["-I", "-B", "-X", "utf8", "tools/i18n_extract.py"])
        .arg(root)
        .arg(stub);
    if !run_quiet("tools/i18n_extract.py", &mut x) {
        return false;
    }
    let ui: Vec<PathBuf> = ["ja", "en", "ko"]
        .iter()
        .map(|l| ts_dir.join(format!("ui_{l}.ts")))
        .collect();
    let codes: Vec<PathBuf> = LANGUAGES
        .iter()
        .map(|(_, q)| ts_dir.join(format!("codes_{q}.ts")))
        .collect();
    let mut a = Command::new(&t.lupdate);
    a.current_dir(root)
        .args([
            "-locations",
            "none",
            "-no-obsolete",
            "-silent",
            "-source-language",
            "zh_TW",
        ])
        .arg(stub)
        .arg("-ts")
        .args(&ui);
    let mut b = Command::new(&t.lupdate);
    b.current_dir(root)
        .args([
            "-locations",
            "none",
            "-no-obsolete",
            "-silent",
            "-source-language",
            "en",
        ])
        .arg(root.join(TABLE))
        .arg("-ts")
        .args(&codes);
    run_quiet("lupdate（介面字串）", &mut a) && run_quiet("lupdate（代碼）", &mut b)
}

/// 編 `.qm`：每種語言一個 `karastella_<語言>.qm`（介面字串＋代碼；繁中只有代碼）。
pub fn lrelease(root: &Path, ts_dir: &Path, out: &Path) -> bool {
    let Some(t) = tools(root) else {
        return false;
    };
    lrelease_with(&t, ts_dir, out)
}

fn lrelease_with(t: &Tools, ts_dir: &Path, out: &Path) -> bool {
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("✗ 建不了 {}：{e}", out.display());
        return false;
    }
    let mut ok = true;
    for (_, q) in LANGUAGES {
        let mut c = Command::new(&t.lrelease);
        c.arg("-silent");
        if q != "zh_TW" {
            c.arg(ts_dir.join(format!("ui_{q}.ts")));
        }
        c.arg(ts_dir.join(format!("codes_{q}.ts")))
            .arg("-qm")
            .arg(out.join(format!("karastella_{q}.qm")));
        ok &= run_quiet(&format!("lrelease {q}"), &mut c);
    }
    ok
}

pub fn generate(root: &Path) -> ExitCode {
    let text = match table_text(root) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::from(1);
        }
    };
    let path = root.join(TABLE);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        if let Err(e) = std::fs::write(&path, &text) {
            eprintln!("✗ 寫不了 {}：{e}", path.display());
            return ExitCode::from(1);
        }
        println!("✓ 更新了 {TABLE}");
    }
    match rust_table_text(root) {
        Ok(text) => {
            let path = root.join(RUST_TABLE);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                if let Err(e) = std::fs::write(&path, &text) {
                    eprintln!("✗ 寫不了 {}：{e}", path.display());
                    return ExitCode::from(1);
                }
                println!("✓ 更新了 {RUST_TABLE}");
            }
        }
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::from(1);
        }
    }
    let Some(t) = tools(root) else {
        return ExitCode::from(1);
    };
    let ts_dir = root.join(TS_DIR);
    if let Err(e) = std::fs::create_dir_all(&ts_dir) {
        eprintln!("✗ 建不了 {}：{e}", ts_dir.display());
        return ExitCode::from(1);
    }
    let stub = root.join("target").join("i18n").join("ui_strings.py");
    if !lupdate(root, &t, &ts_dir, &stub) {
        return ExitCode::from(1);
    }
    println!("✓ 更新了 {TS_DIR}/*.ts（還沒翻的字串在 tools/check_i18n.py 會列出）");
    let out = root.join("target").join("studio").join("i18n");
    if !lrelease_with(&t, &ts_dir, &out) {
        return ExitCode::from(1);
    }
    println!("✓ 編好了 {}", out.display());
    ExitCode::SUCCESS
}

fn copy_dir_files(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        std::fs::remove_dir_all(to).map_err(|e| format!("清不掉 {}：{e}", to.display()))?;
    }
    std::fs::create_dir_all(to).map_err(|e| format!("建不了 {}：{e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("讀不到 {}：{e}", from.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.is_file() {
            std::fs::copy(&p, to.join(p.file_name().unwrap_or_default()))
                .map_err(|e| format!("複製 {}：{e}", p.display()))?;
        }
    }
    Ok(())
}

/// `cargo xtask check` 的 i18n 一項。
pub fn check(root: &Path) -> bool {
    println!("── i18n（代碼表、.ts、完整性、lrelease）");
    let mut ok = true;
    match table_text(root) {
        Ok(text) => {
            if std::fs::read_to_string(root.join(TABLE)).ok().as_deref() != Some(text.as_str()) {
                eprintln!("✗ {TABLE} 不是最新的：跑 cargo xtask i18n");
                ok = false;
            }
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ok = false;
        }
    }
    match rust_table_text(root) {
        Ok(text) => {
            if std::fs::read_to_string(root.join(RUST_TABLE))
                .ok()
                .as_deref()
                != Some(text.as_str())
            {
                eprintln!("✗ {RUST_TABLE} 不是最新的：跑 cargo xtask i18n");
                ok = false;
            }
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ok = false;
        }
    }
    let Some(t) = tools(root) else {
        return false;
    };
    // .ts 跟得上原始碼：在 target/ 的複本上重跑 lupdate，結果要和提交的一樣
    let ts_dir = root.join(TS_DIR);
    let copy = root.join("target").join("i18n-check").join("ts");
    if let Err(e) = copy_dir_files(&ts_dir, &copy) {
        eprintln!("✗ {e}");
        return false;
    }
    let stub = root.join("target").join("i18n-check").join("ui_strings.py");
    if lupdate(root, &t, &copy, &stub) {
        for e in std::fs::read_dir(&ts_dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap_or_default();
            if std::fs::read(&p).ok() != std::fs::read(copy.join(name)).ok() {
                eprintln!(
                    "✗ {} 跟不上原始碼：跑 cargo xtask i18n",
                    p.file_name().unwrap_or_default().to_string_lossy()
                );
                ok = false;
            }
        }
    } else {
        ok = false;
    }
    let mut c = Command::new(&t.python);
    c.current_dir(root)
        .args(["-I", "-B", "-X", "utf8", "tools/check_i18n.py"]);
    ok &= crate::studio::ok("tools/check_i18n.py", &mut c);
    ok &= lrelease_with(
        &t,
        &ts_dir,
        &root.join("target").join("i18n-check").join("qm"),
    );
    ok
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn args_split_outside_parentheses() {
        let a = parse_args(
            "plugin：外掛；reason：選句（§6.2）；message?：字串（細節；外掛自己的說明，不當指令）",
        )
        .unwrap();
        assert_eq!(a.len(), 3);
        assert!(a[0].sentence && a[0].kind == "plugin");
        assert!(!a[1].sentence && a[1].kind == "select");
        assert!(a[2].optional && !a[2].sentence && a[2].kind == "string");
    }

    #[test]
    fn io_errors_share_three_args() {
        let a = parse_args("共通").unwrap();
        let names: Vec<&str> = a.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["path", "op", "os_error"]);
        assert!(a[0].sentence && !a[1].sentence && a[2].optional);
    }

    #[test]
    fn diagnostics_md_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let md = std::fs::read_to_string(root.join("docs/spec/diagnostics.md")).unwrap();
        let codes = parse(&md).unwrap();
        let get = |c: &str| codes.iter().find(|x| x.code == c).unwrap();
        assert!(
            get("time.nonstandard_tag")
                .values
                .contains(&"comma".to_string())
        );
        assert!(
            !get("time.nonstandard_tag")
                .values
                .contains(&"k_fraction".to_string())
        );
        assert!(
            get("time.player_mismatch")
                .values
                .contains(&"k_fraction".to_string())
        );
        assert_eq!(get("channel.timeout").values, ["studio", "lyrics"]);
        assert!(get("write.negative_time").numerus());
        assert_eq!(get("write.plugin_failed").select.as_deref(), Some("reason"));
    }
}
