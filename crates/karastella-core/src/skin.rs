//! 樣式包（overlay-design §6；lyrics-ui §3.3、§3.6）：`skin.toml` 第 1 版的解析與驗證、資產上限、
//! 字型的結構檢查。
//!
//! - **純的那一半**（[`parse`]）：給 `skin.toml` 的文字與樣式包裡每個檔的位元組（已經讀進記憶體），回驗證過的結果；
//!   屬性測試與模糊測試對它（robustness-and-safety §7）。
//! - **讀磁碟的那一半**（[`load_dir`]）：照 §6.3「讀一次」——每個檔僅讀取一次進記憶體（不跟隨連結；總量照上限），驗證的
//!   就是這份位元組；寫進 `skins/` 與交給 Qt 的也是同一份。唯讀，不寫任何東西。
//! - `skin.toml` 的結構照設定檔 `[overlay]` 的樹狀寫法，只收「樣式包能設定的欄位」；值域只在這裡定一處
//!   （Python 的 style.py、overlay.py 照這裡給的值）。
//! - 上限（§6.2）之後**只能放寬、不收緊**。

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// 上限（只能放寬）。
pub const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_FILES: usize = 64;
/// 樣式包資料夾本身是第 0 層，最多到第 3 層。
pub const MAX_DEPTH: usize = 3;
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const MAX_TOML_DEPTH: usize = 4;
pub const MAX_TOML_ARRAY: usize = 32;
pub const MAX_TOML_STRING: usize = 1024;
pub const MAX_NAME_GRAPHEMES: usize = 64;
pub const MAX_DESCRIPTION_GRAPHEMES: usize = 256;
pub const MAX_FONT_BYTES: u64 = 40 * 1024 * 1024;
pub const MAX_FONTS: usize = 8;
pub const MAX_LICENSE_BYTES: u64 = 1024 * 1024;
pub const MAX_FAMILY_CHARS: usize = 128;

/// 角色（style.py 的 ROLES）與可以設的文字系統（`emoji`、`zh` 不給樣式包設）。
pub const ROLES: [&str; 4] = ["main", "ruby", "simultaneous", "translation"];
pub const SCRIPTS: [&str; 6] = ["ja", "zh-Hant", "zh-Hans", "ko", "latin", "other"];
pub const ANCHORS: [&str; 9] = [
    "top_left",
    "top",
    "top_right",
    "left",
    "center",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];
/// 系統色（跟著系統配色）。
pub const SYSTEM_COLORS: [&str; 3] = ["system:window", "system:text", "system:highlight"];

/// 數值欄位的值域（PV-85）：**只在這裡定**，桌面歌詞、Studio 預覽、設定畫面經綁定
/// `karastella.skin_ranges` 讀同一份。鍵是 `overlay.` 底下的路徑，
/// `fonts.*` 是每個角色的欄位；`size`、`letter_spacing`、`outline_width` 收小數，其他的收整數。
pub const RANGES: [(&str, i64, i64); 12] = [
    ("opacity", 20, 100),
    ("fonts.size", 8, 400),
    ("fonts.weight", 100, 900),
    ("fonts.letter_spacing", -20, 100),
    // 外框粗細（0～8 px、0.5 一格；0＝沒有外框）
    ("fonts.outline_width", 0, 8),
    // 名牌讀音的大小（名字字級的倍數；0＝不顯示）
    ("fonts.ruby_scale", 0, 1),
    ("fonts.shadow_alpha", 0, 100),
    ("fonts.shadow_dx", -20, 20),
    ("fonts.shadow_dy", -20, 20),
    ("layout.margin", 0, 1000),
    ("layout.max_width", 200, 16000),
    ("layout.line_spacing", 0, 400),
];

/// `RANGES` 裡的一項（沒有的鍵是寫錯了：測試保證每個用到的鍵都在表裡）。
fn range(key: &str) -> (i64, i64) {
    RANGES
        .iter()
        .find(|(k, _, _)| *k == key)
        .map_or((0, -1), |&(_, lo, hi)| (lo, hi))
}

fn int_range(v: &Value, key: &str) -> bool {
    let (lo, hi) = range(key);
    int_in(v, lo, hi)
}

#[expect(clippy::cast_precision_loss, reason = "值域都是小整數")]
fn num_range(v: &Value, key: &str) -> bool {
    let (lo, hi) = range(key);
    num_in(v, lo as f64, hi as f64)
}

/// 被拒的原因（diagnostics 的 `skin.rejected` 的 `reason`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub reason: &'static str,
    /// 給記錄與畫面用的細節（英文；檔名照原樣）
    pub detail: String,
}

fn reject(reason: &'static str, detail: impl Into<String>) -> Rejected {
    Rejected {
        reason,
        detail: detail.into(),
    }
}

/// 一則提示（略過的鍵、值不對的鍵、略過的檔、字型撞名之類）；不影響載入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub code: &'static str,
    pub what: String,
}

/// 樣式包附的一個字型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinFont {
    /// 樣式包裡的相對路徑（`/` 分隔）
    pub file: String,
    /// 字型自己宣告的家族名（清理過）
    pub family: String,
}

/// 驗證過的樣式包。
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: String,
    pub author: Option<String>,
    pub description: Option<String>,
    /// 照設定檔 `[overlay]` 樹狀結構的欄位（只有樣式包能設定、值也合格的那些）
    pub overlay: Value,
    pub fonts: Vec<SkinFont>,
    /// 要複製的檔（相對路徑 → 位元組）：`skin.toml`、字型、授權文件；系統雜檔不在裡面
    pub files: BTreeMap<String, Vec<u8>>,
    pub notes: Vec<Note>,
}

