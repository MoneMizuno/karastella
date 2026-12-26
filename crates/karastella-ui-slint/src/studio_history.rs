//! 復原步驟的名稱（Qt 版 `apps/karastella_studio/editing.py` 的 `describe`）：編輯選單的「復原(U)：編輯此行文字（第 3 行）」、
//! 復原與重做之後的狀態列。資料是核心的 [`StepLabel`]（種類、位置、時間、幾項），這裡只照介面語言組成一句。

use karastella_core::edit::history::StepLabel;
use karastella_core::edit::session::Session;

fn t(s: &str) -> String {
    crate::tc("Editing", "", s)
}

/// 種類的名稱；不認得的（之後新增、忘了補）回空字串，選單就只寫「復原」。
fn verb(kind: &str) -> String {
    let zh = match kind {
        "set_time" => "設定時間",
        "clear_time" | "clear_range" => "清除時間",
        "nudge" => "微調",
        "reading_stake" => "讀音打樁",
        "stamp" => "蓋章",
        "seg_merge" => "合併單位",
        "seg_split" => "分割單位",
        "seg_reseg" => "依規則重切",
        "edit_text" => "編輯此行文字",
        "line_insert" => "插入行",
        "line_split" => "分割行",
        "line_join" => "與下一行合併",
        "line_delete" => "刪除行",
        "distribute" => "在錨點間自動均分",
        "time_shift" => "整段平移",
        "time_scale" => "比例縮放",
        "align_heads" => "行頭對齊第一個單位",
        "fix_zero_gap" => "修正零間隔重複標籤",
        "fix_order" => "修復逆序",
        "fix_end_overlap" => "行尾對齊下一行的行頭",
        "stall_fill" => "停留字元補完",
        "set_offset" => "全曲偏移",
        "paste" => "貼上",
        "replace_all" => "全部取代",
        "replace_reading" => "取代讀音",
        "apply_text" => "套用文字面板的變更",
        "track_add" => "新增軌",
        "track_settings" => "軌設定",
        "track_delete" => "刪除軌",
        "pair_to" => "配對到行",
        "move_to_track" => "移到軌",
        "realign" => "重新對齊到行",
        "follow_main" => "翻譯行的時間依主行",
        "paste_times" => "特殊貼上（只貼時間）",
        "seg_kana_merge" => "合併 ん 與拉長的母音",
        "pair_line_add" => "新增配對行",
        "kana_line" => "輸入整行假名",
        "ruby" => "輸入ルビ",
        "kana_import" => "從全假名文字檔匯入",
        "mark_singer" => "標註演唱者",
        "mark_part" => "標註聲部",
        "mark_emphasis" => "強調",
        "mark_end" => "結尾標記",
        "mark_info" => "資訊行",
        "singer_add" => "新增演唱者",
        "singer_edit" => "編輯演唱者",
        "singer_delete" => "刪除演唱者",
        "singer_order" => "變更演唱者的順序",
        "meta_edit" => "編輯曲目資訊",
        "legacy_clear" => "清除舊檔標記",
        "recognition_revert" => "還原開檔時的辨識",
        "recognition_apply" => "套用辨識結果的還原",
        "recognize_convention" => "依慣例辨識目前歌詞",
        "recognize_roles" => "指定每組的角色",
        "skip_suggestion" => "略過辨識的建議",
        "kana_timing" => "假名行時間",
        "reading_clear_times" => "清除讀音的時間",
        "reading_merge" => "合併讀音段",
        "reading_split" => "分割讀音段",
        "source_apply" => "套用原始碼",
        "kana_align" => "自動對齊假名",
        "project_setting" => "只用在本專案的設定",
        "auto_reading" => "自動推測讀音",
        _ => return String::new(),
    };
    t(zh)
}

/// 在哪一行（非主軌寫軌名）、第幾個單位；那一行已經不在表上時是空字串。
fn place(s: &Session, l: &StepLabel) -> Option<String> {
    let (track, line, unit) = l.at?;
    let row = s.row_of(track, line).and_then(|r| s.row_view(r))?;
    let no = row.number.to_string();
    let mut text = match &row.label {
        None => t("第 {0} 行").replace("{0}", &no),
        Some(l) => crate::tc("LyricsTable", "", "〈{0}〉 #{1}")
            .replace("{1}", &no)
            .replace("{0}", &crate::studio_table::track_name(l)),
    };
    if let Some(k) = unit {
        text.push_str(&t("第 {0} 個").replace("{0}", &(k + 1).to_string()));
    }
    Some(text)
}

/// 步驟的名稱（寫明位置與時間；tap-flow §2.3）。
#[must_use]
pub fn describe(s: &Session, l: &StepLabel) -> String {
    let verb = verb(l.kind);
    if verb.is_empty() {
        return verb;
    }
    let f = |pattern: &str, args: &[&str]| crate::tf("Editing", pattern, args);
    let count = l.count.to_string();
    let ms = |v: i64| f("{0} ms", &[&format!("{v:+}").replace('-', "−")]);
    if matches!(
        l.kind,
        "recognition_revert" | "recognition_apply" | "recognize_convention" | "project_setting"
    ) {
        return if l.count > 1 {
            f("{0}（{1} 項）", &[&verb, &count])
        } else {
            verb
        };
    }
    match (l.kind, l.value, l.at) {
        ("set_offset", Some(v), _) => f("{0} → {1}", &[&verb, &ms(v)]),
        (_, _, None) if l.count > 1 => f("{0}（{1} 行）", &[&verb, &count]),
        (_, _, None) => verb,
        (kind, value, Some(_)) => {
            let Some(at) = place(s, l) else { return verb };
            match (kind, value) {
                ("nudge", Some(v)) => f("{0}（{1}）{2}", &[&verb, &at, &ms(v)]),
                ("set_time" | "stamp", Some(v)) => f(
                    "{0}（{1}）→ {2}",
                    &[&verb, &at, &crate::studio_table::time_text(v)],
                ),
                _ => f("{0}（{1}）", &[&verb, &at]),
            }
        }
    }
}

/// 接在選單「復原(U)」「重做(R)」後面的字（「：編輯此行文字（第 3 行）」）；沒有名稱時是空字串。
#[must_use]
pub fn menu_suffix(s: &Session, l: Option<&StepLabel>) -> String {
    let name = l.map(|l| describe(s, l)).unwrap_or_default();
    if name.is_empty() {
        return name;
    }
    crate::tf("Editing", "{0}：{1}", &["", &name]).replace('&', "&&")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn label(kind: &'static str, value: Option<i64>, count: usize) -> StepLabel {
        StepLabel {
            kind,
            at: None,
            value,
            count,
        }
    }

    #[test]
    fn a_step_says_what_it_was() {
        let s = Session::new_empty();
        let d = |l: &StepLabel| describe(&s, l);
        assert_eq!(d(&label("time_shift", None, 3)), "整段平移（3 行）");
        assert_eq!(d(&label("meta_edit", None, 1)), "編輯曲目資訊");
        assert_eq!(d(&label("set_offset", Some(-300), 1)), "全曲偏移 → −300 ms");
        assert_eq!(
            d(&label("project_setting", None, 2)),
            "只用在本專案的設定（2 項）"
        );
        // 不認得的種類不寫程式裡的名稱
        assert_eq!(d(&label("something_new", None, 1)), "");
        assert_eq!(menu_suffix(&s, Some(&label("something_new", None, 1))), "");
        assert_eq!(menu_suffix(&s, Some(&label("paste", None, 1))), "：貼上");
        assert_eq!(menu_suffix(&s, None), "");
    }
}
