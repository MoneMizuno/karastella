//! 寫回設定檔時保留你手寫的樣子（`docs/spec/settings.md` §6）：只改這次改動的鍵，
//! 沒改到的鍵、註解、順序、空行原樣保留；新增的鍵加在它的表格最後，表格不存在就加在檔尾。

use std::collections::BTreeMap;

use toml_edit::{DocumentMut, Item, Table, Value as TomlValue};

use super::Value;

/// 一項改動：`value` 是 `None` 時刪掉那個鍵（「改回預設」）。
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: Vec<String>,
    pub value: Option<Value>,
}

impl Change {
    pub fn set(path: &[&str], value: Value) -> Change {
        Change {
            path: path.iter().map(|s| (*s).to_string()).collect(),
            value: Some(value),
        }
    }

    pub fn reset(path: &[&str]) -> Change {
        Change {
            path: path.iter().map(|s| (*s).to_string()).collect(),
            value: None,
        }
    }
}

/// 改動套不上去（路徑上的東西不是表格）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditError {
    pub key: String,
}

/// TOML 的項目轉成 [`Value`]。
pub fn item_to_value(item: &Item) -> Value {
    match item {
        Item::Value(v) => toml_to_value(v),
        Item::Table(t) => Value::Table(
            t.iter()
                .map(|(k, v)| (k.to_string(), item_to_value(v)))
                .collect(),
        ),
        Item::ArrayOfTables(a) => Value::List(
            a.iter()
                .map(|t| {
                    Value::Table(
                        t.iter()
                            .map(|(k, v)| (k.to_string(), item_to_value(v)))
                            .collect(),
                    )
                })
                .collect(),
        ),
        Item::None => Value::Other,
    }
}

fn toml_to_value(v: &TomlValue) -> Value {
    match v {
        TomlValue::String(s) => Value::Str(s.value().clone()),
        TomlValue::Integer(i) => Value::Int(*i.value()),
        TomlValue::Float(f) => Value::Float(*f.value()),
        TomlValue::Boolean(b) => Value::Bool(*b.value()),
        TomlValue::Datetime(_) => Value::Other,
        TomlValue::Array(a) => Value::List(a.iter().map(toml_to_value).collect()),
        TomlValue::InlineTable(t) => Value::Table(
            t.iter()
                .map(|(k, v)| (k.to_string(), toml_to_value(v)))
                .collect::<BTreeMap<_, _>>(),
        ),
    }
}

fn value_to_toml(v: &Value) -> TomlValue {
    match v {
        Value::Bool(b) => TomlValue::from(*b),
        Value::Int(i) => TomlValue::from(*i),
        Value::Float(f) => TomlValue::from(*f),
        Value::Str(s) => TomlValue::from(s.as_str()),
        Value::List(items) => {
            let mut a = toml_edit::Array::new();
            for x in items {
                a.push(value_to_toml(x));
            }
            TomlValue::Array(a)
        }
        Value::Table(t) => {
            let mut it = toml_edit::InlineTable::new();
            for (k, x) in t {
                it.insert(k, value_to_toml(x));
            }
            TomlValue::InlineTable(it)
        }
        Value::Other => TomlValue::from(""),
    }
}

/// 把改動套到設定檔的文字上（§6）。`text` 要先確認讀得懂（不是損壞或較新版本）。
pub fn apply_changes(text: &str, changes: &[Change]) -> Result<String, EditError> {
    let mut doc: DocumentMut = text.parse().map_err(|_| EditError { key: String::new() })?;
    if doc.get("settings_version").is_none() {
        // 新檔：最上層先寫版本（§3）
        let mut root = Table::new();
        root.insert(
            "settings_version",
            toml_edit::value(super::SETTINGS_VERSION),
        );
        for (k, v) in doc.iter() {
            root.insert(k, v.clone());
        }
        let trailing = doc.trailing().as_str().unwrap_or("").to_string();
        doc = DocumentMut::from(root);
        doc.set_trailing(trailing);
    }
    for c in changes {
        apply_one(doc.as_table_mut(), c)?;
    }
    Ok(doc.to_string())
}

