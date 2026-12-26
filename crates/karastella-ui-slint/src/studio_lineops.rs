//! 行的指令（studio-ui §2.2「歌詞」：插入行 ▸ 在上方／在下方、分割行、與下一行合併、刪除行；Qt 版
//! `apps/karastella_studio/lineops.py`）。核心試算：沒有丟失、也沒有配對變動就直接套用；會丟時間、配對要變、
//! 行層的欄位不同時先開影響預覽（[`crate::studio_impact`]）。打點模式中停用（tap-flow §1.2）。
//!
//! 分割行切在跨單位ルビ中間、刪到被跨單位ルビ蓋住的單位時，先問那份ルビ怎麼辦（[`crate::studio_reading`] 的對話框），
//! 再照選的走一次（`LineAction::SplitWith`）。

use karastella_core::edit::session::{LineAction, LinePlan, LineRefusal, Session};

use crate::studio_impact::{Outcome, Row};

/// 指令 ID 與核心的動作。
pub const IDS: [(&str, LineAction); 5] = [
    ("lyric.insertLine.above", LineAction::InsertAbove),
    ("lyric.insertLine.below", LineAction::InsertBelow),
    ("lyric.splitLine", LineAction::Split),
    ("lyric.joinLine", LineAction::Join),
    ("lyric.deleteLine", LineAction::Delete),
];

/// 指令 ID → 動作（不是行的指令時 None）。
#[must_use]
pub fn action_of(id: &str) -> Option<LineAction> {
    IDS.iter().find(|(k, _)| *k == id).map(|(_, a)| *a)
}

fn tl(s: &str) -> String {
    crate::tc("LineOps", "", s)
}

/// 指令的名字（預覽的標題、狀態列）。
#[must_use]
pub fn title(a: LineAction) -> String {
    match a {
        LineAction::InsertAbove | LineAction::InsertBelow => tl("插入行"),
        LineAction::Split | LineAction::SplitWith(_) => tl("分割行"),
        LineAction::Join | LineAction::JoinKeepSecond => tl("與下一行合併"),
        LineAction::Delete => tl("刪除行"),
    }
}

/// 拒絕的原因（Qt 版 `line_refusal_text`，退回 `seg_refusal_text`、`refusal_text` 的說法）。
#[must_use]
pub fn refusal_text(r: LineRefusal) -> String {
    match r {
        LineRefusal::NotLineTrack => {
            tl("翻譯、羅馬字軌的行請在「翻譯」面板新增與合併，此處不提供。")
        }
        LineRefusal::CannotSplitLine => tl("請先選取斷開的起始單位（第二個單位起）。"),
        LineRefusal::NoNextLine => tl("這一條軌沒有下一行可以合併。"),
        LineRefusal::InsertAboveFirstInGroup => tl(
            "這一行是該組在此軌上的第一行：新的行沒有配對與時間，插入上方時將歸入上一組。請改用「插入行 ▸ 在下方」。",
        ),
        LineRefusal::NotLyric => tl("原樣行（註解、無法辨識的行）不分割、不合併。"),
        LineRefusal::HasReadings => {
            tl("這一行有跨越斷開處的讀音或整行假名，目前版本無法分割或合併。")
        }
        LineRefusal::CrossingReading => {
            crate::tc("TapTablet", "", "分割位置位於跨單位的ルビ中間，未分割。")
        }
        LineRefusal::Stale => crate::tc("Segmenting", "", "文件已變更，請重新執行。"),
        LineRefusal::ReadOnly => crate::tc("Editing", "", "此文件僅供檢視，無法修改。"),
        LineRefusal::NoSelection => crate::tc("Editing", "", "先選一個單位或行。"),
        LineRefusal::NegativeTime => {
            crate::tc("Editing", "", "扣除全曲偏移後將成為負的時間，未變更。")
        }
        LineRefusal::BadClip => crate::tc("Editing", "", "先選一個單位或行。"),
    }
}

/// 位置欄（Qt 版 `what_text`）。
fn what_text(what: &str) -> String {
    match what {
        "inserted" => tl("新增"),
        "deleted" => tl("刪除"),
        "split" => tl("分割"),
        "joined" => tl("合併"),
        "reading_dropped" => tl("移除的ルビ"),
        "merged_pair" => tl("配對行併進前一行的配對行"),
        "repaired" => tl("改配對到前一行"),
        "unpaired" => tl("解除配對並保留"),
        "pasted_units" => tl("貼上單位"),
        "pair_dropped" => tl("配對行沒有貼上（貼在非主軌）"),
        "new_translation" => tl("新增翻譯軌"),
        "new_romanization" => tl("新增羅馬字軌"),
        "new_simultaneous" => tl("新增同時歌詞軌"),
        other => other.to_string(),
    }
}

