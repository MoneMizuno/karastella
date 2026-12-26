//! 文字面板（studio-ui §1.4、§2.2「套用文字面板的變更…」、§4.5；design/tap-flow §6.2；Qt 版 `apps/karastella_studio/textpanel.py`）。
//!
//! - 整首主歌詞的純文字，一行一行（大量貼上、分行、改字）；只有主軌（studio-ui §1.9）。
//! - 打字不會馬上改歌詞表：按「套用…」（Ctrl+Enter）才寫回，**一律先開影響預覽**：新增、刪除、修改各幾行，會丟的時間逐項列出；
//!   修改的行裡換掉起點字的照原地改字附「保留這個時間」（可以取消）；刪除的行可以在「你的選擇」配到某一行新增的行（搬動過的行），時間跟過去。
//!   一步就能復原。「捨棄」回到歌詞表目前的文字。
//! - 沒有未套用的變更時，歌詞表一改，面板跟著換成新的文字；有的話留著你打的，上方寫明歌詞表在你打字之後改過了（套用時照當下的歌詞表比）。
//!
//! 這裡是和畫面無關的部分（字、預覽的列與選擇）；畫面在 `ui/textpanel.slint`（是主視窗右欄的上半部），接線在 `studio_app.rs`。

use std::collections::BTreeMap;

use karastella_core::edit::session::{TextPlan, TextRefusal};
use karastella_core::ir::Id;

use crate::studio_impact::{Outcome, Pick, Row};

fn t(s: &str) -> String {
    crate::tc("TextPanel", "", s)
}

/// 面板預設收起（PV-32）。
pub const VISIBLE_BY_DEFAULT: bool = false;

/// 變更的種類的字。
#[must_use]
pub fn what_text(what: &str) -> String {
    match what {
        "inserted" => t("新增"),
        "deleted" => t("刪除"),
        "modified" => t("修改"),
        "unpaired" => t("同時歌詞的配對行解除配對並保留"),
        "pair_deleted" => t("一併刪除配對行"),
        other => other.to_string(),
    }
}

/// 不做的原因。
#[must_use]
pub fn refusal_text(r: TextRefusal) -> String {
    match r {
        TextRefusal::Unchanged => t("與歌詞表的文字相同，無需套用。"),
        TextRefusal::BadPair => t("僅可將刪除的行配對到新增的行。"),
        TextRefusal::Stale => t("文件已變更，請重新執行。"),
        TextRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
    }
}

/// 面板上方的說明：有沒有未套用的變更、歌詞表在你打字之後改過沒。開頭的 ⚠ 拿掉（畫面上另外畫向量）。
#[must_use]
pub fn note(dirty: bool, changed_since: bool) -> (String, bool) {
    if dirty && changed_since {
        (
            t("⚠ 您輸入之後歌詞表已變更：套用時將依目前的歌詞表比對。")
                .trim_start_matches(['⚠', ' ', '\u{3000}'])
                .to_string(),
            true,
        )
    } else if dirty {
        (t("有尚未套用的變更（Ctrl+Enter 套用）。"), false)
    } else {
        (
            t("主歌詞的文字，逐行列出；修改後請按「套用…」寫回歌詞表。"),
            false,
        )
    }
}

/// 預覽一列的「你的選擇」對應到什麼：沒有、保留這個時間（那個單位）、搬動過的行（舊的第幾行；選項第 0 個＝刪除，之後是新的第幾行）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    None,
    Keep(Id),
    Pair { old: usize, targets: Vec<usize> },
}

/// 手動配對與不留的時間（套用前在預覽裡改的）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// 舊的第 i 行 → 新的第 j 行
    pub pairs: BTreeMap<usize, usize>,
    pub drop: Vec<Id>,
}

impl Choices {
    #[must_use]
    pub fn pairs(&self) -> Vec<(usize, usize)> {
        self.pairs.iter().map(|(a, b)| (*a, *b)).collect()
    }

    /// 「你的選擇」改了：勾選（保留這個時間）或下拉（配到哪一行）。回傳有沒有變。
    pub fn change(&mut self, key: &Key, checked: Option<bool>, option: Option<usize>) -> bool {
        match (key, checked, option) {
            (Key::Keep(w), Some(on), _) => {
                let before = self.drop.clone();
                self.drop.retain(|x| x != w);
                if !on {
                    self.drop.push(*w);
                }
                before != self.drop
            }
            (Key::Pair { old, targets }, _, Some(k)) => {
                let before = self.pairs.clone();
                match k.checked_sub(1).and_then(|i| targets.get(i)) {
                    Some(&new) => {
                        self.pairs.insert(*old, new);
                    }
                    None => {
                        self.pairs.remove(old);
                    }
                }
                before != self.pairs
            }
            _ => false,
        }
    }
}

