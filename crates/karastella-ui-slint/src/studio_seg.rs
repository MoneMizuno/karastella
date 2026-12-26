//! 切分（studio-ui §2.2「歌詞 ▸ 切分」；Qt 版 `apps/karastella_studio/segmenting.py`）：合併單位、與前一單位合併、依規則重切本行／全曲、
//! 合併 ん 與拉長的母音。核心試算（`seg_plan`／`seg_apply`），要給你看的開影響預覽（[`crate::studio_impact`]），按「套用」才
//! `seg_commit`。選到的是一段讀音（照全假名打點的站）時，合併改成合併讀音段（核心的 `reading_merge`）。打點模式中停用。
//!
//! 切分規則照設定 `editor.segment_rules`、`editor.latin_split`（這份專案的覆寫優先）；撥音、長母音、雙母音併前是 Studio 的產品預設
//! （核心預設關；PV-160，和 Qt 版 `STUDIO_RULE_DEFAULTS` 一樣）。
//!
//! 「分割單位…」（選分割點的小視窗）在 [`crate::studio_split`]。

use std::collections::BTreeMap;

use karastella_core::edit::session::{SegAction, SegPlan, SegPlanRefusal, Session};
use karastella_core::ir::{Id, Line};
use karastella_core::segment::Rules;
use karastella_core::settings::Value;

use crate::studio_impact::{Outcome, Pick, Row};

/// 這一塊的指令 ID。
pub const IDS: [&str; 5] = [
    "lyric.seg.merge",
    "lyric.seg.mergePrev",
    "lyric.seg.resegLine",
    "lyric.seg.resegAll",
    "lyric.seg.kanaMerge",
];

/// 撥音、長母音、雙母音併前的 Studio 預設（PV-160）。
const STUDIO_RULE_DEFAULTS: [(&str, bool); 3] = [
    ("hatsuon", true),
    ("vowel_long", true),
    ("vowel_pair", true),
];

