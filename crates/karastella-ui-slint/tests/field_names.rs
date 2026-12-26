//! 每個欄位都有報讀軟體念得出來的名稱（docs/spec/gui-style.md §7）：逐一看畫面檔裡的文字框、下拉、數字框、滑桿，
//! 不是設了 `accessible-label`，就是把名稱交給共用元件的 `label`。沒有名稱時報讀軟體只會念「下拉方塊」。

use std::path::Path;

/// Slint 內建的欄位：名稱寫在 `accessible-label`。
const STD: &[&str] = &[
    "LineEdit",
    "TextEdit",
    "TextInput",
    "ComboBox",
    "SpinBox",
    "Slider",
];
/// 共用元件：名稱寫在 `label`，由元件交給裡面的文字框。
const KIT: &[&str] = &[
    "KNumber",
    "KColor",
    "KEditCombo",
    "PlainEdit",
    "PlainField",
    "SourceEdit",
];

/// 這一行是哪一種欄位的開頭（`編號 := 元件 {`、`if 條件: 元件 {`、`for …: 元件 {`）；定義元件的那一行不算。
fn field_on(line: &str) -> Option<&'static str> {
    let head = line.split("//").next()?.split('{').next()?.trim_end();
    if !line.contains('{') || head.contains("component ") || head.contains("import ") {
        return None;
    }
    let name = head
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .next()?;
    STD.iter().chain(KIT).find(|k| **k == name).copied()
}

/// 從 `at` 那一行開始、到大括號收完為止。
fn block(lines: &[&str], at: usize) -> String {
    let mut depth = 0i32;
    let mut out = String::new();
    for line in &lines[at..] {
        let code = line.split("//").next().unwrap_or("");
        depth += i32::try_from(code.matches('{').count()).unwrap_or(0);
        depth -= i32::try_from(code.matches('}').count()).unwrap_or(0);
        out.push_str(code);
        out.push('\n');
        if depth <= 0 {
            break;
        }
    }
    out
}

#[test]
#[allow(clippy::disallowed_methods)]
fn every_field_has_a_name_for_screen_readers() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let (mut seen, mut missing) = (0, Vec::new());
    let mut files: Vec<_> = std::fs::read_dir(&ui)
        .expect("讀得到畫面檔的資料夾")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "slint"))
        .collect();
    files.sort();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("讀得到畫面檔");
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // 藍圖樣稿只拿來畫圖
        if name.starts_with("bp_") || name.starts_with("blueprint") {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let Some(kind) = field_on(line) else {
                continue;
            };
            seen += 1;
            let body = block(&lines, i);
            let named = if STD.contains(&kind) {
                body.contains("accessible-label:") || body.contains("accessible-role: none")
            } else {
                body.contains(" label:")
            };
            if !named {
                missing.push(format!("{name}:{} {kind}", i + 1));
            }
        }
    }
    assert!(seen > 90, "只找到 {seen} 個欄位，檢查可能沒走到畫面檔");
    assert!(
        missing.is_empty(),
        "沒有名稱的欄位（補 accessible-label，共用元件補 label）：\n{}",
        missing.join("\n")
    );
}

#[test]
fn finds_fields_however_they_are_written() {
    assert_eq!(field_on("    cb := ComboBox {"), Some("ComboBox"));
    assert_eq!(field_on("if f.kind == 2: KNumber {"), Some("KNumber"));
    assert_eq!(field_on("x := LineEdit { width: 1px; }"), Some("LineEdit"));
    assert_eq!(
        field_on("export component KNumber inherits HorizontalLayout {"),
        None
    );
    assert_eq!(
        field_on("import { LineEdit } from \"std-widgets.slint\";"),
        None
    );
    assert_eq!(field_on("// LineEdit { 說明"), None);
}