fn note(notes: &mut Vec<Note>, code: &'static str, what: impl Into<String>) {
    notes.push(Note {
        code,
        what: what.into(),
    });
}

/// 檔案的種類（副檔名，不分大小寫）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Manifest,
    Font,
    License,
    Junk,
}

fn kind_of(rel: &str) -> Result<Kind, Rejected> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let lower = name.to_lowercase();
    if rel == "skin.toml" {
        return Ok(Kind::Manifest);
    }
    if matches!(lower.as_str(), "thumbs.db" | ".ds_store" | "desktop.ini") {
        return Ok(Kind::Junk);
    }
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    match ext {
        "ttf" | "otf" => Ok(Kind::Font),
        "txt" | "md" => Ok(Kind::License),
        "qml" | "js" | "mjs" | "frag" | "vert" | "glsl" | "hlsl" | "spv" | "qsb" | "py" | "dll"
        | "exe" | "so" | "dylib" | "bat" | "cmd" | "ps1" | "sh" => Err(reject(
            "not_declarative",
            format!("{rel}: shaders, QML and scripts are not allowed"),
        )),
        _ => Err(reject(
            "bad_extension",
            format!("{rel}: this kind of file is not allowed in a skin"),
        )),
    }
}

/// 名稱比對的鍵（Unicode 大小寫折疊的近似：NFC 後轉小寫）。
fn fold(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

/// 驗證並解析（純的；檔案已經在記憶體）。`files` 的鍵是相對路徑（`/` 分隔），含 `skin.toml`。
/// `installed`：已安裝的字型家族名（撞名的提示用；只用來提示，不拒收）。
pub fn parse(files: &BTreeMap<String, Vec<u8>>, installed: &[String]) -> Result<Skin, Rejected> {
    if files.len() > MAX_FILES {
        return Err(reject(
            "too_many_files",
            format!("{} files (limit {MAX_FILES})", files.len()),
        ));
    }
    let total: u64 = files
        .values()
        .map(|b| u64::try_from(b.len()).unwrap_or(u64::MAX))
        .sum();
    if total > MAX_TOTAL_BYTES {
        return Err(reject(
            "too_large",
            format!("{total} bytes (limit {MAX_TOTAL_BYTES})"),
        ));
    }
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, Kind> = BTreeMap::new();
    let mut notes = Vec::new();
    for rel in files.keys() {
        check_rel(rel)?;
        if let Some(other) = seen.insert(fold(rel), rel) {
            return Err(reject(
                "case_clash",
                format!("{rel} and {other} differ only in letter case"),
            ));
        }
        kinds.insert(rel.as_str(), kind_of(rel)?);
    }
    let manifest = files
        .get("skin.toml")
        .ok_or_else(|| reject("bad_manifest", "skin.toml is missing"))?;
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err(reject(
            "too_large",
            format!(
                "skin.toml is {} bytes (limit {MAX_MANIFEST_BYTES})",
                manifest.len()
            ),
        ));
    }
    let text = std::str::from_utf8(manifest)
        .map_err(|_| reject("bad_manifest", "skin.toml is not UTF-8"))?;
    let doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| reject("bad_manifest", e.message().to_string()))?;
    let root = to_json(doc.as_item(), 0)?;
    let root = root.as_object().cloned().unwrap_or_default();

    // [skin]
    let meta = root
        .get("skin")
        .and_then(Value::as_object)
        .ok_or_else(|| reject("bad_manifest", "[skin] is missing"))?;
    match meta.get("format") {
        Some(Value::Number(n)) if n.as_i64() == Some(1) => {}
        Some(_) => return Err(reject("unknown_format", "only format = 1 is supported")),
        None => return Err(reject("bad_manifest", "[skin] format is missing")),
    }
    let name = text_field(meta.get("name"), MAX_NAME_GRAPHEMES).ok_or_else(|| {
        reject(
            "bad_name",
            "[skin] name is missing or not a plain line of text",
        )
    })?;
    let author = optional_text(meta.get("author"), MAX_NAME_GRAPHEMES, "author", &mut notes);
    let description = optional_text(
        meta.get("description"),
        MAX_DESCRIPTION_GRAPHEMES,
        "description",
        &mut notes,
    );
    for k in meta.keys() {
        if !matches!(
            k.as_str(),
            "format" | "name" | "author" | "description" | "fonts"
        ) {
            note(&mut notes, "skin.key_ignored", format!("skin.{k}"));
        }
    }
    for k in root.keys() {
        if k != "skin" && k != "overlay" {
            note(&mut notes, "skin.key_ignored", k.clone());
        }
    }

    // 附的字型
    let mut fonts = Vec::new();
    let declared: Vec<String> = match meta.get("fonts") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        Some(_) => {
            return Err(reject(
                "bad_manifest",
                "[skin] fonts must be a list of paths",
            ));
        }
    };
    if declared.len() > MAX_FONTS {
        return Err(reject(
            "too_many_files",
            format!("{} fonts (limit {MAX_FONTS})", declared.len()),
        ));
    }
    let installed_keys: Vec<String> = installed.iter().map(|f| fold(f)).collect();
    for path in &declared {
        check_rel(path)
            .map_err(|_| reject("path_escape", format!("{path}: not a path inside the skin")))?;
        let Some(bytes) = files.get(path) else {
            return Err(reject(
                "bad_manifest",
                format!("{path}: listed in fonts but missing"),
            ));
        };
        if kinds.get(path.as_str()) != Some(&Kind::Font) {
            return Err(reject(
                "bad_font",
                format!("{path}: only .ttf and .otf fonts"),
            ));
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FONT_BYTES {
            return Err(reject(
                "too_large",
                format!("{path}: font over {MAX_FONT_BYTES} bytes"),
            ));
        }
        let family = check_font(path, bytes)?;
        if installed_keys.contains(&fold(&family)) {
            note(&mut notes, "skin.font_shadowed", family.clone());
        }
        fonts.push(SkinFont {
            file: path.clone(),
            family,
        });
    }
    for (rel, k) in &kinds {
        if *k == Kind::Font && !declared.iter().any(|d| d == rel) {
            note(&mut notes, "skin.file_unused", (*rel).to_owned());
        }
        if *k == Kind::License
            && u64::try_from(files[*rel].len()).unwrap_or(u64::MAX) > MAX_LICENSE_BYTES
        {
            return Err(reject(
                "too_large",
                format!("{rel}: text file over {MAX_LICENSE_BYTES} bytes"),
            ));
        }
        if *k == Kind::Junk {
            note(&mut notes, "skin.file_skipped", (*rel).to_owned());
        }
    }

    // [overlay]：只收樣式包能設定的鍵、值合格的
    let overlay = match root.get("overlay") {
        None => Value::Object(Map::new()),
        Some(Value::Object(o)) => Value::Object(overlay_fields(o, &mut notes)),
        Some(_) => return Err(reject("bad_manifest", "[overlay] must be a table")),
    };

    let files = files
        .iter()
        .filter(|(rel, _)| kinds.get(rel.as_str()) != Some(&Kind::Junk))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(Skin {
        name,
        author,
        description,
        overlay,
        fonts,
        files,
        notes,
    })
}

