//! `cargo xtask unicode`：從固定版本的 UCD 資料檔產生核心的查表（char-classes §2.1、§2.3）。
//!
//! 資料檔放在 `.toolchain/downloads/ucd-<版本>/`（不進 git）：`Scripts.txt`、`UnicodeData.txt`、
//! `PropList.txt`、`CaseFolding.txt`、`ScriptExtensions.txt`、`emoji/emoji-data.txt`，
//! 以及 `Unihan.zip` 解開的 `unihan/Unihan_Readings.txt`、
//! `unihan/Unihan_Variants.txt`。產生的表提交進 git，之後建置不需要網路。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;

/// 和 unicode-normalization、unicode-segmentation 同一個版本（char-classes §2.3）。
const VERSION: (u8, u8, u8) = (17, 0, 0);

pub fn generate(root: &Path) -> ExitCode {
    let dir = root.join(format!(
        ".toolchain/downloads/ucd-{}.{}.{}",
        VERSION.0, VERSION.1, VERSION.2
    ));
    match run(&dir, root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::from(1)
        }
    }
}

fn read(dir: &Path, name: &str) -> Result<String, String> {
    std::fs::read_to_string(dir.join(name)).map_err(|e| format!("讀不到 {name}：{e}"))
}

/// 去掉註解、切欄位（`;` 分隔、去頭尾空白）。
fn fields(line: &str) -> Option<Vec<&str>> {
    let body = line.split('#').next().unwrap_or("").trim();
    if body.is_empty() {
        return None;
    }
    Some(body.split(';').map(str::trim).collect())
}

fn range(s: &str) -> Result<(u32, u32), String> {
    let hex = |h: &str| u32::from_str_radix(h, 16).map_err(|e| format!("碼位 {h}：{e}"));
    match s.split_once("..") {
        Some((a, b)) => Ok((hex(a)?, hex(b)?)),
        None => {
            let c = hex(s)?;
            Ok((c, c))
        }
    }
}

fn cp(s: &str) -> Result<u32, String> {
    let h = s.strip_prefix("U+").unwrap_or(s);
    u32::from_str_radix(h, 16).map_err(|e| format!("碼位 {s}：{e}"))
}

/// 相鄰而且值相同的範圍合併。
fn merge<T: PartialEq + Copy>(mut v: Vec<(u32, u32, T)>) -> Vec<(u32, u32, T)> {
    v.sort_by_key(|r| r.0);
    let mut out: Vec<(u32, u32, T)> = Vec::with_capacity(v.len());
    for r in v {
        if let Some(last) = out.last_mut()
            && last.1 + 1 == r.0
            && last.2 == r.2
        {
            last.1 = r.1;
            continue;
        }
        out.push(r);
    }
    out
}

/// 一般分類的大類（核心只用到這幾種，char-classes §3、§5、§7）。
fn gc_class(gc: &str) -> Result<u8, String> {
    Ok(match gc.as_bytes().first() {
        Some(b'L') => 1,
        Some(b'M') => 2,
        Some(b'N') => 3,
        Some(b'P') => 4,
        Some(b'S') => 5,
        Some(b'Z') => 6,
        Some(b'C') => 0,
        _ => return Err(format!("不認得的一般分類 {gc}")),
    })
}