/// 試算結果換成預覽的列，與每一列跳至位置的目標（軌, 行；那一行現在不在表上時 None）。
#[must_use]
pub fn rows(
    s: &Session,
    plan: &LinePlan,
) -> (
    Vec<Row>,
    Vec<Option<(karastella_core::ir::Id, karastella_core::ir::Id)>>,
) {
    let offset = karastella_core::time::offset_of(s.document());
    let mut out = Vec::new();
    let mut jumps = Vec::new();
    for it in &plan.items {
        let at = s.row_of(it.track, it.line);
        let number = at
            .and_then(|i| s.row_view(i))
            .map(|v| crate::studio_table::row_of(&v, None).number.to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "—".into());
        let lost: Vec<String> = it
            .losses
            .iter()
            .map(|l| {
                let ms = i64::from(l.value.get()) + offset;
                let f = if l.end { "結束 {0}" } else { "時間 {0}" };
                crate::tc("Segmenting", "", f).replace("{0}", &crate::studio_table::time_text(ms))
            })
            .collect();
        let dash = |s: &str| {
            if s.is_empty() {
                "—".to_string()
            } else {
                s.to_string()
            }
        };
        // 合併行、行層的欄位不同：選留哪一行的（ir-reference §8）
        let choose = it.what == "joined" && plan.attr_conflicts > 0;
        out.push(Row {
            line: number,
            place: what_text(it.what),
            before: dash(&it.before),
            after: dash(&it.after),
            result: if !it.losses.is_empty() {
                Outcome::Loses
            } else if choose {
                Outcome::Choose
            } else {
                Outcome::Modified
            },
            lost: if lost.is_empty() {
                "—".into()
            } else {
                lost.join(&crate::tc("LyricsTable", "", "、"))
            },
            choice: if choose { String::new() } else { "—".into() },
            pick: if choose {
                crate::studio_impact::Pick::Options(
                    vec![tl("前一行的"), tl("後一行的")],
                    usize::from(plan.kept_second),
                )
            } else {
                crate::studio_impact::Pick::None
            },
            jump: at.map(|_| (it.line, None)),
            readings: 0,
        });
        jumps.push(at.map(|_| (it.track, it.line)));
    }
    (out, jumps)
}

/// 預覽上方的摘要（Qt 版 `summary`）。
#[must_use]
pub fn summary(plan: &LinePlan, s: &Session) -> String {
    let losses = plan.losses();
    let mut parts = vec![tl("影響 {0} 行").replace("{0}", &plan.items.len().to_string())];
    parts.push(if losses > 0 {
        crate::tc("Segmenting", "", "將捨棄 {0} 個時間").replace("{0}", &losses.to_string())
    } else {
        crate::tc("Segmenting", "", "沒有將捨棄的時間")
    });
    if plan.attr_conflicts > 0 {
        parts.push(tl(
            "兩行的演唱者、行標記或假名行時間不同，請選擇保留哪一行的",
        ));
    }
    // 下一行在別組：寫明併到哪一行、在哪一組（studio-ui §1.9）
    if let (Some((number, group)), Some(item)) = (plan.joins_group, plan.items.first()) {
        let name = s
            .document()
            .tracks
            .iter()
            .position(|t| t.id == item.track)
            .map(|i| crate::studio_table::track_name(&s.track_label(i)))
            .unwrap_or_default();
        parts.push(if group > 0 {
            tl("合併到〈{0}〉 #{1}（第 {2} 行所屬的組）")
                .replace("{0}", &name)
                .replace("{1}", &number.to_string())
                .replace("{2}", &group.to_string())
        } else {
            tl("合併到〈{0}〉 #{1}（在第一行之前）")
                .replace("{0}", &name)
                .replace("{1}", &number.to_string())
        });
    }
    parts.join(&crate::tc("Segmenting", "", "；"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn ids_map_to_actions_and_refusals_have_text() {
        assert_eq!(action_of("lyric.joinLine"), Some(LineAction::Join));
        assert_eq!(action_of("lyric.splitLine"), Some(LineAction::Split));
        assert_eq!(action_of("edit.undo"), None);
        for r in [
            LineRefusal::NotLineTrack,
            LineRefusal::CannotSplitLine,
            LineRefusal::NoNextLine,
            LineRefusal::InsertAboveFirstInGroup,
            LineRefusal::NotLyric,
            LineRefusal::HasReadings,
            LineRefusal::CrossingReading,
            LineRefusal::Stale,
            LineRefusal::ReadOnly,
            LineRefusal::NoSelection,
        ] {
            assert!(!refusal_text(r).is_empty());
        }
    }
}