/// 相對路徑：`/` 分隔、每一段都是合法的檔名、不准 `..`、深度不超過上限。
fn check_rel(rel: &str) -> Result<(), Rejected> {
    let parts: Vec<&str> = rel.split('/').collect();
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') {
        return Err(reject("path_escape", format!("{rel}: not a relative path")));
    }
    if parts.len() > MAX_DEPTH + 1 {
        return Err(reject(
            "too_deep",
            format!("{rel}: deeper than {MAX_DEPTH} folders"),
        ));
    }
    for p in &parts {
        if *p == ".." || *p == "." {
            return Err(reject("path_escape", format!("{rel}: . or .. in the path")));
        }
        crate::sandbox::check_name(p)
            .and_then(|()| crate::sandbox::check_new_name(p))
            .map_err(|d| reject("bad_name", format!("{rel}: {d}")))?;
    }
    Ok(())
}

/// TOML → JSON（有深度、陣列長度、字串長度的上限）。
fn to_json(item: &toml_edit::Item, depth: usize) -> Result<Value, Rejected> {
    if depth > MAX_TOML_DEPTH {
        return Err(reject("bad_manifest", "skin.toml is nested too deeply"));
    }
    Ok(match item {
        toml_edit::Item::None => Value::Null,
        toml_edit::Item::Value(v) => value_json(v, depth)?,
        toml_edit::Item::Table(t) => {
            let mut m = Map::new();
            for (k, v) in t {
                m.insert(k.to_owned(), to_json(v, depth + 1)?);
            }
            Value::Object(m)
        }
        toml_edit::Item::ArrayOfTables(a) => {
            if a.len() > MAX_TOML_ARRAY {
                return Err(reject("bad_manifest", "an array in skin.toml is too long"));
            }
            let mut out = Vec::new();
            for t in a {
                let mut m = Map::new();
                for (k, v) in t {
                    m.insert(k.to_owned(), to_json(v, depth + 2)?);
                }
                out.push(Value::Object(m));
            }
            Value::Array(out)
        }
    })
}

fn value_json(v: &toml_edit::Value, depth: usize) -> Result<Value, Rejected> {
    if depth > MAX_TOML_DEPTH {
        return Err(reject("bad_manifest", "skin.toml is nested too deeply"));
    }
    Ok(match v {
        toml_edit::Value::String(s) => {
            let s = s.value();
            if s.chars().count() > MAX_TOML_STRING {
                return Err(reject("bad_manifest", "a string in skin.toml is too long"));
            }
            Value::String(s.clone())
        }
        toml_edit::Value::Integer(i) => json!(*i.value()),
        toml_edit::Value::Float(f) => {
            serde_json::Number::from_f64(*f.value()).map_or(Value::Null, Value::Number)
        }
        toml_edit::Value::Boolean(b) => Value::Bool(*b.value()),
        toml_edit::Value::Datetime(_) => Value::Null,
        toml_edit::Value::Array(a) => {
            if a.len() > MAX_TOML_ARRAY {
                return Err(reject("bad_manifest", "an array in skin.toml is too long"));
            }
            Value::Array(
                a.iter()
                    .map(|x| value_json(x, depth + 1))
                    .collect::<Result<_, _>>()?,
            )
        }
        toml_edit::Value::InlineTable(t) => {
            let mut m = Map::new();
            for (k, x) in t {
                m.insert(k.to_owned(), value_json(x, depth + 1)?);
            }
            Value::Object(m)
        }
    })
}

/// 一行純文字（不准控制字元與換行）、字位叢集不超過上限、去掉頭尾空白後不空。
fn text_field(v: Option<&Value>, max: usize) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() || s.chars().any(char::is_control) || s.graphemes(true).count() > max {
        return None;
    }
    Some(s.to_owned())
}

fn optional_text(
    v: Option<&Value>,
    max: usize,
    key: &str,
    notes: &mut Vec<Note>,
) -> Option<String> {
    let v = v?;
    let got = text_field(Some(v), max);
    if got.is_none() {
        note(notes, "skin.value_ignored", format!("skin.{key}"));
    }
    got
}

fn color_ok(s: &str, allow_none: bool) -> bool {
    (allow_none && s.is_empty())
        || SYSTEM_COLORS.contains(&s)
        || (s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()))
}