#[allow(clippy::too_many_lines)]
fn run(dir: &Path, root: &Path) -> Result<(), String> {
    // Scripts.txt
    let mut names: Vec<String> = Vec::new();
    let mut scripts = Vec::new();
    for line in read(dir, "Scripts.txt")?.lines() {
        let Some(f) = fields(line) else { continue };
        let (a, b) = range(f[0])?;
        let id = match names.iter().position(|n| n == f[1]) {
            Some(i) => i,
            None => {
                names.push(f[1].to_owned());
                names.len() - 1
            }
        };
        scripts.push((a, b, id));
    }
    // 名稱照字母排，id 跟著換（輸出穩定、不受檔案順序影響）
    let mut sorted = names.clone();
    sorted.sort();
    let remap: Vec<u8> = names
        .iter()
        .map(|n| u8::try_from(sorted.iter().position(|s| s == n).unwrap_or(0)).unwrap_or(0))
        .collect();
    let scripts = merge(
        scripts
            .into_iter()
            .map(|(a, b, i)| (a, b, remap[i]))
            .collect(),
    );

    // UnicodeData.txt：一般分類與寬窄分解
    let mut gcs = Vec::new();
    // 開頭類的屬性部分：gc＝Ps（開括號）∪ Pi（開引號）（char-classes §6.1；清單補的字在核心）
    let mut opening = Vec::new();
    let mut width = Vec::new();
    let mut first: Option<(u32, u8)> = None;
    let mut canon: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for line in read(dir, "UnicodeData.txt")?.lines() {
        let f: Vec<&str> = line.split(';').collect();
        if f.len() < 6 {
            continue;
        }
        let c = cp(f[0])?;
        let class = gc_class(f[2])?;
        if f[1].ends_with(", First>") {
            first = Some((c, class));
            continue;
        }
        if f[1].ends_with(", Last>") {
            let (a, k) = first.take().ok_or("Last 前面沒有 First")?;
            gcs.push((a, c, k));
            continue;
        }
        gcs.push((c, c, class));
        if f[2] == "Ps" || f[2] == "Pi" {
            opening.push((c, c, ()));
        }
        let d = f[5];
        if !d.is_empty() && !d.starts_with('<') {
            canon.insert(c, d.split(' ').map(cp).collect::<Result<Vec<_>, _>>()?);
        }
        if let Some(rest) = d
            .strip_prefix("<wide> ")
            .or_else(|| d.strip_prefix("<narrow> "))
        {
            let parts: Vec<&str> = rest.split(' ').collect();
            if parts.len() == 1 {
                width.push((c, cp(parts[0])?));
            }
        }
    }
    let gcs = merge(gcs);
    let opening = merge(opening);

    // PropList.txt：White_Space
    let mut ws = Vec::new();
    for line in read(dir, "PropList.txt")?.lines() {
        let Some(f) = fields(line) else { continue };
        if f[1] == "White_Space" {
            let (a, b) = range(f[0])?;
            ws.push((a, b, ()));
        }
    }
    let ws = merge(ws);

    // ScriptExtensions.txt：只記和字型分段有關的幾種（ISO 15924 的四字母代號）——
    // 1 Hira、2 Kana、4 Hani、8 Hang、16 Bopo、32 Latn、64 其他。沒有列的字＝只有自己的 Script（不在表裡）。
    let mut scx = Vec::new();
    for line in read(dir, "ScriptExtensions.txt")?.lines() {
        let Some(f) = fields(line) else { continue };
        let (a, b) = range(f[0])?;
        let mut mask = 0u8;
        for code in f[1].split_whitespace() {
            mask |= match code {
                "Hira" => 1,
                "Kana" => 2,
                "Hani" => 4,
                "Hang" => 8,
                "Bopo" => 16,
                "Latn" => 32,
                _ => 64,
            };
        }
        scx.push((a, b, mask));
    }
    let scx = merge(scx);

    // emoji-data.txt：Extended_Pictographic（char-classes §5.1）
    let mut pict = Vec::new();
    for line in read(dir, "emoji/emoji-data.txt")?.lines() {
        let Some(f) = fields(line) else { continue };
        if f[1] == "Extended_Pictographic" {
            let (a, b) = range(f[0])?;
            pict.push((a, b, 1u8));
        }
    }
    let pict = merge(pict);

    // CaseFolding.txt：C＋F（char-classes §8.3）
    let mut fold: Vec<(u32, Vec<u32>)> = Vec::new();
    for line in read(dir, "CaseFolding.txt")?.lines() {
        let Some(f) = fields(line) else { continue };
        if f[1] == "C" || f[1] == "F" {
            let to = f[2].split(' ').map(cp).collect::<Result<Vec<_>, _>>()?;
            fold.push((cp(f[0])?, to));
        }
    }
    fold.sort_by_key(|r| r.0);
    if fold.iter().any(|r| r.1.len() > 3) {
        return Err("CaseFolding 有超過三個字的對應".into());
    }

    // Unihan：kJapanese 的第一拍（authoring-conventions §6.5 依據 (c)、char-classes §4.1）
    let mut morae: BTreeSet<String> = BTreeSet::new();
    let mut per_char: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for line in read(dir, "unihan/Unihan_Readings.txt")?.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 || f[1] != "kJapanese" {
            continue;
        }
        let c = cp(f[0])?;
        let set = per_char.entry(c).or_default();
        for reading in f[2].split(' ') {
            if let Some(m) = first_mora(reading, &canon) {
                morae.insert(m.clone());
                set.insert(m);
            }
        }
    }
    per_char.retain(|_, s| !s.is_empty());
    let morae: Vec<String> = morae.into_iter().collect();

    // Unihan：繁簡證據（authoring-conventions §6.8）
    let mut simp_of: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut trad_of: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for line in read(dir, "unihan/Unihan_Variants.txt")?.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 {
            continue;
        }
        let target = match f[1] {
            "kSimplifiedVariant" => &mut simp_of,
            "kTraditionalVariant" => &mut trad_of,
            _ => continue,
        };
        let vs = f[2].split(' ').map(cp).collect::<Result<Vec<_>, _>>()?;
        target.insert(cp(f[0])?, vs);
    }
    // 有 kSimplifiedVariant 而且不含自己 → 繁體證據；有 kTraditionalVariant 而且不含自己 → 簡體證據；兩種都有、或變體含自己的不算
    let mut evidence: BTreeMap<u32, u8> = BTreeMap::new();
    let keys: BTreeSet<u32> = simp_of.keys().chain(trad_of.keys()).copied().collect();
    for c in keys {
        let s = simp_of.get(&c);
        let t = trad_of.get(&c);
        if s.is_some_and(|v| v.contains(&c)) || t.is_some_and(|v| v.contains(&c)) {
            continue;
        }
        match (s, t) {
            (Some(_), None) => {
                evidence.insert(c, 1);
            }
            (None, Some(_)) => {
                evidence.insert(c, 2);
            }
            _ => {}
        }
    }

    // ── 輸出
    let out_dir = root.join("crates/karastella-core/src/unicode");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建不了 {}：{e}", out_dir.display()))?;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "// 由 `cargo xtask unicode` 從 UCD {}.{}.{} 產生，不要手改（char-classes §2.1、§2.3）。",
        VERSION.0, VERSION.1, VERSION.2
    );
    let _ = writeln!(
        s,
        "// 資料來源：Unicode Character Database 與 Unihan，© Unicode, Inc.，依 Unicode License v3 使用（見 crates/karastella-core/UNICODE-LICENSE）。\n"
    );
    let _ = writeln!(
        s,
        "pub(super) const UNICODE_VERSION: (u8, u8, u8) = ({}, {}, {});\n",
        VERSION.0, VERSION.1, VERSION.2
    );
    let _ = writeln!(
        s,
        "pub(super) static SCRIPT_NAMES: [&str; {}] = [",
        sorted.len()
    );
    for n in &sorted {
        let _ = writeln!(s, "    {n:?},");
    }
    s.push_str("];\n\n");
    table3(&mut s, "SCRIPTS", &scripts);
    table3(&mut s, "GENERAL", &gcs);
    table3(&mut s, "SCRIPT_EXT", &scx);
    table3(&mut s, "EXT_PICT", &pict);
    let _ = writeln!(
        s,
        "pub(super) static WHITE_SPACE: [(u32, u32); {}] = [",
        ws.len()
    );
    for (a, b, ()) in &ws {
        let _ = writeln!(s, "    (0x{a:04X}, 0x{b:04X}),");
    }
    s.push_str("];\n\n");
    let _ = writeln!(
        s,
        "pub(super) static OPENING: [(u32, u32); {}] = [",
        opening.len()
    );
    for (a, b, ()) in &opening {
        let _ = writeln!(s, "    (0x{a:04X}, 0x{b:04X}),");
    }
    s.push_str("];\n\n");
    width.sort_by_key(|r| r.0);
    let _ = writeln!(
        s,
        "pub(super) static WIDTH: [(u32, u32); {}] = [",
        width.len()
    );
    for (a, b) in &width {
        let _ = writeln!(s, "    (0x{a:04X}, 0x{b:04X}),");
    }
    s.push_str("];\n\n");
    let _ = writeln!(
        s,
        "pub(super) static CASE_FOLD: [(u32, [u32; 3]); {}] = [",
        fold.len()
    );
    for (a, to) in &fold {
        let mut t = [0u32; 3];
        t[..to.len()].copy_from_slice(to);
        let _ = writeln!(
            s,
            "    (0x{a:04X}, [0x{:04X}, 0x{:04X}, 0x{:04X}]),",
            t[0], t[1], t[2]
        );
    }
    s.push_str("];\n\n");
    let _ = writeln!(
        s,
        "pub(super) static HAN_EVIDENCE: [(u32, u8); {}] = [",
        evidence.len()
    );
    for (c, e) in &evidence {
        let _ = writeln!(s, "    (0x{c:04X}, {e}),");
    }
    s.push_str("];\n\n");
    let _ = writeln!(s, "pub(super) static MORAE: [&str; {}] = [", morae.len());
    for m in &morae {
        let _ = writeln!(s, "    {m:?},");
    }
    s.push_str("];\n");
    write(&out_dir.join("tables.rs"), s.as_bytes())?;

    // kJapanese 的第一拍另存成二進位（五萬多字，寫成原始碼太大）：
    // 字數 n（u32），n 個碼位（u32），n＋1 個起點（u32），然後每個字的拍的序號（u8）。全部小端序。
    let mut bin = Vec::new();
    let n = u32::try_from(per_char.len()).map_err(|e| e.to_string())?;
    bin.extend_from_slice(&n.to_le_bytes());
    for c in per_char.keys() {
        bin.extend_from_slice(&c.to_le_bytes());
    }
    let mut ids = Vec::new();
    for set in per_char.values() {
        let off = u32::try_from(ids.len()).map_err(|e| e.to_string())?;
        bin.extend_from_slice(&off.to_le_bytes());
        for m in set {
            let i = morae.iter().position(|x| x == m).unwrap_or(0);
            ids.push(u8::try_from(i).map_err(|_| "拍的種類超過 256 個")?);
        }
    }
    let end = u32::try_from(ids.len()).map_err(|e| e.to_string())?;
    bin.extend_from_slice(&end.to_le_bytes());
    bin.extend_from_slice(&ids);
    write(&out_dir.join("kjapanese.bin"), &bin)?;

    println!(
        "UCD {}.{}.{}：文字種類 {} 種／{} 段，一般分類 {} 段，空白 {} 段，開頭類 {} 段，寬窄 {} 個，大小寫 {} 個，繁簡證據 {} 字，日文讀音 {} 字／第一拍 {} 種",
        VERSION.0,
        VERSION.1,
        VERSION.2,
        sorted.len(),
        scripts.len(),
        gcs.len(),
        ws.len(),
        opening.len(),
        width.len(),
        fold.len(),
        evidence.len(),
        per_char.len(),
        morae.len()
    );
    Ok(())
}