fn time_text(ms: i64) -> String {
    crate::studio_table::time_text(ms)
}

fn ts(s: &str) -> String {
    crate::tc("Segmenting", "", s)
}

/// 試算結果換成預覽的列、每一列的選擇、會丟的時間個數（Qt 版 `rows`）。`offset`：全曲偏移（有效時間＝標籤＋偏移）；
/// `lines`：主軌目前每一行的識別碼（跳至位置用）。
#[must_use]
pub fn rows(
    plan: &TextPlan,
    choices: &Choices,
    offset: i64,
    lines: &[karastella_core::ir::Id],
) -> (Vec<Row>, Vec<Key>, usize) {
    let mut inserted: Vec<(usize, String)> = plan
        .items
        .iter()
        .filter(|it| it.what == "inserted")
        .filter_map(|it| it.new.map(|n| (n, it.after.clone())))
        .collect();
    inserted.sort_by_key(|x| x.0);
    let (mut out, mut keys, mut losses) = (Vec::new(), Vec::new(), 0usize);
    let dash = |s: &str| {
        if s.is_empty() {
            "—".to_string()
        } else {
            s.to_string()
        }
    };
    for it in &plan.items {
        let mut lost: Vec<String> = it
            .losses
            .iter()
            .map(|l| {
                ts(if l.end { "結束 {0}" } else { "時間 {0}" })
                    .replace("{0}", &time_text(i64::from(l.value.get()) + offset))
            })
            .collect();
        for r in &it.readings_lost {
            if r.times.is_empty() {
                lost.push(ts("讀音「{0}」").replace("{0}", &r.text));
            } else {
                let times: Vec<String> = r
                    .times
                    .iter()
                    .map(|m| time_text(i64::from(m.get()) + offset))
                    .collect();
                lost.push(
                    ts("讀音「{0}」（時間 {1}）")
                        .replace("{0}", &r.text)
                        .replace("{1}", &times.join(&ts("、"))),
                );
            }
        }
        losses += it.losses.len()
            + it.readings_lost
                .iter()
                .map(|r| r.times.len())
                .sum::<usize>();
        let number = match (it.new, it.old) {
            (Some(n), _) => t("第 {0} 行").replace("{0}", &(n + 1).to_string()),
            (None, Some(o)) => t("原第 {0} 行").replace("{0}", &(o + 1).to_string()),
            _ => "—".into(),
        };
        let loses = !it.losses.is_empty() || !it.readings_lost.is_empty();
        let manual = it.what == "modified"
            && it
                .old
                .is_some_and(|o| choices.pairs.get(&o) == it.new.as_ref());
        // 新增的行還不在文件裡，沒有位置
        let at = it.old.and_then(|o| lines.get(o)).map(|l| (*l, None));
        let mut row = Row {
            line: number.clone(),
            place: what_text(it.what),
            before: dash(&it.before),
            after: dash(&it.after),
            result: if loses {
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
            jump: at,
            readings: 0,
        };
        let mut key = Key::None;
        if let Some(old) = it.old
            && ((it.what == "deleted" && !inserted.is_empty()) || manual)
        {
            // 搬動過的行：配到某一行新增的行，時間跟過去
            let mut targets: Vec<(usize, String)> = inserted.clone();
            if manual && let Some(n) = it.new {
                targets.push((n, it.after.clone()));
                targets.sort_by_key(|x| x.0);
            }
            let mut options = vec![t("刪除（將捨棄時間）")];
            options.extend(targets.iter().map(|(n, text)| {
                t("配到第 {0} 行「{1}」")
                    .replace("{0}", &(n + 1).to_string())
                    .replace("{1}", text)
            }));
            let chosen = if manual {
                it.new
                    .and_then(|n| targets.iter().position(|x| x.0 == n))
                    .map_or(0, |i| i + 1)
            } else {
                0
            };
            row.result = if loses {
                Outcome::Loses
            } else {
                Outcome::Choose
            };
            row.choice = String::new();
            row.pick = Pick::Options(options, chosen);
            key = Key::Pair {
                old,
                targets: targets.iter().map(|x| x.0).collect(),
            };
        }
        out.push(row);
        keys.push(key);
        for k in &it.choices {
            let ms = i64::from(k.value.get()) + offset;
            out.push(Row {
                line: number.clone(),
                place: t("變更了單位的第一個字"),
                before: format!("{} {}", k.text, time_text(ms)),
                after: if k.keep {
                    time_text(ms)
                } else {
                    k.text.clone()
                },
                result: Outcome::Choose,
                lost: if k.keep {
                    "—".into()
                } else {
                    ts("時間 {0}").replace("{0}", &time_text(ms))
                },
                choice: ts("保留這個時間"),
                pick: Pick::Check(k.keep),
                jump: at,
                readings: 0,
            });
            keys.push(Key::Keep(k.word));
        }
    }
    (out, keys, losses)
}

/// 預覽上方的摘要（Qt 版 `summary`）。
#[must_use]
pub fn summary(plan: &TextPlan, losses: usize) -> String {
    let mut parts = vec![
        t("新增 {0} 行、刪除 {1} 行、修改 {2} 行")
            .replace("{0}", &plan.inserted.to_string())
            .replace("{1}", &plan.deleted.to_string())
            .replace("{2}", &plan.modified.to_string()),
        if losses > 0 {
            ts("將捨棄 {0} 個時間").replace("{0}", &losses.to_string())
        } else {
            ts("沒有將捨棄的時間")
        },
    ];
    if plan.deleted > 0 && plan.inserted > 0 {
        parts.push(t(
            "移動過的行視為刪除＋新增：在「您的選擇」欄配對到新的位置，時間即會隨之移動",
        ));
    }
    parts.join(&ts("；"))
}

/// 套用按鈕寫的處數（新增＋刪除＋修改）。
#[must_use]
pub fn count(plan: &TextPlan) -> usize {
    plan.inserted + plan.deleted + plan.modified
}

/// 面板的字（右欄上半部的標題列與按鈕）。
pub fn texts(p: &crate::StudioTextTab<'_>) {
    p.set_title(t("文字").into());
    p.set_apply_text(t("套用…").into());
    p.set_discard_text(t("捨棄").into());
}

/// 編輯框的字型：主軌的歌詞字型（PV-408，和歌詞表同一套；認不出＝介面預設）。
#[must_use]
pub fn main_font(doc: &karastella_core::ir::Document) -> &'static str {
    doc.tracks
        .iter()
        .find(|t| t.role == karastella_core::ir::TrackRole::Main)
        .and_then(|m| crate::studio_table::track_families(doc).get(&m.id).copied())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::session::Session;
    use karastella_core::plugins::host::{Host, NoCalls};
    use karastella_core::segment::Rules;
    use karastella_core::settings::Settings;

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .expect("讀得進來");
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    const SAMPLE: &str = "[00:01.00]<00:01.00>一<00:01.50>行<00:02.00>\n[00:03.00]<00:03.00>二<00:03.50>行<00:04.00>\n";

    #[test]
    fn moved_line_offers_pairing_and_choice_moves_the_times() {
        let mut s = session(SAMPLE);
        assert_eq!(s.panel_text().lines().collect::<Vec<_>>(), ["一行", "二行"]);
        // 把第 1 行搬到最後：算刪除＋新增，刪除那一列可以配到新增的那一行
        let plan = s
            .text_plan("二行\n一行", &[], &[], &Rules::default())
            .expect("試算");
        let mut c = Choices::default();
        let (shown, keys, losses) = rows(&plan, &c, 0, &[]);
        assert!(losses > 0, "沒配對時時間會丟");
        let (i, key) = keys
            .iter()
            .enumerate()
            .find(|(_, k)| matches!(k, Key::Pair { .. }))
            .expect("有一列可以配對");
        let Pick::Options(opts, chosen) = &shown[i].pick else {
            panic!("那一列是下拉")
        };
        assert_eq!(*chosen, 0);
        assert!(opts.len() >= 2);
        assert!(c.change(key, None, Some(1)));
        let plan2 = s
            .text_plan("二行\n一行", &c.pairs(), &c.drop, &Rules::default())
            .expect("重算");
        let (_, _, losses2) = rows(&plan2, &c, 0, &[]);
        assert!(losses2 < losses, "配對之後時間跟過去");
        // 改回「刪除」
        let key = key.clone();
        assert!(c.change(&key, None, Some(0)));
        assert!(c.pairs.is_empty());
    }

    #[test]
    fn same_text_is_refused_and_notes_follow_state() {
        let mut s = session(SAMPLE);
        let text = s.panel_text();
        assert_eq!(
            s.text_plan(&text, &[], &[], &Rules::default()).unwrap_err(),
            TextRefusal::Unchanged
        );
        assert!(!note(false, false).1);
        assert!(note(true, true).1);
        assert!(!note(true, true).0.starts_with('⚠'));
    }
}