/// `#rrggbb`（演唱者的顏色要算得出距離，不收系統色的名稱）。
fn hex_ok(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.starts_with('#') && color_ok(s, false))
}

fn int_in(v: &Value, lo: i64, hi: i64) -> bool {
    v.as_i64().is_some_and(|n| (lo..=hi).contains(&n))
}

fn num_in(v: &Value, lo: f64, hi: f64) -> bool {
    v.as_f64()
        .is_some_and(|n| n.is_finite() && (lo..=hi).contains(&n))
}

/// 角色欄位的值域（PV-85）。
fn role_field_ok(k: &str, v: &Value) -> Option<bool> {
    Some(match k {
        "size" => num_range(v, "fonts.size"),
        "weight" => int_range(v, "fonts.weight"),
        "color" => v.as_str().is_some_and(|s| color_ok(s, false)),
        "outline" | "shadow" => v.as_str().is_some_and(|s| color_ok(s, true)),
        "letter_spacing" => num_range(v, "fonts.letter_spacing"),
        "outline_width" => num_range(v, "fonts.outline_width"),
        "ruby_scale" => num_range(v, "fonts.ruby_scale"),
        "shadow_alpha" => int_range(v, "fonts.shadow_alpha"),
        "shadow_dx" | "shadow_dy" => int_range(v, &format!("fonts.{k}")),
        _ => return None,
    })
}

/// `[overlay]` 裡樣式包能設定的鍵：其他的略過並提示，值不對的那一個鍵當作沒寫並提示。
fn overlay_fields(o: &Map<String, Value>, notes: &mut Vec<Note>) -> Map<String, Value> {
    let mut out = Map::new();
    let bad =
        |notes: &mut Vec<Note>, k: &str| note(notes, "skin.value_ignored", format!("overlay.{k}"));
    for (k, v) in o {
        match k.as_str() {
            "sweep_colors" => {
                let mut m = Map::new();
                if let Some(t) = v.as_object() {
                    for (ck, cv) in t {
                        if matches!(ck.as_str(), "unsung" | "sung")
                            && cv.as_str().is_some_and(|s| color_ok(s, false))
                        {
                            m.insert(ck.clone(), cv.clone());
                        } else {
                            bad(notes, &format!("sweep_colors.{ck}"));
                        }
                    }
                } else {
                    bad(notes, k);
                }
                if !m.is_empty() {
                    out.insert(k.clone(), Value::Object(m));
                }
            }
            // 只有幾種寫法的鍵：換句方式、對齊、掃光方式、標成伴唱與強調的字怎麼畫（PV-570）
            "line_flow" | "align" | "sweep_easing" | "part_style" | "emphasis_style" => {
                let known: &[&str] = match k.as_str() {
                    "line_flow" => &["scroll", "slots"],
                    "align" => &["left", "center", "right", "alternate"],
                    "sweep_easing" => &["linear", "ease"],
                    "part_style" => &["dim", "dim_small", "plain"],
                    _ => &["line", "large", "plain"],
                };
                if v.as_str().is_some_and(|s| known.contains(&s)) {
                    out.insert(k.clone(), v.clone());
                } else {
                    bad(notes, k);
                }
            }
            "singer_chorus_color" => {
                // 合唱色（singer-display §3.6）
                if hex_ok(v) {
                    out.insert(k.clone(), v.clone());
                } else {
                    bad(notes, k);
                }
            }
            "singer_palette" => {
                // 演唱者的色盤：1～12 色，有一個不對就整個不用（singer-display §3.2）
                if v.as_array()
                    .is_some_and(|a| (1..=12).contains(&a.len()) && a.iter().all(hex_ok))
                {
                    out.insert(k.clone(), v.clone());
                } else {
                    bad(notes, k);
                }
            }
            "window_background" => {
                if v.as_str().is_some_and(|s| color_ok(s, false)) {
                    out.insert(k.clone(), v.clone());
                } else {
                    bad(notes, k);
                }
            }
            "opacity" => {
                if int_range(v, "opacity") {
                    out.insert(k.clone(), v.clone());
                } else {
                    bad(notes, k);
                }
            }
            "fonts" => {
                let mut roles = Map::new();
                for (role, fields) in v.as_object().into_iter().flatten() {
                    if !ROLES.contains(&role.as_str()) {
                        note(notes, "skin.key_ignored", format!("overlay.fonts.{role}"));
                        continue;
                    }
                    let mut m = Map::new();
                    for (fk, fv) in fields.as_object().into_iter().flatten() {
                        match role_field_ok(fk, fv) {
                            Some(true) => {
                                m.insert(fk.clone(), fv.clone());
                            }
                            Some(false) => bad(notes, &format!("fonts.{role}.{fk}")),
                            None => note(
                                notes,
                                "skin.key_ignored",
                                format!("overlay.fonts.{role}.{fk}"),
                            ),
                        }
                    }
                    if !m.is_empty() {
                        roles.insert(role.clone(), Value::Object(m));
                    }
                }
                if !roles.is_empty() {
                    out.insert(k.clone(), Value::Object(roles));
                }
            }
            "script_font_map" => {
                let mut m = Map::new();
                for (code, list) in v.as_object().into_iter().flatten() {
                    if !SCRIPTS.contains(&code.as_str()) {
                        note(
                            notes,
                            "skin.key_ignored",
                            format!("overlay.script_font_map.{code}"),
                        );
                        continue;
                    }
                    let names: Option<Vec<Value>> = list.as_array().map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                            .map(|s| Value::String(s.trim().to_owned()))
                            .collect()
                    });
                    match names {
                        Some(n) if !n.is_empty() => {
                            m.insert(code.clone(), Value::Array(n));
                        }
                        _ => bad(notes, &format!("script_font_map.{code}")),
                    }
                }
                if !m.is_empty() {
                    out.insert(k.clone(), Value::Object(m));
                }
            }
            "layout" => {
                let mut m = Map::new();
                for (lk, lv) in v.as_object().into_iter().flatten() {
                    let ok = match lk.as_str() {
                        "anchor" => lv.as_str().is_some_and(|s| ANCHORS.contains(&s)),
                        "margin" | "max_width" | "line_spacing" => {
                            int_range(lv, &format!("layout.{lk}"))
                        }
                        _ => {
                            // 螢幕、位置只屬於你（lyrics-ui §3.3）
                            note(notes, "skin.key_ignored", format!("overlay.layout.{lk}"));
                            continue;
                        }
                    };
                    if ok {
                        m.insert(lk.clone(), lv.clone());
                    } else {
                        bad(notes, &format!("layout.{lk}"));
                    }
                }
                if !m.is_empty() {
                    out.insert(k.clone(), Value::Object(m));
                }
            }
            // 只屬於你的（螢幕、行為、熱鍵、時間偏移、模式…）與不認得的：略過
            _ => note(notes, "skin.key_ignored", format!("overlay.{k}")),
        }
    }
    out
}