fn table3<T: std::fmt::Display>(s: &mut String, name: &str, v: &[(u32, u32, T)]) {
    let _ = writeln!(
        s,
        "pub(super) static {name}: [(u32, u32, u8); {}] = [",
        v.len()
    );
    for (a, b, k) in v {
        let _ = writeln!(s, "    (0x{a:04X}, 0x{b:04X}, {k}),");
    }
    s.push_str("];\n\n");
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("寫不了 {}：{e}", path.display()))
}

/// 片假名換成平假名（char-classes §4.3：U+30A1–30F6 ↔ U+3041–3096，`ヽヾ` ↔ `ゝゞ`；其他不變）。
fn hira(c: char) -> char {
    let u = c as u32;
    let m = match u {
        0x30A1..=0x30F6 => u - 0x60,
        0x30FD | 0x30FE => u - 0x60,
        _ => u,
    };
    char::from_u32(m).unwrap_or(c)
}

/// 去掉濁點與半濁點：NFD 分解後去掉 U+3099、U+309A（char-classes §4.3）。
fn strip_voicing(c: char, canon: &BTreeMap<u32, Vec<u32>>) -> Vec<char> {
    let mut out = Vec::new();
    nfd(c as u32, canon, &mut out);
    out.retain(|&u| u != 0x3099 && u != 0x309A);
    out.into_iter().filter_map(char::from_u32).collect()
}