fn apply_one(root: &mut Table, c: &Change) -> Result<(), EditError> {
    let err = || EditError {
        key: c.path.join("."),
    };
    let Some((last, parents)) = c.path.split_last() else {
        return Err(err());
    };
    // 走到放這個鍵的表格；沒有就建（中間層是隱含的，只有最內層寫表頭）
    let mut table: &mut dyn toml_edit::TableLike = root;
    for (depth, name) in parents.iter().enumerate() {
        if table.get(name).is_none() {
            if c.value.is_none() {
                return Ok(());
            }
            let mut t = Table::new();
            t.set_implicit(depth + 1 < parents.len());
            table.insert(name, Item::Table(t));
        }
        let next = table.get_mut(name).ok_or_else(err)?;
        table = match next {
            Item::Table(t) => t,
            Item::Value(TomlValue::InlineTable(t)) => t,
            _ => return Err(err()),
        };
    }
    match &c.value {
        None => {
            table.remove(last);
        }
        Some(v) => {
            let mut new = value_to_toml(v);
            // 保留原值前後的空白與行尾註解
            if let Some(Item::Value(old)) = table.get(last) {
                *new.decor_mut() = old.decor().clone();
            }
            match table.get_mut(last) {
                Some(item) => *item = Item::Value(new),
                None => {
                    table.insert(last, Item::Value(new));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_comments_and_order() {
        let text = "settings_version = 1\n\n# 我的輸出設定\n[output]\nformat = \"a2\"   # 平常用 A2\nnewline = \"lf\"\n\n[timing]\nlast_word_cap_ms = 5000\n";
        let out = apply_changes(
            text,
            &[Change::set(&["output", "format"], Value::Str("srt".into()))],
        )
        .expect("改得了");
        assert_eq!(
            out,
            "settings_version = 1\n\n# 我的輸出設定\n[output]\nformat = \"srt\"   # 平常用 A2\nnewline = \"lf\"\n\n[timing]\nlast_word_cap_ms = 5000\n"
        );
    }

    #[test]
    fn adds_key_at_end_of_table_and_new_table_at_end() {
        let text = "settings_version = 1\n[output]\nformat = \"a2\"\n\n[timing]\nlast_word_cap_ms = 5000\n";
        let out = apply_changes(
            text,
            &[
                Change::set(&["output", "newline"], Value::Str("crlf".into())),
                Change::set(&["logging", "max_mb"], Value::Int(10)),
            ],
        )
        .expect("改得了");
        assert_eq!(
            out,
            "settings_version = 1\n[output]\nformat = \"a2\"\nnewline = \"crlf\"\n\n[timing]\nlast_word_cap_ms = 5000\n\n[logging]\nmax_mb = 10\n"
        );
    }

    #[test]
    fn reset_removes_only_that_key() {
        let text = "settings_version = 1\n[output]\nformat = \"a2\" # x\nbom = true\n";
        let out = apply_changes(text, &[Change::reset(&["output", "bom"])]).expect("改得了");
        assert_eq!(out, "settings_version = 1\n[output]\nformat = \"a2\" # x\n");
        // 不存在的鍵與表格：什麼都不做
        let same = apply_changes(text, &[Change::reset(&["limits", "lines"])]).expect("改得了");
        assert_eq!(same, text);
    }

    #[test]
    fn new_file_starts_with_version() {
        let out = apply_changes(
            "",
            &[Change::set(&["output", "format"], Value::Str("a2".into()))],
        )
        .expect("改得了");
        assert_eq!(out, "settings_version = 1\n\n[output]\nformat = \"a2\"\n");
    }

    #[test]
    fn nested_tables_use_one_header() {
        let out = apply_changes(
            "settings_version = 1\n",
            &[Change::set(
                &["plugins", "options", "ext:demo:one", "read", "unit"],
                Value::Str("ms".into()),
            )],
        )
        .expect("改得了");
        assert_eq!(
            out,
            "settings_version = 1\n\n[plugins.options.\"ext:demo:one\".read]\nunit = \"ms\"\n"
        );
    }

    #[test]
    fn path_through_a_value_is_an_error() {
        let e = apply_changes(
            "settings_version = 1\noutput = 3\n",
            &[Change::set(&["output", "format"], Value::Str("a2".into()))],
        );
        assert_eq!(
            e,
            Err(EditError {
                key: "output.format".into()
            })
        );
    }
}