/// 字型的結構檢查：單一的 TrueType／OpenType 字型、表格目錄的數量與邊界、`head`／`hhea`／`maxp`／
/// `cmap`／`name` 解得開、不帶 SVG 與 sbix 彩色字表；回家族名（清理過）。
///
/// 表格由 `read-fonts`（Google Fonts 的 fontations，純 Rust、禁用 unsafe）解析。
/// 這只是把關，真正的解析由系統的字型引擎做（overlay-design §6 承認的風險面）。
fn check_font(path: &str, bytes: &[u8]) -> Result<String, Rejected> {
    use read_fonts::{FontRef, TableProvider};

    let bad = |why: &str| reject("bad_font", format!("{path}: {why}"));
    // 單一字型（TrueType 或 CFF）；字型合集、網頁字型不收
    match bytes.get(..4) {
        Some([0, 1, 0, 0] | b"OTTO" | b"true") => {}
        _ => return Err(bad("not a single TrueType or OpenType font")),
    }
    let font = FontRef::new(bytes).map_err(|e| bad(&format!("bad table directory ({e})")))?;
    let records = font.table_directory().table_records();
    if records.is_empty() || records.len() > MAX_FONT_TABLES {
        return Err(bad("bad table count"));
    }
    let mut tags = std::collections::BTreeSet::new();
    for rec in records {
        let off = usize::try_from(rec.offset()).unwrap_or(usize::MAX);
        let len = usize::try_from(rec.length()).unwrap_or(usize::MAX);
        if off.checked_add(len).is_none_or(|e| e > bytes.len()) {
            return Err(bad("a table is outside the file"));
        }
        if !tags.insert(rec.tag().to_be_bytes()) {
            return Err(bad("a table appears twice"));
        }
    }
    // 彩色字表看表格目錄本身（內容是不是合格的都一樣拒收）
    if tags.contains(b"SVG ") || tags.contains(b"sbix") {
        return Err(reject(
            "color_font",
            format!("{path}: SVG or sbix color fonts are not allowed"),
        ));
    }
    let head = font.head().map_err(|_| bad("bad head table"))?;
    if head.magic_number() != 0x5F0F_3CF5 {
        return Err(bad("bad head table"));
    }
    if !(16..=16384).contains(&head.units_per_em()) {
        return Err(bad("bad units per em"));
    }
    font.hhea().map_err(|_| bad("bad hhea table"))?;
    if font.maxp().map_err(|_| bad("bad maxp table"))?.num_glyphs() < 1 {
        return Err(bad("bad maxp table"));
    }
    let cmap = font.cmap().map_err(|_| bad("bad cmap table"))?;
    if cmap.encoding_records().is_empty() {
        return Err(bad("empty cmap table"));
    }
    for rec in cmap.encoding_records() {
        rec.subtable(cmap.offset_data())
            .map_err(|_| bad("a cmap subtable is outside the table"))?;
    }
    let name = font.name().map_err(|_| bad("no family name"))?;
    let raw = family_name(&name).ok_or_else(|| bad("no family name"))?;
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .take(MAX_FAMILY_CHARS)
        .collect::<String>()
        .trim()
        .to_owned();
    if clean.is_empty() {
        return Err(bad("empty family name"));
    }
    Ok(clean)
}

/// 一個字型最多幾張表（正常的字型二、三十張）。
const MAX_FONT_TABLES: usize = 256;

/// `name` 表的家族名：先找排版用的家族名（16），沒有才用家族名（1）；只看 Unicode 編碼的（平台 0，或平台 3 的
/// 編碼 1、10），平台 3 優先英文（0x409）。
fn family_name(name: &read_fonts::tables::name::Name<'_>) -> Option<String> {
    let mut best: [Option<(u8, String)>; 2] = [None, None];
    for rec in name.name_record() {
        let slot = match rec.name_id().to_u16() {
            16 => 0,
            1 => 1,
            _ => continue,
        };
        let (platform, encoding, lang) = (rec.platform_id(), rec.encoding_id(), rec.language_id());
        let unicode = platform == 0 || (platform == 3 && matches!(encoding, 1 | 10));
        if !unicode {
            continue;
        }
        let Ok(text) = rec.string(name.string_data()) else {
            continue;
        };
        let text: String = text.chars().collect();
        // 排名：平台 3 的英文 > 平台 3 的其他語言 > 平台 0
        let rank = match (platform, lang) {
            (3, 0x409) => 3,
            (3, _) => 2,
            _ => 1,
        };
        if best[slot].as_ref().is_none_or(|(r, _)| rank > *r) {
            best[slot] = Some((rank, text));
        }
    }
    let [typographic, family] = best;
    typographic.or(family).map(|(_, s)| s)
}