/// 切分規則：`table` 是 `editor.segment_rules` 的值、`latin` 是 `editor.latin_split`（都可以沒有）。
#[must_use]
pub fn rules(table: Option<&Value>, latin: Option<&Value>) -> Rules {
    let mut t: BTreeMap<String, bool> = STUDIO_RULE_DEFAULTS
        .iter()
        .map(|(k, v)| ((*k).to_string(), *v))
        .collect();
    if let Some(Value::Table(m)) = table {
        for (k, v) in m {
            if let Value::Bool(b) = v {
                t.insert(k.clone(), *b);
            }
        }
    }
    let latin = match latin {
        Some(Value::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    Rules::from_settings(&t, latin)
}

fn ts(s: &str) -> String {
    crate::tc("Segmenting", "", s)
}

/// 指令的名字（預覽的標題）。
#[must_use]
pub fn title(id: &str) -> String {
    match id {
        "lyric.seg.merge" => ts("合併單位"),
        "lyric.seg.mergePrev" => ts("與前一單位合併"),
        "lyric.seg.resegLine" => ts("依規則重切本行"),
        "lyric.seg.resegAll" => ts("依規則重切全曲"),
        "lyric.seg.kanaMerge" => ts("合併 ん 與拉長的母音"),
        "lyric.seg.split" => ts("分割單位"),
        _ => ts("切分"),
    }
}

/// 指令 ID → 核心的動作（重切的「手動調整過的行也重切」另外給）。
#[must_use]
pub fn action(id: &str, include_manual: bool) -> Option<SegAction> {
    Some(match id {
        "lyric.seg.merge" => SegAction::Merge,
        "lyric.seg.mergePrev" => SegAction::MergePrev,
        "lyric.seg.resegLine" => SegAction::Reseg {
            all: false,
            include_manual,
        },
        "lyric.seg.resegAll" => SegAction::Reseg {
            all: true,
            include_manual,
        },
        "lyric.seg.kanaMerge" => SegAction::KanaMerge,
        _ => return None,
    })
}

/// 拒絕的原因（Qt 版 `seg_refusal_text`，退回 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: SegPlanRefusal) -> String {
    use karastella_core::edit::seg::SegRefusal;
    match r {
        SegPlanRefusal::NotSegmentable => ts("翻譯、羅馬字軌的行不切分（整行一個單位）。"),
        SegPlanRefusal::NothingToDo => ts("依目前的切分規則，沒有需要變更的行。"),
        SegPlanRefusal::Stale => ts("文件已變更，請重新執行。"),
        SegPlanRefusal::Seg(SegRefusal::NotLyric) => ts("這一行沒有單位。"),
        SegPlanRefusal::Seg(SegRefusal::HasReadings) => ts(
            "讀音無法套用新的切分（跨越多個單位的讀音與其他讀音重疊，或讀音的第一個時間無處可放），本次未執行。",
        ),
        SegPlanRefusal::Seg(SegRefusal::NoUnit) => ts("沒有可合併的其他單位。"),
        SegPlanRefusal::Seg(SegRefusal::CannotSplit) => ts("只有一個字的單位無法分割。"),
        SegPlanRefusal::Seg(SegRefusal::Unchanged) => ts("切分沒有變更。"),
        SegPlanRefusal::RangeAcrossLines => {
            ts("選取的單位跨越多行：合併單位僅限同一行；如需合併行，請使用「與下一行合併」。")
        }
        SegPlanRefusal::NoAnchor => ts("範圍前後找不到有時間的錨點，或範圍內均已有時間。"),
        SegPlanRefusal::ReadOnly => crate::tc("Editing", "", "此文件僅供檢視，無法修改。"),
        SegPlanRefusal::NoSelection => crate::tc("Editing", "", "先選一個單位或行。"),
    }
}

/// 合併、分割讀音段不做的原因。
#[must_use]
pub fn reading_refusal_text(r: karastella_core::edit::session::ReadingRefusal) -> String {
    use karastella_core::edit::session::ReadingRefusal as R;
    match r {
        R::Unchanged => ts("同一份讀音中沒有可合併的其他段（尚未分段的讀音原本即為一份）。"),
        R::BadSplit => ts("分割點不得位於拗音、小寫的假名或組合字元之前。"),
        R::ReadOnly => crate::tc("Editing", "", "此文件僅供檢視，無法修改。"),
        R::Stale => ts("文件已變更，請重新執行。"),
        _ => crate::tc("Editing", "", "先選一個單位或行。"),
    }
}

/// 一行的單位：（文字, 有效時間）。
fn units(l: &Line, offset: i64) -> Vec<(String, Option<i64>)> {
    l.words
        .iter()
        .map(|w| (w.text.clone(), w.start.map(|m| i64::from(m.get()) + offset)))
        .collect()
}

/// 「た」（伴唱、強調）：合併時選留哪一個單位的聲部與強調（Qt 版 `attr_text`）。
fn attr_text(text: &str, part: Option<karastella_core::ir::Part>, emphasis: bool) -> String {
    let mut names = vec![match part {
        Some(_) => crate::studio_tracks::part_text(part),
        None => ts("無聲部"),
    }];
    names.extend(emphasis.then(|| ts("強調")));
    ts("「{0}」（{1}）")
        .replace("{0}", text)
        .replace("{1}", &names.join(&ts("、")))
}

/// ［な 00:12.800］［っ —］
fn units_text(u: &[(String, Option<i64>)]) -> String {
    u.iter()
        .map(|(t, ms)| {
            ts("［{0} {1}］").replace("{0}", t).replace(
                "{1}",
                &ms.map_or("—".to_string(), crate::studio_table::time_text),
            )
        })
        .collect()
}

/// 跳至位置的目標：（軌, 行, 單位）；那一行現在不在表上時 None。
pub type Jump = Option<(Id, Id, usize)>;

/// 試算結果換成預覽的列、跳至位置的目標（軌, 行, 單位）、會丟的時間個數。
#[must_use]
pub fn rows(s: &Session, plan: &SegPlan) -> (Vec<Row>, Vec<Jump>, usize) {
    let offset = karastella_core::time::offset_of(s.document());
    let (mut out, mut jumps, mut losses) = (Vec::new(), Vec::new(), 0);
    for c in &plan.changes {
        let (before, after) = (units(&c.before, offset), units(&c.after, offset));
        let first = before
            .iter()
            .zip(after.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(before.len().min(after.len()));
        let at = s.row_of(c.track, c.before.id);
        let number = at
            .and_then(|i| s.row_view(i))
            .map(|v| crate::studio_table::row_of(&v, None).number.to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "—".into());
        let mut lost: Vec<String> = c
            .losses
            .iter()
            .map(|l| {
                let ms = i64::from(l.value.get()) + offset;
                ts(if l.end { "結束 {0}" } else { "時間 {0}" })
                    .replace("{0}", &crate::studio_table::time_text(ms))
            })
            .collect();
        for r in &c.readings_lost {
            if r.times.is_empty() {
                lost.push(ts("讀音「{0}」").replace("{0}", &r.text));
            } else {
                let times: Vec<String> = r
                    .times
                    .iter()
                    .map(|m| crate::studio_table::time_text(i64::from(m.get()) + offset))
                    .collect();
                lost.push(
                    ts("讀音「{0}」（時間 {1}）")
                        .replace("{0}", &r.text)
                        .replace("{1}", &times.join(&ts("、"))),
                );
            }
        }
        losses += c.losses.len() + c.readings_lost.iter().map(|r| r.times.len()).sum::<usize>();
        let unit = if first < after.len() { first } else { 0 };
        if shows_text(c) {
            out.push(Row {
                line: number.clone(),
                place: ts("第 {0} 個單位").replace("{0}", &(first + 1).to_string()),
                before: units_text(&before),
                after: units_text(&after),
                result: if !c.losses.is_empty() || !c.readings_lost.is_empty() {
                    Outcome::Loses
                } else {
                    Outcome::Modified
                },
                lost: if lost.is_empty() {
                    "—".into()
                } else {
                    lost.join(&ts("、"))
                },
                choice: "—".into(),
                pick: Pick::None,
                jump: at.map(|_| (c.before.id, Some(unit))),
                readings: c.readings_lost.len(),
            });
            jumps.push(at.map(|_| (c.track, c.before.id, unit)));
        }
        // 合成一個的單位聲部或強調不同：一項一列，選留哪一個的（tap-flow §5.1；預設起點字那一個）
        for a in &c.attr_choices {
            let names: Vec<String> = a
                .options
                .iter()
                .map(|(text, part, emphasis)| attr_text(text, *part, *emphasis))
                .collect();
            let new = c.after.words.iter().find(|w| w.id == a.word).map(|w| {
                let ms = w.start.map(|m| i64::from(m.get()) + offset);
                units_text(&[(w.text.clone(), ms)])
            });
            out.push(Row {
                line: number.clone(),
                place: ts("第 {0} 個單位").replace("{0}", &(first + 1).to_string()),
                before: names.join("＋"),
                after: new.unwrap_or_else(|| "—".into()),
                result: Outcome::Choose,
                lost: ts("聲部與強調"),
                choice: String::new(),
                pick: Pick::Attr(a.word, names, a.chosen),
                jump: at.map(|_| (c.before.id, Some(unit))),
                readings: 0,
            });
            jumps.push(at.map(|_| (c.track, c.before.id, unit)));
        }
        // 取代時改到的讀音：一份一列
        for r in &c.readings_changed {
            losses += r.times.len();
            let times: Vec<String> = r
                .times
                .iter()
                .map(|m| {
                    let ms = i64::from(m.get()) + offset;
                    ts("時間 {0}").replace("{0}", &crate::studio_table::time_text(ms))
                })
                .collect();
            let named = |x: &str| ts("讀音「{0}」").replace("{0}", x);
            out.push(Row {
                line: number.clone(),
                place: r.unit.map_or_else(
                    || ts("整行假名"),
                    |u| ts("第 {0} 個單位").replace("{0}", &(u + 1).to_string()),
                ),
                before: named(&r.before),
                after: if r.after.is_empty() {
                    "—".into()
                } else {
                    named(&r.after)
                },
                result: if !times.is_empty() || r.after.is_empty() {
                    Outcome::Loses
                } else {
                    Outcome::Modified
                },
                lost: if times.is_empty() {
                    "—".into()
                } else {
                    times.join(&ts("、"))
                },
                choice: "—".into(),
                pick: Pick::None,
                jump: at.map(|_| (c.before.id, r.unit)),
                readings: usize::from(r.after.is_empty()),
            });
            jumps.push(at.map(|_| (c.track, c.before.id, r.unit.unwrap_or(0))));
        }
        // 換掉起點字、預設保留時間的單位：一項一列（原地改字；tap-flow §6.1 第 4 點）；不勾＝這個時間不留（drop）
        for k in &c.choices {
            let ms = i64::from(k.value.get()) + offset;
            let new = c
                .after
                .words
                .iter()
                .find(|w| w.id == k.word)
                .map(|w| w.text.clone());
            out.push(Row {
                line: number.clone(),
                place: ts("第 {0} 個單位").replace("{0}", &(first + 1).to_string()),
                before: units_text(&[(k.text.clone(), Some(ms))]),
                after: new.map_or("—".into(), |t| units_text(&[(t, k.keep.then_some(ms))])),
                result: Outcome::Choose,
                lost: if k.keep {
                    "—".into()
                } else {
                    ts("時間 {0}").replace("{0}", &crate::studio_table::time_text(ms))
                },
                choice: ts("保留這個時間"),
                pick: Pick::Check(k.keep),
                jump: at.map(|_| (c.before.id, Some(unit))),
                readings: 0,
            });
            jumps.push(at.map(|_| (c.track, c.before.id, unit)));
        }
    }
    (out, jumps, losses)
}

/// 這一行的文字那一列要不要列：只改到讀音的行沒有東西可看，只列讀音。
fn shows_text(c: &karastella_core::edit::session::SegChange) -> bool {
    let units =
        |l: &Line| -> Vec<_> { l.words.iter().map(|w| (w.text.clone(), w.start)).collect() };
    c.readings_changed.is_empty()
        || !c.losses.is_empty()
        || !c.readings_lost.is_empty()
        || units(&c.before) != units(&c.after)
}

/// 和 [`rows`] 一列一列對齊：「保留這個時間」那一列是那個單位的 id（取消勾選時放進 drop），其他列是 None。
#[must_use]
pub fn keep_words(plan: &SegPlan) -> Vec<Option<Id>> {
    let mut out = Vec::new();
    for c in &plan.changes {
        out.extend(shows_text(c).then_some(None));
        out.extend(c.attr_choices.iter().map(|_| None));
        out.extend(c.readings_changed.iter().map(|_| None));
        out.extend(c.choices.iter().map(|k| Some(k.word)));
    }
    out
}

/// 重算的結果：列、摘要、會丟幾個時間、和列對齊的「保留這個時間」單位（[`keep_words`]）。
pub type Replanned = (Vec<Row>, String, usize, Vec<Option<Id>>);

/// 影響預覽的「保留這個時間」接上：勾選改了就照新的不留清單（drop）請呼叫端重做同一個動作的試算（`plan_again`），
/// 換掉預覽的內容（Qt 版 `_on_check` → `replan`）。`count`：套用按鈕寫的處數（None＝列數）。
pub fn wire_keep(
    dlg: &crate::StudioImpactDialog,
    keys: Vec<Option<Id>>,
    count: Option<usize>,
    plan_again: impl Fn(&[Id]) -> Option<Replanned> + 'static,
) {
    let keys = std::rc::Rc::new(std::cell::RefCell::new(keys));
    let drop: std::rc::Rc<std::cell::RefCell<Vec<Id>>> = std::rc::Rc::default();
    crate::studio_impact::with_choices(
        dlg,
        move |d, rows, on| {
            let words: Vec<Id> = {
                let keys = keys.borrow();
                rows.iter()
                    .filter_map(|&i| keys.get(i).copied().flatten())
                    .collect()
            };
            if words.is_empty() {
                return;
            }
            let now = {
                let mut dr = drop.borrow_mut();
                dr.retain(|w| !words.contains(w));
                if !on {
                    dr.extend(&words);
                }
                dr.clone()
            };
            if let Some((rows, summary, losses, k)) = plan_again(&now) {
                *keys.borrow_mut() = k;
                crate::studio_impact::fill(d, &rows, &summary, losses, count);
                crate::studio_impact::resync();
                println!("影響預覽：重算（不留 {} 個時間）", now.len());
            }
        },
        |_, _, _| {},
    );
}

/// 預覽上方的摘要（Qt 版 `summary`）。
#[must_use]
pub fn summary(plan: &SegPlan, losses: usize) -> String {
    let mut parts = vec![ts("影響 {0} 行").replace("{0}", &plan.changes.len().to_string())];
    parts.push(if losses > 0 {
        ts("將捨棄 {0} 個時間").replace("{0}", &losses.to_string())
    } else {
        ts("沒有將捨棄的時間")
    });
    let keeps: usize = plan.changes.iter().map(|c| c.choices.len()).sum();
    if keeps > 0 {
        parts.push(
            ts("{0} 處變更了單位的第一個字（預設保留時間）").replace("{0}", &keeps.to_string()),
        );
    }
    let dropped: usize = plan.changes.iter().map(|c| c.readings_lost.len()).sum();
    if dropped > 0 {
        parts.push(ts("{0} 份讀音的親文字已變更，將會捨棄").replace("{0}", &dropped.to_string()));
    }
    let changed: usize = plan.changes.iter().map(|c| c.readings_changed.len()).sum();
    if changed > 0 {
        parts.push(ts("變更 {0} 份讀音").replace("{0}", &changed.to_string()));
    }
    let conflicts: usize = plan.changes.iter().map(|c| c.attr_choices.len()).sum();
    if conflicts > 0 {
        parts.push(
            ts("{0} 處聲部或強調不同，請選擇保留哪一個").replace("{0}", &conflicts.to_string()),
        );
    }
    if plan.skipped_manual > 0 {
        parts.push(ts("略過 {0} 行手動調整過的").replace("{0}", &plan.skipped_manual.to_string()));
    }
    if plan.skipped_readings > 0 {
        parts.push(
            ts("略過 {0} 行（讀音無法套用新的切分）")
                .replace("{0}", &plan.skipped_readings.to_string()),
        );
    }
    parts.join(&ts("；"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn studio_defaults_merge_hatsuon_and_your_settings_win() {
        let r = rules(None, None);
        assert!(r.hatsuon && r.vowel_long && r.vowel_pair);
        let mut m = BTreeMap::new();
        m.insert("hatsuon".to_string(), Value::Bool(false));
        let r = rules(Some(&Value::Table(m)), None);
        assert!(!r.hatsuon && r.vowel_long);
        assert!(action("lyric.seg.split", false).is_none());
        assert_eq!(
            action("lyric.seg.resegAll", true),
            Some(SegAction::Reseg {
                all: true,
                include_manual: true
            })
        );
    }
}