fn nfd(u: u32, canon: &BTreeMap<u32, Vec<u32>>, out: &mut Vec<u32>) {
    match canon.get(&u) {
        Some(d) => d.iter().for_each(|&x| nfd(x, canon, out)),
        None => out.push(u),
    }
}

/// 第一拍：第一個假名連同緊接的小寫假名（拗音、外來語母音、子音結尾；不含促音與量詞用字），
/// 去掉濁點、換成平假名。第一個字是 `ー` 或 `っ`（含片假名）的沒有第一拍（依據 (c) 不符）。
fn first_mora(reading: &str, canon: &BTreeMap<u32, Vec<u32>>) -> Option<String> {
    let mut it = reading
        .chars()
        .flat_map(|c| strip_voicing(c, canon))
        .map(hira);
    let head = it.next()?;
    if matches!(head, 'ー' | 'っ') {
        return None;
    }
    let mut m = String::from(head);
    if let Some(next) = it.next()
        && is_small_joining(next)
    {
        m.push(next);
    }
    Some(m)
}

/// 和前一拍合成一拍的小寫假名（char-classes §4.1：拗音、外來語母音、子音結尾三組），已換成平假名的寫法。
fn is_small_joining(c: char) -> bool {
    matches!(
        c as u32,
        0x3083 | 0x3085 | 0x3087 | 0x308E // ゃゅょゎ
            | 0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 // ぁぃぅぇぉ
            | 0x1B132 | 0x1B155 // 小書き「こ」
            | 0x1B150..=0x1B152 | 0x1B164..=0x1B166 // 小書き「ゐゑを」
            | 0x31F0..=0x31FF | 0x1B167 // 子音結尾
            | 0xFF67..=0xFF6E // 半形小寫（不會出現在 kJapanese，照列）
    )
}