/// 雙向文字的控制字元（字型名稱裡不該有，畫面上會把名稱前後的字翻過去）。
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// 從磁碟讀一個樣式包（唯讀；§6.3）：每個檔僅讀取一次、不跟隨連結（連結就整份拒絕）、總量照上限。
pub fn load_dir(dir: &Path, installed: &[String]) -> Result<Skin, Rejected> {
    if crate::sandbox::is_link_any(dir) {
        return Err(reject("link", "the skin folder itself is a link"));
    }
    let mut files = BTreeMap::new();
    let mut total: u64 = 0;
    walk(dir, "", 0, &mut files, &mut total)?;
    parse(&files, installed)
}

fn walk(
    dir: &Path,
    prefix: &str,
    depth: usize,
    files: &mut BTreeMap<String, Vec<u8>>,
    total: &mut u64,
) -> Result<(), Rejected> {
    if depth > MAX_DEPTH {
        return Err(reject(
            "too_deep",
            format!("{prefix}: deeper than {MAX_DEPTH} folders"),
        ));
    }
    let entries = crate::sandbox::list_any(dir).map_err(|e| reject("unreadable", e.to_string()))?;
    for e in entries {
        let rel = if prefix.is_empty() {
            e.name.clone()
        } else {
            format!("{prefix}/{}", e.name)
        };
        if e.is_link {
            return Err(reject(
                "link",
                format!("{rel}: shortcuts, symbolic links and junctions are not allowed"),
            ));
        }
        let path = dir.join(&e.name);
        if e.is_dir {
            walk(&path, &rel, depth + 1, files, total)?;
            continue;
        }
        if files.len() >= MAX_FILES {
            return Err(reject(
                "too_many_files",
                format!("more than {MAX_FILES} files"),
            ));
        }
        // 系統雜檔不讀（也不複製）
        if kind_of(&rel)? == Kind::Junk {
            files.insert(rel, Vec::new());
            continue;
        }
        let left = MAX_TOTAL_BYTES.saturating_sub(*total);
        let bytes = crate::sandbox::read_nofollow_any(&path, left).map_err(|f| match f {
            crate::sandbox::ReadFailure::TooLarge { .. } => {
                reject("too_large", format!("over {MAX_TOTAL_BYTES} bytes in all"))
            }
            crate::sandbox::ReadFailure::Io(e) if e.code == "io.link" => {
                reject("link", format!("{rel}: a link"))
            }
            crate::sandbox::ReadFailure::Io(e) => reject("unreadable", e.to_string()),
        })?;
        *total += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        files.insert(rel, bytes);
    }
    Ok(())
}

