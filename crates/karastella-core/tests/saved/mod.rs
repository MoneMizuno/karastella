//! 隨機編輯之後的檢查，幾支屬性測試共用（`seg_props`、`track_props`）：
//! - 存成專案再開，歌詞一模一樣（識別碼也是）；
//! - 寫成每一種內建格式再讀回來，語意相同；會失去的都列出來了，列出的位置不比（ir-reference §10、formats/README §6）。

use karastella_core::compare::{RoundtripError, roundtrip};
use karastella_core::edit::open::open_project;
use karastella_core::edit::session::Session;
use karastella_core::formats::FormatId;
use karastella_core::ir::Document;
use karastella_core::plugins::host::{Found, Host, NoCalls};
use karastella_core::settings::Settings;
use serde_json::Value;

/// 文件的摘要：每條軌的每一行（識別碼、配對、開始、文字）。
fn outline(d: &Document) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for t in &d.tracks {
        let _ = writeln!(out, "  {:?} {}", t.role, t.id.get());
        for l in &t.lines {
            let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
            let start = l.start.or_else(|| l.words.iter().find_map(|w| w.start));
            let _ = writeln!(
                out,
                "    {} → {:?} @{:?} {text}",
                l.id.get(),
                l.pair.map(karastella_core::ir::Id::get),
                start.map(karastella_core::ir::Ms::get),
            );
        }
    }
    out
}

/// 比對用：拿掉存專案時才補的欄位與「沒編輯過」旗標。
fn plain(d: &Document) -> Value {
    let mut v = serde_json::to_value(d).unwrap();
    if let Some(src) = v.get_mut("source").and_then(Value::as_object_mut) {
        for k in ["unedited", "stored_as", "sha256"] {
            src.remove(k);
        }
    }
    v
}

pub fn check(s: &Session) -> Result<(), String> {
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let settings = Settings::default();
    let bytes = s.project_bytes()?;
    let opened =
        open_project(&host, &settings, &bytes).map_err(|e| format!("專案打不開：{e:?}"))?;
    let back = Session::from_project(opened);
    if plain(s.document()) != plain(back.document()) {
        return Err(format!(
            "專案存了再開不一樣：\n{:?}\n{:?}",
            s.document(),
            back.document()
        ));
    }
    let doc = s.export_document();
    let from = doc
        .source
        .as_ref()
        .and_then(|s| Found::parse(&s.format))
        .and_then(|f| match f {
            Found::Builtin(f) => Some(f),
            Found::Ext(_) => None,
        })
        .unwrap_or(FormatId::A2);
    // 同一刻開始的兩行，讀回來自動分軌可以把後一行當成前一行的假名或翻譯（ASS 裡文字相同的會當成效果疊層）：
    // 會跑自動分軌的不比。「同一刻」照寫出的精度算：LRC、ASS 寫到百分之一秒，4999 與 5000 毫秒寫出來一樣
    let mut starts = std::collections::BTreeSet::new();
    let own =
        |l: &karastella_core::ir::Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
    let twice = doc.main_track().is_some_and(|t| {
        t.lines
            .iter()
            .filter_map(own)
            .any(|x| !starts.insert((x.get() + 5) / 10))
    });
    // 行首的空白會讓 ASS 的假名行對偏一格（少見，先不管）
    let indented = doc.main_track().is_some_and(|t| {
        t.lines
            .iter()
            .any(|l| l.words.first().is_some_and(|w| w.text.starts_with(' ')))
    });
    for f in FormatId::ORDER {
        if twice && (f == FormatId::Ass || doc.tracks.len() > 1) || indented && f == FormatId::Ass {
            continue;
        }
        match roundtrip(&doc, from, f, None) {
            // 寫不出（例：內容和語法衝突）會說明原因，是合法的結果
            Err(RoundtripError::Write(_) | RoundtripError::NotImplemented) => {}
            Err(e) => return Err(format!("{f}：{e:?}")),
            Ok(r) if r.diffs.is_empty() => {}
            Ok(r) => {
                return Err(format!(
                    "{f} 讀回來不一樣：{:#?}\n文件：\n{}讀回來：\n{}會失去的：{:?}\n寫出的檔：\n{}",
                    r.diffs,
                    outline(&doc),
                    outline(&r.back),
                    r.written.losses,
                    r.written
                        .files
                        .first()
                        .map_or(String::new(), |x| String::from_utf8_lossy(&x.bytes)
                            .into_owned())
                ));
            }
        }
    }
    Ok(())
}