/// 給畫面用的 JSON（名稱、作者、說明、`overlay`、字型、提示）。
#[must_use]
pub fn to_view(skin: &Skin) -> Value {
    json!({
        "name": skin.name,
        "author": skin.author,
        "description": skin.description,
        "overlay": skin.overlay,
        "fonts": skin.fonts.iter().map(|f| json!({"file": f.file, "family": f.family})).collect::<Vec<_>>(),
        "files": skin.files.len(),
        "bytes": skin.files.values().map(Vec::len).sum::<usize>(),
        "notes": skin.notes.iter().map(|n| json!({"code": n.code, "what": n.what})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn every_range_lookup_is_in_the_table() {
        // 程式裡用到的每個鍵都在 RANGES 裡（查不到時是 (0, -1)＝一律不合格，會默默把值丟掉）
        for k in [
            "opacity",
            "fonts.size",
            "fonts.weight",
            "fonts.letter_spacing",
            "fonts.outline_width",
            "fonts.ruby_scale",
            "fonts.shadow_alpha",
            "fonts.shadow_dx",
            "fonts.shadow_dy",
            "layout.margin",
            "layout.max_width",
            "layout.line_spacing",
        ] {
            let (lo, hi) = range(k);
            assert!(lo < hi, "{k}");
        }
        // 邊界值收、超出一點不收
        let s = parse(
            &pack(
                "[skin]\nformat = 1\nname = \"R\"\n[overlay]\nopacity = 20\n[overlay.layout]\nmax_width = 16000\nline_spacing = 401\n[overlay.fonts.main]\nsize = 400\nshadow_dx = -20\nshadow_dy = 21\n",
                &[],
            ),
            &[],
        )
        .unwrap();
        assert_eq!(s.overlay["opacity"], 20);
        assert_eq!(s.overlay["layout"]["max_width"], 16000);
        assert!(s.overlay["layout"].get("line_spacing").is_none());
        assert_eq!(s.overlay["fonts"]["main"]["shadow_dx"], -20);
        assert!(s.overlay["fonts"]["main"].get("shadow_dy").is_none());
    }

    fn pack(manifest: &str, extra: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
        let mut m = BTreeMap::new();
        m.insert("skin.toml".to_owned(), manifest.as_bytes().to_vec());
        for (k, v) in extra {
            m.insert((*k).to_owned(), v.to_vec());
        }
        m
    }

    const BASIC: &str = r##"
[skin]
format = 1
name = "KTV 經典"

[overlay]
sweep_colors = { unsung = "#FFFFFF", sung = "#40B0FF" }
align = "center"
window_background = "system:window"
opacity = 100
offset_ms = 20

[overlay.fonts.main]
size = 48
weight = 400
outline = "#202020"
shadow = ""
blink = true

[overlay.layout]
anchor = "bottom"
margin = 48
positions = {}
"##;

    #[test]
    fn a_basic_skin_keeps_only_the_skin_fields() {
        let s = parse(&pack(BASIC, &[]), &[]).unwrap();
        assert_eq!(s.name, "KTV 經典");
        let o = &s.overlay;
        assert_eq!(o["sweep_colors"]["sung"], "#40B0FF");
        assert_eq!(o["fonts"]["main"]["size"], 48);
        assert_eq!(o["fonts"]["main"]["shadow"], "");
        assert_eq!(o["layout"]["anchor"], "bottom");
        // 只屬於你的鍵與不認得的鍵：略過並提示
        assert!(o.get("offset_ms").is_none());
        assert!(o["layout"].get("positions").is_none());
        assert!(o["fonts"]["main"].get("blink").is_none());
        let ignored: Vec<&str> = s.notes.iter().map(|n| n.what.as_str()).collect();
        assert!(ignored.contains(&"overlay.offset_ms"));
        assert!(ignored.contains(&"overlay.layout.positions"));
        assert!(ignored.contains(&"overlay.fonts.main.blink"));
    }

    /// 樣式包可以設合唱色與演唱者的色盤；不是 `#rrggbb` 或太多色時整個鍵不用、有提示。
    #[test]
    fn a_skin_can_set_the_chorus_color_and_the_singer_palette() {
        let pack_of = |chorus: &str, palette: &str| {
            let m = format!(
                "[skin]\nformat = 1\nname = \"x\"\n[overlay]\nsinger_chorus_color = {chorus}\nsinger_palette = {palette}\n"
            );
            parse(&pack(&m, &[]), &[]).unwrap()
        };
        let s = pack_of("\"#AA2200\"", "[\"#112233\", \"#445566\"]");
        assert_eq!(s.overlay["singer_chorus_color"], "#AA2200");
        assert_eq!(s.overlay["singer_palette"], json!(["#112233", "#445566"]));
        assert!(s.notes.is_empty(), "{:?}", s.notes);
        let s = pack_of("\"system:text\"", "[\"#112233\", \"red\"]");
        assert!(s.overlay.get("singer_chorus_color").is_none());
        assert!(s.overlay.get("singer_palette").is_none());
        assert_eq!(s.notes.len(), 2);
        assert!(
            pack_of("\"#AA2200\"", "[]")
                .overlay
                .get("singer_palette")
                .is_none()
        );
    }

    #[test]
    fn bad_values_drop_only_that_key() {
        let m = r##"
[skin]
format = 1
name = "x"
[overlay]
opacity = 5
align = "middle"
[overlay.fonts.main]
size = 9999
color = "#12345"
weight = 700
"##;
        let s = parse(&pack(m, &[]), &[]).unwrap();
        assert!(s.overlay.get("opacity").is_none() && s.overlay.get("align").is_none());
        assert_eq!(s.overlay["fonts"]["main"], json!({"weight": 700}));
        assert_eq!(
            s.notes
                .iter()
                .filter(|n| n.code == "skin.value_ignored")
                .count(),
            4
        );
    }

    #[test]
    fn rejections() {
        let ok_head = "[skin]\nformat = 1\nname = \"x\"\n";
        let cases: Vec<(BTreeMap<String, Vec<u8>>, &str)> = vec![
            (
                pack("[skin]\nformat = 2\nname = \"x\"\n", &[]),
                "unknown_format",
            ),
            (pack("[skin]\nname = \"x\"\n", &[]), "bad_manifest"),
            (
                pack("[skin]\nformat = 1\nname = \"a\nb\"\n", &[]),
                "bad_manifest",
            ),
            (
                pack("[skin]\nformat = 1\nname = \"a\\u0007b\"\n", &[]),
                "bad_name",
            ),
            (pack("not toml [", &[]), "bad_manifest"),
            (pack(ok_head, &[("main.qml", b"x")]), "not_declarative"),
            (pack(ok_head, &[("fx/glow.frag", b"x")]), "not_declarative"),
            (pack(ok_head, &[("bg.png", b"x")]), "bad_extension"),
            (pack(ok_head, &[("a/b/c/d/e.txt", b"x")]), "too_deep"),
            (pack(ok_head, &[("../x.txt", b"x")]), "path_escape"),
            (
                pack(ok_head, &[("Read.txt", b"x"), ("read.TXT", b"y")]),
                "case_clash",
            ),
            (
                pack(
                    &format!("{ok_head}fonts = [\"f.ttf\"]\n"),
                    &[("f.ttf", b"not a font")],
                ),
                "bad_font",
            ),
            (
                pack(&format!("{ok_head}fonts = [\"missing.ttf\"]\n"), &[]),
                "bad_manifest",
            ),
            (
                pack(&format!("{ok_head}fonts = [\"../f.ttf\"]\n"), &[]),
                "path_escape",
            ),
        ];
        for (files, want) in cases {
            let got = parse(&files, &[]).unwrap_err();
            assert_eq!(got.reason, want, "{got:?}");
        }
        // 太多檔
        let mut many = pack(ok_head, &[]);
        for i in 0..MAX_FILES {
            many.insert(format!("n{i}.txt"), Vec::new());
        }
        assert_eq!(parse(&many, &[]).unwrap_err().reason, "too_many_files");
        // 深度太深的 TOML
        let deep = format!("{ok_head}[overlay]\nx = {{ a = {{ b = {{ c = {{ d = 1 }} }} }} }}\n");
        assert_eq!(
            parse(&pack(&deep, &[]), &[]).unwrap_err().reason,
            "bad_manifest"
        );
    }

    #[test]
    fn junk_files_are_skipped_and_licenses_kept() {
        let s = parse(
            &pack(
                "[skin]\nformat = 1\nname = \"x\"\n",
                &[("Thumbs.db", b"x"), ("OFL.txt", b"license")],
            ),
            &[],
        )
        .unwrap();
        assert!(s.files.contains_key("OFL.txt") && !s.files.contains_key("Thumbs.db"));
        assert!(s.notes.iter().any(|n| n.code == "skin.file_skipped"));
    }

    #[test]
    fn fonts_are_checked_and_named() {
        let head = "[skin]\nformat = 1\nname = \"x\"\nfonts = [\"fonts/A.ttf\"]\n";
        let ok = test_font("My Font", &[]);
        let s = parse(&pack(head, &[("fonts/A.ttf", &ok)]), &["Other".to_owned()]).unwrap();
        assert_eq!(
            s.fonts,
            vec![SkinFont {
                file: "fonts/A.ttf".into(),
                family: "My Font".into()
            }]
        );
        assert!(s.notes.is_empty(), "{:?}", s.notes);
        // 和已安裝的同名：照收、提示
        let s = parse(
            &pack(head, &[("fonts/A.ttf", &ok)]),
            &["my font".to_owned()],
        )
        .unwrap();
        assert!(s.notes.iter().any(|n| n.code == "skin.font_shadowed"));
        // 家族名裡的控制字元與雙向控制字元拿掉
        let tricky = test_font("\u{202E}Evil\u{7}Font", &[]);
        let s = parse(&pack(head, &[("fonts/A.ttf", &tricky)]), &[]).unwrap();
        assert_eq!(s.fonts[0].family, "EvilFont");
        // 彩色字表（內容是不是合格的都一樣拒收）
        for tag in [b"SVG ", b"sbix"] {
            let color = test_font("C", &[(*tag, b"junk")]);
            assert_eq!(
                parse(&pack(head, &[("fonts/A.ttf", &color)]), &[])
                    .unwrap_err()
                    .reason,
                "color_font"
            );
        }
        // 字型合集、網頁字型、截斷的
        for bad in [
            b"ttcf\0\0\0\0".to_vec(),
            b"wOFF\0\0\0\0".to_vec(),
            ok[..40].to_vec(),
        ] {
            assert_eq!(
                parse(&pack(head, &[("fonts/A.ttf", &bad)]), &[])
                    .unwrap_err()
                    .reason,
                "bad_font"
            );
        }
        // 沒宣告的字型檔：照收、提示用不到
        let s = parse(
            &pack("[skin]\nformat = 1\nname = \"x\"\n", &[("B.otf", &ok)]),
            &[],
        )
        .unwrap();
        assert!(s.fonts.is_empty() && s.notes.iter().any(|n| n.code == "skin.file_unused"));
    }

    /// 最小的 TrueType 字型（head、hhea、maxp、cmap、name；家族名＝`family`），可以多加表格。
    pub(crate) fn test_font(family: &str, extra: &[([u8; 4], &[u8])]) -> Vec<u8> {
        fn be16(v: &mut Vec<u8>, x: u16) {
            v.extend_from_slice(&x.to_be_bytes());
        }
        let mut head = Vec::new();
        head.extend_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        head.extend_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
        be16(&mut head, 0);
        be16(&mut head, 1000);
        head.extend_from_slice(&[0; 16]);
        head.extend_from_slice(&[0; 8]);
        head.extend_from_slice(&[0; 6]);
        head.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(head.len(), 54);
        let mut hhea = vec![0, 1, 0, 0];
        for x in [800_u16, 0xFF38, 0, 1000, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1] {
            be16(&mut hhea, x);
        }
        assert_eq!(hhea.len(), 36);
        let maxp = vec![0, 0, 0x50, 0, 0, 1];
        let mut cmap = Vec::new();
        for x in [0_u16, 1, 3, 1, 0, 12] {
            be16(&mut cmap, x);
        }
        for x in [4_u16, 24, 0, 2, 2, 0, 0, 0xFFFF, 0, 0xFFFF, 1, 0] {
            be16(&mut cmap, x);
        }
        let utf16: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut name = Vec::new();
        for x in [
            0_u16,
            1,
            18,
            3,
            1,
            0x409,
            1,
            u16::try_from(utf16.len()).unwrap(),
            0,
        ] {
            be16(&mut name, x);
        }
        name.extend_from_slice(&utf16);
        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"cmap", cmap),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"maxp", maxp),
            (*b"name", name),
        ];
        for (t, b) in extra {
            tables.push((*t, b.to_vec()));
        }
        tables.sort_by_key(|t| t.0);
        let n = u16::try_from(tables.len()).unwrap();
        let mut out = vec![0, 1, 0, 0];
        for x in [n, 0, 0, 0] {
            be16(&mut out, x);
        }
        let mut offset = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, b) in &tables {
            out.extend_from_slice(tag);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&u32::try_from(offset).unwrap().to_be_bytes());
            out.extend_from_slice(&u32::try_from(b.len()).unwrap().to_be_bytes());
            let mut padded = b.clone();
            while padded.len() % 4 != 0 {
                padded.push(0);
            }
            offset += padded.len();
            body.extend_from_slice(&padded);
        }
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn names_are_limited_by_graphemes() {
        let long: String = "あ".repeat(MAX_NAME_GRAPHEMES + 1);
        let m = format!("[skin]\nformat = 1\nname = \"{long}\"\n");
        assert_eq!(parse(&pack(&m, &[]), &[]).unwrap_err().reason, "bad_name");
        let ok: String = "あ".repeat(MAX_NAME_GRAPHEMES);
        let m = format!("[skin]\nformat = 1\nname = \"{ok}\"\n");
        assert!(parse(&pack(&m, &[]), &[]).is_ok());
    }
}
